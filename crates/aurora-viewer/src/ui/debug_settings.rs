// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/llfloatersettingsdebug.cpp,
//   newview/llfloatersettingsdebug.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Beq Janus (FS:Beq, changed-setting marker and filter)
//   [Second Life viewer] llui/llspinctrl.cpp, llui/lllineeditor.cpp,
//   llui/llfloater.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The Debug Settings window (Advanced.ShowDebugSettings), every setting by
//! its name, over `settings/registry.rs`.
//!
//! Port of LLFloaterSettingsDebug (indra/newview/llfloatersettingsdebug.cpp,
//! floater_settings_debug.xml, originally LGPL 2.1): the search in the names
//! and the comments, "Show changed settings only" (DebugSettingsHideDefault),
//! the star of a changed setting, the editor of the value's type, Copy name,
//! Reset to default, and the DebugSettingsWarning notification with its
//! "ignore". A setting RLVa holds is greyed, as `updateControl` does.
//!
//! Differences: the names are Aurora's own (`camera.fov`), its settings being
//! typed fields (the Legacy names are in Preferences' code comments); the
//! comment of a setting is what Preferences says of it, in the interface's
//! language, and a setting Preferences does not show has only its name; a
//! setting's bounds are those of a settings file, and a value its type refuses
//! is refused with the reason. No sanity warning (SanityCheck): the bounds
//! already apply. A change is saved at once, as Quick preferences and
//! Phototools do: Firestorm, Alchemy and the Second Life viewer leave it to
//! the next save of the settings file, and a crash before that loses it
//! (#7273).

use super::options::cx::fold;
use super::widgets::{self, ActionKind, Floater};
use crate::build::ui::escape_pressed;
use crate::settings::Settings;
use crate::settings::registry::{self, Entry, Kind, Locks};
use crate::theme::Palette;
use aurora_i18n::tr;
use egui::{RichText, Vec2};
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// The window's id (Floater.ToggleOrBringToFront "settings_debug").
pub const WINDOW: &str = "debug_settings";

const WIDTH: f32 = 720.0;
const HEIGHT: f32 = 520.0;
const LIST_W: f32 = 340.0;
const GAP: f32 = 12.0;
const BUTTON: Vec2 = Vec2::new(0.0, 28.0);
/// How often the values are read again while the window is open: another
/// window may change them, and reading all of them each frame is wasted work.
const REFRESH: Duration = Duration::from_millis(500);
/// "Copied" stays on the button this long.
const COPIED_FOR: Duration = Duration::from_secs(2);

/// What Preferences says of a setting: its row's label, its hint and the
/// label's other names (`prefs-keywords-<key>`, lower case).
type Words = (String, String, Vec<String>);

/// A number being typed.
#[derive(Clone, Copy)]
struct Typed {
    /// The last one the text read as.
    value: f64,
    /// The text reads as a number now.
    valid: bool,
}

/// What the window asks of the app.
#[derive(Default)]
pub struct Out {
    /// A setting changed: applied by the frame's settings pass.
    pub changed: bool,
    /// Changes to save, once the button is released.
    pub save: bool,
}

#[derive(Default)]
pub struct DebugSettingsUi {
    filter: String,
    selected: Option<String>,
    /// `registry::defaults`, read once.
    defaults: Option<Value>,
    /// Every setting, as of `read_at`.
    entries: Vec<Entry>,
    read_at: Option<Instant>,
    /// By path, as the catalogue and the money write them
    /// (`describe_settings`).
    words: HashMap<String, Words>,
    /// The `aurora_i18n::changes` the words were read at.
    words_changes: u64,
    /// The settings the search finds, whatever their values.
    found: Option<Found>,
    /// The warning was answered since the window opened.
    warned: bool,
    was_open: bool,
    /// The text being typed in the selected setting's field, not given yet.
    typing: Option<String>,
    /// The numbers being typed in its fields, not given yet, by their place
    /// in the value (0 but for a vector).
    typed: HashMap<usize, Typed>,
    /// Why the last value was refused.
    refused: Option<String>,
    copied: Option<Instant>,
    /// Changed since the last save, waiting for the button's release.
    unsaved: bool,
}

/// What a search finds, kept until the search, the settings or their words
/// change: indices of `entries`.
struct Found {
    /// The search, folded.
    query: String,
    typed: Vec<usize>,
    /// The second look (`near`), taken once nothing listed matches as typed.
    near: Option<Vec<usize>>,
}

/// The words of `key`: its own row's, or those of the nearest row that edits
/// a whole section holding it.
fn words_of<'a>(words: &'a HashMap<String, Words>, key: &str) -> Option<&'a Words> {
    let mut at = key;
    loop {
        if let Some(found) = words.get(at) {
            return Some(found);
        }
        at = &at[..at.rfind('.')?];
    }
}

/// `onUpdateFilter`: the name or the comment holds the search, in any case.
/// Aurora also reads the other names Preferences' search knows the row by
/// ("view distance" finds `draw_distance`), and folds the texts as it does:
/// without accents, and "fps" finds the full width ＦＰＳ of Japanese.
fn matches(entry: &Entry, words: Option<&Words>, query: &str) -> bool {
    query.is_empty()
        || fold(&entry.key).contains(query)
        || words.is_some_and(|(label, hint, keywords)| {
            fold(label).contains(query) || fold(hint).contains(query) || keywords.iter().any(|k| fold(k).contains(query))
        })
}

