// Original copyright notices of the code this file ports or follows, from the
// Alchemy sources (indra/):
//   [Alchemy] llcommon/llstring.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2026, Rye
//     originally LGPL 2.1 only
//   [Alchemy] llui/lltexteditor.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Alchemy] llui/lltextbase.cpp
//     Copyright (C) 2009-2010, Linden Research, Inc.
//     Copyright (C) 2010-2016, Kitty Barnett
//     originally LGPL 2.1 only
// Alchemy's changes to these sources: Copyright (C) Alchemy Viewer Project.
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! The cursor of the script and notecard editors moves and deletes by whole
//! characters as the user sees them (UAX #29 grapheme clusters), like
//! Alchemy's LLTextEditor (`utf8str_step_grapheme_backward` / `_forward` in
//! removeChar and the arrow keys, `utf8str_grapheme_align_*` in
//! LLTextBase::setCursorPos). egui steps one code point at a time: an emoji
//! such as 🏵️ (U+1F3F5 U+FE0F) or 👩‍💻 (U+1F469 U+200D U+1F4BB) held cursor
//! stops the user could not see, so Backspace removed only the invisible
//! selector and a click or a typed letter landed inside the emoji (#5753).
//! The Second Life viewer and Firestorm still step by code point; Alchemy is
//! followed as the better behaviour for the user.

use egui::text::{CCursor, CCursorRange, CharIndex};
use unicode_segmentation::GraphemeCursor;

fn byte_of(text: &str, at: CharIndex) -> usize {
    text.char_indices().nth(at.0).map_or(text.len(), |(byte, _)| byte)
}

fn char_of(text: &str, byte: usize) -> CharIndex {
    CharIndex(text[..byte].chars().count())
}

/// A notecard's embedded inventory item (`FIRST_EMBEDDED_CHAR` and up): a
/// character of its own, never joined to the text around it. A combining
/// accent after it forms one grapheme with it, and deleting both would drop
/// the item from the notecard on save.
fn is_marker(c: char) -> bool {
    c as u32 >= aurora_net::inventory::notecard::FIRST_EMBEDDED_CHAR
}

/// The start of the character before `at` (`at` itself at the start).
pub(super) fn previous(text: &str, at: CharIndex) -> CharIndex {
    let byte = byte_of(text, at);
    let start = match GraphemeCursor::new(byte, text.len(), true).prev_boundary(text, 0) {
        Ok(Some(start)) => start,
        Ok(None) => 0,
        // the whole text is the chunk: no context can be missing
        Err(_) => return CharIndex(at.0.saturating_sub(1)),
    };
    // an item marker inside the character ends it
    match text[start..byte].char_indices().rev().find(|(_, c)| is_marker(*c)) {
        // the marker itself is the character before `at`
        Some((offset, c)) if start + offset + c.len_utf8() == byte => CharIndex(at.0.saturating_sub(1)),
        // the text after the marker is
        Some((offset, c)) => char_of(text, start + offset + c.len_utf8()),
        None => char_of(text, start),
    }
}

/// The end of the character after `at` (`at` itself at the end).
pub(super) fn next(text: &str, at: CharIndex) -> CharIndex {
    let byte = byte_of(text, at);
    let end = match GraphemeCursor::new(byte, text.len(), true).next_boundary(text, 0) {
        Ok(Some(end)) => end,
        Ok(None) => text.len(),
        Err(_) => return CharIndex((at.0 + 1).min(text.chars().count())),
    };
    // an item marker inside the character starts a new one
    match text[byte..end].char_indices().find(|(_, c)| is_marker(*c)) {
        Some((0, _)) => CharIndex((at.0 + 1).min(text.chars().count())),
        Some((offset, _)) => char_of(text, byte + offset),
        None => char_of(text, end),
    }
}

fn is_boundary(text: &str, at: CharIndex) -> bool {
    let byte = byte_of(text, at);
    // either side of an item marker is an edge
    text[..byte].chars().next_back().is_some_and(is_marker)
        || text[byte..].chars().next().is_some_and(is_marker)
        || GraphemeCursor::new(byte, text.len(), true).is_boundary(text, 0).unwrap_or(true)
}

