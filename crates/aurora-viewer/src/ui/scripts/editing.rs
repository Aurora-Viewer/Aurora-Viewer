// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/llscrollcontainer.cpp, llui/llscrollcontainer.h, llui/lltextbase.cpp,
//   llui/lltextbase.h, llui/lltexteditor.cpp, llui/lltexteditor.h
//     Copyright (C) 2009-2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLScriptEdCore::performAction, LLTextEditor selection / search (Firestorm,
//! LGPL 2.1). Commands share egui's cursor and undo history with keyboard edits.

use egui::{
    Id, TextBuffer,
    text::{CCursor, CCursorRange, CharIndex},
};
use std::ops::Range;

#[derive(Clone, Copy)]
pub(super) enum SelectionCommand {
    Indent,
    Outdent,
    LineComment,
    BlockComment,
}

struct Replacement {
    bytes: Range<usize>,
    text: String,
}

fn selected_lines(source: &str, range: Range<usize>) -> Range<usize> {
    let start = source[..range.start].rfind('\n').map_or(0, |n| n + 1);
    let last = if range.end > range.start {
        source[..range.end].char_indices().next_back().map_or(range.start, |(i, _)| i)
    } else {
        range.end
    };
    let end = source[last..].find('\n').map_or(source.len(), |n| last + n);
    start..end
}

fn replacements(source: &str, selection: Range<usize>, command: SelectionCommand, scope: Range<usize>) -> Option<Vec<Replacement>> {
    let lines = selected_lines(source, selection.clone());
    if matches!(command, SelectionCommand::BlockComment) {
        let empty = selection.is_empty();
        let at = selection.start;
        let mut range = if empty { lines } else { selection };
        let cursor = if empty { at } else { range.start };
        if let Some(comment) = super::syntax::block_comment_at(&source[scope.clone()], cursor - scope.start)
            .map(|range| scope.start + range.start..scope.start + range.end)
            && (empty || range.end <= comment.end)
        {
            range = comment;
        }
        let text = &source[range.clone()];
        let trimmed = text.trim();
        if trimmed.starts_with("/*") && trimmed.ends_with("*/") && trimmed.len() >= 4 {
            let start = range.start + text.len() - text.trim_start().len();
            let end = range.end - (text.len() - text.trim_end().len());
            return Some(vec![
                Replacement {
                    bytes: start..start + 2,
                    text: String::new(),
                },
                Replacement {
                    bytes: end - 2..end,
                    text: String::new(),
                },
            ]);
        }
        if range.start >= 2 && source[..range.start].ends_with("/*") && source[range.end..].starts_with("*/") {
            range.start -= 2;
            range.end += 2;
            return Some(vec![
                Replacement {
                    bytes: range.start..range.start + 2,
                    text: String::new(),
                },
                Replacement {
                    bytes: range.end - 2..range.end,
                    text: String::new(),
                },
            ]);
        }
        // LSL block comments do not nest. Refuse an early terminator rather
        // than making the rest of the selected code unexpectedly executable.
        if text.contains("/*") || text.contains("*/") {
            return None;
        }
        return Some(vec![
            Replacement {
                bytes: range.start..range.start,
                text: "/*".into(),
            },
            Replacement {
                bytes: range.end..range.end,
                text: "*/".into(),
            },
        ]);
    }
    let mut offset = lines.start;
    let line_ranges: Vec<_> = source[lines]
        .split('\n')
        .map(|line| {
            let start = offset;
            offset += line.len() + 1;
            (start, line)
        })
        .collect();
    let uncomment = line_ranges
        .iter()
        .filter(|(_, l)| !l.trim().is_empty())
        .all(|(_, l)| l.trim_start().starts_with("//"));
    let mut edits = Vec::new();
    for (start, line) in line_ranges {
        let indent = line.bytes().take_while(|b| matches!(b, b' ' | b'\t')).count();
        match command {
            SelectionCommand::Indent => edits.push(Replacement {
                bytes: start..start,
                text: "    ".into(),
            }),
            SelectionCommand::Outdent => {
                let count = if line.starts_with('\t') {
                    1
                } else {
                    line.bytes().take_while(|b| *b == b' ').take(4).count()
                };
                if count != 0 {
                    edits.push(Replacement {
                        bytes: start..start + count,
                        text: String::new(),
                    });
                }
            }
            SelectionCommand::LineComment => {
                if line.trim().is_empty() && !selection.is_empty() {
                    continue;
                }
                let at = start + indent;
                if uncomment && line[indent..].starts_with("//") {
                    let count = if line[indent..].starts_with("// ") { 3 } else { 2 };
                    edits.push(Replacement {
                        bytes: at..at + count,
                        text: String::new(),
                    });
                } else {
                    edits.push(Replacement {
                        bytes: at..at,
                        text: "// ".into(),
                    });
                }
            }
            SelectionCommand::BlockComment => unreachable!("handled above"),
        }
    }
    Some(edits)
}

