// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/lllineeditor.cpp, llui/lllineeditor.h,
//   llui/llspellcheckmenuhandler.h, llui/lltexteditor.cpp,
//   llui/lltexteditor.h, newview/llviewermenu.cpp
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Right-click menu of every text field, like Firestorm's text editors
//! (LLLineEditor / LLTextEditor::showContextMenu and menu_text_editor.xml,
//! indra/llui, originally LGPL 2.1): Cut, Copy, Paste, Delete and Select
//! All, greyed out by the rules of canCut / canCopy / canPaste /
//! canDoDelete; above them, on a misspelled word of a spell-checked field
//! (`ui/spelling.rs`), up to five suggestions, Add to Dictionary and Add to
//! Ignore (LLSpellCheckMenuHandler, the "SpellCheck.*" entries of
//! llviewermenu.cpp).
//!
//! egui's `TextEdit` has no menu of its own, and the viewer has well over a
//! hundred of them: one hook around the interface pass covers them all
//! without touching their call sites. `before` runs on the raw input of the
//! frame, `after` at the end of the pass:
//! - the field is the focused one with a `TextEditState` under the right
//!   click (egui focuses a field on any press);
//! - whether it is editable or a password comes from the IME request egui
//!   makes for a focused, editable field (none for a read-only one);
//! - a chosen entry is played into the field at the next frame as the
//!   keyboard would (egui's Cut / Copy events, the clipboard's text as a
//!   Paste, Delete, Ctrl+A), so each field keeps its own rules (password,
//!   single line, character limit); a suggestion selects its word and is
//!   pasted over it (LLLineEditor::replaceWithSuggestion);
//! - a field with a right-click menu of its own (script editor, notecards)
//!   keeps it.

use crate::theme::Palette;
use egui::text::CCursorRange;
use egui::text_edit::TextEditState;
use egui::{Context, Event, IMEPurpose, Id, Key, Modifiers, PointerButton, Pos2};

/// The entries, in Firestorm's order (menu_text_editor.xml).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    Cut,
    Copy,
    Paste,
    Delete,
    SelectAll,
}

const ENTRIES: [(Entry, &str); 5] = [
    (Entry::Cut, "cut"),
    (Entry::Copy, "copy-filled"),
    (Entry::Paste, "clipboard-text-filled"),
    (Entry::Delete, "trash-filled"),
    (Entry::SelectAll, "select-all"),
];

fn label(entry: Entry) -> &'static str {
    match entry {
        Entry::Cut => aurora_i18n::tr!("common-cut"),
        Entry::Copy => aurora_i18n::tr!("common-copy-2"),
        Entry::Paste => aurora_i18n::tr!("common-paste"),
        Entry::Delete => aurora_i18n::tr!("common-delete"),
        Entry::SelectAll => aurora_i18n::tr!("common-select-all"),
    }
}

/// What the right-clicked field allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Field {
    editable: bool,
    password: bool,
    selection: bool,
}

/// LLLineEditor::canCut, canCopy, canPaste (text in the clipboard),
/// canDoDelete (Delete without a selection removes the next character) and
/// canSelectAll.
fn enabled(entry: Entry, field: Field, clipboard: bool) -> bool {
    match entry {
        Entry::Cut => field.editable && !field.password && field.selection,
        Entry::Copy => !field.password && field.selection,
        Entry::Paste => field.editable && clipboard,
        Entry::Delete => field.editable,
        Entry::SelectAll => true,
    }
}

/// egui collapses the selection on any press; Firestorm keeps the one
/// right-clicked inside, its cursor at its end, and otherwise leaves the
/// cursor where the click put it (LLLineEditor::showContextMenu).
fn after_right_press(before: CCursorRange, now: CCursorRange) -> CCursorRange {
    if !before.is_empty() && now.is_empty() && before.contains(now) {
        let [start, end] = before.sorted_cursors();
        CCursorRange::two(start, end)
    } else {
        now
    }
}

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