/// `at` moved to the edge of the character it falls inside: back to its start
/// for a cursor the keyboard moved backwards, else to its end.
///
/// Between the CR and the LF of a line ending it always goes before the CR,
/// the end of that line (as `editing::line_cursor`): egui's End, Down and a
/// click past a line's end stop there, and the character's own end is the
/// next line. Alchemy has no such stop: LLTextBase removes the CR
/// (`removeCRLF`).
///
/// A visible difference from Alchemy, whose LLTextBase::setCursorPos also
/// snaps a click backwards when it lands before the old cursor: egui draws an
/// emoji's invisible stop at the emoji's right edge, so a click there means
/// after the emoji, wherever the cursor was before.
pub(crate) fn align(text: &str, at: CharIndex, backward: bool) -> CharIndex {
    if is_boundary(text, at) {
        at
    } else if backward || text[byte_of(text, at)..].starts_with('\n') {
        previous(text, at)
    } else {
        next(text, at)
    }
}

fn pressed(event: &egui::Event) -> Option<(egui::Key, egui::Modifiers)> {
    match event {
        egui::Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } => Some((*key, *modifiers)),
        _ => None,
    }
}

/// Keys that move the cursor backwards; the cursor they leave inside a
/// character goes to its start. On the Mac, Ctrl+B, Ctrl+P and Ctrl+A are
/// Left, Up and Home (egui's `cursor_range.rs`; Ctrl is not Command there).
fn moves_back(event: &egui::Event) -> bool {
    use egui::Key::*;
    pressed(event).is_some_and(|(key, modifiers)| {
        matches!(key, ArrowLeft | ArrowUp | Home | PageUp) || (matches!(key, B | P | A) && modifiers.ctrl && !modifiers.command)
    })
}

/// An input method event egui acts on, `composing` being whether a
/// composition is under way. It ignores an empty preedit or commit without
/// one (winit on Wayland can send one after any frame) and a lone line end.
pub(super) fn ime_acts(event: &egui::Event, composing: bool) -> bool {
    use egui::ImeEvent::{Commit, DeleteSurrounding, Preedit};
    match event {
        egui::Event::Ime(Preedit { text, .. } | Commit(text)) => match text.as_str() {
            "" => composing,
            "\n" | "\r" => false,
            _ => true,
        },
        egui::Event::Ime(DeleteSurrounding { .. }) => true,
        _ => false,
    }
}

/// Whether an input method is composing in the editor `id`, after this
/// frame's events: from a non-empty preedit to its commit or an empty
/// preedit. egui keeps its own flag private (`TextEditCursorPurpose`), and
/// its preedit range is no cursor to align: a frame with an IME event egui
/// acts on counts too. Losing the focus ends it, and so does a press or a
/// drag in the editor, which egui applies after the events: macOS and
/// Windows send no event for it.
pub(super) fn composing(ui: &egui::Ui, id: egui::Id, focused: bool) -> bool {
    let key = id.with("grapheme_ime");
    let mut on = focused
        && ui.ctx().data(|d| d.get_temp::<bool>(key)).unwrap_or(false)
        && !ui
            .ctx()
            .read_response(id)
            .is_some_and(|r| r.is_pointer_button_down_on() || r.clicked());
    let mut seen = false;
    if focused {
        ui.input(|i| {
            for event in &i.events {
                if ime_acts(event, on) {
                    seen = true;
                    on = match event {
                        egui::Event::Ime(egui::ImeEvent::Preedit { text, .. }) => !text.is_empty(),
                        egui::Event::Ime(egui::ImeEvent::DeleteSurrounding { .. }) => on,
                        _ => false,
                    };
                }
            }
        });
    }
    ui.ctx().data_mut(|d| d.insert_temp(key, on));
    on || seen
}

/// Events egui applies at its cursor: a key, text, a paste, a click. Asked
/// only while no input method composes ([`composing`]).
fn acts(event: &egui::Event) -> bool {
    pressed(event).is_some()
        || ime_acts(event, false)
        || matches!(
            event,
            egui::Event::Text(_)
                | egui::Event::Paste(_)
                | egui::Event::Cut
                | egui::Event::Copy
                | egui::Event::PointerButton { pressed: true, .. }
        )
}