/// The second look, once nothing matches as typed: every word of the query
/// is in the name, the label, the other names or the hint, or one letter off
/// a word of the first three ("shadwos"), as in Preferences. The hint only
/// as typed: its many words would find a near one for almost any typo.
fn near(entry: &Entry, words: Option<&Words>, query: &str) -> bool {
    let mut text = fold(&entry.key);
    let mut hint = String::new();
    if let Some((label, row_hint, keywords)) = words {
        text.push(' ');
        text.push_str(&fold(label));
        for k in keywords {
            text.push(' ');
            text.push_str(&fold(k));
        }
        hint = fold(row_hint);
    }
    crate::ui::search_words::every_word_near(query, &text, &hint)
}

/// A value as the list and the default line write it. A float is an `f32`
/// widened on its way through JSON: written back as one, 0.1 stays 0.1.
fn written(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(n) if n.is_f64() => n.as_f64().map_or_else(|| n.to_string(), |f| (f as f32).to_string()),
        Value::Array(items) => items.iter().map(written).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}

/// TYPE_COL4: four whole numbers named a colour are an `Rgba` (`colors.*`,
/// `build.new_prim_color`).
fn is_color(entry: &Entry) -> bool {
    entry.kind == (Kind::Vector { len: 4, whole: true }) && (entry.key.starts_with("colors.") || entry.key.ends_with("_color"))
}

fn kind_name(entry: &Entry) -> &'static str {
    if is_color(entry) {
        return tr!("debug-settings-type-color");
    }
    match entry.kind {
        Kind::Bool => tr!("debug-settings-type-bool"),
        Kind::Int => tr!("debug-settings-type-int"),
        Kind::Float => tr!("debug-settings-type-float"),
        Kind::Text => tr!("debug-settings-type-text"),
        Kind::Vector { .. } => tr!("debug-settings-type-vector"),
    }
}

impl DebugSettingsUi {
    /// The demo scenario: `warning` opens on the warning; otherwise no
    /// warning, `search` typed, the first match chosen.
    pub fn demo(&mut self, search: &str) {
        self.was_open = true;
        if search != "warning" {
            self.warned = true;
            self.filter = search.to_owned();
        }
    }

    /// The session ended: what was being typed goes with it. Given later, it
    /// would land in the next account's own settings (its automatic replies).
    pub fn session_ended(&mut self) {
        self.typing = None;
        self.typed.clear();
    }

    /// The window. A drag still waiting for its save when the window closes
    /// is saved too.
    pub fn show(&mut self, ctx: &egui::Context, p: &Palette, open: &mut bool, settings: &mut Settings, locks: Locks) -> Out {
        let changed = self.window(ctx, p, open, settings, locks);
        self.unsaved |= changed;
        // not at every frame of a drag
        let save = self.unsaved && !ctx.input(|i| i.pointer.any_down());
        self.unsaved &= !save;
        Out { changed, save }
    }

