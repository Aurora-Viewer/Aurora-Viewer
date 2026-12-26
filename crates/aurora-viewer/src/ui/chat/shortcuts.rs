// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaterim.cpp, newview/fsfloaterim.h, llui/llchatentry.cpp,
//   llui/llchatentry.h
//     Copyright (C) 2010-2012, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/fsfloaternearbychat.cpp, newview/fsnearbychatcontrol.cpp,
//   newview/fsnearbychatcontrol.h, newview/fsnearbychathub.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The chat fields' rebindable shortcuts (Preferences › Controls ›
//! Shortcuts › Communication › Chat (while typing), `keybinds::is_chat`): a line break, shout, whisper,
//! ((OOC)), the sent messages' history and the conversations' cycling.
//! The Legacy Viewer hard-codes them (FSFloaterIM::handleKeyHere,
//! FSNearbyChatControl::handleKeyHere, indra/newview); Aurora reads them
//! from the user's table (human request of 2026-11-15). Send (Enter),
//! Close (Ctrl+W) and Find (Ctrl+F) stay fixed.
//!
//! The app publishes the table once a frame (`publish`); the fields read
//! it from the context (`get`), which falls back to the defaults (tests,
//! a frame before the first publish).

use crate::keybinds::{Action, Binding, KeyBindings};

/// The chat actions' bindings, as the user set them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ChatKeys {
    map: Vec<(Action, [Option<Binding>; 2])>,
}

impl ChatKeys {
    pub(crate) fn of(kb: &KeyBindings) -> ChatKeys {
        ChatKeys {
            map: kb.map.iter().filter(|(a, _)| crate::keybinds::is_chat(*a)).cloned().collect(),
        }
    }

    fn bindings(&self, a: Action) -> impl Iterator<Item = &Binding> {
        self.map.iter().filter(move |(x, _)| *x == a).flat_map(|(_, b)| b.iter().flatten())
    }

    /// Whether a key press is one of the action's bindings.
    pub(super) fn hit(&self, a: Action, key: egui::Key, physical: Option<egui::Key>, m: egui::Modifiers) -> bool {
        self.bindings(a).any(|b| b.matches_egui(key, physical, m))
    }

    /// The same for an event: a key pressed (repeats included).
    pub(super) fn pressed(&self, a: Action, event: &egui::Event) -> bool {
        matches!(
            event,
            egui::Event::Key { key, physical_key, pressed: true, modifiers, .. } if self.hit(a, *key, *physical_key, *modifiers)
        )
    }

    /// Whether the event is a press of any chat shortcut.
    pub(super) fn any_pressed(&self, event: &egui::Event) -> bool {
        self.map.iter().any(|(a, _)| self.pressed(*a, event))
    }

    /// The first binding's keys, for a tooltip; None when unbound.
    pub(super) fn label(&self, a: Action) -> Option<String> {
        self.bindings(a).next().map(Binding::label)
    }
}

fn id() -> egui::Id {
    egui::Id::unique("chat_shortcuts")
}

/// The user's table, for this frame's chat fields.
pub(crate) fn publish(ctx: &egui::Context, kb: &KeyBindings) {
    let keys = ChatKeys::of(kb);
    ctx.data_mut(|d| {
        if d.get_temp::<ChatKeys>(id()).as_ref() != Some(&keys) {
            d.insert_temp(id(), keys);
        }
    });
}

/// The table published, else the defaults.
pub(super) fn get(ctx: &egui::Context) -> ChatKeys {
    ctx.data(|d| d.get_temp::<ChatKeys>(id()))
        .unwrap_or_else(|| ChatKeys::of(&KeyBindings::default()))
}

/// The field's tooltip: Enter to send, then each shortcut that is bound
/// (the nearby chat's volumes and ((OOC)) only there), joined as the
/// language joins a list of keys.
pub(super) fn tip(keys: &ChatKeys, local: bool, channel: bool) -> String {
    let mut parts = vec![aurora_i18n::tr!("ui-chat-key-send").to_owned()];
    let mut add = |a: Action, line: fn(String) -> String| {
        if let Some(k) = keys.label(a) {
            parts.push(line(k));
        }
    };
    add(Action::ChatNewLine, |k| aurora_i18n::tr!("ui-chat-key-new-line", keys = k));
    if local {
        add(Action::ChatShout, |k| aurora_i18n::tr!("ui-chat-key-shout", keys = k));
        add(Action::ChatWhisper, |k| aurora_i18n::tr!("ui-chat-key-whisper", keys = k));
    }
    add(Action::ChatOoc, |k| aurora_i18n::tr!("ui-chat-key-ooc", keys = k));
    if channel {
        parts.push(aurora_i18n::tr!("ui-chat-key-channel").to_owned());
    }
    parts.join(aurora_i18n::tr!("ui-chat-keys-join"))
}