/// The one-character steps of egui's `CCursorRange::on_key_press`: Left /
/// Right alone (`Some((forward, false))`) or with Shift (`(forward, true)`),
/// and the Mac's Ctrl+B / Ctrl+F. Word and line moves (Ctrl, Alt, Command)
/// land on word and line edges, which are character edges: egui keeps them.
fn one_step(event: &egui::Event, mac: bool) -> Option<(bool, bool)> {
    use egui::{Key, Modifiers};
    let (key, modifiers) = pressed(event)?;
    let forward = match key {
        Key::ArrowLeft => false,
        Key::ArrowRight => true,
        Key::B | Key::F if mac && modifiers == Modifiers::CTRL => return Some((key == Key::F, false)),
        _ => return None,
    };
    if modifiers == Modifiers::NONE {
        Some((forward, false))
    } else if modifiers == Modifiers::SHIFT {
        Some((forward, true))
    } else {
        None
    }
}

/// A Mac Ctrl+B/F as the plain Left/Right arrow it stands for: egui moves
/// the primary end of a selection one code point for Ctrl+B/F before
/// collapsing it, where an arrow collapses it to its side, the one move
/// `step` predicts (a letter typed after it in the same frame would split a
/// character otherwise).
fn as_arrow(event: egui::Event, forward: bool) -> egui::Event {
    use egui::{Event, Key, Modifiers};
    match event {
        Event::Key {
            key: Key::B | Key::F,
            physical_key,
            pressed,
            repeat,
            ..
        } => Event::Key {
            key: if forward { Key::ArrowRight } else { Key::ArrowLeft },
            physical_key,
            pressed,
            repeat,
            modifiers: Modifiers::NONE,
        },
        event => event,
    }
}

/// `range` after one step over a whole character, and the number of egui's
/// one-code-point steps that make it: without Shift a selection collapses to
/// the side of the arrow in one press, as egui does.
fn step(text: &str, range: CCursorRange, forward: bool, shift: bool) -> (CCursorRange, usize) {
    if !shift && !range.is_empty() {
        let [first, last] = range.sorted_cursors();
        return (CCursorRange::one(if forward { last } else { first }), 1);
    }
    let from = range.primary.index;
    let to = if forward { next(text, from) } else { previous(text, from) };
    let primary = CCursor {
        index: to,
        prefer_next_row: true,
    };
    let moved = CCursorRange {
        primary,
        secondary: if shift { range.secondary } else { primary },
        h_pos: None,
    };
    (moved, from.0.abs_diff(to.0))
}

/// Left and Right step over whole characters, like Alchemy's
/// LLTextEditor::handleNavigationKey: each arrow that leads the frame's
/// events is repeated once per code point of the character it crosses, and
/// egui makes the steps itself (its scroll to the caret and caret blink
/// included). A later arrow, after another key, text or click, is left as it
/// is: the events before it change where it starts, and [`align_cursor`]
/// puts it on an edge after the frame. No event waits for another frame, so
/// a Save, a File Open or a view switch between two frames reads every key
/// typed. Runs after `editing::keyboard`, on the events it leaves to egui.
/// Returns whether the frame moves the cursor backwards.
pub(super) fn step_arrows(ui: &mut egui::Ui, id: egui::Id, text: &str) -> bool {
    let mac = ui.ctx().os() == egui::os::OperatingSystem::Mac;
    let events = ui.input_mut(|i| std::mem::take(&mut i.events));
    let mut range = egui::TextEdit::load_state(ui.ctx(), id).and_then(|state| state.cursor.char_range());
    let mut leading = true;
    let mut out = Vec::with_capacity(events.len());
    for event in events {
        if leading && let (Some((forward, shift)), Some(current)) = (one_step(&event, mac), range) {
            let (moved, presses) = step(text, current, forward, shift);
            range = Some(moved);
            out.extend(std::iter::repeat_n(as_arrow(event, forward), presses.max(1)));
            continue;
        }
        leading = leading && !acts(&event);
        out.push(event);
    }
    let back = out.iter().any(moves_back);
    ui.input_mut(|i| i.events = out);
    back
}

/// Both ends of the editor's selection on character edges, after egui moved
/// them this frame.
pub(super) fn align_cursor(ctx: &egui::Context, id: egui::Id, text: &str, backward: bool) {
    let Some(mut state) = egui::TextEdit::load_state(ctx, id) else {
        return;
    };
    let Some(range) = state.cursor.char_range() else {
        return;
    };
    let fix = |cursor: CCursor| CCursor {
        index: align(text, cursor.index, backward),
        ..cursor
    };
    let aligned = CCursorRange {
        primary: fix(range.primary),
        secondary: fix(range.secondary),
        ..range
    };
    if aligned != range {
        realign_undo(&mut state, range, aligned, text);
        state.cursor.set_char_range(Some(aligned));
        state.store(ctx, id);
    }
}

