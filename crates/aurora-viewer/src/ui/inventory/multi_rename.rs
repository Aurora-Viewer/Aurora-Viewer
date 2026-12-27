//! Several inventory names edited at once (F2 on a multi-selection), one
//! caret per name, like a code editor's multiple cursors. Aurora's own:
//! Firestorm renames one item at a time.
//!
//! Every edit is applied to every row, each at its own caret:
//!
//!   "Kiss red|"    Home      "|Kiss red"    type "v2 "   "v2 |Kiss red"
//!   "Kiss pink|"   ----->    "|Kiss pink"   --------->   "v2 |Kiss pink"
//!
//! Carets and the length limit count characters, not bytes, so accented
//! and CJK names move by whole letters.

use crate::world::inventory::Inventory;
use aurora_net::inventory::operations::Mutation;
use uuid::Uuid;

/// One edit, applied at every caret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    Insert(String),
    Backspace,
    Delete,
    Left,
    Right,
    WordLeft,
    WordRight,
    Home,
    End,
}

/// One name being edited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: Uuid,
    /// The name before the edit: unchanged rows are not renamed.
    pub original: String,
    pub text: String,
    /// In characters, `0..=text.chars().count()`.
    pub caret: usize,
}

/// How the edit ends, read once the frame's keys are taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// Enter, or the keyboard or a click went elsewhere: the names are sent.
    Commit,
    /// Escape: nothing is renamed.
    Cancel,
}

/// The names of a multi-selection under edit.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MultiRename {
    pub rows: Vec<Row>,
    /// The longest name allowed, in characters (`rules::clean_name`).
    max_chars: usize,
    pub end: Option<End>,
}

impl MultiRename {
    /// Starts with every caret at the end of its name.
    pub fn new(items: impl IntoIterator<Item = (Uuid, String)>, max_chars: usize) -> Self {
        let rows = items
            .into_iter()
            .map(|(id, name)| Row {
                id,
                caret: name.chars().count(),
                original: name.clone(),
                text: name,
            })
            .collect();
        Self {
            rows,
            max_chars,
            end: None,
        }
    }

    pub fn apply(&mut self, edit: &Edit) {
        for row in &mut self.rows {
            row.apply(edit, self.max_chars);
        }
    }

    /// The renames to send: names that changed and are not blank once trimmed.
    pub fn renames(&self) -> Vec<(Uuid, String)> {
        self.rows
            .iter()
            .filter_map(|row| {
                let name = row.text.trim();
                if name.is_empty() || name == row.original {
                    return None;
                }
                Some((row.id, name.to_owned()))
            })
            .collect()
    }
}

impl Row {
    fn apply(&mut self, edit: &Edit, max_chars: usize) {
        let len = self.text.chars().count();
        match edit {
            Edit::Insert(s) => self.insert(s, max_chars - len.min(max_chars)),
            Edit::Backspace => {
                if self.caret == 0 {
                    return;
                }
                self.caret -= 1;
                self.remove_at(self.caret);
            }
            Edit::Delete => {
                if self.caret < len {
                    self.remove_at(self.caret);
                }
            }
            Edit::Left => self.caret = self.caret.saturating_sub(1),
            Edit::Right => self.caret = (self.caret + 1).min(len),
            Edit::WordLeft => self.caret = word_left(&self.text, self.caret),
            Edit::WordRight => self.caret = word_right(&self.text, self.caret),
            Edit::Home => self.caret = 0,
            Edit::End => self.caret = len,
        }
    }

    /// Inserts the first `room` characters: a row already full takes
    /// nothing, the others still get the text.
    fn insert(&mut self, s: &str, room: usize) {
        let fitting: String = s.chars().take(room).collect();
        let at = self.byte_at(self.caret);
        self.text.insert_str(at, &fitting);
        self.caret += fitting.chars().count();
    }

    fn remove_at(&mut self, caret: usize) {
        let at = self.byte_at(caret);
        self.text.remove(at);
    }

