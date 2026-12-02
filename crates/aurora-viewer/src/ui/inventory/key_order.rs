// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llviewerwindow.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   llui/llfolderview.cpp, newview/llinventorypanel.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The inventory lists' keys, one at a time. Firestorm handles each key
//! in turn (LLViewerWindow::handleKey, to the focused view's handleKeyHere:
//! LLFolderView, LLInventoryPanel), so a key sees what the one before it
//! did. egui hands a pass all of a frame's events at once, and the lists
//! read them where each piece of code runs: an arrow pressed in the frame
//! of Enter moved in the folder Enter was leaving, egui moves the keyboard
//! on Tab before any list code runs, and the rows an arrow, a Delete or a
//! paste act on are those the list drew last (`keyboard::navigate`).
//!
//! So while a list has the keyboard of its window, that window's pass takes
//! one key: the events from the next key on are cut off and handed to its
//! next pass, in their order.
//! A key held down (its repeats, a held copy, cut or paste's too) and a run
//! of typed text (the type-ahead) stay in one pass, and an Alt key keeps
//! the text it types. What comes between the keys (their releases, the
//! pointer) stays in its place, except after a change of the modifiers: it
//! goes with the key that follows it, and what comes after it too.

use egui::Event;

/// What a pressed key or a typed character is, for the cut.
#[derive(Clone, Copy, PartialEq)]
enum Press {
    /// Text, and a key that types it (egui-winit sends the key then the
    /// text): a run of them is one pass.
    Typing,
    /// Any other key, pressed or repeated.
    Key(egui::Key),
    /// Copy, cut or paste (Ctrl+C, Ctrl+X, Ctrl+V and the others egui-winit
    /// turns into these events), pressed or repeated.
    Clipboard(Clip),
}

/// Which of the clipboard's events.
#[derive(Clone, Copy, PartialEq)]
enum Clip {
    Copy,
    Cut,
    Paste,
}

fn clip(event: &Event) -> Option<Clip> {
    match event {
        Event::Copy => Some(Clip::Copy),
        Event::Cut => Some(Clip::Cut),
        Event::Paste(_) | Event::PasteImage(_) => Some(Clip::Paste),
        _ => None,
    }
}

fn press(events: &[Event], at: usize) -> Option<Press> {
    match &events[at] {
        // an Alt key's text is that key's (egui-winit sends it as a Text,
        // never as an input method's)
        Event::Text(_) if after_alt(events, at) => None,
        Event::Text(_) | Event::Ime(egui::ImeEvent::Commit(_)) => Some(Press::Typing),
        Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } => {
            // the next press is the text this key typed; a key the list acts
            // on, or a chord, types nothing (a text after it came from
            // another source: an input method). Alt is a chord too (Alt+D,
            // Alt+P), its text staying with it ([`after_alt`]).
            let types = !acts(*key)
                && !function_key(*key)
                && !(modifiers.ctrl || modifiers.command || modifiers.alt)
                && events[at + 1..].iter().find_map(press_kind_only) == Some(Press::Typing);
            Some(if types { Press::Typing } else { Press::Key(*key) })
        }
        event => clip(event).map(Press::Clipboard),
    }
}

/// The keys that move, open, edit or leave, which egui-winit sends without
/// a text.
fn acts(key: egui::Key) -> bool {
    use egui::Key::*;
    matches!(
        key,
        Enter | Tab | Escape | Backspace | Delete | Insert | Home | End | PageUp | PageDown | ArrowUp | ArrowDown | ArrowLeft | ArrowRight
    )
}