/// The events that run `entry` in the focused field.
fn events(entry: Entry, clipboard: Option<String>) -> Vec<Event> {
    match entry {
        Entry::Cut => vec![Event::Cut],
        Entry::Copy => vec![Event::Copy],
        Entry::Paste => clipboard.filter(|text| !text.is_empty()).map(Event::Paste).into_iter().collect(),
        Entry::Delete => vec![key(Key::Delete, Modifiers::NONE)],
        Entry::SelectAll => vec![key(Key::A, Modifiers::COMMAND)],
    }
}

/// The misspelled word under the right click: its characters and itself.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Misspelled {
    range: std::ops::Range<usize>,
    word: String,
}

/// What runs in the field at the next frame.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Pending {
    Entry(Entry),
    /// The word replaced by a suggestion.
    Replace(Misspelled, String),
}

struct Open {
    field: Id,
    pos: Pos2,
    can: Field,
    clipboard: Option<bool>,
    spell: Option<Misspelled>,
    /// One menu id per opening: a right click on another field while a
    /// menu is open opens the new one instead of closing both.
    serial: u64,
}

/// `AURORA_DEMO_TEXT_MENU`: the chat bar gets a line, selected, then the
/// menu over it.
fn demo_wanted() -> bool {
    static WANTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *WANTED.get_or_init(|| std::env::var_os("AURORA_DEMO_TEXT_MENU").is_some())
}

/// `AURORA_DEMO_SPELLING`: the app fills the chat bar and gives it the
/// keyboard (frame 700); then the menu opens on its last word, or keywords
/// are typed for the auto-replace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpellingDemo {
    Words,
    Menu,
    Replace,
}

pub(crate) fn spelling_demo() -> Option<SpellingDemo> {
    static MODE: std::sync::OnceLock<Option<SpellingDemo>> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| {
        std::env::var("AURORA_DEMO_SPELLING").ok().map(|mode| match mode.trim() {
            "menu" => SpellingDemo::Menu,
            "replace" => SpellingDemo::Replace,
            _ => SpellingDemo::Words,
        })
    })
}

const DEMO_FOCUS: u64 = 700;
const DEMO_TYPE: u64 = 703;
const DEMO_TYPE_MORE: u64 = 705;
const DEMO_OPEN: u64 = 706;

fn hold_id(owner: egui::ViewportId) -> Id {
    // egui 0.37 shares Context::data across viewports: one idle window must
    // not clear another's open menu hold.
    Id::unique("text_field_menu_hold").with(owner)
}

fn menu_rect_id(owner: egui::ViewportId) -> Id {
    Id::unique("text_field_menu_rect").with(owner)
}

/// True while this menu is open on `field`, or a chosen entry is waiting to
/// run there next frame. `popup_at` uses `open_bool`, so egui's
/// `Popup::is_any_open` never sees it: callers that dismiss a field on focus
/// loss (the SLURL editor) check this instead.
pub(crate) fn holds_field(ctx: &Context, field: Id) -> bool {
    let id = hold_id(ctx.viewport_id());
    ctx.data(|d| d.get_temp::<Id>(id) == Some(field))
}

/// Last laid-out screen rect of the open menu, if any. Used to ignore
/// "outside" presses that land on a Paste (or other) row.
pub(crate) fn open_menu_rect(ctx: &Context) -> Option<egui::Rect> {
    let id = menu_rect_id(ctx.viewport_id());
    ctx.data(|d| d.get_temp::<egui::Rect>(id))
}

pub(crate) fn publish(ctx: &Context, owner: egui::ViewportId, field: Option<Id>, rect: Option<egui::Rect>) {
    ctx.data_mut(|d| {
        let hold = hold_id(owner);
        let menu = menu_rect_id(owner);
        if let Some(id) = field {
            d.insert_temp(hold, id);
        } else {
            d.remove::<Id>(hold);
        }
        if let Some(r) = rect {
            d.insert_temp(menu, r);
        } else {
            d.remove::<egui::Rect>(menu);
        }
    });
}