/// One history entry for the whole operation, including its final selection.
/// Keeping both cursors also preserves backward selections and repeated Tab.
pub(super) fn selection_command(ctx: &egui::Context, id: Id, source: &mut String, command: SelectionCommand) -> bool {
    selection_command_in(ctx, id, source, command, 0..source.len())
}

fn selection_command_in(ctx: &egui::Context, id: Id, source: &mut String, command: SelectionCommand, scope: Range<usize>) -> bool {
    let before = cursor(ctx, id);
    let selection = bytes(source, before);
    let Some(edits) = replacements(source, selection.clone(), command, scope) else {
        return false;
    };
    if edits.is_empty() {
        return true;
    }
    let mut updated = source.clone();
    for edit in edits.iter().rev() {
        updated.replace_range(edit.bytes.clone(), &edit.text);
    }
    if updated.len() > aurora_net::scripts::MAX_SOURCE {
        return false;
    }
    let map = |mut cursor: CCursor| {
        let at = source.byte_index_from_char_index(cursor.index).0;
        let mut delta = 0_isize;
        for edit in &edits {
            let start = source[..edit.bytes.start].chars().count();
            let removed = source[edit.bytes.clone()].chars().count();
            let added = edit.text.chars().count();
            if at >= edit.bytes.end {
                delta += added as isize - removed as isize;
            } else if at >= edit.bytes.start {
                cursor.index = CharIndex(start + added);
                break;
            }
        }
        cursor.index = CharIndex(cursor.index.0.saturating_add_signed(delta));
        cursor
    };
    let mut after = CCursorRange {
        primary: map(before.primary),
        secondary: map(before.secondary),
        ..before
    };
    if !selection.is_empty() && matches!(command, SelectionCommand::BlockComment) && edits.first().is_some_and(|e| e.text == "/*") {
        // Keep the delimiters selected so repeating the shortcut removes the
        // same wrapper, also when the selection was made backwards.
        if before.primary.index < before.secondary.index {
            after.primary.index = before.primary.index;
        } else {
            after.secondary.index = before.secondary.index;
        }
    }
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    let mut undo = state.undoer();
    undo.add_undo(&(before, source.clone()));
    *source = updated;
    state.cursor.set_char_range(Some(after));
    undo.add_undo(&(after, source.clone()));
    state.set_undoer(undo);
    state.store(ctx, id);
    ctx.data_mut(|d| d.insert_temp(Id::unique((id, "history_dirty")), true));
    ctx.memory_mut(|m| m.request_focus(id));
    true
}

/// The spaces Shift+Tab removes before `at` (a byte index): back to the
/// previous four-column stop when they are all spaces, else one, none
/// when the cursor does not follow a space (LLTextEditor::handleSpecialKey,
/// indra/llui/lltexteditor.cpp).
fn pseudo_tab_before(source: &str, at: usize) -> Option<usize> {
    let line = source[..at].rsplit('\n').next().unwrap_or_default();
    if !line.ends_with(' ') {
        return None;
    }
    let offset = line.chars().count();
    let step = match offset % 4 {
        0 => 4,
        rest => rest,
    };
    Some(if line.chars().rev().take(step).all(|c| c == ' ') && offset >= step {
        step
    } else {
        1
    })
}