/// F1 to F35, which type nothing either: F2 followed by an input method's
/// text is two keys.
fn function_key(key: egui::Key) -> bool {
    key.name()
        .strip_prefix('F')
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The text at `at` is the one an Alt key (Option on macOS) typed:
/// egui-winit sends the key, then its text, with nothing between. It goes
/// with the key, which the list reads as a chord: a run of typed text
/// before or after it is apart, and so is a text after the key's release
/// (a key egui has no name for, numpad `*`, sends its text alone).
fn after_alt(events: &[Event], at: usize) -> bool {
    at.checked_sub(1).and_then(|before| events.get(before)).is_some_and(|e| {
        matches!(e, Event::Key { key, pressed: true, modifiers, .. }
            if modifiers.alt && !modifiers.ctrl && !modifiers.command && !acts(*key) && !function_key(*key))
    })
}

/// [`press`] without the look-ahead: a key counts as a key.
fn press_kind_only(event: &Event) -> Option<Press> {
    match event {
        Event::Text(_) | Event::Ime(egui::ImeEvent::Commit(_)) => Some(Press::Typing),
        Event::Key { key, pressed: true, .. } => Some(Press::Key(*key)),
        event => clip(event).map(Press::Clipboard),
    }
}

/// The press at `at` repeats `key` held down since its press at `since`:
/// egui-winit sends a repeat as a plain press (`repeat` is false; egui sets
/// it later, in its pass), so a press of the same key with no release of it
/// in between is a repeat.
fn repeats(events: &[Event], since: usize, at: usize, key: egui::Key) -> bool {
    matches!(events[at], Event::Key { repeat: true, .. })
        || !events[since + 1..at]
            .iter()
            .any(|e| matches!(e, Event::Key { key: k, pressed: false, .. } if *k == key))
}

/// The clipboard event at `at` repeats the one at `since`, its chord held
/// down: egui-winit sends each repeat as the event again, and only the
/// release of the key as a key. Another key let go between them (Enter
/// rolled into a held Ctrl+V) is not this one's.
fn clip_repeats(events: &[Event], since: usize, at: usize, clip: Clip) -> bool {
    !events[since + 1..at]
        .iter()
        .any(|e| matches!(e, Event::Key { key, pressed: false, .. } if clip_key(clip, *key)))
}

/// The keys egui-winit turns into `clip` (its `is_cut_command`,
/// `is_copy_command`, `is_paste_command`): the letter, the key of its own,
/// and on Windows Shift+Delete, Ctrl+Insert and Shift+Insert.
fn clip_key(clip: Clip, key: egui::Key) -> bool {
    use egui::Key;
    match clip {
        Clip::Cut => matches!(key, Key::X | Key::Cut | Key::Delete),
        Clip::Copy => matches!(key, Key::C | Key::Copy | Key::Insert),
        Clip::Paste => matches!(key, Key::V | Key::Paste | Key::Insert),
    }
}

/// Cuts `events` before the second key: returns the events from there on,
/// for the next pass, and leaves the first key's in `events`. A change of
/// the modifiers after the first key goes with the next one: egui's
/// `i.modifiers` is the last of a pass, and Enter followed by Ctrl+V must
/// not see Ctrl.
pub(super) fn cut(events: &mut Vec<Event>) -> Vec<Event> {
    let mut first = None;
    let mut last = 0;
    for at in 0..events.len() {
        let Some(this) = press(events, at) else { continue };
        let Some(run) = first else {
            first = Some(this);
            last = at;
            continue;
        };
        let joins = match (run, this) {
            (Press::Typing, Press::Typing) => true,
            // the repeats of a key held down: `navigate` walks them all
            (Press::Key(held), Press::Key(key)) => held == key && repeats(events, last, at, key),
            // and of a copy, cut or paste, which the list takes once a pass
            (Press::Clipboard(held), Press::Clipboard(clip)) => held == clip && clip_repeats(events, last, at, clip),
            _ => false,
        };
        if !joins {
            let from = (last + 1..at)
                .find(|&n| matches!(events[n], Event::ModifiersChanged(_)))
                .unwrap_or(at);
            return events.split_off(from);
        }
        last = at;
    }
    Vec::new()
}

/// The events of this pass, `held` (what the last pass handed on) first:
/// cut to one key while an inventory list has the keyboard of `window`, the
/// rest put back in `held` and a pass asked for to take it. None: the
/// window's keys go to no list (a dialog is over it), and what was held is
/// handed on whole.
pub(super) fn in_order(ctx: &egui::Context, window: Option<egui::ViewportId>, held: &mut Vec<Event>, events: &mut Vec<Event>) {
    if !held.is_empty() {
        events.splice(..0, held.drain(..));
    }
    if !window.is_some_and(|window| super::clipboard::list_focused_in(ctx, window)) {
        return;
    }
    *held = cut(events);
    if !held.is_empty() {
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Key, Modifiers};

    fn key(key: Key) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    fn release(key: Key) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    fn passes(mut events: Vec<Event>) -> Vec<Vec<Event>> {
        let mut out = Vec::new();
        while !events.is_empty() {
            let later = cut(&mut events);
            out.push(events);
            events = later;
        }
        out
    }

    #[test]
    fn each_key_takes_a_pass_of_its_own() {
        assert_eq!(
            passes(vec![key(Key::Enter), key(Key::ArrowDown), key(Key::Delete)]),
            vec![vec![key(Key::Enter)], vec![key(Key::ArrowDown)], vec![key(Key::Delete)]]
        );
        // a key pressed twice is two keys
        assert_eq!(passes(vec![key(Key::Enter), release(Key::Enter), key(Key::Enter)]).len(), 2);
        // Tab is alone in its pass: egui moves the keyboard on it before any
        // list code runs
        assert_eq!(
            passes(vec![key(Key::Tab), key(Key::Enter)]),
            vec![vec![key(Key::Tab)], vec![key(Key::Enter)]]
        );
        // the clipboard's events are keys
        assert_eq!(
            passes(vec![key(Key::Enter), Event::Paste("x".into()), Event::Copy]),
            vec![vec![key(Key::Enter)], vec![Event::Paste("x".into())], vec![Event::Copy]]
        );
        // Ctrl+V held down: its repeats stay in one pass, where the list
        // takes the first; let go and pressed again, two
        let paste = Event::Paste("x".into());
        assert_eq!(passes(vec![paste.clone(), paste.clone(), paste.clone()]).len(), 1);
        assert_eq!(passes(vec![paste.clone(), release(Key::V), paste.clone()]).len(), 2);
        // Enter rolled into a held Ctrl+V: Enter's release is not V's
        assert_eq!(
            passes(vec![key(Key::Enter), paste.clone(), release(Key::Enter), paste.clone()]).len(),
            2
        );
        assert_eq!(passes(vec![paste, Event::Copy]).len(), 2);
    }

    #[test]
    fn a_key_held_down_and_typed_text_stay_in_one_pass() {
        // egui-winit sends the repeats as plain presses, with no release
        let down = vec![key(Key::ArrowDown), key(Key::ArrowDown), key(Key::ArrowDown)];
        assert_eq!(
            passes([down.clone(), vec![key(Key::Enter)]].concat()),
            vec![down, vec![key(Key::Enter)]]
        );
        // let go and pressed again: two keys
        assert_eq!(
            passes(vec![key(Key::ArrowDown), release(Key::ArrowDown), key(Key::ArrowDown)]).len(),
            2
        );
        // the repeats of another key are another key
        assert_eq!(passes(vec![key(Key::ArrowDown), key(Key::ArrowUp), key(Key::ArrowUp)]).len(), 2);
        // egui-winit sends a letter's key, then its text
        let typed = vec![key(Key::A), Event::Text("a".into()), key(Key::B), Event::Text("b".into())];
        assert_eq!(
            passes([typed.clone(), vec![key(Key::Enter)]].concat()),
            vec![typed.clone(), vec![key(Key::Enter)]]
        );
        // Alt (Option on macOS) keeps the text it types; held down, one pass
        let alt = |key| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::ALT,
        };
        let e = alt(Key::E);
        assert_eq!(
            passes(vec![e.clone(), Event::Text("é".into()), e, Event::Text("é".into())]).len(),
            1
        );
        // but it is a chord (Alt+D, Alt+P): the text typed before it and
        // after it is apart, where `i.modifiers` has no Alt
        let a = vec![key(Key::A), Event::Text("a".into()), release(Key::A)];
        let alt_d = vec![
            Event::ModifiersChanged(Modifiers::ALT),
            alt(Key::D),
            Event::Text("d".into()),
            release(Key::D),
        ];
        let o = vec![Event::ModifiersChanged(Modifiers::NONE), key(Key::O), Event::Text("o".into())];
        assert_eq!(passes([a.clone(), alt_d.clone(), o.clone()].concat()), vec![a, alt_d, o]);
        // an input method's text after Alt+D, which typed none, is not the
        // key's
        let ime = vec![
            Event::ModifiersChanged(Modifiers::NONE),
            Event::Ime(egui::ImeEvent::Commit("あ".into())),
        ];
        let alt_d = vec![Event::ModifiersChanged(Modifiers::ALT), alt(Key::D), release(Key::D)];
        assert_eq!(passes([alt_d.clone(), ime.clone()].concat()), vec![alt_d.clone(), ime]);
        // nor a key's text that came alone (numpad `*`, no egui key)
        let star = vec![Event::ModifiersChanged(Modifiers::NONE), Event::Text("*".into())];
        assert_eq!(passes([alt_d.clone(), star.clone()].concat()), vec![alt_d, star]);
        // a text after Enter or F2 (an input method's) is not theirs
        assert_eq!(passes(vec![key(Key::Enter), Event::Text("a".into())]).len(), 2);
        assert_eq!(passes(vec![key(Key::F2), Event::Text("a".into())]).len(), 2);
        // typing after Enter goes to the folder it went into
        assert_eq!(
            passes([vec![key(Key::Enter)], typed.clone()].concat()),
            vec![vec![key(Key::Enter)], typed]
        );
        let composed = Event::Ime(egui::ImeEvent::Commit("ä".into()));
        assert_eq!(passes(vec![Event::Text("a".into()), composed.clone()]).len(), 1);
    }

    #[test]
    fn what_comes_between_the_keys_keeps_its_place() {
        let pos = egui::pos2(10.0, 10.0);
        let events = vec![
            Event::PointerMoved(pos),
            key(Key::Enter),
            release(Key::Enter),
            Event::ModifiersChanged(Modifiers::CTRL),
            key(Key::W),
            Event::PointerMoved(pos),
        ];
        assert_eq!(
            passes(events.clone()),
            vec![events[..3].to_vec(), events[3..].to_vec()],
            "the release stays with its key, the modifiers go with the next"
        );
        // a key's own modifiers stay with it: Ctrl+C, then Ctrl let go
        let copy = vec![
            Event::ModifiersChanged(Modifiers::CTRL),
            Event::Copy,
            Event::ModifiersChanged(Modifiers::NONE),
            key(Key::Enter),
        ];
        assert_eq!(passes(copy.clone()), vec![copy[..2].to_vec(), copy[2..].to_vec()]);
        // nothing pressed: one pass
        assert_eq!(passes(vec![Event::PointerMoved(pos), release(Key::A)]).len(), 1);
    }
}