    fn byte_at(&self, caret: usize) -> usize {
        self.text.char_indices().nth(caret).map_or(self.text.len(), |(i, _)| i)
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Ctrl+Left: the start of the word before the caret (spaces skipped first).
fn word_left(text: &str, caret: usize) -> usize {
    let chars: Vec<char> = text.chars().collect();
    let mut i = caret.min(chars.len());
    while i > 0 && !is_word(chars[i - 1]) {
        i -= 1;
    }
    while i > 0 && is_word(chars[i - 1]) {
        i -= 1;
    }
    i
}

/// Ctrl+Right: the end of the word after the caret (spaces skipped first).
fn word_right(text: &str, caret: usize) -> usize {
    let chars: Vec<char> = text.chars().collect();
    let mut i = caret.min(chars.len());
    while i < chars.len() && !is_word(chars[i]) {
        i += 1;
    }
    while i < chars.len() && is_word(chars[i]) {
        i += 1;
    }
    i
}

// ---- the inventory list's side: keys in, carets drawn, renames out ----

use super::{InvAction, InventoryUi, Palette, clipboard, keyboard, rules};
use crate::ui::{bidi, widgets};

/// The inventory name limit, in characters (`rules::clean_name`).
const NAME_CHARS: usize = 63;

/// Space between a row's edit frame and its text.
const PAD: f32 = 4.0;

/// The least height of a row's edit frame, a single rename's.
const FIELD_HEIGHT: f32 = 20.0;

/// Starts on F2 over two or more renameable selected rows, then takes
/// every key of the list while editing. Runs before the list's own keys
/// (`keyboard::navigate`): true while editing, so they are left alone.
pub(super) fn input(ui: &egui::Ui, inv: &Inventory, st: &mut InventoryUi) -> bool {
    let focused = clipboard::list_has_focus(ui, st);
    if st.multi_rename.is_none() {
        start(ui, inv, st, focused);
        return st.multi_rename.is_some();
    }

    // egui lets the focus go on Escape before any list code: read it first,
    // and hand the keyboard back to the list as a single rename does
    let escaped = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    if escaped && st.multi_rename.as_ref().is_some_and(|m| m.end.is_none()) {
        clipboard::request_focus(ui, st);
    }

    // a click or the keyboard elsewhere ends it, as a text field's focus loss
    let left = !focused || ui.input(|i| i.pointer.any_pressed());
    let Some(multi) = st.multi_rename.as_mut() else {
        return false;
    };
    if multi.end.is_some() {
        return true;
    }
    if escaped {
        multi.end = Some(End::Cancel);
        return true;
    }
    if left {
        multi.end = Some(End::Commit);
        return true;
    }

    let edits = ui.input_mut(|i| take_keys(&mut i.events, multi));
    for edit in &edits {
        multi.apply(edit);
    }
    true
}

fn start(ui: &egui::Ui, inv: &Inventory, st: &mut InventoryUi, focused: bool) {
    if !focused || st.rename.is_some() || st.pending.is_some() || st.selection.len() < 2 {
        return;
    }

    // the selected rows as shown, top to bottom
    let rows: Vec<(Uuid, String)> = keyboard::shown_order(st)
        .iter()
        .filter(|id| st.selection.contains(id) && rules::renameable(inv, **id))
        .map(|id| (*id, rules::name(inv, *id)))
        .collect();
    if rows.len() < 2 || !ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F2)) {
        return;
    }
    st.multi_rename = Some(MultiRename::new(rows, NAME_CHARS));
}

/// The frame's edits, taken out of the input so that no shortcut of the
/// list (Delete moving to the Trash, Ctrl+C copying the items) acts too.
fn take_keys(events: &mut Vec<egui::Event>, multi: &mut MultiRename) -> Vec<Edit> {
    let mut edits = Vec::new();
    events.retain(|event| {
        let edit = match event {
            egui::Event::Text(text) | egui::Event::Paste(text) | egui::Event::Ime(egui::ImeEvent::Commit(text)) => typed(text),
            egui::Event::Copy | egui::Event::Cut => None,
            egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                match key {
                    egui::Key::Enter => multi.end = Some(End::Commit),
                    egui::Key::Escape => multi.end = Some(End::Cancel),
                    _ => {}
                }
                key_edit(*key, *modifiers)
            }
            egui::Event::Key { .. } => return true,
            _ => return true,
        };
        edits.extend(edit);
        false
    });
    edits
}

/// What a name accepts of typed or pasted text: printable, no `|`.
fn typed(text: &str) -> Option<Edit> {
    let kept: String = text
        .chars()
        .filter(|c| widgets::TextPolicy::PrintableNoPipe.accepts_char(*c))
        .collect();
    (!kept.is_empty()).then_some(Edit::Insert(kept))
}

