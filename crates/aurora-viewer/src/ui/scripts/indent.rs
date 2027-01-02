// Original copyright notices of the code this file ports or follows, from the
// Firestorm and Alchemy sources (indra/):
//   [Firestorm] llui/lltexteditor.cpp, llui/lltexteditor.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Alchemy] llui/lltexteditor.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Alchemy] llcommon/llstring.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2026, Rye
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLTextEditor::autoIndent, removeCharOrTab and handleSpecialKey (Firestorm
//! indra/llui/lltexteditor.cpp, originally LGPL 2.1): four-column tab stops.
//! Insert spaces for new tabs; preserve imported indentation and pasted text.
//! Closing braces follow unindentLineBeforeCloseBrace, but match their opener
//! instead of blindly removing one stop (also supports imported literal tabs).

use egui::{
    Event, Id, TextBuffer,
    text::{CCursor, CharIndex},
};
use std::ops::Range;

pub(super) const TAB_SIZE: usize = 4;

fn line_before(source: &str, at: CharIndex) -> &str {
    let byte = source.byte_index_from_char_index(at).0;
    source[..byte].rsplit('\n').next().unwrap_or_default()
}

fn column(line: &str, tab: usize) -> usize {
    line.chars()
        .fold(0, |column, c| if c == '\t' { column + next_stop(column, tab) } else { column + 1 })
}

pub(super) fn next_stop(column: usize, tab: usize) -> usize {
    tab - column % tab
}

fn newline(source: &str, at: CharIndex, tab: usize) -> String {
    let line = line_before(source, at);
    let indent = &line[..line.find(|c| c != ' ' && c != '\t').unwrap_or(line.len())];
    let mut result = format!("\n{indent}");
    if line.trim_end().ends_with('{') {
        result.push_str(&" ".repeat(next_stop(column(indent, tab), tab)));
    }
    result
}

struct Buffer<'a> {
    source: &'a mut String,
    tab_size: usize,
    enter: Option<&'a str>,
    tab: Option<&'a str>,
    close: Option<&'a str>,
    scope: &'a dyn Fn(&str, usize) -> Option<Range<usize>>,
}

