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

/// The start of the character before `at` (`at` itself at the start).
pub(super) fn previous(text: &str, at: CharIndex) -> CharIndex {
    let byte = byte_of(text, at);
    match GraphemeCursor::new(byte, text.len(), true).prev_boundary(text, 0) {
        Ok(Some(start)) => char_of(text, start),
        Ok(None) => CharIndex(0),
        // the whole text is the chunk: no context can be missing
        Err(_) => CharIndex(at.0.saturating_sub(1)),
    }
}

/// The end of the character after `at` (`at` itself at the end).
pub(super) fn next(text: &str, at: CharIndex) -> CharIndex {
    let byte = byte_of(text, at);
    match GraphemeCursor::new(byte, text.len(), true).next_boundary(text, 0) {
        Ok(Some(end)) => char_of(text, end),
        Ok(None) => char_of(text, text.len()),
        Err(_) => CharIndex((at.0 + 1).min(text.chars().count())),
    }
}

fn is_boundary(text: &str, at: CharIndex) -> bool {
    let byte = byte_of(text, at);
    GraphemeCursor::new(byte, text.len(), true).is_boundary(text, 0).unwrap_or(true)
}

/// `at` moved to the edge of the character it falls inside: back to its start
/// for a cursor the keyboard moved backwards, else to its end.
///
/// A visible difference from Alchemy, whose LLTextBase::setCursorPos also
/// snaps a click backwards when it lands before the old cursor: egui draws an
/// emoji's invisible stop at the emoji's right edge, so a click there means
/// after the emoji, wherever the cursor was before.
pub(super) fn align(text: &str, at: CharIndex, backward: bool) -> CharIndex {
    if is_boundary(text, at) {
        at
    } else if backward {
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

/// Events that move the cursor without editing: the arrows and their kin,
/// and a click on the editor (`editor`, its last rect): a click in another
/// editor is that editor's, and its text input must reach it.
fn moves(event: &egui::Event, editor: Option<egui::Rect>) -> bool {
    use egui::Key::*;
    moves_back(event)
        || matches!(event, egui::Event::PointerButton { pos, pressed: true, .. } if editor.is_some_and(|rect| rect.contains(*pos)))
        || pressed(event).is_some_and(|(key, modifiers)| {
            matches!(key, ArrowRight | ArrowDown | End | PageDown) || (matches!(key, F | N | E) && modifiers.ctrl && !modifiers.command)
        })
}

/// Whether an input method is composing in the editor `id`, after this
/// frame's events: from a non-empty preedit to its commit or an empty
/// preedit. egui keeps its own flag private (`TextEditCursorPurpose`), and
/// its preedit range is no cursor to align: a frame with an IME event counts
/// too. Losing the focus ends it.
pub(super) fn composing(ui: &egui::Ui, id: egui::Id, focused: bool) -> bool {
    let key = id.with("grapheme_ime");
    let mut on = focused && ui.ctx().data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
    let mut seen = false;
    if focused {
        ui.input(|i| {
            for event in &i.events {
                if let egui::Event::Ime(ime) = event {
                    seen = true;
                    on = matches!(ime, egui::ImeEvent::Preedit { text, .. } if !text.is_empty());
                }
            }
        });
    }
    ui.ctx().data_mut(|d| d.insert_temp(key, on));
    on || seen
}

/// Events egui applies at its cursor.
fn acts(event: &egui::Event, editor: Option<egui::Rect>) -> bool {
    moves(event, editor)
        || pressed(event).is_some()
        || matches!(
            event,
            egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Ime(_) | egui::Event::Cut | egui::Event::Copy
        )
}

/// egui applies every event of a frame to its own cursor before
/// [`align_cursor`] runs: Left then a letter in the same frame (a low frame
/// rate, a held key) typed the letter inside the emoji. The events after the
/// frame's first cursor move wait for the next frame, once the cursor is on a
/// character's edge, as `editing::keyboard` does for its own commands. Only
/// a text holding a character of several code points is concerned: any other
/// keeps egui's order of events within the frame.
/// The commands `editing::keyboard` held for the next frame replay through
/// here first, so the same rule applies to them.
/// Returns whether the frame moves the cursor backwards.
pub(super) fn one_move_per_frame(ui: &mut egui::Ui, id: egui::Id, text: &str) -> bool {
    let queue = id.with("grapheme_held");
    // held by `keyboard` from the frame's events before ours were
    let commands = ui
        .ctx()
        .data_mut(|d| d.remove_temp::<Vec<egui::Event>>(super::editing::held_commands(id)))
        .unwrap_or_default();
    let frame = ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT);
    // held for the next frame only: a later frame (the editor closed, the
    // focus gone) drops them rather than replaying old keys
    let held = ui
        .ctx()
        .data_mut(|d| d.remove_temp::<(u64, Vec<egui::Event>)>(queue))
        .filter(|(at, _)| at + 1 == frame)
        .map(|(_, events)| events)
        .unwrap_or_default();
    let mut events = ui.input_mut(|i| std::mem::take(&mut i.events));
    if !held.is_empty() || !commands.is_empty() {
        events.splice(0..0, commands.into_iter().chain(held));
    }
    let editor = ui.ctx().read_response(id).map(|response| response.interact_rect);
    // a character of several code points in the text, or typed or pasted
    // before the move in this frame
    let split = events
        .iter()
        .position(|event| moves(event, editor))
        .map(|at| at + 1)
        .filter(|at| events[*at..].iter().any(|event| acts(event, editor)))
        .filter(|at| has_clusters(text) || events[..*at].iter().any(inserts_cluster));
    if let Some(at) = split {
        let tail = events.split_off(at);
        ui.ctx().data_mut(|d| d.insert_temp(queue, (frame, tail)));
        ui.ctx().request_repaint();
    }
    let back = events.iter().any(moves_back);
    ui.input_mut(|i| i.events = events);
    back
}

/// Whether a character of `text` is made of several code points (CR LF
/// aside, which egui already steps over as one).
fn has_clusters(text: &str) -> bool {
    use unicode_segmentation::UnicodeSegmentation;
    text.graphemes(true).any(|g| g != "\r\n" && g.chars().nth(1).is_some())
}

/// Whether `event` types text that holds, or may join the text into, a
/// character of several code points: a cluster of its own, a first code
/// point that extends the one before it (a combining mark, a selector, a
/// joiner), or a flag's half.
fn inserts_cluster(event: &egui::Event) -> bool {
    let text = match event {
        egui::Event::Text(text) | egui::Event::Paste(text) | egui::Event::Ime(egui::ImeEvent::Commit(text)) => text,
        _ => return false,
    };
    has_clusters(text) || !is_boundary(&format!("x{text}"), CharIndex(1)) || text.chars().any(|c| ('\u{1F1E6}'..='\u{1F1FF}').contains(&c))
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
        state.cursor.set_char_range(Some(aligned));
        state.store(ctx, id);
    }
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
    fn a_cursor_inside_a_character_goes_to_its_edge() {
        assert_eq!(align(ROSETTE, CharIndex(2), false), CharIndex(3));
        assert_eq!(align(ROSETTE, CharIndex(2), true), CharIndex(1));
        assert_eq!(align(CODER, CharIndex(3), false), CharIndex(4));
        assert_eq!(align(CODER, CharIndex(2), true), CharIndex(1));
        for at in 0..=4 {
            assert_eq!(align(BOLD, CharIndex(at), false), CharIndex(at), "already an edge");
        }
    }
}