    /// The window drawn; true when a setting changed.
    fn window(&mut self, ctx: &egui::Context, p: &Palette, open: &mut bool, settings: &mut Settings, locks: Locks) -> bool {
        if !*open {
            let mut changed = false;
            // the list and the words are not worth keeping while closed
            if self.was_open {
                changed = self.give_typed(settings, locks);
                self.was_open = false;
                self.warned = false;
                self.entries = Vec::new();
                self.found = None;
                self.read_at = None;
                self.refused = None;
            }
            return changed;
        }
        self.was_open = true;
        self.refresh(settings);

        let mut changed = false;
        Floater::new(
            WINDOW,
            tr!("toolbar-command-debug-settings"),
            egui::Pos2::new(120.0, 80.0),
            Vec2::new(WIDTH, HEIGHT),
        )
        .show(ctx, p, open, |ui| {
            // Fixed areas, not rows sized by what they hold: a window grows
            // with its content, so content that fills its room and a little
            // more would widen the window at every frame.
            let width = ui.available_width();
            widgets::search_field(ui, p, &mut self.filter, tr!("debug-settings-search"), width);
            changed |= widgets::checkbox(ui, p, &mut settings.debug_settings_changed_only, tr!("debug-settings-changed-only")).changed();
            ui.add_space(6.0);
            let shown = self.shown(settings.debug_settings_changed_only);
            // `onUpdateFilter` selects the first match of a search
            if !self.filter.is_empty() && !shown.iter().any(|i| Some(&self.entries[*i].key) == self.selected.as_ref()) {
                let first = shown.first().map(|i| self.entries[*i].key.clone());
                changed |= self.select(first, settings, locks);
            }
            let (room, _) = ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
            let list = egui::Rect::from_min_size(room.min, Vec2::new(LIST_W.min(room.width() * 0.5), room.height()));
            let details = egui::Rect::from_min_max(egui::Pos2::new(list.right() + GAP, room.top()), room.max);
            let list_layout = egui::Layout::top_down_justified(egui::Align::LEFT);
            ui.scope_builder(egui::UiBuilder::new().max_rect(list).layout(list_layout), |ui| {
                if let Some(chosen) = self.list(ui, p, &shown) {
                    changed |= self.select(Some(chosen), settings, locks);
                }
            });
            let details_layout = egui::Layout::top_down(egui::Align::LEFT);
            ui.scope_builder(egui::UiBuilder::new().max_rect(details).layout(details_layout), |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(details));
                changed |= self.details(ui, p, settings, locks);
            });
        });
        changed |= self.warning(ctx, p, settings, open);
        changed
    }

    /// Reads the values when they may have moved, and the words when the
    /// interface changed catalogue (the user's file may have the bundled
    /// one's language) or money.
    fn refresh(&mut self, settings: &Settings) {
        let changes = aurora_i18n::changes();
        if self.words.is_empty() || self.words_changes != changes {
            self.words = crate::ui::options::describe_settings()
                .into_iter()
                .map(|(path, label, hint, keywords)| (path, (label, hint, keywords)))
                .collect();
            self.words_changes = changes;
            self.found = None;
        }
        if self.read_at.is_none_or(|at| at.elapsed() >= REFRESH) {
            self.read_entries(settings);
        }
    }

    fn read_entries(&mut self, settings: &Settings) {
        let defaults = self.defaults.get_or_insert_with(registry::defaults);
        let entries = registry::entries(settings, defaults);
        // the search reads their names, not their values
        if !entries.iter().map(|e| &e.key).eq(self.entries.iter().map(|e| &e.key)) {
            self.found = None;
        }
        self.entries = entries;
        self.read_at = Some(Instant::now());
    }

    /// The indices of the listed settings.
    fn shown(&mut self, changed_only: bool) -> Vec<usize> {
        let listed = |i: &usize| !changed_only || self.entries[*i].changed();
        let query = fold(self.filter.trim());
        if query.is_empty() {
            return (0..self.entries.len()).filter(listed).collect();
        }
        let search = |found: fn(&Entry, Option<&Words>, &str) -> bool| -> Vec<usize> {
            let found = |e: &Entry| found(e, words_of(&self.words, &e.key), &query);
            (0..self.entries.len()).filter(|i| found(&self.entries[*i])).collect()
        };
        let mut kept = self.found.take().filter(|f| f.query == query).unwrap_or_else(|| Found {
            query: query.clone(),
            typed: search(matches),
            near: None,
        });
        let mut shown: Vec<usize> = kept.typed.iter().copied().filter(listed).collect();
        if shown.is_empty() {
            let near = kept.near.get_or_insert_with(|| search(near));
            shown = near.iter().copied().filter(listed).collect();
        }
        self.found = Some(kept);
        shown
    }

    /// Shows `key`; true when the setting shown until now took what was typed
    /// for it.
    fn select(&mut self, key: Option<String>, settings: &mut Settings, locks: Locks) -> bool {
        if self.selected == key {
            return false;
        }
        let changed = self.give_typed(settings, locks);
        self.selected = key;
        self.refused = None;
        self.copied = None;
        changed
    }

    /// Gives the selected setting what is still being typed for it, when its
    /// field goes away with the focus: another setting chosen, the window
    /// closed. `LLFloater::closeFloater` releases the focus first, and a line
    /// editor that loses it commits its text (`LLLineEditor::onFocusLost`).
    fn give_typed(&mut self, settings: &mut Settings, locks: Locks) -> bool {
        let (text, typed) = (self.typing.take(), std::mem::take(&mut self.typed));
        let Some(entry) = self.selected_entry().filter(|e| !locks.locked(&e.key)) else {
            return false;
        };
        let value = match entry.kind {
            Kind::Text => text.map(|text| json!(text)),
            Kind::Int | Kind::Float => typed.get(&0).and_then(|t| t.given(&entry.value, entry.kind == Kind::Int)),
            Kind::Vector { whole, .. } => {
                let mut items = entry.value.as_array().cloned().unwrap_or_default();
                let mut edited = false;
                for (place, item) in items.iter_mut().enumerate() {
                    if let Some(new) = typed.get(&place).and_then(|t| t.given(item, whole)) {
                        *item = new;
                        edited = true;
                    }
                }
                edited.then_some(Value::Array(items))
            }
            Kind::Bool => None,
        };
        value.is_some_and(|value| self.apply(settings, &entry.key, value))
    }

    fn selected_entry(&self) -> Option<Entry> {
        let key = self.selected.as_ref()?;
        self.entries.iter().find(|e| &e.key == key).cloned()
    }

    /// The list; the setting clicked.
    fn list(&self, ui: &mut egui::Ui, p: &Palette, shown: &[usize]) -> Option<String> {
        let mut chosen = None;
        // what a selectable row takes, for the scroll bar to be true
        let row_h = ui.spacing().interact_size.y;
        let selected_row = shown.iter().position(|i| Some(&self.entries[*i].key) == self.selected.as_ref());
        widgets::search_scroll_to_row(ui, crate::ui::scroll_area::ScrollArea::vertical(), selected_row, row_h)
            .id_salt("debug_settings_list")
            .auto_shrink([false, false])
            .show_rows(ui, row_h, shown.len(), |ui, rows| {
                // a long name is cut, with the whole of it under the pointer
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                for index in rows {
                    let entry = &self.entries[shown[index]];
                    // the star of a changed setting (FS: changed_setting)
                    let mark = if entry.changed() { "* " } else { "  " };
                    let selected = self.selected.as_ref() == Some(&entry.key);
                    let text = RichText::new(format!("{mark}{}", entry.key)).monospace().size(11.5).color(p.ink);
                    if ui.selectable_label(selected, text).on_hover_text(&entry.key).clicked() {
                        chosen = Some(entry.key.clone());
                    }
                }
            });
        chosen
    }

    /// The selected setting; true when it changed.
    fn details(&mut self, ui: &mut egui::Ui, p: &Palette, settings: &mut Settings, locks: Locks) -> bool {
        let Some(entry) = self.selected_entry() else {
            ui.label(RichText::new(tr!("debug-settings-none-selected")).color(p.muted));
            return false;
        };
        ui.label(RichText::new(&entry.key).strong().color(p.ink));
        ui.label(RichText::new(kind_name(&entry)).size(11.5).color(p.muted));
        ui.add_space(4.0);
        match words_of(&self.words, &entry.key) {
            Some((label, hint, _)) => {
                ui.label(RichText::new(label).color(p.ink));
                if !hint.is_empty() {
                    ui.label(RichText::new(hint).size(11.5).color(p.muted));
                }
            }
            None => {
                ui.label(RichText::new(tr!("debug-settings-not-in-preferences")).size(11.5).color(p.muted));
            }
        }
        ui.add_space(8.0);

        let locked = locks.locked(&entry.key);
        // the field is the setting's own: what is typed for one never goes to
        // the next one shown at the same place
        let edited = ui
            .push_id(&entry.key, |ui| ui.add_enabled_ui(!locked, |ui| self.editor(ui, p, &entry)).inner)
            .inner;
        let mut changed = false;
        if let Some(value) = edited.filter(|_| !locked) {
            changed |= self.apply(settings, &entry.key, value);
        }
        if locked {
            // a lock that comes while typing ends it: nothing is given
            self.typing = None;
            self.typed.clear();
            ui.add_space(4.0);
            ui.label(RichText::new(tr!("debug-settings-rlva-locked")).size(11.5).color(p.muted));
        }
        if let Some(reason) = &self.refused {
            ui.add_space(4.0);
            ui.label(RichText::new(tr!("debug-settings-refused")).size(11.5).color(p.ink));
            ui.label(RichText::new(reason).size(11.5).color(p.muted));
        }
        ui.add_space(8.0);
        let default = written(&entry.default);
        ui.label(
            RichText::new(tr!("debug-settings-default", value = default.as_str()))
                .size(11.5)
                .color(p.muted),
        );
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            let copied = self.copied.is_some_and(|at| at.elapsed() < COPIED_FOR);
            let label = if copied {
                tr!("debug-settings-copied")
            } else {
                tr!("debug-settings-copy-name")
            };
            // the name only, as `onCopyToClipboard`: never a value
            if widgets::action_button(ui, p, "copy-filled", label, ActionKind::Flat, BUTTON).clicked() {
                ui.ctx().copy_text(entry.key.clone());
                self.copied = Some(Instant::now());
            }
            let can_reset = !locked && entry.changed();
            if widgets::action_button_if(ui, p, "restore", tr!("debug-settings-reset"), ActionKind::Flat, BUTTON, can_reset).clicked() {
                self.typing = None;
                self.typed.clear();
                changed |= self.apply(settings, &entry.key, entry.default.clone());
            }
        });
        changed
    }

    /// The editor of the value's kind; the new value when one was given.
    fn editor(&mut self, ui: &mut egui::Ui, p: &Palette, entry: &Entry) -> Option<Value> {
        match entry.kind {
            Kind::Bool => {
                let mut on = entry.value.as_bool().unwrap_or(false);
                widgets::switch(ui, p, &mut on).changed().then(|| json!(on))
            }
            Kind::Int => self.number(ui, 0, &entry.value, true),
            Kind::Float => self.number(ui, 0, &entry.value, false),
            Kind::Text => {
                let current = entry.value.as_str().unwrap_or_default();
                let mut text = self.typing.take().unwrap_or_else(|| current.to_owned());
                let response = ui.add(egui::TextEdit::singleline(&mut text).desired_width(f32::INFINITY));
                if text == current {
                    return None;
                }
                // given when typed in full, not at each letter: a half-typed
                // word is rarely a value of its type
                if response.has_focus() {
                    self.typing = Some(text);
                    return None;
                }
                (!escape_pressed(ui)).then(|| json!(text))
            }
            _ if is_color(entry) => {
                let mut color: crate::settings::Rgba = serde_json::from_value(entry.value.clone()).ok()?;
                widgets::color_button(ui, p, ("debug_settings_color", &entry.key), &mut color, true)
                    .changed()
                    .then(|| json!(color))
            }
            Kind::Vector { whole, .. } => {
                let mut items = entry.value.as_array().cloned().unwrap_or_default();
                let mut edited = false;
                ui.horizontal_wrapped(|ui| {
                    for (place, item) in items.iter_mut().enumerate() {
                        if let Some(new) = self.number(ui, place, item, whole) {
                            *item = new;
                            edited = true;
                        }
                    }
                });
                edited.then_some(Value::Array(items))
            }
        }
    }

    /// A number's field (0.1 per step, 1 for a whole number); the new value
    /// when one was given. A drag and the arrow keys give theirs at once; a
    /// typed one is given in full, by Enter or by leaving the field, and
    /// dropped by Escape, as `LLSpinCtrl::onEditorCommit` and `handleKeyHere`
    /// do (indra/llui/llspinctrl.cpp), the spinner of this window in Firestorm
    /// and the Second Life viewer (Alchemy's window has a property grid):
    /// `registry::set` brings a value within its bounds, and the first digit
    /// of 2500 would already become a minimum of 1000.
    fn number(&mut self, ui: &mut egui::Ui, place: usize, value: &Value, whole: bool) -> Option<Value> {
        let typed = self.typed.remove(&place);
        let mut n = typed.map_or_else(|| value.as_f64().unwrap_or(0.0), |t| t.value);
        // whether the text was read at this pass, and as a number
        let read = Cell::new(None);
        let editing = ui.memory(|m| m.has_focus(ui.next_auto_id()));
        let field = egui::DragValue::new(&mut n)
            .speed(if whole { 1.0 } else { 0.1 })
            .custom_parser(|text| {
                let number = parse(text);
                read.set(Some(number.is_some()));
                number
            });
        let field = if whole { field.fixed_decimals(0) } else { field.max_decimals(6) };
        let response = ui.add(field);
        if response.changed() && read.get().is_none() {
            return Some(number_value(n, whole));
        }
        // (egui reads the text again once the field is left, typed in or not)
        let typed = match read.get().filter(|_| editing) {
            Some(valid) => Typed { value: n, valid },
            None => typed?,
        };
        if response.has_focus() {
            self.typed.insert(place, typed);
            return None;
        }
        typed.given(value, whole).filter(|_| !escape_pressed(ui))
    }

    /// Gives the value; a refusal stays on screen with its reason.
    fn apply(&mut self, settings: &mut Settings, key: &str, value: Value) -> bool {
        match registry::set(settings, key, value) {
            Ok(()) => {
                self.refused = None;
                self.read_entries(settings);
                true
            }
            Err(reason) => {
                self.refused = Some(reason);
                false
            }
        }
    }

    /// DebugSettingsWarning: an alert with "do not show again".
    fn warning(&mut self, ctx: &egui::Context, p: &Palette, settings: &mut Settings, open: &mut bool) -> bool {
        if self.warned || settings.debug_settings_warning_ignored || !*open {
            return false;
        }
        let mut changed = false;
        widgets::Modal::new(egui::Id::unique("debug_settings_warning")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(RichText::new(tr!("debug-settings-warning-title")).size(15.0).strong().color(p.ink));
            ui.add_space(6.0);
            crate::ui::widgets::dialog_text(ui, RichText::new(tr!("debug-settings-warning-text")).size(12.5).color(p.muted));
            ui.add_space(8.0);
            let mut ignore = settings.debug_settings_warning_ignored;
            if widgets::checkbox(ui, p, &mut ignore, tr!("debug-settings-warning-ignore")).changed() {
                settings.debug_settings_warning_ignored = ignore;
                changed = true;
            }
            ui.add_space(10.0);
            if widgets::primary_button_sized(ui, p, tr!("common-ok"), Vec2::new(96.0, 28.0)).clicked() {
                self.warned = true;
            }
        });
        changed
    }
}