/// Commands run at an input boundary. If native cursor movement / typing came
/// first, defer the suffix to the next frame so it uses egui's actual cursor.
pub(super) fn keyboard(ui: &mut egui::Ui, id: Id, source: &mut String, scope: &dyn Fn(&str, usize) -> Option<Range<usize>>) -> bool {
    if !ui.memory(|m| m.has_focus(id)) {
        return false;
    }
    let queue_id = id.with("selection_keys");
    let mut events = ui
        .ctx()
        .data_mut(|d| d.remove_temp::<Vec<egui::Event>>(queue_id))
        .unwrap_or_default();
    events.extend(ui.input_mut(|i| std::mem::take(&mut i.events)));
    let mut native = Vec::new();
    let mut changed = false;
    let mut events = events.into_iter();
    while let Some(event) = events.next() {
        let candidate = match &event {
            egui::Event::Key {
                key: egui::Key::K,
                pressed: true,
                modifiers,
                ..
            } if modifiers.command && !modifiers.alt => Some(if modifiers.shift {
                SelectionCommand::BlockComment
            } else {
                SelectionCommand::LineComment
            }),
            egui::Event::Key {
                key: egui::Key::Slash,
                pressed: true,
                modifiers,
                ..
            } if modifiers.command && !modifiers.alt => Some(SelectionCommand::LineComment),
            egui::Event::Key {
                key: egui::Key::Tab,
                pressed: true,
                modifiers,
                ..
            } if !modifiers.command && !modifiers.ctrl && !modifiers.alt => Some(if modifiers.shift {
                SelectionCommand::Outdent
            } else {
                SelectionCommand::Indent
            }),
            _ => None,
        };
        if let Some(command) = candidate {
            let selected = bytes(source, cursor(ui.ctx(), id));
            let selection_input = native.iter().any(|e| {
                matches!(e,
                    egui::Event::Key { modifiers, pressed: true, .. } if modifiers.shift || modifiers.command
                ) || matches!(e, egui::Event::PointerButton { pressed: true, .. })
            });
            if matches!(command, SelectionCommand::Indent) && !source[selected.clone()].contains('\n') && !selection_input {
                native.push(event);
                continue;
            }
            if native.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::Text(_)
                        | egui::Event::Paste(_)
                        | egui::Event::Key { pressed: true, .. }
                        | egui::Event::PointerButton { pressed: true, .. }
                )
            }) {
                let tail = std::iter::once(event).chain(events).collect::<Vec<_>>();
                ui.ctx().data_mut(|d| d.insert_temp(queue_id, tail));
                ui.ctx().request_repaint();
                break;
            }
            let language = scope(source, selected.start).filter(|range| selected.end <= range.end);
            if matches!(command, SelectionCommand::LineComment | SelectionCommand::BlockComment) && language.is_none() {
                native.push(event);
                continue;
            }
            // Text with no language (a notecard): Shift+Tab after spaces
            // removes a pseudo-tab before the cursor, as Firestorm's
            // LLTextEditor::handleSpecialKey does (FS:Ansariel, Shift-Tab
            // tab-remove); elsewhere on the line it outdents the line.
            if matches!(command, SelectionCommand::Outdent)
                && language.is_none()
                && selected.is_empty()
                && let Some(count) = pseudo_tab_before(source, selected.start)
            {
                let at = source[..selected.start].chars().count();
                changed |= replace(ui.ctx(), id, source, at - count..at, "");
                continue;
            }
            if selection_command_in(ui.ctx(), id, source, command, language.unwrap_or(0..source.len())) {
                changed = true;
            } else {
                ui.ctx().data_mut(|d| d.insert_temp(id.with("selection_error"), true));
            }
        } else {
            native.push(event);
        }
    }
    ui.input_mut(|i| i.events = native);
    changed
}