/// The nearby chat's volume button: its name, and the keys that shout or
/// whisper when they are bound.
pub(super) fn volume_tip(keys: &ChatKeys) -> String {
    let mut tip = aurora_i18n::tr!("ui-chat-volume-tip").to_owned();
    let lines: Vec<String> = [
        keys.label(Action::ChatShout)
            .map(|k| aurora_i18n::tr!("ui-chat-key-shout", keys = k)),
        keys.label(Action::ChatWhisper)
            .map(|k| aurora_i18n::tr!("ui-chat-key-whisper", keys = k)),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !lines.is_empty() {
        tip.push('\n');
        tip.push_str(&lines.join(aurora_i18n::tr!("ui-chat-keys-join")));
    }
    tip
}

/// The defaults with the Legacy Viewer's Ctrl+Enter shout set, as a user
/// would, for the tests of the shout path.
#[cfg(test)]
pub(crate) fn ctrl_enter_shout() -> KeyBindings {
    let mut kb = KeyBindings::default();
    let ctrl = crate::keybinds::Mods {
        ctrl: true,
        ..Default::default()
    };
    let enter = crate::keybinds::Input::key(winit::keyboard::KeyCode::Enter);
    kb.set(Action::ChatShout, 0, Some(Binding::captured(enter, ctrl)));
    kb
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keybinds::Input;
    use egui::{Key, Modifiers};

    fn press(key: Key, modifiers: Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    const SHIFT: Modifiers = Modifiers::SHIFT;
    const CTRL: Modifiers = Modifiers::CTRL;

    #[test]
    fn the_defaults_are_the_ones_chosen() {
        let keys = ChatKeys::of(&KeyBindings::default());
        let ctrl_shift = CTRL | SHIFT;
        assert!(keys.pressed(Action::ChatNewLine, &press(Key::Enter, SHIFT)));
        assert!(keys.pressed(Action::ChatNewLine, &press(Key::Enter, ctrl_shift)));
        assert!(keys.pressed(Action::ChatOoc, &press(Key::Enter, Modifiers::ALT)));
        assert!(keys.pressed(Action::ChatHistoryPrevious, &press(Key::ArrowUp, CTRL)));
        assert!(keys.pressed(Action::ChatHistoryNext, &press(Key::ArrowDown, CTRL)));
        assert!(keys.pressed(Action::ChatNextConversation, &press(Key::Tab, CTRL)));
        assert!(keys.pressed(Action::ChatNextConversation, &press(Key::ArrowDown, Modifiers::ALT)));
        assert!(keys.pressed(Action::ChatPreviousConversation, &press(Key::Tab, ctrl_shift)));
        assert!(keys.pressed(Action::ChatPreviousConversation, &press(Key::ArrowUp, Modifiers::ALT)));
        // whisper is unbound: Shift+Enter is the line break now
        assert_eq!(keys.label(Action::ChatWhisper), None);
        assert!(!keys.pressed(Action::ChatWhisper, &press(Key::Enter, SHIFT)));
        // shout too: Ctrl+Enter sends at the volume chosen
        assert_eq!(keys.label(Action::ChatShout), None);
        assert!(!keys.pressed(Action::ChatShout, &press(Key::Enter, CTRL)));
        // Alt+Left / Right no longer cycle (two keys per action)
        assert!(!keys.pressed(Action::ChatNextConversation, &press(Key::ArrowRight, Modifiers::ALT)));
        // exact modifiers: plain Enter is none of them, Ctrl+Alt+Enter neither
        for a in [Action::ChatNewLine, Action::ChatOoc] {
            assert!(!keys.pressed(a, &press(Key::Enter, Modifiers::NONE)));
            assert!(!keys.pressed(a, &press(Key::Enter, CTRL | Modifiers::ALT)));
        }
        // a release is no press
        let release = egui::Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: SHIFT,
        };
        assert!(!keys.pressed(Action::ChatNewLine, &release));
    }

    #[test]
    fn a_rebound_key_follows_the_table_by_its_place() {
        let mut kb = KeyBindings::default();
        let f5 = Binding::captured(Input::key(winit::keyboard::KeyCode::F5), crate::keybinds::Mods::default());
        kb.set(Action::ChatWhisper, 0, Some(f5));
        kb.set(Action::ChatNewLine, 0, None);
        kb.set(Action::ChatNewLine, 1, None);
        let keys = ChatKeys::of(&kb);
        assert!(keys.pressed(Action::ChatWhisper, &press(Key::F5, Modifiers::NONE)));
        assert!(!keys.pressed(Action::ChatNewLine, &press(Key::Enter, SHIFT)));
        // the physical key decides, as for the world's bindings (AZERTY's A
        // is the Q place)
        let mut kb = KeyBindings::default();
        kb.set(
            Action::ChatOoc,
            0,
            Some(Binding::captured(
                Input::key(winit::keyboard::KeyCode::KeyQ),
                crate::keybinds::Mods {
                    ctrl: true,
                    ..Default::default()
                },
            )),
        );
        let keys = ChatKeys::of(&kb);
        let azerty_a = egui::Event::Key {
            key: Key::A,
            physical_key: Some(Key::Q),
            pressed: true,
            repeat: false,
            modifiers: CTRL,
        };
        assert!(keys.pressed(Action::ChatOoc, &azerty_a));
    }

    #[test]
    fn command_is_control_and_the_keypad_arrows_are_arrows() {
        let keys = ChatKeys::of(&KeyBindings::default());
        let cmd = Modifiers {
            mac_cmd: true,
            command: true,
            ..Default::default()
        };
        // the table's Ctrl chords answer to Command, as the Legacy Viewer's
        // MASK_CONTROL on macOS
        assert!(keys.pressed(Action::ChatNewLine, &press(Key::Enter, cmd | SHIFT)));
        assert!(keys.pressed(Action::ChatPreviousConversation, &press(Key::Tab, cmd | SHIFT)));
        // Command+Up too: LLChatEntry's history on MASK_CONTROL, so the
        // ⌘↑ the table shows (and records) is the key that works
        assert!(keys.pressed(Action::ChatHistoryPrevious, &press(Key::ArrowUp, cmd)));
        let up = Binding::captured(
            Input::key(winit::keyboard::KeyCode::ArrowUp),
            crate::keybinds::Mods {
                ctrl: true,
                ..Default::default()
            },
        );
        assert!(up.label_on(true).starts_with('⌘'), "{}", up.label_on(true));
        // the keypad's 8 with Num Lock off: an Up arrow from another place
        let keypad_up = egui::Event::Key {
            key: Key::ArrowUp,
            physical_key: Some(Key::Num8),
            pressed: true,
            repeat: false,
            modifiers: CTRL,
        };
        assert!(keys.pressed(Action::ChatHistoryPrevious, &keypad_up));
        // but a letter keeps its place: AZERTY's A (the Q place) is not KeyA
        let mut kb = KeyBindings::default();
        let ctrl = crate::keybinds::Mods {
            ctrl: true,
            ..Default::default()
        };
        kb.set(
            Action::ChatOoc,
            0,
            Some(Binding::captured(Input::key(winit::keyboard::KeyCode::KeyA), ctrl)),
        );
        let azerty_a = egui::Event::Key {
            key: Key::A,
            physical_key: Some(Key::Q),
            pressed: true,
            repeat: false,
            modifiers: CTRL,
        };
        assert!(!ChatKeys::of(&kb).pressed(Action::ChatOoc, &azerty_a));
    }

    #[test]
    fn a_mouse_binding_never_matches_a_key() {
        let b = Binding::captured(Input::Mouse("Middle".into()), crate::keybinds::Mods::default());
        assert!(!b.matches_egui(Key::Enter, None, Modifiers::NONE));
    }

    #[test]
    fn the_tip_lists_only_what_is_bound() {
        let keys = ChatKeys::of(&KeyBindings::default());
        let local = tip(&keys, true, true);
        let im = tip(&keys, false, false);
        let new_line = keys.label(Action::ChatNewLine).expect("new line bound");
        assert!(local.contains(&new_line) && im.contains(&new_line));
        // shout and whisper are unbound: send, new line, ((OOC)) and the channel
        assert_eq!(local.split(aurora_i18n::tr!("ui-chat-keys-join")).count(), 4);
        assert_eq!(im.split(aurora_i18n::tr!("ui-chat-keys-join")).count(), 3);
        assert_eq!(volume_tip(&keys), aurora_i18n::tr!("ui-chat-volume-tip"));
        // a shout key set: the nearby chat's tip and the volume's say it, an IM's not
        let mut kb = KeyBindings::default();
        let f6 = Binding::captured(Input::key(winit::keyboard::KeyCode::F6), crate::keybinds::Mods::default());
        kb.set(Action::ChatShout, 0, Some(f6));
        let keys = ChatKeys::of(&kb);
        let shout = keys.label(Action::ChatShout).expect("shout bound");
        assert!(tip(&keys, true, true).contains(&shout) && !tip(&keys, false, false).contains(&shout));
        assert!(volume_tip(&keys).contains(&shout));
    }
}