impl TextBuffer for Buffer<'_> {
    fn type_id(&self) -> std::any::TypeId {
        std::any::TypeId::of::<Buffer<'static>>()
    }
    fn is_mutable(&self) -> bool {
        true
    }
    fn as_str(&self) -> &str {
        self.source
    }
    fn insert_text(&mut self, text: &str, at: CharIndex) -> usize {
        if Some(text) == self.enter {
            let insertion = if (self.scope)(self.source, self.source.byte_index_from_char_index(at).0).is_some() {
                newline(self.source, at, self.tab_size)
            } else {
                "\n".into()
            };
            self.source.insert_text(&insertion, at)
        } else if Some(text) == self.tab {
            let insertion = " ".repeat(next_stop(column(line_before(self.source, at), self.tab_size), self.tab_size));
            self.source.insert_text(&insertion, at)
        } else {
            self.source.insert_text(text, at)
        }
    }
    fn insert_text_at(&mut self, cursor: &mut CCursor, text: &str, limit: usize) {
        if Some(text) == self.close {
            let at = self.source.byte_index_from_char_index(cursor.index).0;
            let line = line_before(self.source, cursor.index);
            let start = at - line.len();
            let whitespace = line.chars().all(|c| c == ' ' || c == '\t');
            let scope = (self.scope)(self.source, at);
            cursor.index += self.source.insert_text("}", cursor.index);
            if whitespace
                && let Some(scope) = scope
                && let Some(open) = super::syntax::matching_open_brace(&self.source[scope.start..at + 1], at - scope.start)
            {
                let open = scope.start + open;
                let opener = self.source[..open].rsplit('\n').next().unwrap_or_default();
                let indent = &opener[..opener.find(|c| c != ' ' && c != '\t').unwrap_or(opener.len())];
                if column(&self.source[start..at], self.tab_size) > column(indent, self.tab_size) {
                    let indent = indent.to_owned();
                    let removed = self.source[start..at].chars().count();
                    self.source.replace_range(start..at, &indent);
                    cursor.index = CharIndex(cursor.index.0 - removed + indent.chars().count());
                }
            }
        } else {
            let cutoff = limit.saturating_sub(self.source.chars().count());
            let text = text.char_indices().nth(cutoff).map_or(text, |(i, _)| &text[..i]);
            cursor.index += self.insert_text(text, cursor.index);
        }
    }
    fn delete_char_range(&mut self, range: Range<CharIndex>) {
        self.source.delete_char_range(range);
    }
    fn delete_previous_char(&mut self, cursor: CCursor) -> CCursor {
        if cursor.index == CharIndex::ZERO {
            return cursor;
        }
        let line = line_before(self.source, cursor.index);
        let spaces = line.bytes().rev().take_while(|c| *c == b' ').count();
        let remainder = column(line, self.tab_size) % self.tab_size;
        let step = if remainder == 0 { self.tab_size } else { remainder };
        // Like Firestorm, only remove a complete pseudo-tab: never eat code
        // or join lines just to reach a stop. Literal tabs delete atomically.
        // Anything else goes back one whole character, an emoji with its
        // selectors and joiners included, like Alchemy's removeCharOrTab
        // (#5753, graphemes.rs); a cursor inside one removes all of it.
        if spaces >= step {
            return self.source.delete_selected_ccursor_range([cursor - step, cursor]);
        }
        let end = super::graphemes::align(self.source, cursor.index, false);
        let start = super::graphemes::previous(self.source, end);
        self.source.delete_selected_ccursor_range([CCursor::new(start), CCursor::new(end)])
    }
    fn delete_next_char(&mut self, cursor: CCursor) -> CCursor {
        // LLTextEditor::handleSpecialKey's Delete, by whole character as Alchemy
        let start = super::graphemes::align(self.source, cursor.index, true);
        let end = super::graphemes::next(self.source, start);
        self.source.delete_selected_ccursor_range([CCursor::new(start), CCursor::new(end)])
    }
    fn replace_with(&mut self, text: &str) {
        self.source.replace_with(text);
    }
}

pub(super) fn edit<R>(
    ui: &mut egui::Ui,
    id: Id,
    source: &mut String,
    tab_size: usize,
    show: impl FnOnce(&mut egui::Ui, &mut dyn TextBuffer) -> R,
) -> R {
    edit_tabbed(ui, id, source, tab_size.clamp(1, 8), &|source, _| Some(0..source.len()), show).0
}

/// A press, in a frame where no input method acts.
fn clicked(ui: &egui::Ui) -> bool {
    ui.input(|i| {
        i.events.iter().any(|e| matches!(e, Event::PointerButton { pressed: true, .. }))
            && !i.events.iter().any(|e| super::graphemes::ime_acts(e, false))
    })
}

/// A text shown but not edited (a script or a notecard without the modify
/// right, a preview): its cursor also goes by whole characters, so that a
/// selection never copies half an emoji.
pub(crate) fn read_only<R>(ui: &mut egui::Ui, id: Id, mut text: &str, show: impl FnOnce(&mut egui::Ui, &mut dyn TextBuffer) -> R) -> R {
    let focused = ui.memory(|m| m.has_focus(id));
    let click = !focused && clicked(ui);
    let backward = focused && super::graphemes::step_arrows(ui, id, text);
    let input = focused && ui.input(|i| !i.events.is_empty());
    let result = show(ui, &mut text);
    if input || (click && ui.memory(|m| m.has_focus(id))) {
        super::graphemes::align_cursor(ui.ctx(), id, text, backward);
    }
    result
}

/// Tab stops and block indentation also serve Markdown source editors. Only
/// a language scope enables script comments, auto-indent and brace matching.
/// They keep the four-space stops; only the script editor passes its own.
pub(crate) fn edit_scoped<R>(
    ui: &mut egui::Ui,
    id: Id,
    source: &mut String,
    scope: &dyn Fn(&str, usize) -> Option<Range<usize>>,
    show: impl FnOnce(&mut egui::Ui, &mut dyn TextBuffer) -> R,
) -> (R, bool) {
    edit_tabbed(ui, id, source, TAB_SIZE, scope, show)
}