pub(crate) fn cursor(ctx: &egui::Context, id: Id) -> CCursorRange {
    egui::TextEdit::load_state(ctx, id)
        .and_then(|s| s.cursor.char_range())
        .unwrap_or_default()
}

pub(crate) fn select(ctx: &egui::Context, id: Id, range: Range<usize>, focus: bool) {
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    state
        .cursor
        .set_char_range(Some(CCursorRange::two(CCursor::new(range.start), CCursor::new(range.end))));
    state.store(ctx, id);
    if focus {
        ctx.memory_mut(|m| m.request_focus(id));
    }
}

pub(crate) fn bytes(source: &str, range: CCursorRange) -> Range<usize> {
    let [start, end] = range.sorted_cursors();
    source.byte_index_from_char_index(start.index).0..source.byte_index_from_char_index(end.index).0
}

pub(super) fn replace(ctx: &egui::Context, id: Id, source: &mut String, range: Range<usize>, text: &str) -> bool {
    let start = source.byte_index_from_char_index(CharIndex(range.start)).0;
    let end = source.byte_index_from_char_index(CharIndex(range.end)).0;
    if source.len() - (end - start) + text.len() > aurora_net::scripts::MAX_SOURCE {
        return false;
    }
    replace_text(ctx, id, source, range, text);
    true
}

/// Replace the characters `range` of the editor `id` as one undo step, the
/// cursor after the new text. No size limit: the caller checks its own.
pub(crate) fn replace_text(ctx: &egui::Context, id: Id, source: &mut String, range: Range<usize>, text: &str) {
    let start = source.byte_index_from_char_index(CharIndex(range.start)).0;
    let end = source.byte_index_from_char_index(CharIndex(range.end)).0;
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    let mut undo = state.undoer();
    undo.add_undo(&(cursor(ctx, id), source.clone()));
    source.replace_range(start..end, text);
    let at = CCursorRange::one(CCursor::new(range.start + text.chars().count()));
    state.cursor.set_char_range(Some(at));
    undo.add_undo(&(at, source.clone()));
    state.set_undoer(undo);
    state.store(ctx, id);
    ctx.data_mut(|d| d.insert_temp(Id::unique((id, "history_dirty")), true));
}

/// `source` with every character range of `ranges` (in order, apart)
/// replaced by `replacement`: LLTextEditor::replaceTextAll's result.
pub(crate) fn replaced_all(source: &str, ranges: &[Range<usize>], replacement: &str) -> String {
    let boundaries: Vec<_> = source.char_indices().map(|(i, _)| i).chain([source.len()]).collect();
    let mut output = String::with_capacity(source.len());
    let mut previous = 0;
    for range in ranges {
        output.push_str(&source[previous..boundaries[range.start]]);
        output.push_str(replacement);
        previous = boundaries[range.end];
    }
    output.push_str(&source[previous..]);
    output
}

pub(crate) fn undo(ctx: &egui::Context, id: Id, source: &mut String, redo: bool) {
    let Some(mut state) = egui::TextEdit::load_state(ctx, id) else {
        return;
    };
    let current = (cursor(ctx, id), source.clone());
    let mut undo = state.undoer();
    let next = if redo { undo.redo(&current) } else { undo.undo(&current) };
    if let Some((range, text)) = next {
        source.clone_from(text);
        state.cursor.set_char_range(Some(*range));
    }
    state.set_undoer(undo);
    state.store(ctx, id);
    ctx.data_mut(|d| d.insert_temp(Id::unique((id, "history_dirty")), true));
}

pub(super) fn position(source: &str, at: usize) -> (usize, usize) {
    let byte = source.byte_index_from_char_index(CharIndex(at)).0;
    let prefix = &source[..byte];
    (
        prefix.bytes().filter(|c| *c == b'\n').count(),
        prefix.rsplit('\n').next().unwrap_or_default().chars().count(),
    )
}

pub(super) fn line_cursor(source: &str, line: usize, column: usize) -> usize {
    let mut at = 0;
    for (n, text) in source.split('\n').enumerate() {
        if n == line {
            return at + column.min(text.trim_end_matches('\r').chars().count());
        }
        at += text.chars().count() + 1;
    }
    source.chars().count()
}