impl Typed {
    /// The value to give in place of `current`, when it is another one.
    fn given(self, current: &Value, whole: bool) -> Option<Value> {
        let same = current
            .as_f64()
            .is_some_and(|c| number_value(c, whole) == number_value(self.value, whole));
        (self.valid && !same).then(|| number_value(self.value, whole))
    }
}

/// A number as the settings hold it.
fn number_value(n: f64, whole: bool) -> Value {
    if whole { json!(n as i64) } else { json!(n as f32) }
}

/// Reads a typed number as egui does (spaces ignored, U+2212 as a minus), in
/// the interface's decimal separator too.
fn parse(text: &str) -> Option<f64> {
    let text: String = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| if c == '\u{2212}' { '-' } else { c })
        .collect();
    aurora_i18n::parse_number(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str, value: Value, default: Value) -> Entry {
        Entry {
            key: key.to_owned(),
            kind: Kind::Text,
            value,
            default,
        }
    }

    #[test]
    fn search_reads_the_name_and_the_words_in_any_case() {
        let e = entry("camera.fov", json!(""), json!(""));
        let words = (
            "Field of view".to_owned(),
            "The angle the camera sees".to_owned(),
            vec!["zoom level".to_owned()],
        );
        assert!(matches(&e, None, ""));
        assert!(matches(&e, None, "fov"));
        assert!(matches(&e, None, "camera.f"));
        assert!(!matches(&e, None, "angle"));
        assert!(matches(&e, Some(&words), "angle"));
        assert!(matches(&e, Some(&words), "field"));
        assert!(!matches(&e, Some(&words), "brightness"));
        assert!(matches(&e, Some(&words), "zoom"));
        // one letter off the name or the label, never the hint
        assert!(near(&e, Some(&words), "feild"));
        assert!(near(&e, None, "camere"));
        assert!(!near(&e, Some(&words), "angel"));
        // a word of the hint as typed, beside one letter off the label
        assert!(near(&e, Some(&words), "angle feild"));
    }

    /// The list finds a setting by the other names Preferences knows its row
    /// by, and by a typo only once nothing matches as typed.
    #[test]
    fn search_finds_a_setting_by_its_other_names_and_forgives_a_typo() {
        let s = Settings::default();
        let mut st = DebugSettingsUi::default();
        st.refresh(&s);
        let mut listed = |query: &str| -> Vec<String> {
            st.filter = query.to_owned();
            st.shown(false).into_iter().map(|i| st.entries[i].key.clone()).collect()
        };
        let view = listed("view distance");
        assert!(view.iter().any(|k| k == "draw_distance"), "{view:?}");
        let jelly = listed("jelly dolls");
        assert!(jelly.iter().any(|k| k.ends_with("max_complexity")), "{jelly:?}");
        let shadows = listed("shadwos");
        assert!(shadows.iter().any(|k| k.contains("shadow")), "{shadows:?}");
        assert!(listed("qzxwvk").is_empty());
    }

    /// The search is kept from frame to frame: the values read again and the
    /// "changed only" box still count, another search starts over.
    #[test]
    fn a_kept_search_follows_the_values_and_the_text() {
        let mut s = Settings::default();
        let mut st = DebugSettingsUi::default();
        st.read_entries(&s);
        let keys = |st: &mut DebugSettingsUi, changed_only: bool| -> Vec<String> {
            st.shown(changed_only).into_iter().map(|i| st.entries[i].key.clone()).collect()
        };
        st.filter = "show_huds".to_owned();
        assert_eq!(keys(&mut st, false), ["show_huds"]);
        assert!(!keys(&mut st, true).contains(&"show_huds".to_owned()));
        s.show_huds = !s.show_huds;
        st.read_entries(&s);
        assert!(st.found.is_some(), "the same settings: the search is kept");
        assert_eq!(keys(&mut st, true), ["show_huds"]);
        st.filter = "draw_distnace".to_owned();
        assert!(keys(&mut st, false).contains(&"draw_distance".to_owned()), "a letter off");
        st.filter.clear();
        assert_eq!(keys(&mut st, true), ["show_huds"]);
        assert_eq!(keys(&mut st, false).len(), st.entries.len());
    }

    /// The user's language file may have the code of the catalogue it
    /// replaces (`en`), and a grid a money of its own: the words, and the
    /// search kept, are taken again at both.
    #[test]
    fn the_words_follow_the_language_file_and_the_money() {
        // the catalogue and the money are shared by every test of a run: a
        // process of its own
        const ALONE: &str = "AURORA_TEST_SEARCH_CATALOGUE_ALONE";
        if std::env::var_os(ALONE).is_none() {
            let path = concat!(module_path!(), "::the_words_follow_the_language_file_and_the_money");
            let (_, name) = path.split_once("::").expect("test module path");
            let run = std::process::Command::new(std::env::current_exe().expect("the test binary"))
                .args([name, "--exact", "--test-threads=1"])
                .env(ALONE, "1")
                .output()
                .expect("the test binary starts");
            let stdout = String::from_utf8_lossy(&run.stdout);
            let stderr = String::from_utf8_lossy(&run.stderr);
            assert!(run.status.success(), "the run on its own failed:\n{stdout}\n{stderr}");
            assert!(stdout.contains("1 passed"), "the run on its own ran this test:\n{stdout}");
            return;
        }
        let s = Settings::default();
        let mut st = DebugSettingsUi::default();
        let mut listed = |query: &str| -> Vec<String> {
            st.refresh(&s);
            st.filter = query.to_owned();
            st.shown(false).into_iter().map(|i| st.entries[i].key.clone()).collect()
        };

        // `en.ftl`: the language of the bundled catalogue it stands in for
        aurora_i18n::install_user_catalog("en", "prefs-keywords-common-draw-distance = qzxwvk").expect("a readable file");
        for file in [false, true, false] {
            aurora_i18n::select_with("en", file, None);
            assert_eq!(aurora_i18n::language(), "en");
            let found = listed("qzxwvk").contains(&"draw_distance".to_owned());
            assert_eq!(found, file, "with the language file: {file}");
        }

        assert!(listed("KC balance").is_empty());
        aurora_i18n::set_currency("KC");
        let label = tr!("ui-options-show-balance");
        assert!(label.contains("KC balance"), "{label}");
        assert_eq!(listed("KC balance").len(), 1, "{label}");
        aurora_i18n::set_currency("");
        aurora_i18n::select("default", None);
    }

    /// Japanese writes abbreviations full width; they are typed either way.
    #[test]
    fn search_reads_full_width_letters_as_plain_ones() {
        let e = entry("camera.fov", json!(""), json!(""));
        let words = ("フレームレート".to_owned(), String::new(), vec!["ｆｐｓ上限".to_owned()]);
        assert!(matches(&e, Some(&words), &fold("FPS上限")));
        assert!(matches(&e, Some(&words), &fold("ＦＰＳ上限")));
    }

    #[test]
    fn a_setting_takes_the_words_of_its_section_row() {
        let words = HashMap::from([("camera".to_owned(), ("Camera".to_owned(), String::new(), Vec::new()))]);
        assert_eq!(words_of(&words, "camera.fov").map(|w| w.0.as_str()), Some("Camera"));
        assert_eq!(words_of(&words, "camera").map(|w| w.0.as_str()), Some("Camera"));
        assert!(words_of(&words, "cameras").is_none());
        assert!(words_of(&words, "audio.volume").is_none());
    }

    #[test]
    fn floats_are_written_as_the_f32_they_are() {
        assert_eq!(written(&json!(0.1_f32)), "0.1");
        assert_eq!(written(&json!(2)), "2");
        assert_eq!(written(&json!(true)), "true");
        assert_eq!(written(&json!("text")), "text");
        assert_eq!(written(&json!([0.5_f32, 1, 2.25_f32])), "0.5, 1, 2.25");
    }

    #[test]
    fn preferences_describe_settings_of_the_list() {
        let words: HashMap<String, Words> = crate::ui::options::describe_settings()
            .into_iter()
            .map(|(path, label, hint, keywords)| (path, (label, hint, keywords)))
            .collect();
        assert!(words_of(&words, "camera.fov").is_some());
        let defaults = registry::defaults();
        let list = registry::entries(&Settings::default(), &defaults);
        let described = list.iter().filter(|e| words_of(&words, &e.key).is_some()).count();
        // most of the list has words of its own; print the share for the PR
        println!("debug settings: {described} of {} have Preferences' words", list.len());
        assert!(described * 2 > list.len(), "{described} of {}", list.len());
    }

    /// A window whose content asks for a little more than it has grows at
    /// every frame: its size stays the same whichever setting is chosen.
    #[test]
    fn no_setting_makes_the_window_grow() {
        let p = crate::theme::Theme::default().palette();
        let mut s = Settings {
            debug_settings_warning_ignored: true,
            ..Settings::default()
        };
        let mut st = DebugSettingsUi::default();
        st.read_entries(&s);
        let keys: Vec<String> = st.entries.iter().map(|e| e.key.clone()).collect();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(4000.0, 2000.0));
        let mut grew = Vec::new();
        for key in keys {
            let ctx = egui::Context::default();
            let raw = || egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            st.selected = Some(key.clone());
            st.typing = None;
            let width = |ctx: &egui::Context, st: &mut DebugSettingsUi, s: &mut Settings| {
                let mut open = true;
                crate::ui::options::run_ui(ctx, raw(), |ui| {
                    st.show(ui.ctx(), &p, &mut open, s, Locks::default());
                });
                ctx.globally_used_rect().width()
            };
            for _ in 0..3 {
                width(&ctx, &mut st, &mut s);
            }
            let settled = width(&ctx, &mut st, &mut s);
            for _ in 0..6 {
                width(&ctx, &mut st, &mut s);
            }
            let last = width(&ctx, &mut st, &mut s);
            if last > settled + 0.5 {
                grew.push(format!("{key}: {settled} -> {last}"));
            }
        }
        assert!(grew.is_empty(), "{} settings: {}", grew.len(), grew.join("\n"));
    }

    /// The window as the viewer draws it, its focus rule included
    /// (click_away_focus.rs).
    struct Bench {
        ctx: egui::Context,
        st: DebugSettingsUi,
        s: Settings,
        locks: Locks,
        open: bool,
        saves: usize,
        texts: Vec<(String, egui::Pos2)>,
    }

    impl Bench {
        fn new(filter: &str, selected: &str) -> Self {
            let ctx = egui::Context::default();
            crate::ui::click_away_focus::install(&ctx);
            let mut bench = Bench {
                ctx,
                st: DebugSettingsUi {
                    filter: filter.to_owned(),
                    selected: Some(selected.to_owned()),
                    ..Default::default()
                },
                s: Settings {
                    debug_settings_warning_ignored: true,
                    ..Settings::default()
                },
                locks: Locks::default(),
                open: true,
                saves: 0,
                texts: Vec::new(),
            };
            for _ in 0..4 {
                let out = bench.frame(Vec::new());
                assert!(!out.changed && !out.save, "nothing to save before a change");
            }
            bench
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> Out {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 1000.0))),
                events,
                ..Default::default()
            };
            let p = crate::theme::Theme::default().palette();
            let mut out = Out::default();
            let (st, s, open, locks) = (&mut self.st, &mut self.s, &mut self.open, self.locks);
            let mut output = self.ctx.run_ui(raw, |ui| out = st.show(ui.ctx(), &p, open, s, locks));
            output.textures_delta.clear();
            self.texts = output
                .shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::Text(t) => {
                        let center = egui::Rect::from_min_size(t.pos, t.galley.size()).center();
                        Some((t.galley.text().trim().to_owned(), center))
                    }
                    _ => None,
                })
                .collect();
            self.saves += usize::from(out.save);
            out
        }

        fn at(&self, text: &str) -> Option<egui::Pos2> {
            self.texts.iter().find(|(t, _)| t == text).map(|(_, pos)| *pos)
        }

        fn button(&mut self, pos: egui::Pos2, pressed: bool) -> Out {
            self.frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }])
        }

        fn click(&mut self, pos: egui::Pos2) {
            self.frame(vec![egui::Event::PointerMoved(pos)]);
            self.button(pos, true);
            self.button(pos, false);
            self.frame(Vec::new());
        }

        fn type_text(&mut self, text: &str) {
            self.frame(vec![egui::Event::Text(text.to_owned())]);
            self.frame(Vec::new());
        }

        fn rest(&mut self) {
            for _ in 0..4 {
                self.frame(Vec::new());
            }
        }

        fn key(&mut self, key: egui::Key) {
            for pressed in [true, false] {
                self.frame(vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
            self.rest();
        }
    }

    /// `new` typed in the field of the setting `key`, which shows `shown`
    /// once `set` has given it its value.
    fn typing(key: &str, shown: &str, new: &str, set: impl FnOnce(&mut Settings)) -> Bench {
        let mut b = Bench::new(key, key);
        set(&mut b.s);
        b.st.read_at = None;
        b.rest();
        b.click(b.at(shown).expect("the setting's field"));
        b.frame(vec![egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }]);
        b.type_text(new);
        assert!(b.at(new).is_some(), "{new} is in the field");
        assert_eq!(b.saves, 0);
        b
    }

    fn typing_fov() -> Bench {
        typing("camera.fov", "1.25", "1.5", |s| s.camera.fov = 1.25)
    }

    /// A change is saved by the window itself (#7273: only the next save
    /// made for another reason kept it, and a crash before that lost it):
    /// once at the end of a drag, not at each of its frames, and also when
    /// the window closes during the drag.
    #[test]
    fn a_drag_is_saved_once_when_the_button_is_released() {
        for closed_during_the_drag in [false, true] {
            let mut b = Bench::new("", "mute_list_limit");
            let before = b.s.mute_list_limit;
            let mut at = b.at(&before.to_string()).expect("the value's field");
            b.frame(vec![egui::Event::PointerMoved(at)]);
            b.button(at, true);
            let mut changes = 0;
            for _ in 0..5 {
                at.x += 20.0;
                changes += usize::from(b.frame(vec![egui::Event::PointerMoved(at)]).changed);
                assert_eq!(b.saves, 0, "saved during the drag");
            }
            assert!(changes > 1 && b.s.mute_list_limit > before, "the drag changes the value");
            b.open = !closed_during_the_drag;
            b.button(at, false);
            b.rest();
            assert_eq!(b.saves, 1, "closed during the drag: {closed_during_the_drag}");
        }
    }

    /// `mute_list_limit`'s field with 2500 typed in, its minimum being 1000:
    /// each digit stays there and nothing is given yet.
    fn typed_2500() -> Bench {
        let mut b = Bench::new("_limit", "mute_list_limit");
        let before = b.s.mute_list_limit;
        b.click(b.at(&before.to_string()).expect("the value's field"));
        let mut typed = String::new();
        for digit in ["2", "5", "0", "0"] {
            typed.push_str(digit);
            b.type_text(digit);
            assert!(b.at(&typed).is_some(), "{typed} stays in the field");
            assert_eq!(b.s.mute_list_limit, before, "given at {typed}");
        }
        assert_eq!(b.saves, 0);
        b
    }

    /// #7285: the bounds apply to the number typed in full, given by Enter.
    #[test]
    fn a_number_is_typed_in_full_before_its_bounds_apply() {
        let mut b = typed_2500();
        b.key(egui::Key::Enter);
        assert_eq!((b.s.mute_list_limit, b.saves), (2500, 1));
    }

    /// A click on another setting gives the number to the one it was typed
    /// for, then shows the other, whose value stays.
    #[test]
    fn a_number_typed_goes_to_its_setting_when_another_is_chosen() {
        let mut b = typed_2500();
        let other = b.s.background_fps_limit;
        b.click(b.at("background_fps_limit").expect("another setting's row"));
        b.rest();
        assert_eq!((b.s.mute_list_limit, b.saves), (2500, 1));
        assert_eq!(b.st.selected.as_deref(), Some("background_fps_limit"));
        assert_eq!(b.s.background_fps_limit, other);
    }

    /// Closing the window gives what is typed, unless RLVa holds the setting.
    #[test]
    fn closing_the_window_gives_what_is_typed() {
        let mut b = typed_2500();
        widgets::close_floater(&b.ctx, WINDOW);
        b.rest();
        assert!(!b.open);
        assert_eq!((b.s.mute_list_limit, b.saves), (2500, 1));

        let mut b = typing("browser_home_page", "Before", "After", |s| {
            s.browser_home_page = "Before".to_owned()
        });
        b.open = false;
        b.rest();
        assert_eq!((b.s.browser_home_page.as_str(), b.saves), ("After", 1));

        let mut b = typing_fov();
        let before = b.s.camera.fov;
        b.locks.camera_fov = true;
        b.open = false;
        b.rest();
        assert_eq!((b.s.camera.fov, b.saves), (before, 0));
    }

    #[test]
    fn escape_drops_what_was_typed() {
        let mut b = typed_2500();
        let before = b.s.mute_list_limit;
        b.key(egui::Key::Escape);
        assert_eq!((b.s.mute_list_limit, b.saves), (before, 0));
        assert!(b.at(&before.to_string()).is_some(), "the field shows its value again");

        let mut b = typing("browser_home_page", "Before", "After", |s| {
            s.browser_home_page = "Before".to_owned()
        });
        b.key(egui::Key::Escape);
        assert_eq!((b.s.browser_home_page.as_str(), b.saves), ("Before", 0));
        assert!(b.at("Before").is_some(), "the field shows its value again");
    }

    /// A session that ends while something is typed (a lost connection) gives
    /// nothing to the next one, whose settings may be another account's.
    #[test]
    fn what_was_typed_ends_with_the_session() {
        let text = typing("browser_home_page", "Before", "After", |s| {
            s.browser_home_page = "Before".to_owned()
        });
        for mut b in [text, typed_2500()] {
            let before = (b.s.browser_home_page.clone(), b.s.mute_list_limit);
            b.st.session_ended();
            // the login screen: the window is not drawn, its field loses the focus
            for _ in 0..2 {
                b.ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
            }
            b.rest();
            assert_eq!(
                (b.s.browser_home_page.clone(), b.s.mute_list_limit, b.saves),
                (before.0, before.1, 0)
            );
        }
    }

    /// `LLSpinCtrl::onUpBtn` steps from the number typed.
    #[test]
    fn the_arrow_keys_step_from_the_number_typed() {
        let mut b = typed_2500();
        b.key(egui::Key::ArrowUp);
        assert_eq!((b.s.mute_list_limit, b.saves), (2501, 1));
    }

    /// A field emptied gives nothing, and one only clicked neither: its text
    /// is rounded, 0.1 in place of the `f32`'s 0.10000000149.
    #[test]
    fn a_field_without_a_new_number_gives_nothing() {
        let mut b = typed_2500();
        let before = b.s.mute_list_limit;
        for _ in 0..4 {
            b.key(egui::Key::Backspace);
        }
        b.key(egui::Key::Enter);
        assert_eq!((b.s.mute_list_limit, b.saves), (before, 0));

        let mut b = Bench::new("camera.fov", "camera.fov");
        b.s.camera.fov = 1.123_456_8;
        b.st.read_at = None;
        b.rest();
        b.click(b.at("1.123457").expect("the value's field"));
        b.key(egui::Key::Enter);
        b.click(b.at("1.123457").expect("the value's field"));
        b.click(egui::Pos2::new(1500.0, 950.0));
        b.rest();
        assert_eq!((b.s.camera.fov, b.saves), (1.123_456_8, 0));
    }

    /// RLVa: a lock that comes while a number is typed gives nothing.
    #[test]
    fn a_lock_while_typing_gives_nothing() {
        let mut b = typing_fov();
        let before = b.s.camera.fov;
        b.locks.camera_fov = true;
        b.rest();
        b.locks.camera_fov = false;
        b.rest();
        assert_eq!((b.s.camera.fov, b.saves), (before, 0));
        assert!(b.at("1.25").is_some(), "the field shows its value again");
    }

    #[test]
    fn changed_only_and_the_search_filter_the_list() {
        let mut st = DebugSettingsUi::default();
        let mut s = Settings::default();
        s.show_huds = !s.show_huds;
        st.read_entries(&s);
        assert_eq!(st.shown(true).len(), 1);
        let first = st.shown(true)[0];
        assert_eq!(st.entries[first].key, "show_huds");
        assert!(st.shown(false).len() > 1);
        st.filter = "NO SUCH SETTING".to_owned();
        assert!(st.shown(false).is_empty());
        st.filter = "SHOW_HUDS".to_owned();
        assert_eq!(st.shown(false).len(), 1);
    }
}