fn edit_tabbed<R>(
    ui: &mut egui::Ui,
    id: Id,
    source: &mut String,
    tab_size: usize,
    scope: &dyn Fn(&str, usize) -> Option<Range<usize>>,
    show: impl FnOnce(&mut egui::Ui, &mut dyn TextBuffer) -> R,
) -> (R, bool) {
    let focused = ui.memory(|m| m.has_focus(id));
    // an input method's composition is egui's range to replace, not a
    // cursor: aligning it would type the next preedit twice
    let composing = super::graphemes::composing(ui, id, focused);
    // a click that gives the editor its focus lands where egui put it, maybe
    // inside a character: aligned once `show` gave the focus (not while an
    // input method is at work)
    let click = !focused && clicked(ui);
    let changed = super::editing::keyboard(ui, id, source, scope);
    // egui moves the cursor one code point at a time (#5753, graphemes.rs):
    // a command's cursor goes to a character's edge, the leading Left /
    // Right step over whole characters, and what egui moves itself is
    // aligned after `show`
    let mut backward = false;
    if focused && !composing {
        if changed {
            super::graphemes::align_cursor(ui.ctx(), id, source, false);
        }
        backward = super::graphemes::step_arrows(ui, id, source);
    }
    let input = focused && !composing && ui.input(|i| !i.events.is_empty());
    let active = focused
        && ui.input(|i| {
            i.events.iter().any(|event| {
                insertion(event).is_some()
                    || matches!(
                        event,
                        Event::Key {
                            key: egui::Key::Backspace | egui::Key::Delete,
                            pressed: true,
                            ..
                        } | Event::Key {
                            // egui's Ctrl+H is a Backspace
                            key: egui::Key::H,
                            pressed: true,
                            modifiers: egui::Modifiers { ctrl: true, .. },
                            ..
                        }
                    )
            })
        });
    // an idle frame leaves the cursor where it is: no scan of the text
    let align = |ui: &egui::Ui, source: &str| {
        if input || (click && ui.memory(|m| m.has_focus(id))) {
            super::graphemes::align_cursor(ui.ctx(), id, source, backward);
        }
    };
    if !active {
        let result = show(ui, source);
        align(ui, source);
        return (result, changed);
    }
    // egui 0.36 has no insertion callback for Return / Tab. Route those keys
    // through a private per-frame token, expanded at the actual cursor after
    // any preceding events / selection deletion. Native cursor movement and
    // undo then include the whole insertion atomically. Real paste is untouched.
    let tokens = ui.input(|i| i.events.iter().any(|e| insertion(e).is_some())).then(|| {
        let id = uuid::Uuid::new_v4();
        [
            format!("\0aurora-return-{id}\0"),
            format!("\0aurora-tab-{id}\0"),
            format!("\0aurora-close-{id}\0"),
        ]
    });
    let mut keys = ui.input_mut(|i| {
        i.events
            .iter_mut()
            .filter_map(|event| {
                let [enter, tab, close] = tokens.as_ref()?;
                let token = match insertion(event)? {
                    Insertion::Newline => enter,
                    Insertion::Tab => tab,
                    Insertion::CloseBrace => close,
                };
                Some(std::mem::replace(event, Event::Paste(token.clone())))
            })
            .collect::<Vec<_>>()
            .into_iter()
    });
    let result = show(
        ui,
        &mut Buffer {
            source,
            tab_size,
            enter: tokens.as_ref().map(|t| t[0].as_str()),
            tab: tokens.as_ref().map(|t| t[1].as_str()),
            close: tokens.as_ref().map(|t| t[2].as_str()),
            scope,
        },
    );
    ui.input_mut(|i| {
        for event in &mut i.events {
            if matches!(event, Event::Paste(text) if tokens.as_ref().is_some_and(|tokens| tokens.contains(text)))
                && let Some(key) = keys.next()
            {
                *event = key;
            }
        }
    });
    align(ui, source);
    (result, changed)
}

enum Insertion {
    Newline,
    Tab,
    CloseBrace,
}