#[derive(Default)]
pub(crate) struct TextMenu {
    /// The focused field's selection when the right button went down.
    pressed: Option<(Id, CCursorRange)>,
    paste: Option<String>,
    open: Option<Open>,
    serial: u64,
    /// The entry chosen last frame, played into its field this frame.
    pending: Option<(Id, Pending)>,
    demo_open: bool,
}

impl TextMenu {
    /// All windows read the same clipboard that receives their Copy and Cut commands.
    pub fn prepare_clipboard(&mut self, mut read: impl FnMut() -> Option<String>) {
        if let Some(open) = &mut self.open {
            open.clipboard
                .get_or_insert_with(|| open.can.editable && read().is_some_and(|text| !text.is_empty()));
        }
        if matches!(self.pending, Some((_, Pending::Entry(Entry::Paste)))) {
            self.paste.get_or_insert_with(|| read().unwrap_or_default());
        }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Screen rect of the open menu once laid out (tests that click a row
    /// without knowing its serial).
    #[cfg(test)]
    pub(crate) fn open_rect(&self, ctx: &Context) -> Option<egui::Rect> {
        let open = self.open.as_ref()?;
        ctx.memory(|m| m.area_rect(Id::unique("text_field_menu").with((ctx.viewport_id(), open.serial))))
    }

    /// A Paste chosen outside this menu (the script editor's own menus and
    /// toolbar) runs like this menu's: `field` takes the focus back, the
    /// clipboard is read before the next frame and played there as the
    /// Event::Paste of Ctrl+V. Read during the click, Windows often gives
    /// nothing for text copied outside the viewer (#5040).
    pub fn paste_into(&mut self, ctx: &Context, field: Id) {
        ctx.memory_mut(|m| m.request_focus(field));
        self.paste = None;
        self.pending = Some((field, Pending::Entry(Entry::Paste)));
        publish(ctx, ctx.viewport_id(), Some(field), open_menu_rect(ctx));
    }

    /// Clears the open menu. `owner` is the viewport that published the hold
    /// and rect: pass it explicitly when dismissing before that viewport's
    /// `run_ui` (an overlay pass still sees the parent's id).
    pub fn dismiss(&mut self, ctx: &Context, owner: egui::ViewportId) {
        self.open = None;
        if self.pending.is_none() {
            publish(ctx, owner, None, None);
        }
    }

    pub fn before(&mut self, ctx: &Context, input: &mut Vec<Event>, demo_frame: Option<u64>) {
        let paste = self.paste.take();
        // A second layout pass can run before the next frame reads the shared clipboard.
        if let Some((field, pending)) = self
            .pending
            .take_if(|(_, action)| !matches!(action, Pending::Entry(Entry::Paste)) || paste.is_some())
            && ctx.memory(|m| m.has_focus(field))
        {
            match pending {
                Pending::Entry(entry) => input.extend(events(entry, paste)),
                Pending::Replace(word, with) => replace(ctx, input, field, &word, with),
            }
        }
        self.pressed = if input.iter().any(|e| {
            matches!(
                e,
                Event::PointerButton {
                    button: PointerButton::Secondary,
                    pressed: true,
                    ..
                }
            )
        }) {
            ctx.memory(|m| m.focused()).and_then(|field| {
                let range = TextEditState::load(ctx, field)?.cursor.char_range()?;
                (!range.is_empty()).then_some((field, range))
            })
        } else {
            None
        };
        if let Some(frame) = demo_frame {
            match (spelling_demo(), frame) {
                (Some(SpellingDemo::Menu), DEMO_OPEN) => {
                    self.demo_open = true;
                }
                (Some(SpellingDemo::Replace), DEMO_TYPE) => input.push(Event::Text("brb ".into())),
                (Some(SpellingDemo::Replace), DEMO_TYPE_MORE) => input.push(Event::Text("ty ".into())),
                _ => {}
            }
        }
        if let Some(frame) = demo_frame.filter(|_| demo_wanted()) {
            let chat = Id::unique("nearby_chat_input");
            match frame {
                DEMO_FOCUS => ctx.memory_mut(|m| m.request_focus(chat)),
                DEMO_TYPE => {
                    input.push(Event::Text("Hello from the demo".into()));
                    input.push(key(Key::A, Modifiers::COMMAND));
                }
                DEMO_OPEN => {
                    self.demo_open = true;
                }
                _ => {}
            }
        }
    }

    pub(crate) fn outside(&mut self, ui: &mut egui::Ui, p: &Palette, draw: impl FnOnce(&mut egui::Ui)) {
        // Focus belongs to the child viewport only after its pass has begun.
        let mut events = ui.input_mut(|i| std::mem::take(&mut i.events));
        self.before(ui.ctx(), &mut events, None);
        ui.input_mut(|i| i.events = events);
        draw(ui);
        if ui.input(|i| i.focused) {
            self.after(ui.ctx(), p);
        } else {
            self.dismiss(ui.ctx(), ui.ctx().viewport_id());
        }
    }

    /// At the end of the pass: keeps the selection, opens the menu of a
    /// right-clicked field and shows it.
    pub fn after(&mut self, ctx: &Context, p: &Palette) {
        let focused = ctx.memory(|m| m.focused());
        if let Some((field, before)) = self.pressed.take()
            && focused == Some(field)
            && let Some(mut state) = TextEditState::load(ctx, field)
            && let Some(now) = state.cursor.char_range()
        {
            let kept = after_right_press(before, now);
            if kept != now {
                state.cursor.set_char_range(Some(kept));
                state.store(ctx, field);
            }
        }
        let clicked = ctx.input(|i| i.pointer.secondary_clicked().then(|| i.pointer.interact_pos()).flatten());
        let demo = std::mem::take(&mut self.demo_open)
            .then(|| {
                let field = Id::unique("nearby_chat_input");
                ctx.read_response(field)
                    .map(|r| (field, crate::ui::bar_scale::layer_rect_on_screen(ctx, r.layer_id, r.rect).center()))
            })
            .flatten();
        let target = match (clicked, focused) {
            (Some(pos), Some(field)) => Some((field, pos)),
            _ => demo,
        };
        if let Some((field, pos)) = target
            && let Some(can) = field_at(ctx, field, pos)
        {
            self.serial += 1;
            self.open = Some(Open {
                field,
                pos,
                can,
                clipboard: None,
                spell: can.editable.then(|| misspelled_at_cursor(ctx, field)).flatten(),
                serial: self.serial,
            });
        }
        self.show(ctx, p);
        let hold = self
            .open
            .as_ref()
            .map(|o| o.field)
            .or_else(|| self.pending.as_ref().map(|(id, _)| *id));
        let owner = ctx.viewport_id();
        let rect = self
            .open
            .as_ref()
            .and_then(|o| ctx.memory(|m| m.area_rect(Id::unique("text_field_menu").with((owner, o.serial)))));
        publish(ctx, owner, hold, rect);
    }

    fn show(&mut self, ctx: &Context, p: &Palette) {
        let Some(open) = &self.open else {
            return;
        };
        // the field went with its window
        if ctx.read_response(open.field).is_none() {
            self.open = None;
            return;
        }
        let (field, can, clipboard) = (open.field, open.can, open.clipboard.unwrap_or_default());
        let spell = open.spell.clone();
        // the spelling thread may still be looking: the entries come as
        // soon as it has them
        let suggestions = spell.as_ref().map(|s| crate::spelling::suggestions(&s.word));
        if matches!(suggestions, Some(None)) {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        let mut keep = true;
        let mut chosen = None;
        let mut done = false;
        let id = Id::unique("text_field_menu").with((ctx.viewport_id(), open.serial));
        super::menu::popup_at(ctx, id, open.pos, &mut keep, p, |ui| {
            if let Some(word) = &spell {
                match &suggestions {
                    Some(Some(list)) => {
                        for with in list {
                            if super::menu::item(ui, p, "replace-filled", with) {
                                chosen = Some(Pending::Replace(word.clone(), with.clone()));
                            }
                        }
                        // "Suggestion Separator", only with suggestions
                        if !list.is_empty() {
                            super::menu::separator(ui, p);
                        }
                    }
                    _ => {
                        super::menu::item_if(ui, p, "replace-filled", aurora_i18n::tr!("spelling-looking"), false);
                        super::menu::separator(ui, p);
                    }
                }
                if super::menu::item(ui, p, "book-filled", aurora_i18n::tr!("spelling-add-to-dictionary")) {
                    crate::spelling::add_to_dictionary(&word.word);
                    done = true;
                }
                if super::menu::item(ui, p, "eye-off", aurora_i18n::tr!("spelling-ignore")) {
                    crate::spelling::ignore(&word.word);
                    done = true;
                }
                super::menu::separator(ui, p);
            }
            for (entry, icon) in ENTRIES {
                if super::menu::item_if(ui, p, icon, label(entry), enabled(entry, can, clipboard)) {
                    chosen = Some(Pending::Entry(entry));
                }
            }
        });
        if let Some(pending) = chosen {
            // the click on the menu took the focus from the field: it gets
            // it back, and the entry runs there at the next frame
            ctx.memory_mut(|m| m.request_focus(field));
            self.pending = Some((field, pending));
            keep = false;
        } else if done {
            ctx.memory_mut(|m| m.request_focus(field));
            keep = false;
        }
        if !keep {
            self.open = None;
        }
    }
}

/// The misspelled word at the cursor of `field` (where the right click put
/// it, or the end of the selection it kept: LLLineEditor::showContextMenu).
fn misspelled_at_cursor(ctx: &Context, field: Id) -> Option<Misspelled> {
    let marked = super::spelling::marked(ctx, field)?;
    let range = TextEditState::load(ctx, field)?.cursor.char_range()?;
    let at = range.sorted_cursors()[1].index.0;
    crate::spelling::words::at(&marked, at).map(|(range, word)| Misspelled {
        range: range.clone(),
        word: word.clone(),
    })
}

/// A suggestion pasted over its word, selected first, if the field still
/// holds that misspelled word there (LLLineEditor::replaceWithSuggestion).
fn replace(ctx: &Context, input: &mut Vec<Event>, field: Id, word: &Misspelled, with: String) {
    let still = super::spelling::marked(ctx, field).is_some_and(|marked| marked.iter().any(|(r, w)| *r == word.range && *w == word.word));
    if !still || with.is_empty() {
        return;
    }
    let Some(mut state) = TextEditState::load(ctx, field) else {
        return;
    };
    state.cursor.set_char_range(Some(CCursorRange::two(
        egui::text::CCursor::new(word.range.start),
        egui::text::CCursor::new(word.range.end),
    )));
    state.store(ctx, field);
    input.push(Event::Paste(with));
}

/// The text field `field` under `pos`, if the menu may open there.
fn field_at(ctx: &Context, field: Id, pos: Pos2) -> Option<Field> {
    let state = TextEditState::load(ctx, field)?;
    let response = ctx.read_response(field)?;
    // (a field of the bars is laid out at their scale)
    let shown = crate::ui::bar_scale::layer_rect_on_screen(ctx, response.layer_id, response.interact_rect);
    if !shown.contains(pos) || ctx.layer_id_at(pos) != Some(response.layer_id) {
        return None;
    }
    // the field's own right-click menu (`menu::context_menu`)
    if egui::Popup::is_id_open(ctx, egui::Popup::default_response_id(&response)) {
        return None;
    }
    // egui asks for the IME (with its purpose) only for a focused, editable field
    let purpose = ctx.output(|o| o.ime.map(|ime| ime.purpose));
    Some(Field {
        editable: purpose.is_some(),
        password: purpose == Some(IMEPurpose::Password),
        selection: state.cursor.char_range().is_some_and(|range| !range.is_empty()),
    })
}

#[cfg(test)]
mod tests;