pub(super) fn error_location(error: &str) -> Option<(usize, usize)> {
    let text = error.trim().strip_prefix('(')?.split_once(')')?.0;
    let (line, column) = text.split_once(',')?;
    Some((line.trim().parse().ok()?, column.trim().parse().ok()?))
}

/// The word around `at`; an SLua word keeps its library (`ll.Say`).
pub(super) fn word(source: &str, at: usize, lua: bool) -> &str {
    let byte = source.byte_index_from_char_index(CharIndex(at)).0;
    let is_word = |c: char| c == '_' || c.is_alphanumeric() || (lua && c == '.');
    let start = source[..byte]
        .char_indices()
        .rev()
        .find(|(_, c)| !is_word(*c))
        .map_or(0, |(i, c)| i + c.len_utf8());
    let end = source[byte..]
        .char_indices()
        .find(|(_, c)| !is_word(*c))
        .map_or(source.len(), |(i, _)| byte + i);
    &source[start..end]
}

/// Unicode lowercase may change byte length: keep original character ranges.
pub(crate) fn matches(source: &str, needle: &str, insensitive: bool) -> Vec<Range<usize>> {
    if needle.is_empty() {
        return Vec::new();
    }
    if !insensitive {
        let mut previous = 0;
        let mut chars = 0;
        return source
            .match_indices(needle)
            .map(|(byte, text)| {
                chars += source[previous..byte].chars().count();
                let start = chars;
                chars += text.chars().count();
                previous = byte + text.len();
                start..chars
            })
            .collect();
    }
    let mut folded = String::new();
    let mut boundaries = Vec::new();
    for (n, c) in source.chars().enumerate() {
        boundaries.push((folded.len(), n));
        folded.extend(c.to_lowercase());
    }
    boundaries.push((folded.len(), source.chars().count()));
    let needle = needle.to_lowercase();
    folded
        .match_indices(&needle)
        .filter_map(|(byte, text)| {
            let start = boundaries.binary_search_by_key(&byte, |b| b.0).ok()?;
            let end = boundaries.binary_search_by_key(&(byte + text.len()), |b| b.0).ok()?;
            Some(boundaries[start].1..boundaries[end].1)
        })
        .collect()
}

/// Optional whole-word filtering shared by script and notecard Find / Replace.
/// Character offsets, not UTF-8 byte offsets, match TextEdit's cursor model.
/// Underscores belong to identifiers; punctuation and whitespace delimit words.
/// A rejected match must not hide an overlapping, valid whole-word match.
pub(crate) fn matches_filtered(source: &str, needle: &str, insensitive: bool, whole_words: bool) -> Vec<Range<usize>> {
    if !whole_words {
        return matches(source, needle, insensitive);
    }
    if needle.is_empty() {
        return Vec::new();
    }

    let chars: Vec<char> = source.chars().collect();
    let word_char = |c: char| c.is_alphanumeric() || c == '_';

    // Preserve original character boundaries even when Unicode lowercase
    // expands a character into multiple characters.
    let mut folded = String::new();
    let mut boundaries = Vec::with_capacity(chars.len() + 1);
    for c in &chars {
        boundaries.push(folded.len());
        if insensitive {
            folded.extend(c.to_lowercase());
        } else {
            folded.push(*c);
        }
    }
    boundaries.push(folded.len());
    let needle = if insensitive { needle.to_lowercase() } else { needle.to_owned() };

    let mut result = Vec::new();
    let mut offset = 0;
    while offset < folded.len() {
        let Some(relative) = folded[offset..].find(&needle) else { break };
        let byte = offset + relative;
        let end_byte = byte + needle.len();

        let candidate = boundaries
            .binary_search(&byte)
            .ok()
            .zip(boundaries.binary_search(&end_byte).ok())
            .map(|(start, end)| start..end);

        if let Some(range) = candidate
            && (range.start == 0 || !word_char(chars[range.start - 1]))
            && (range.end == chars.len() || !word_char(chars[range.end]))
        {
            offset = end_byte;
            result.push(range);
        } else {
            // Advance one character, not the rejected match's full length.
            offset = byte + folded[byte..].chars().next().unwrap().len_utf8();
        }
    }
    result
}

