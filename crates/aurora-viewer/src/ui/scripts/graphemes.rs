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
/// for a cursor the keyboard moved backwards, else to its end (a click on an
/// emoji's invisible stop is at its right edge, where egui draws it).
pub(super) fn align(text: &str, at: CharIndex, backward: bool) -> CharIndex {
    if is_boundary(text, at) {
        at
    } else if backward {
        previous(text, at)
    } else {
        next(text, at)
    }
}

/// Keys that move the cursor backwards; the cursor they leave inside a
/// character goes to its start.
pub(super) fn moves_back(event: &egui::Event) -> bool {
    matches!(
        event,
        egui::Event::Key {
            key: egui::Key::ArrowLeft | egui::Key::ArrowUp | egui::Key::Home | egui::Key::PageUp,
            pressed: true,
            ..
        }
    )
}

/// Both ends of the editor's selection on character edges, after egui moved
/// them this frame. `before` is the cursor before the frame.
pub(super) fn align_cursor(ctx: &egui::Context, id: egui::Id, text: &str, before: Option<CCursor>, back_key: bool) {
    let Some(mut state) = egui::TextEdit::load_state(ctx, id) else {
        return;
    };
    let Some(range) = state.cursor.char_range() else {
        return;
    };
    let fix = |cursor: CCursor| {
        let backward = back_key && before.is_some_and(|before| cursor.index < before.index);
        CCursor {
            index: align(text, cursor.index, backward),
            ..cursor
        }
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