fn insertion(event: &Event) -> Option<Insertion> {
    match event {
        Event::Text(text) if text == "}" => Some(Insertion::CloseBrace),
        Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } if modifiers.matches_logically(egui::Modifiers::NONE) => match key {
            egui::Key::Enter => Some(Insertion::Newline),
            egui::Key::Tab if !modifiers.shift => Some(Insertion::Tab),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{
        Key, Modifiers, RawInput,
        text::{CCursor, CCursorRange},
    };

    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    fn frame(ctx: &egui::Context, source: &mut String, events: Vec<Event>, time: f64) -> CCursorRange {
        let mut cursor = None;
        let mut frame_output = ctx.run_ui(
            RawInput {
                events,
                time: Some(time),
                ..Default::default()
            },
            |ui| {
                let output = edit(ui, Id::unique("code"), source, TAB_SIZE, |ui, source| {
                    egui::TextEdit::multiline(source).id(Id::unique("code")).code_editor().show(ui)
                });
                cursor = output.cursor_range;
            },
        );
        // Headless tests inspect editing state without uploading GPU textures.
        frame_output.textures_delta.clear();
        cursor.unwrap_or_default()
    }

    fn setup(ctx: &egui::Context, source: &mut String, start: usize, end: usize) {
        frame(ctx, source, vec![], 0.0);
        let mut state = egui::TextEdit::load_state(ctx, Id::unique("code")).expect("state");
        state
            .cursor
            .set_char_range(Some(CCursorRange::two(CCursor::new(start), CCursor::new(end))));
        state.store(ctx, Id::unique("code"));
        ctx.memory_mut(|m| m.request_focus(Id::unique("code")));
        // Let code_editor register its focus filter before sending Tab, as it
        // does on the real mouse-focus frame in the viewer.
        frame(ctx, source, vec![], 0.01);
    }

    #[test]
    fn arrows_and_commands_keep_the_cursor_on_whole_characters_like_alchemy() {
        // #5753: Left / Right step over a whole emoji, Shift extends the
        // selection over it, and an arrow with a selection collapses it
        let ctx = egui::Context::default();
        let mut source = "x\u{1F3F5}\u{FE0F}y".to_owned();
        setup(&ctx, &mut source, 1, 1);
        let cursor = frame(&ctx, &mut source, vec![key(Key::ArrowRight, Modifiers::SHIFT)], 0.1);
        assert_eq!((cursor.secondary.index.0, cursor.primary.index.0), (1, 3));
        let cursor = frame(&ctx, &mut source, vec![key(Key::ArrowLeft, Modifiers::NONE)], 0.2);
        assert_eq!((cursor.secondary.index.0, cursor.primary.index.0), (1, 1), "collapsed to its start");
        // an arrow and a letter in the same frame: the letter goes where the
        // arrow left the cursor, in that frame
        let cursor = frame(
            &ctx,
            &mut source,
            vec![key(Key::ArrowRight, Modifiers::NONE), Event::Text("a".into())],
            0.3,
        );
        assert_eq!(source, "x\u{1F3F5}\u{FE0F}ay");
        assert_eq!(cursor.primary.index.0, 4);
        // a command (Ctrl+/) that leaves the cursor inside a character: the
        // space it adds joins the accent after it, and the next letter goes
        // after both instead of taking the accent
        let mut source = "\u{301}a".to_owned();
        setup(&ctx, &mut source, 0, 0);
        frame(&ctx, &mut source, vec![key(Key::Slash, Modifiers::COMMAND)], 0.4);
        assert_eq!(source, "// \u{301}a");
        frame(&ctx, &mut source, vec![Event::Text("x".into())], 0.5);
        assert_eq!(source, "// \u{301}xa");
    }

    #[test]
    fn undo_goes_past_a_point_egui_saved_with_the_cursor_inside_a_character() {
        // 30 seconds of typing without a one-second pause: egui saves an undo
        // point at the next key, before the cursor it leaves between the CR
        // and the LF (End), or inside the emoji (a letter then Right in one
        // frame), goes to the character's edge
        let right = vec![Event::Text("a".into()), key(Key::ArrowRight, Modifiers::NONE)];
        for (original, last, at) in [
            ("b\r\nc", vec![key(Key::End, Modifiers::NONE)], 35),
            ("\u{1F3F5}\u{FE0F}y", right, 37),
        ] {
            let ctx = egui::Context::default();
            let mut source = original.to_owned();
            setup(&ctx, &mut source, 0, 0);
            for i in 1..=34 {
                frame(&ctx, &mut source, vec![Event::Text("a".into())], f64::from(i) * 0.9);
            }
            frame(&ctx, &mut source, last, 31.5);
            let typed = source.clone();
            let cursor = frame(&ctx, &mut source, vec![], 31.6);
            assert_eq!((cursor.primary.index.0, cursor.is_empty()), (at, true));
            let cursor = frame(&ctx, &mut source, vec![key(Key::Z, Modifiers::COMMAND)], 31.7);
            assert_eq!(source, original, "one undo takes the typing back");
            assert_eq!(cursor.primary.index.0, 0);
            let cursor = frame(&ctx, &mut source, vec![key(Key::Y, Modifiers::COMMAND)], 31.8);
            assert_eq!(source, typed, "and redo brings it again");
            assert_eq!(cursor.primary.index.0, at);
        }
    }

    #[test]
    fn mac_ctrl_b_and_f_step_like_the_arrows() {
        // #5753: on a Mac, Ctrl+B / Ctrl+F with a selection collapse it to
        // its side like Left / Right, so a letter typed in the same frame
        // never lands inside the emoji
        let ctx = egui::Context::default();
        ctx.set_os(egui::os::OperatingSystem::Mac);
        let mut source = "x\u{1F3F5}\u{FE0F}y".to_owned();
        setup(&ctx, &mut source, 1, 3);
        frame(&ctx, &mut source, vec![key(Key::B, Modifiers::CTRL), Event::Text("a".into())], 0.1);
        assert_eq!(source, "xa\u{1F3F5}\u{FE0F}y");
        let cursor = frame(&ctx, &mut source, vec![key(Key::F, Modifiers::CTRL)], 0.2);
        assert_eq!(cursor.primary.index.0, 4, "over the whole emoji");
    }

    #[test]
    fn real_keyboard_multiline_tab_comments_and_undo_preserve_the_selection() {
        let ctx = egui::Context::default();
        let mut source = "éあ\n  second\nthird".to_owned();
        setup(&ctx, &mut source, 0, 12);
        frame(&ctx, &mut source, vec![key(Key::Tab, Modifiers::NONE)], 0.1);
        assert_eq!(source, "    éあ\n      second\nthird");
        frame(&ctx, &mut source, vec![key(Key::Tab, Modifiers::SHIFT)], 0.2);
        assert_eq!(source, "éあ\n  second\nthird");
        frame(&ctx, &mut source, vec![key(Key::K, Modifiers::COMMAND)], 0.3);
        assert_eq!(source, "// éあ\n  // second\nthird");
        frame(&ctx, &mut source, vec![key(Key::K, Modifiers::COMMAND)], 0.4);
        assert_eq!(source, "éあ\n  second\nthird");
        frame(&ctx, &mut source, vec![key(Key::K, Modifiers::COMMAND | Modifiers::SHIFT)], 0.5);
        assert_eq!(source, "/*éあ\n  second\n*/third");
        frame(&ctx, &mut source, vec![key(Key::Z, Modifiers::COMMAND)], 0.6);
        assert_eq!(source, "éあ\n  second\nthird");
    }

    #[test]
    fn commands_after_native_selection_changes_wait_for_the_actual_cursor() {
        let ctx = egui::Context::default();
        let mut source = "first\nsecond\n".into();
        setup(&ctx, &mut source, 0, 0);
        frame(
            &ctx,
            &mut source,
            vec![key(Key::A, Modifiers::COMMAND), key(Key::Tab, Modifiers::NONE)],
            0.1,
        );
        frame(&ctx, &mut source, vec![], 0.2);
        assert_eq!(source, "    first\n    second\n");
    }

    #[test]
    fn close_brace_matches_nested_openers_tabs_and_unicode_and_undo_is_atomic() {
        for (original, expected) in [
            ("default {\n    event() {\n        ", "default {\n    event() {\n    }"),
            ("\t{\r\n\t\t\t", "\t{\r\n\t}"),
            ("   if (TRUE) {\n        ", "   if (TRUE) {\n   }"),
            (
                "// éあ\ndefault {\n    llSay(0, \"{\\\"}\"); // {\n    /* { } */\n        ",
                "// éあ\ndefault {\n    llSay(0, \"{\\\"}\"); // {\n    /* { } */\n}",
            ),
        ] {
            let ctx = egui::Context::default();
            let mut source = original.to_owned();
            let end = source.chars().count();
            setup(&ctx, &mut source, end, end);
            let cursor = frame(&ctx, &mut source, vec![Event::Text("}".into()), Event::Text(" // fin".into())], 0.1);
            assert_eq!(source, format!("{expected} // fin"));
            assert_eq!(cursor.primary.index.0, source.chars().count());
            frame(&ctx, &mut source, vec![key(Key::Z, Modifiers::COMMAND)], 0.2);
            assert_eq!(source, original);
            frame(&ctx, &mut source, vec![key(Key::Y, Modifiers::COMMAND)], 0.3);
            assert_eq!(source, format!("{expected} // fin"));
        }
    }

    #[test]
    fn close_brace_keeps_inline_code_paste_unmatched_and_non_code_contexts() {
        for original in ["    ", "{ code ", "    {\n  ", "{\n    /*\n        ", "{\n    \"line\n        "] {
            let ctx = egui::Context::default();
            let mut source = original.to_owned();
            let end = source.chars().count();
            setup(&ctx, &mut source, end, end);
            frame(&ctx, &mut source, vec![Event::Text("}".into())], 0.1);
            assert_eq!(source, format!("{original}}}"));
        }
        let ctx = egui::Context::default();
        let mut source = "{\n    ".to_owned();
        setup(&ctx, &mut source, 6, 6);
        frame(&ctx, &mut source, vec![Event::Paste("}".into())], 0.1);
        assert_eq!(source, "{\n    }");
    }

    #[test]
    fn enter_tab_selection_and_multiple_closers_use_the_current_buffer() {
        let ctx = egui::Context::default();
        let mut source = "{\n    {\n        selected".to_owned();
        setup(&ctx, &mut source, 16, 24);
        let cursor = frame(
            &ctx,
            &mut source,
            vec![
                Event::Text("}".into()),
                key(Key::Enter, Modifiers::NONE),
                key(Key::Tab, Modifiers::NONE),
                Event::Text("}".into()),
            ],
            0.1,
        );
        assert_eq!(source, "{\n    {\n    }\n}");
        assert_eq!(cursor.primary.index.0, source.chars().count());
    }

    #[test]
    fn newline_copies_spaces_tabs_and_adds_one_level_after_a_brace() {
        for (source, expected) in [
            ("    llSay();", "\n    "),
            ("\t\tllSay();", "\n\t\t"),
            ("    {", "\n        "),
            ("\t{ ", "\n\t    "),
            ("   {", "\n    "),
            ("    ", "\n    "),
            ("default", "\n"),
        ] {
            assert_eq!(newline(source, CharIndex(source.chars().count()), TAB_SIZE), expected);
        }
        assert_eq!(newline("    éあsuite", CharIndex(6), TAB_SIZE), "\n    ");
    }

    #[test]
    fn enter_and_typing_in_one_frame_use_the_actual_cursor_and_paste_stays_exact() {
        let ctx = egui::Context::default();
        let mut source = "\téあ".to_owned();
        setup(&ctx, &mut source, 3, 3);
        let cursor = frame(
            &ctx,
            &mut source,
            vec![
                Event::Text("{ type".into()),
                key(Key::Backspace, Modifiers::NONE),
                key(Key::Backspace, Modifiers::NONE),
                key(Key::Backspace, Modifiers::NONE),
                key(Key::Backspace, Modifiers::NONE),
                key(Key::Enter, Modifiers::NONE),
                Event::Text("code".into()),
            ],
            0.1,
        );
        assert_eq!(source, "\téあ{ \n\t    code");
        assert_eq!(cursor.primary.index.0, source.chars().count());
        frame(&ctx, &mut source, vec![Event::Paste("\n".into())], 0.2);
        assert!(source.ends_with("code\n"));
    }

    #[test]
    fn selection_replacement_and_undo_redo_include_the_indentation() {
        let ctx = egui::Context::default();
        let mut source = "    éあ rest".to_owned();
        setup(&ctx, &mut source, 6, 11);
        let cursor = frame(&ctx, &mut source, vec![key(Key::Enter, Modifiers::NONE)], 0.1);
        assert_eq!(source, "    éあ\n    ");
        assert_eq!(cursor.primary.index.0, 11);
        frame(&ctx, &mut source, vec![key(Key::Z, Modifiers::COMMAND)], 0.2);
        assert_eq!(source, "    éあ rest");
        frame(&ctx, &mut source, vec![key(Key::Y, Modifiers::COMMAND)], 0.3);
        assert_eq!(source, "    éあ\n    ");
    }

    #[test]
    fn tab_uses_spaces_and_advances_to_the_next_stop_from_every_offset() {
        for spaces in 0..13 {
            let ctx = egui::Context::default();
            let mut source = format!("{}code", " ".repeat(spaces));
            setup(&ctx, &mut source, spaces, spaces);
            let cursor = frame(&ctx, &mut source, vec![key(Key::Tab, Modifiers::NONE)], 0.1);
            let expected = spaces + next_stop(spaces, TAB_SIZE);
            assert_eq!(source, format!("{}code", " ".repeat(expected)), "offset {spaces}");
            assert_eq!(cursor.primary.index.0, expected);
            assert!(!source.contains('\t'));
        }
    }

    #[test]
    fn backspace_removes_full_or_incomplete_groups_without_touching_the_suffix() {
        for spaces in 1..14 {
            let ctx = egui::Context::default();
            let mut source = format!("previous\r\n{}éあ", " ".repeat(spaces));
            let at = 10 + spaces;
            setup(&ctx, &mut source, at, at);
            let cursor = frame(&ctx, &mut source, vec![key(Key::Backspace, Modifiers::NONE)], 0.1);
            let expected = (spaces - 1) / TAB_SIZE * TAB_SIZE;
            assert_eq!(source, format!("previous\r\n{}éあ", " ".repeat(expected)), "offset {spaces}");
            assert_eq!(cursor.primary.index.0, 10 + expected);
        }
    }

    #[test]
    fn selection_and_code_backspace_keep_native_deletion_rules() {
        for (original, start, end, expected, at) in [
            ("    code", 1, 3, "  code", 1),
            ("x   ", 4, 4, "x  ", 3),
            ("    éあ", 6, 6, "    é", 5),
            ("    \n", 5, 5, "    ", 4),
            ("code", 0, 0, "code", 0),
        ] {
            let ctx = egui::Context::default();
            let mut source = original.to_owned();
            setup(&ctx, &mut source, start, end);
            let cursor = frame(&ctx, &mut source, vec![key(Key::Backspace, Modifiers::NONE)], 0.1);
            assert_eq!(source, expected);
            assert_eq!(cursor.primary.index.0, at);
        }
    }

    #[test]
    fn tabs_then_backspace_in_one_frame_use_the_current_column_and_undo_atomically() {
        let ctx = egui::Context::default();
        let mut source = "\t  code".to_owned();
        setup(&ctx, &mut source, 3, 3);
        let cursor = frame(
            &ctx,
            &mut source,
            vec![
                key(Key::Tab, Modifiers::NONE),
                key(Key::Tab, Modifiers::NONE),
                key(Key::Backspace, Modifiers::NONE),
                Event::Text("éあ".into()),
                Event::Paste("\t   ".into()),
            ],
            0.1,
        );
        assert_eq!(source, "\t    éあ\t   code");
        assert_eq!(cursor.primary.index.0, 11);
        frame(&ctx, &mut source, vec![key(Key::Z, Modifiers::COMMAND)], 0.2);
        assert_eq!(source, "\t  code");
        frame(&ctx, &mut source, vec![key(Key::Y, Modifiers::COMMAND)], 0.3);
        assert_eq!(source, "\t    éあ\t   code");
    }

    fn frame_tabbed(ctx: &egui::Context, source: &mut String, events: Vec<Event>, time: f64, tab: usize) -> CCursorRange {
        let mut cursor = None;
        let mut frame_output = ctx.run_ui(
            RawInput {
                events,
                time: Some(time),
                ..Default::default()
            },
            |ui| {
                let output = edit(ui, Id::unique("code"), source, tab, |ui, source| {
                    egui::TextEdit::multiline(source).id(Id::unique("code")).code_editor().show(ui)
                });
                cursor = output.cursor_range;
            },
        );
        frame_output.textures_delta.clear();
        cursor.unwrap_or_default()
    }

    #[test]
    fn stops_follow_the_tab_size_setting() {
        // next stop from several columns, at sizes 2, 3, 4 and 8
        for (tab, at, added) in [
            (2, 0, 2),
            (2, 1, 1),
            (2, 5, 1),
            (3, 0, 3),
            (3, 4, 2),
            (3, 6, 3),
            (4, 6, 2),
            (8, 0, 8),
            (8, 7, 1),
            (8, 9, 7),
        ] {
            assert_eq!(next_stop(at, tab), added, "tab {tab} column {at}");
        }
        // a literal tab counts by the same stops (the letters count too)
        assert_eq!(column("\t\tcode", 3), 10);
        assert_eq!(column(" \tx", 2), 3);
        assert_eq!(column("\t", 8), 8);
        // Enter after an opener adds one stop of the setting
        assert_eq!(newline("  {", CharIndex(3), 2), "\n    ");
        assert_eq!(newline("   {", CharIndex(4), 3), "\n      ");
        assert_eq!(newline("\t{", CharIndex(2), 8), "\n\t        ");
        assert_eq!(newline("  x", CharIndex(3), 2), "\n  ");
    }

    #[test]
    fn tab_and_backspace_use_the_setting_in_the_editor() {
        for (tab, expected) in [(2, "  code"), (3, "   code"), (8, "        code")] {
            let ctx = egui::Context::default();
            let mut source = "code".to_owned();
            setup(&ctx, &mut source, 0, 0);
            frame_tabbed(&ctx, &mut source, vec![key(Key::Tab, Modifiers::NONE)], 0.1, tab);
            assert_eq!(source, expected, "tab {tab}");
            // Backspace inside the leading spaces returns to the previous
            // stop of the setting (column 0 here).
            frame_tabbed(&ctx, &mut source, vec![key(Key::Backspace, Modifiers::NONE)], 0.2, tab);
            assert_eq!(source, "code", "tab {tab}");
        }
        // backspace from column 5 at width 2 lands on the stop at 4, and a
        // literal tab still deletes as one unit at any width
        let ctx = egui::Context::default();
        let mut source = "     code".to_owned();
        setup(&ctx, &mut source, 5, 5);
        frame_tabbed(&ctx, &mut source, vec![key(Key::Backspace, Modifiers::NONE)], 0.1, 2);
        assert_eq!(source, "    code");
        let ctx = egui::Context::default();
        let mut source = "\tcode".to_owned();
        setup(&ctx, &mut source, 1, 1);
        frame_tabbed(&ctx, &mut source, vec![key(Key::Backspace, Modifiers::NONE)], 0.1, 8);
        assert_eq!(source, "code");
    }

    #[test]
    fn tab_replaces_selection_and_backspace_deletes_an_imported_tab_as_one_unit() {
        let ctx = egui::Context::default();
        let mut source = "\ttext".to_owned();
        setup(&ctx, &mut source, 1, 1);
        let cursor = frame(&ctx, &mut source, vec![key(Key::Backspace, Modifiers::NONE)], 0.1);
        assert_eq!(source, "text");
        assert_eq!(cursor.primary.index.0, 0);
        setup(&ctx, &mut source, 0, 4);
        let cursor = frame(&ctx, &mut source, vec![key(Key::Tab, Modifiers::NONE)], 0.2);
        assert_eq!(source, "    ");
        assert_eq!(cursor.primary.index.0, 4);
    }
}