/// When egui's last undo point is `text` with the cursor at `range`, it gets
/// the `aligned` one. egui can save a point before the cursor is aligned
/// (after 30 seconds without a pause); Ctrl+Z would go back to that point,
/// see the aligned cursor as a new change and never go past it.
fn realign_undo(state: &mut egui::text_edit::TextEditState, range: CCursorRange, aligned: CCursorRange, text: &str) {
    let mut undo = state.undoer();
    if undo.is_in_flux() {
        return; // the last point is an older state
    }
    let point = (range, text.to_owned());
    // on this copy, only a state other than the last point starts a change
    undo.feed_state(0.0, &point);
    if undo.is_in_flux() {
        return;
    }
    if undo.undo(&point).is_some() {
        undo.redo(&point); // `point` is no longer the last one: forgets it
    } else {
        undo = Default::default(); // it was the only one
    }
    undo.add_undo(&(aligned, point.1));
    state.set_undoer(undo);
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROSETTE: &str = "x\u{1F3F5}\u{FE0F}y"; // 🏵️
    const CODER: &str = "x\u{1F469}\u{200D}\u{1F4BB}y"; // 👩‍💻
    const FLAG: &str = "x\u{1F1EB}\u{1F1F7}y"; // 🇫🇷
    const ACCENT: &str = "xe\u{301}y"; // é as e + combining acute
    const BOLD: &str = "x\u{1D400}\u{1D401}y"; // 𝐀𝐁: one code point each

    #[test]
    fn steps_over_whole_emoji_and_accented_letters() {
        assert_eq!(previous(ROSETTE, CharIndex(3)), CharIndex(1));
        assert_eq!(next(ROSETTE, CharIndex(1)), CharIndex(3));
        assert_eq!(previous(CODER, CharIndex(4)), CharIndex(1));
        assert_eq!(next(CODER, CharIndex(1)), CharIndex(4));
        assert_eq!(next(FLAG, CharIndex(1)), CharIndex(3));
        assert_eq!(previous(ACCENT, CharIndex(3)), CharIndex(1));
        // characters of one code point step by one, as before
        assert_eq!(previous(BOLD, CharIndex(3)), CharIndex(2));
        assert_eq!(next(BOLD, CharIndex(1)), CharIndex(2));
        assert_eq!(next("ab\r\nc", CharIndex(2)), CharIndex(4), "CR LF is one character");
        // the ends of the text
        assert_eq!(previous(ROSETTE, CharIndex(0)), CharIndex(0));
        assert_eq!(next(ROSETTE, CharIndex(4)), CharIndex(4));
        assert_eq!(previous("", CharIndex(0)), CharIndex(0));
        assert_eq!(next("", CharIndex(0)), CharIndex(0));
    }

    #[test]
    fn an_embedded_item_is_a_character_of_its_own() {
        // an item marker, then a combining accent: one grapheme for UAX #29,
        // two characters here, so deleting the accent keeps the item
        let text = "x\u{100000}\u{301}y";
        assert_eq!(previous(text, CharIndex(3)), CharIndex(2));
        assert_eq!(previous(text, CharIndex(2)), CharIndex(1));
        assert_eq!(next(text, CharIndex(1)), CharIndex(2));
        assert_eq!(next(text, CharIndex(2)), CharIndex(3));
        assert_eq!(align(text, CharIndex(2), false), CharIndex(2), "an edge");
        // an emoji next to a marker still steps whole
        let text = "\u{100000}\u{1F3F5}\u{FE0F}";
        assert_eq!(next(text, CharIndex(1)), CharIndex(3));
        assert_eq!(previous(text, CharIndex(3)), CharIndex(1));
    }

    #[test]
    fn a_cursor_inside_a_character_goes_to_its_edge() {
        assert_eq!(align(ROSETTE, CharIndex(2), false), CharIndex(3));
        assert_eq!(align(ROSETTE, CharIndex(2), true), CharIndex(1));
        assert_eq!(align(CODER, CharIndex(3), false), CharIndex(4));
        assert_eq!(align(CODER, CharIndex(2), true), CharIndex(1));
        // between CR and LF: the end of the line, never the next one
        for backward in [false, true] {
            assert_eq!(align("ab\r\nc", CharIndex(3), backward), CharIndex(2));
        }
        for at in 0..=4 {
            assert_eq!(align(BOLD, CharIndex(at), false), CharIndex(at), "already an edge");
        }
    }
}