/// Ctrl (Alt on a Mac) moves by words; Cmd+arrows to the ends on a Mac.
fn key_edit(key: egui::Key, m: egui::Modifiers) -> Option<Edit> {
    let word = m.ctrl || m.alt;
    Some(match key {
        egui::Key::Backspace => Edit::Backspace,
        egui::Key::Delete => Edit::Delete,
        egui::Key::ArrowLeft if m.mac_cmd => Edit::Home,
        egui::Key::ArrowRight if m.mac_cmd => Edit::End,
        egui::Key::ArrowLeft if word => Edit::WordLeft,
        egui::Key::ArrowRight if word => Edit::WordRight,
        egui::Key::ArrowLeft => Edit::Left,
        egui::Key::ArrowRight => Edit::Right,
        egui::Key::Home => Edit::Home,
        egui::Key::End => Edit::End,
        _ => return None,
    })
}

/// Draws `id`'s name with its caret, in the place of the row's label.
/// False when `id` is not being edited: the row draws as usual.
pub(super) fn row(ui: &mut egui::Ui, p: &Palette, st: &InventoryUi, id: Uuid) -> bool {
    let Some(row) = st.multi_rename.as_ref().and_then(|m| m.rows.iter().find(|r| r.id == id)) else {
        return false;
    };

    let font = egui::FontId::proportional(13.0);
    let job = egui::text::LayoutJob::simple(row.text.clone(), font, p.ink, f32::INFINITY);
    let name = ui.fonts_mut(|f| bidi::layout(f, job, bidi::Base::Auto));
    let size = name.galley.size();
    let caret = name.cursor_rect(row.caret);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), size.y.max(FIELD_HEIGHT)), egui::Sense::hover());
    let visuals = ui.visuals();
    let painter = ui.painter_at(rect);
    painter.rect(
        rect,
        visuals.widgets.inactive.corner_radius,
        visuals.extreme_bg_color,
        visuals.selection.stroke,
        egui::StrokeKind::Inside,
    );

    // a name wider than its field slides left, just enough to show its caret
    let slide = (caret.center().x - (rect.width() - 2.0 * PAD)).max(0.0);
    let origin = egui::pos2(rect.left() + PAD - slide, rect.center().y - size.y / 2.0);
    painter.galley(origin, name.galley, p.ink);
    let caret = caret.translate(origin.to_vec2());
    painter.vline(caret.center().x, caret.y_range(), visuals.text_cursor.stroke);
    true
}

/// Sends the edited names as one change once the edit ends (the app takes
/// one change at a time), or drops them on Escape. Run after the rows.
pub(super) fn finish(inv: &Inventory, st: &mut InventoryUi, actions: &mut Vec<InvAction>) {
    // no row drawn, the window is closed or minimized: this ends it too
    let hidden = st.visible.is_empty();
    // the names wait for the change under way: no row is left to edit them in
    if hidden && st.pending.is_some() {
        return;
    }
    let Some(multi) = st.multi_rename.take_if(|m| m.end.is_some() || hidden) else {
        return;
    };
    if multi.end == Some(End::Cancel) {
        return;
    }

    match change(inv, st, &multi) {
        Ok(Some(change)) => actions.push(InvAction::Edit(change)),
        Ok(None) => {}
        // kept open on its names, as a single rename is
        Err(reason) => {
            st.message = reason;
            if !hidden {
                st.multi_rename = Some(MultiRename { end: None, ..multi });
            }
        }
    }
}

/// One change renaming every edited name, None when none changed.
fn change(inv: &Inventory, st: &InventoryUi, multi: &MultiRename) -> Result<Option<Mutation>, String> {
    let mut change = Mutation::default();
    for (id, name) in multi.renames() {
        if !rules::renameable(inv, id) {
            continue;
        }
        let name = rules::clean_name(&name)?;
        if name == rules::name(inv, id) {
            continue;
        }
        let one = rules::patch(inv, id, aurora_llsd::llsd_map! { "name" => name })?;
        change.operations.extend(one.operations);
        change.refresh.extend(one.refresh);
    }
    if change.operations.is_empty() {
        return Ok(None);
    }
    if st.pending.is_some() {
        return Err(aurora_i18n::tr!("ui-inventory-wait-for-the-current-change-to-finish").into());
    }
    change.refresh.sort();
    change.refresh.dedup();
    Ok(Some(change))
}

#[cfg(test)]
#[path = "multi_rename_tests.rs"]
mod tests;