pub(crate) fn next_match(ranges: &[Range<usize>], selection: Range<usize>, up: bool) -> Option<Range<usize>> {
    if up {
        ranges
            .iter()
            .rev()
            .find(|r| r.end <= selection.start)
            .or_else(|| ranges.last())
            .cloned()
    } else {
        ranges
            .iter()
            .find(|r| r.start >= selection.end && **r != selection)
            .or_else(|| ranges.first())
            .cloned()
    }
}

/// LLScrollContainer::autoScroll: a mouse selection held at the edge of the
/// visible source, or past it, scrolls the view towards the pointer. egui
/// 0.37 only scrolls a TextEdit to its cursor after a keyboard change, so a
/// drag never reached the lines outside the view. `visible` is the text's
/// visible area and `content` the whole laid-out text, both on screen.
/// Within 16 px of an edge, the rate starts at 260 px/s and gains 156 px/s
/// every second, up to 1040 px/s: the text editor's scroller (200 and 800
/// px/s in LLTextBase::LLTextBase, indra/llui/lltextbase.cpp, with
/// AUTO_SCROLL_RATE_ACCEL's 120) made 30% faster, as a script is often
/// taller than one view.
pub(super) fn drag_autoscroll(ui: &egui::Ui, response: &egui::Response, visible: egui::Rect, content: egui::Rect, horizontal: bool) {
    const MIN_RATE: f32 = 260.0;
    const MAX_RATE: f32 = 1040.0;
    const ACCELERATION: f32 = 156.0;
    const ZONE: f32 = 16.0;
    let rate_id = response.id.with("drag_autoscroll_rate");
    let pointer = response.dragged().then(|| ui.input(|i| i.pointer.interact_pos())).flatten();
    let mut direction = egui::Vec2::ZERO;
    if let Some(pointer) = pointer {
        for axis in [0, 1] {
            if axis == 0 && !horizontal {
                continue;
            }
            let zone = ZONE.min(visible.size()[axis] / 3.0);
            // Content moving down shows what is above the view.
            if pointer[axis] < visible.min[axis] + zone && content.min[axis] < visible.min[axis] - 0.5 {
                direction[axis] = 1.0;
            } else if pointer[axis] > visible.max[axis] - zone && content.max[axis] > visible.max[axis] + 0.5 {
                direction[axis] = -1.0;
            }
        }
    }
    if direction == egui::Vec2::ZERO {
        ui.ctx().data_mut(|d| d.remove::<f32>(rate_id));
        return;
    }
    let dt = ui.input(|i| i.stable_dt).min(0.1);
    let rate = ui.ctx().data_mut(|d| {
        let rate = d.get_temp_mut_or(rate_id, MIN_RATE);
        let now = *rate;
        *rate = (*rate + dt * ACCELERATION).min(MAX_RATE);
        now
    });
    ui.scroll_with_delta_animation(direction * rate * dt, egui::style::ScrollAnimation::none());
    // The pointer may stay still: the next frame extends the selection.
    ui.ctx().request_repaint();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_words_exclude_substrings_but_accept_punctuation_delimiters() {
        let text = "This hi high hi_there hi-there (hi) \u{E9}hi hi\u{E9}";
        let found = matches_filtered(text, "hi", true, true);
        let substrings: Vec<String> = found
            .iter()
            .map(|range| text.chars().skip(range.start).take(range.len()).collect())
            .collect();
        assert_eq!(substrings, vec!["hi", "hi", "hi"]);
        // The original partial-word search still includes "hi" inside "This".
        assert!(matches_filtered(text, "hi", true, false).len() > found.len());
        assert_eq!(matches_filtered("HI hi Hi", "hi", false, true), vec![3..5]);
        assert_eq!(matches_filtered("HI hi Hi", "hi", true, true), vec![0..2, 3..5, 6..8]);
    }

    #[test]
    fn whole_word_search_checks_overlapping_candidates_and_identifier_boundaries() {
        assert_eq!(matches_filtered("xab ab ab", "ab ab", false, true), vec![4..9]);
        assert_eq!(matches_filtered("xAB aB AB", "ab ab", true, true), vec![4..9]);
        assert_eq!(matches_filtered("hi_there _hi hi_ hi", "hi", false, true), vec![17..19]);

        // Unicode case expansion must still respect original character boundaries.
        assert!(matches_filtered("İ", "i", true, true).is_empty());
        assert_eq!(matches_filtered("İ", "i\u{307}", true, true), vec![0..1]);
    }

    #[test]
    fn multiline_indent_keeps_backward_selection_and_excludes_the_final_line_at_column_zero() {
        let ctx = egui::Context::default();
        let id = Id::unique("lines");
        let original = "éあ\r\n  second\r\nthird";
        let mut source = original.to_owned();
        let end = original[..original.find("third").expect("third")].chars().count();
        select(&ctx, id, end..0, false);
        assert!(selection_command(&ctx, id, &mut source, SelectionCommand::Indent));
        assert_eq!(source, "    éあ\r\n      second\r\nthird");
        assert!(cursor(&ctx, id).primary.index < cursor(&ctx, id).secondary.index);
        assert!(selection_command(&ctx, id, &mut source, SelectionCommand::Outdent));
        assert_eq!(source, original);
        undo(&ctx, id, &mut source, false);
        assert_eq!(source, "    éあ\r\n      second\r\nthird");
        undo(&ctx, id, &mut source, false);
        assert_eq!(source, original);
    }

    #[test]
    fn shift_tab_removes_a_pseudo_tab_before_the_cursor_like_firestorm() {
        assert_eq!(pseudo_tab_before("a       b", 8), Some(4), "back to the stop");
        assert_eq!(pseudo_tab_before("a   b", 4), Some(1), "text within the stop: one space");
        assert_eq!(pseudo_tab_before("        x", 8), Some(4));
        assert_eq!(pseudo_tab_before("ab x ", 5), Some(1), "fewer than a stop of spaces");
        assert_eq!(pseudo_tab_before("ab\n", 3), None, "line start");
        assert_eq!(pseudo_tab_before("abc", 3), None, "after text");
    }

    #[test]
    fn outdent_handles_literal_tabs_short_indentation_and_unindented_code() {
        let ctx = egui::Context::default();
        let id = Id::unique("outdent");
        let mut source = "\tfirst\n  second\nthird\n".to_owned();
        let len = source.chars().count();
        select(&ctx, id, 0..len, false);
        selection_command(&ctx, id, &mut source, SelectionCommand::Outdent);
        assert_eq!(source, "first\nsecond\nthird\n");
    }

    #[test]
    fn line_comments_toggle_current_or_selected_lines_and_restore_spacing_exactly() {
        let ctx = egui::Context::default();
        let id = Id::unique("comments");
        let original = "    éあ\r\n\t// existing\r\n\r\nlast";
        let mut source = original.to_owned();
        let end = original[..original.find("last").expect("last")].chars().count();
        select(&ctx, id, 0..end, false);
        selection_command(&ctx, id, &mut source, SelectionCommand::LineComment);
        assert_eq!(source, "    // éあ\r\n\t// // existing\r\n\r\nlast");
        selection_command(&ctx, id, &mut source, SelectionCommand::LineComment);
        assert_eq!(source, original);
        let at = source.chars().count();
        select(&ctx, id, at..at, false);
        selection_command(&ctx, id, &mut source, SelectionCommand::LineComment);
        assert!(source.ends_with("// last"));
        selection_command(&ctx, id, &mut source, SelectionCommand::LineComment);
        assert_eq!(source, original);
    }

    #[test]
    fn indented_block_comments_toggle_at_the_caret_and_keep_surrounding_whitespace() {
        let ctx = egui::Context::default();
        let id = Id::unique("indented_comment");
        let mut source = "    /* code */ tail".to_owned();
        select(&ctx, id, 8..8, false);
        assert!(selection_command(&ctx, id, &mut source, SelectionCommand::BlockComment));
        assert_eq!(source, "     code  tail");
        let mut source = "\t/*\néあ\n*/\r\n".to_owned();
        let len = source.chars().count();
        select(&ctx, id, 0..len, false);
        assert!(selection_command(&ctx, id, &mut source, SelectionCommand::BlockComment));
        assert_eq!(source, "\t\néあ\n\r\n");
    }

    #[test]
    fn block_comment_wraps_selection_and_toggles_from_inside_without_nesting() {
        let ctx = egui::Context::default();
        let id = Id::unique("block");
        let original = "éあ\n  code;\nlast";
        let mut source = original.to_owned();
        select(&ctx, id, 0..10, false);
        selection_command(&ctx, id, &mut source, SelectionCommand::BlockComment);
        assert_eq!(source, "/*éあ\n  code;*/\nlast");
        selection_command(&ctx, id, &mut source, SelectionCommand::BlockComment);
        assert_eq!(source, original);
        let mut source = "/*\n  code;\n*/".into();
        select(&ctx, id, 5..5, false);
        selection_command(&ctx, id, &mut source, SelectionCommand::BlockComment);
        assert_eq!(source, "\n  code;\n");
        let mut source = "code; /* existing */ rest".to_owned();
        let len = source.chars().count();
        select(&ctx, id, 0..len, false);
        assert!(!selection_command(&ctx, id, &mut source, SelectionCommand::BlockComment));
        assert_eq!(source, "code; /* existing */ rest");
    }

    #[test]
    fn command_edits_share_native_undo_and_redo_and_reject_oversized_input() {
        let ctx = egui::Context::default();
        let id = Id::unique("command_edit");
        let mut source = "éあ start".to_owned();
        select(&ctx, id, 2..8, false);
        assert!(replace(&ctx, id, &mut source, 2..8, " finish"));
        assert_eq!(source, "éあ finish");
        undo(&ctx, id, &mut source, false);
        assert_eq!(source, "éあ start");
        assert_eq!(
            cursor(&ctx, id).as_sorted_char_range(),
            egui::text::CharIndex(2)..egui::text::CharIndex(8)
        );
        undo(&ctx, id, &mut source, true);
        assert_eq!(source, "éあ finish");
        let before = source.clone();
        assert!(!replace(&ctx, id, &mut source, 0..0, &"x".repeat(aurora_net::scripts::MAX_SOURCE)));
        assert_eq!(source, before);
    }
    #[test]
    fn search_ranges_wrap_and_handle_unicode_case_expansion() {
        let ranges = matches("Été été ÉTÉ", "été", true);
        assert_eq!(ranges, vec![0..3, 4..7, 8..11]);
        assert_eq!(next_match(&ranges, 8..11, false), Some(0..3));
        assert_eq!(next_match(&ranges, 0..3, true), Some(8..11));
        assert!(matches("İ", "i", true).is_empty());
        assert_eq!(matches("İ", "i\u{307}", true), vec![0..1]);
        assert!(matches("abc", "", true).is_empty());
    }
    #[test]
    fn navigation_clamps_lines_and_columns_and_parses_diagnostics() {
        assert_eq!(position("é\r\nあx", 4), (1, 1));
        assert_eq!(line_cursor("é\r\nあx", 1, 1), 4);
        assert_eq!(line_cursor("é\r\nあx", 0, 99), 1);
        assert_eq!(line_cursor("é\r\nあx", 99, 0), 5);
        assert_eq!(error_location("(3, 7) : ERROR : Syntax error"), Some((3, 7)));
        assert_eq!(error_location("network error"), None);
        assert_eq!(word("é llSay(0)", 4, false), "llSay");
        assert_eq!(word("x = ll.Say(0)", 8, true), "ll.Say");
    }
}
