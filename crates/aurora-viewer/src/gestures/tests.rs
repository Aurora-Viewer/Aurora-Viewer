// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llappviewer.cpp, newview/llappviewer.h, newview/llgesturemgr.cpp,
//   newview/llgesturemgr.h, newview/llviewerinput.cpp, newview/llviewerinput.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

use super::*;

fn chat(text: &str) -> Step {
    Step::Chat {
        text: text.into(),
        flags: 0,
    }
}

#[test]
fn completion_uses_active_triggers_exact_matches_and_common_suffixes() {
    let mut manager = Manager::default();
    for (id, trigger, active) in [
        (1, "/eject", true),
        (2, "/ejection", true),
        (3, "/enjoy", false),
        (4, "/éject", true),
    ] {
        let id = Uuid::from_u128(id);
        manager.entries.insert(
            id,
            Entry {
                asset: Uuid::nil(),
                definition: Gesture {
                    trigger: trigger.into(),
                    ..Default::default()
                },
            },
        );
        if active {
            manager.active.insert(id);
        }
    }
    manager.active.insert(Uuid::from_u128(99)); // Still loading.
    assert_eq!(manager.complete("/ej").as_deref(), Some("/eject"));
    assert_eq!(manager.complete("/EJ").as_deref(), Some("/EJect"));
    assert_eq!(manager.complete("/eject").as_deref(), Some("/eject"));
    assert_eq!(manager.complete("/Éj").as_deref(), Some("/Éject"));
    assert_eq!(manager.complete("/en"), None);
    assert_eq!(manager.complete("/missing"), None);
    assert_eq!(manager.complete(""), None);
    manager.active.insert(Uuid::from_u128(3));
    assert_eq!(manager.complete("/e").as_deref(), Some("/e"));
    assert_eq!(manager.complete("/ej").as_deref(), Some("/eject"));
    manager.enabled = false;
    assert_eq!(manager.complete("/ej"), None);
}

#[test]
fn simultaneous_steps_and_explicit_timer() {
    let mut manager = Manager::default();
    let now = Instant::now();
    let id = Uuid::from_u128(1);
    manager.play(
        id,
        Gesture {
            steps: vec![
                chat("first"),
                chat("second"),
                Step::Wait {
                    seconds: 2.0,
                    flags: WAIT_TIME,
                },
                chat("last"),
            ],
            ..Default::default()
        },
        None,
    );
    assert_eq!(
        manager.tick(now, &BTreeSet::new()),
        [Effect::Chat("first".into()), Effect::Chat("second".into())]
    );
    assert!(manager.tick(now + Duration::from_secs(1), &BTreeSet::new()).is_empty());
    assert_eq!(
        manager.tick(now + Duration::from_secs(2), &BTreeSet::new()),
        [Effect::Chat("last".into())]
    );
    assert!(!manager.is_playing(id));
}

#[test]
fn preload_blocks_every_step_until_assets_settle() {
    let mut m = Manager::default();
    let id = Uuid::from_u128(1);
    let now = Instant::now();
    m.play(
        id,
        Gesture {
            steps: vec![
                chat("first"),
                Step::Sound {
                    name: String::new(),
                    asset: Uuid::from_u128(2),
                    flags: 0,
                },
            ],
            ..Default::default()
        },
        None,
    );
    assert!(m.tick_ready(now, &BTreeSet::new(), |s| !matches!(s, Step::Sound { .. })).is_empty());
    assert_eq!(
        m.tick_ready(now, &BTreeSet::new(), |_| true),
        [Effect::Chat("first".into()), Effect::Sound(Uuid::from_u128(2))]
    );
}

#[test]
fn animation_wait_needs_server_start_then_stop_and_stop_owns_only_its_animations() {
    let mut m = Manager::default();
    let now = Instant::now();
    let id = Uuid::from_u128(1);
    let anim = Uuid::from_u128(2);
    let unrelated = Uuid::from_u128(3);
    let g = Gesture {
        steps: vec![
            Step::Animation {
                name: "test".into(),
                asset: anim,
                flags: 0,
            },
            Step::Wait {
                seconds: 0.0,
                flags: WAIT_ANIMATIONS,
            },
            chat("done"),
        ],
        ..Default::default()
    };
    m.play(id, g.clone(), None);
    assert_eq!(m.tick(now, &BTreeSet::from([unrelated])), [Effect::Animation(anim, true)]);
    assert!(m.tick(now + Duration::from_secs(1), &BTreeSet::from([unrelated])).is_empty());
    assert!(m.tick(now + Duration::from_secs(2), &BTreeSet::from([anim, unrelated])).is_empty());
    assert_eq!(
        m.tick(now + Duration::from_secs(3), &BTreeSet::from([unrelated])),
        [Effect::Chat("done".into())]
    );
    m.play(id, g, None);
    m.tick(now, &BTreeSet::from([unrelated]));
    assert_eq!(m.stop(id), [Effect::Animation(anim, false)]);
}

/// A hotkey pressed again and again plays its gesture at each press, as in
/// the Legacy Viewer (LLGestureMgr::triggerGesture): a press while it still
/// plays starts it over, the animation asked again with no stop before it;
/// only a step waiting for the key's release holds the key back.
#[test]
fn a_repeated_hotkey_plays_the_gesture_at_each_press() {
    let mut m = Manager::default();
    let now = Instant::now();
    let id = Uuid::from_u128(1);
    let anim = Uuid::from_u128(3);
    let dance = Gesture {
        key: 0xa2,
        steps: vec![
            Step::Animation {
                name: String::new(),
                asset: anim,
                flags: 0,
            },
            Step::Wait {
                seconds: 3.0,
                flags: WAIT_TIME,
            },
            chat("ta-da"),
        ],
        ..Default::default()
    };
    m.entries.insert(
        id,
        Entry {
            asset: Uuid::nil(),
            definition: dance.clone(),
        },
    );
    m.active.insert(id);
    // first press: the animation starts, the gesture waits its 3 s
    assert_eq!(m.key_trigger(0xa2, 0), Some(id));
    m.play(id, dance.clone(), Some(0xa2));
    assert_eq!(m.tick(now, &BTreeSet::new()), [Effect::Animation(anim, true)]);
    // pressed again while it plays (its release not seen yet): played again
    assert_eq!(m.key_trigger(0xa2, 0), Some(id), "the press was held back while the gesture played");
    m.play(id, dance.clone(), Some(0xa2));
    assert_eq!(
        m.tick(now + Duration::from_millis(100), &BTreeSet::from([anim])),
        [Effect::Animation(anim, true)],
        "a restart asks the animation again, without stopping it first"
    );
    // a step that waits for the key's release holds the key until then
    let hold = Gesture {
        key: 0xa2,
        steps: vec![
            Step::Wait {
                seconds: 5.0,
                flags: WAIT_RELEASE | WAIT_TIME,
            },
            chat("released"),
        ],
        ..Default::default()
    };
    m.entries.insert(
        id,
        Entry {
            asset: Uuid::nil(),
            definition: hold.clone(),
        },
    );
    m.play(id, hold, Some(0xa2));
    assert!(m.tick(now, &BTreeSet::new()).is_empty());
    assert_eq!(m.key_trigger(0xa2, 0), None);
    m.release(Some(0xa2));
    assert_eq!(m.tick(now, &BTreeSet::new()), [Effect::Chat("released".into())]);
    assert_eq!(m.key_trigger(0xa2, 0), Some(id));
    // a held key repeats into gestures, except F1 to F12 (LLViewerInput::handleKey)
    assert!(Manager::repeat_triggers(b'G'));
    assert!(!Manager::repeat_triggers(0xa2));
    assert!(!Manager::repeat_triggers(0xac));
}

/// A clap (a sound, short waits, the sound again) pressed again before its
/// end starts over at once and keeps its rhythm from the new press (#915).
/// The app steps playing gestures at every frame, as LLAppViewer::idle
/// does: stepped with a half-second poll, its 0.3 s waits lasted 0.5 s.
#[test]
fn a_clap_pressed_again_starts_over_on_its_own_rhythm() {
    let mut m = Manager::default();
    let now = Instant::now();
    let id = Uuid::from_u128(1);
    let sound = Uuid::from_u128(2);
    let clap = || Step::Sound {
        name: String::new(),
        asset: sound,
        flags: 0,
    };
    let wait = || Step::Wait {
        seconds: 0.3,
        flags: WAIT_TIME,
    };
    let g = Gesture {
        key: 0xa7,
        steps: vec![clap(), wait(), clap(), wait(), clap()],
        ..Default::default()
    };
    let at = |ms| now + Duration::from_millis(ms);
    m.play(id, g.clone(), Some(0xa7));
    assert_eq!(m.tick(now, &BTreeSet::new()), [Effect::Sound(sound)]);
    assert!(m.tick(at(250), &BTreeSet::new()).is_empty());
    m.play(id, g, Some(0xa7));
    assert_eq!(m.tick(at(250), &BTreeSet::new()), [Effect::Sound(sound)], "the press plays at once");
    assert!(m.tick(at(400), &BTreeSet::new()).is_empty(), "the first wait starts over too");
    assert_eq!(m.tick(at(560), &BTreeSet::new()), [Effect::Sound(sound)]);
    assert_eq!(m.tick(at(870), &BTreeSet::new()), [Effect::Sound(sound)]);
    assert!(!m.is_playing(id));
}

#[test]
fn animation_wait_timeout_and_key_release() {
    let mut m = Manager::default();
    let now = Instant::now();
    let id = Uuid::from_u128(1);
    m.play(
        id,
        Gesture {
            steps: vec![
                Step::Animation {
                    name: String::new(),
                    asset: Uuid::from_u128(3),
                    flags: 0,
                },
                Step::Wait {
                    seconds: 0.0,
                    flags: WAIT_ANIMATIONS,
                },
                chat("timeout"),
            ],
            ..Default::default()
        },
        None,
    );
    m.tick(now, &BTreeSet::new());
    assert_eq!(
        m.tick(now + Duration::from_secs(30), &BTreeSet::new()),
        [Effect::Chat("timeout".into())]
    );
    m.stop(id);
    m.play(
        id,
        Gesture {
            steps: vec![
                Step::Wait {
                    seconds: 5.0,
                    flags: WAIT_RELEASE | WAIT_TIME,
                },
                chat("release"),
            ],
            ..Default::default()
        },
        Some(65),
    );
    assert!(m.tick(now, &BTreeSet::new()).is_empty());
    m.release(Some(66));
    assert!(m.tick(now, &BTreeSet::new()).is_empty());
    m.release(Some(65));
    assert_eq!(m.tick(now, &BTreeSet::new()), [Effect::Chat("release".into())]);
}

#[test]
fn first_word_trigger_replacement_case_and_global_disable() {
    let mut m = Manager::default();
    let id = Uuid::from_u128(1);
    m.active.insert(id);
    m.entries.insert(
        id,
        Entry {
            asset: Uuid::from_u128(2),
            definition: Gesture {
                trigger: "/hello".into(),
                replacement: "Hello".into(),
                key: 0xa8,
                mask: 4,
                ..Default::default()
            },
        },
    );
    assert_eq!(m.revise("one  /HELLO /hello"), ("one Hello /hello".into(), Some(id)));
    assert_eq!(m.revise("/hello!"), ("/hello!".into(), None));
    assert_eq!(m.key_trigger(0xa8, 4), Some(id));
    assert_eq!(m.key_trigger(0xa8, 0), None);
    m.enabled = false;
    assert_eq!(m.revise("one  /hello"), ("one  /hello".into(), None));
    assert_eq!(m.key_trigger(0xa8, 4), None);
}

#[test]
fn numeric_gesture_shortcuts_accept_both_keyboard_rows() {
    use winit::keyboard::{Key, KeyCode, NamedKey, NativeKey};

    // winit removes NumLock in key_without_modifiers, so keypad digits can
    // arrive as navigation keys or as an unidentified key (keypad 5).
    for (digit, row, pad, unmodified) in [
        (b'0', KeyCode::Digit0, KeyCode::Numpad0, Key::Named(NamedKey::Insert)),
        (b'1', KeyCode::Digit1, KeyCode::Numpad1, Key::Named(NamedKey::End)),
        (b'2', KeyCode::Digit2, KeyCode::Numpad2, Key::Named(NamedKey::ArrowDown)),
        (b'3', KeyCode::Digit3, KeyCode::Numpad3, Key::Named(NamedKey::PageDown)),
        (b'4', KeyCode::Digit4, KeyCode::Numpad4, Key::Named(NamedKey::ArrowLeft)),
        (b'5', KeyCode::Digit5, KeyCode::Numpad5, Key::Unidentified(NativeKey::Windows(0x0c))),
        (b'6', KeyCode::Digit6, KeyCode::Numpad6, Key::Named(NamedKey::ArrowRight)),
        (b'7', KeyCode::Digit7, KeyCode::Numpad7, Key::Named(NamedKey::Home)),
        (b'8', KeyCode::Digit8, KeyCode::Numpad8, Key::Named(NamedKey::ArrowUp)),
        (b'9', KeyCode::Digit9, KeyCode::Numpad9, Key::Named(NamedKey::PageUp)),
    ] {
        let id = Uuid::from_u128(u128::from(digit));
        let mut manager = Manager::default();
        manager.active.insert(id);
        for mask in [0, 1, 4, 5] {
            let definition = Gesture {
                key: digit,
                mask,
                steps: vec![
                    Step::Wait {
                        seconds: 0.0,
                        flags: WAIT_RELEASE,
                    },
                    chat("released"),
                ],
                ..Default::default()
            };
            manager.entries.insert(
                id,
                Entry {
                    asset: Uuid::nil(),
                    definition,
                },
            );
            for (code, key) in [
                (row, &unmodified),
                (pad, &unmodified),
                (pad, &Key::Character(char::from(digit).to_string().into())),
            ] {
                let translated = keys::from_key(code, key);
                assert_eq!(translated, Some(digit), "{code:?} with {key:?}");
                let translated = translated.expect("numeric shortcut");
                assert_eq!(manager.key_trigger(translated, mask ^ 1), None);
                assert_eq!(manager.key_trigger(translated, mask), Some(id));
                let definition = manager.entries[&id].definition.clone();
                manager.play(id, definition, Some(translated));
                let now = Instant::now();
                assert!(manager.tick(now, &BTreeSet::new()).is_empty());
                assert_eq!(manager.key_trigger(translated, mask), None, "wait for the triggering key");
                manager.release(keys::from_key(code, key));
                assert_eq!(manager.tick(now, &BTreeSet::new()), [Effect::Chat("released".into())]);
                assert_eq!(manager.key_trigger(translated, mask), Some(id), "allow the next press");
            }
        }
    }
    assert_eq!(keys::from_key(KeyCode::ArrowRight, &Key::Named(NamedKey::ArrowRight)), Some(0x83));
}

/// A letter is listed once, as the upper-case code a key press gives, and a
/// gesture saved with a lower-case letter by an earlier Aurora still plays.
#[test]
fn letter_shortcuts_are_upper_case_in_the_menu_and_on_a_key_press() {
    use winit::keyboard::Key;
    let choices: Vec<u8> = keys::choices().collect();
    let mut unique = choices.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), choices.len(), "no key twice");
    assert!(!choices.iter().any(u8::is_ascii_lowercase));
    for letter in b'a'..=b'z' {
        let pressed = keys::from_event(&Key::Character(char::from(letter).to_string().into()));
        assert_eq!(pressed, Some(letter.to_ascii_uppercase()));
        assert!(choices.contains(&letter.to_ascii_uppercase()), "{}", char::from(letter));
    }
    for symbol in *b" 09`{|}~" {
        assert!(choices.contains(&symbol), "{}", char::from(symbol));
    }

    let id = Uuid::from_u128(1);
    let mut manager = Manager::default();
    manager.active.insert(id);
    let definition = Gesture::decode(b"2\n101\n0\n\n\n1\n2\nhi\n0\n").expect("gesture saved with 'e'");
    manager.entries.insert(
        id,
        Entry {
            asset: Uuid::nil(),
            definition,
        },
    );
    let pressed = keys::from_event(&Key::Character("e".into())).expect("E");
    assert_eq!(manager.key_trigger(pressed, 0), Some(id));
}

#[test]
fn firestorm_key_codes_and_ctrl_g_default() {
    use winit::keyboard::{Key, NamedKey};
    assert_eq!(keys::from_event(&Key::Character("g".into())), Some(b'G'));
    assert_eq!(keys::from_event(&Key::Named(NamedKey::F8)), Some(0xa8));
    assert_eq!(keys::from_event(&Key::Character("é".into())), None);
    assert_eq!(
        keys::from_key(winit::keyboard::KeyCode::Digit4, &Key::Character("'".into())),
        Some(b'4')
    );
    assert_eq!(
        keys::from_key(winit::keyboard::KeyCode::KeyW, &Key::Character("z".into())),
        Some(b'Z')
    );
    assert_eq!(
        keys::from_key(winit::keyboard::KeyCode::NumpadAdd, &Key::Character("+".into())),
        Some(0x95)
    );
    let binding = crate::keybinds::KeyBindings::default();
    assert_eq!(
        binding.triggered(
            &crate::keybinds::Input::Key("KeyG".into()),
            crate::keybinds::Mods {
                ctrl: true,
                ..Default::default()
            }
        ),
        Some(crate::keybinds::Action::Gestures)
    );
}

/// A failed preload may retry, and a decoded sound may be evicted while a
/// gesture waits. Neither can suspend an already-started gesture (#2931).
#[test]
fn gesture_preload_is_checked_once_before_steps_start() {
    let mut manager = Manager::default();
    let item = Uuid::from_u128(2931);
    let sound = Uuid::from_u128(2932);
    let now = Instant::now();
    manager.play(
        item,
        Gesture {
            steps: vec![
                Step::Sound {
                    name: String::new(),
                    asset: sound,
                    flags: 0,
                },
                Step::Wait {
                    seconds: 0.3,
                    flags: WAIT_TIME,
                },
                chat("done"),
            ],
            ..Default::default()
        },
        None,
    );
    assert!(manager.tick_ready(now, &BTreeSet::new(), |_| false).is_empty());
    let loaded = now + Duration::from_secs(5);
    assert_eq!(manager.tick_ready(loaded, &BTreeSet::new(), |_| true), [Effect::Sound(sound)]);
    assert_eq!(
        manager.tick_ready(loaded + Duration::from_millis(301), &BTreeSet::new(), |_| false),
        [Effect::Chat("done".into())],
        "later reloads must not stall the running steps"
    );
    assert!(!manager.is_playing(item));
}

/// One key press as the window handler sees it on Windows: winit has
/// already set the modifiers the key itself changes, and the levels are
/// raised after the mask is taken (app.rs `window_event`).
fn press(levels: &mut u8, code: winit::keyboard::KeyCode, key: u8, repeat: bool, ctrl: bool, shift: bool, alt: bool) -> Option<u32> {
    let before = *levels;
    *levels = keys::modifier_levels_after(before, code, true);
    keys::gesture_mask(key, before, repeat, ctrl, shift, alt)
}

fn release(levels: &mut u8, code: winit::keyboard::KeyCode) {
    *levels = keys::modifier_levels_after(*levels, code, false);
}

#[test]
fn modifier_key_alone_triggers_its_gesture_like_legacy_viewer() {
    use winit::keyboard::KeyCode;
    // LLKeyboardWin32::currentMask reads the key levels before
    // LLKeyboard::handleTranslatedKeyDown raises the pressed key's: Shift
    // alone is mask 0, while winit already reports Shift as held
    let mut m = Manager::default();
    for (n, key, mask) in [(1, keys::KEY_SHIFT, 0), (2, keys::KEY_CONTROL, 0), (3, keys::KEY_SHIFT, 1)] {
        let id = Uuid::from_u128(n);
        m.entries.insert(
            id,
            Entry {
                asset: Uuid::nil(),
                definition: Gesture {
                    key,
                    mask,
                    ..Default::default()
                },
            },
        );
        m.active.insert(id);
    }
    let mut levels = 0;
    // Shift alone plays the Shift gesture; its auto-repeats keep Shift
    let mask = press(&mut levels, KeyCode::ShiftLeft, keys::KEY_SHIFT, false, false, true, false);
    assert_eq!(mask, Some(0));
    assert_eq!(m.key_trigger(keys::KEY_SHIFT, 0), Some(Uuid::from_u128(1)));
    let repeat = press(&mut levels, KeyCode::ShiftLeft, keys::KEY_SHIFT, true, false, true, false);
    assert_eq!(repeat, Some(4));
    assert_eq!(m.key_trigger(keys::KEY_SHIFT, 4), None, "a held Shift plays once");
    // the right Shift while the left one is held: the Shift level is up
    assert_eq!(
        press(&mut levels, KeyCode::ShiftRight, keys::KEY_SHIFT, false, false, true, false),
        Some(4)
    );
    // either side's release lowers the one level, as LLKeyboard::mKeyLevel
    release(&mut levels, KeyCode::ShiftRight);
    assert_eq!(levels, 0);
    release(&mut levels, KeyCode::ShiftLeft);
    // pressed again after its release, Shift is alone again
    assert_eq!(
        press(&mut levels, KeyCode::ShiftRight, keys::KEY_SHIFT, false, false, true, false),
        Some(0)
    );
    release(&mut levels, KeyCode::ShiftRight);
    // Ctrl alone plays the Ctrl gesture
    assert_eq!(
        press(&mut levels, KeyCode::ControlLeft, keys::KEY_CONTROL, false, true, false, false),
        Some(0)
    );
    assert_eq!(m.key_trigger(keys::KEY_CONTROL, 0), Some(Uuid::from_u128(2)));
    // Ctrl held, then Shift: Ctrl+Shift
    let ctrl_shift = press(&mut levels, KeyCode::ShiftLeft, keys::KEY_SHIFT, false, true, true, false);
    assert_eq!(ctrl_shift, Some(1));
    assert_eq!(m.key_trigger(keys::KEY_SHIFT, 1), Some(Uuid::from_u128(3)));
    release(&mut levels, KeyCode::ShiftLeft);
    release(&mut levels, KeyCode::ControlLeft);
    // Shift held, then Ctrl: Shift+Ctrl
    press(&mut levels, KeyCode::ShiftLeft, keys::KEY_SHIFT, false, false, true, false);
    assert_eq!(
        press(&mut levels, KeyCode::ControlRight, keys::KEY_CONTROL, false, true, true, false),
        Some(4)
    );
    // other keys keep every modifier held with them
    assert_eq!(press(&mut levels, KeyCode::KeyG, b'G', false, true, true, false), Some(5));
    assert_eq!(keys::modifier_levels_after(0, KeyCode::KeyG, true), 0);
}

#[test]
fn one_level_per_modifier_comes_down_with_either_side() {
    use winit::keyboard::KeyCode;
    // with both Shift keys down Windows sends no release for the first one
    // let go: the last release still lowers the one Shift level, as
    // LLKeyboard::mKeyLevel, so Shift alone plays again afterwards
    let mut levels = 0;
    press(&mut levels, KeyCode::ShiftLeft, keys::KEY_SHIFT, false, false, true, false);
    press(&mut levels, KeyCode::ShiftRight, keys::KEY_SHIFT, false, false, true, false);
    // (no release event for ShiftLeft)
    release(&mut levels, KeyCode::ShiftRight);
    assert_eq!(levels, 0);
    assert_eq!(
        press(&mut levels, KeyCode::ShiftLeft, keys::KEY_SHIFT, false, false, true, false),
        Some(0)
    );
    release(&mut levels, KeyCode::ShiftLeft);
    // each modifier keeps its own level
    press(&mut levels, KeyCode::ControlRight, keys::KEY_CONTROL, false, true, false, false);
    assert_eq!(
        press(&mut levels, KeyCode::AltLeft, keys::KEY_ALT, false, true, false, true),
        Some(1)
    );
    release(&mut levels, KeyCode::ControlRight);
    release(&mut levels, KeyCode::AltLeft);
    assert_eq!(levels, 0);
}

#[test]
fn alt_pressed_alone_is_a_gesture_key_but_alt_with_a_key_is_not() {
    use winit::keyboard::KeyCode;
    let mut levels = 0;
    // no Alt held: every key may play
    assert_eq!(press(&mut levels, KeyCode::KeyG, b'G', false, false, false, false), Some(0));
    // Alt alone, first press: no modifier, as the Legacy Viewer sends it
    assert_eq!(
        press(&mut levels, KeyCode::AltLeft, keys::KEY_ALT, false, false, false, true),
        Some(0)
    );
    // its auto-repeats, the other Alt and Alt+key carry Alt: no gesture
    assert_eq!(press(&mut levels, KeyCode::AltLeft, keys::KEY_ALT, true, false, false, true), None);
    assert_eq!(
        press(&mut levels, KeyCode::AltRight, keys::KEY_ALT, false, false, false, true),
        None
    );
    assert_eq!(press(&mut levels, KeyCode::KeyG, b'G', false, false, false, true), None);
    assert_eq!(
        press(&mut levels, KeyCode::ShiftLeft, keys::KEY_SHIFT, false, false, true, true),
        None
    );
    // Ctrl held, then Alt: Alt's first press, with Ctrl
    let mut levels = 0;
    press(&mut levels, KeyCode::ControlLeft, keys::KEY_CONTROL, false, true, false, false);
    assert_eq!(
        press(&mut levels, KeyCode::AltLeft, keys::KEY_ALT, false, true, false, true),
        Some(1)
    );
}

/// #4167: saving a gesture with the shortcut and trigger of another active
/// gesture keeps both active (LLGestureMgr::replaceGesture never deactivates
/// similar gestures), and a press of the key plays one of them at random,
/// as LLGestureMgr::triggerGesture does.
#[test]
fn a_saved_gesture_keeps_the_others_with_its_shortcut_active() {
    let mut manager = Manager::default();
    let gesture = |key, trigger: &str| Gesture {
        key,
        mask: 0,
        trigger: trigger.into(),
        steps: vec![chat("hi")],
        ..Default::default()
    };
    let (kept, saved, other) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
    for (id, definition) in [
        (kept, gesture(b'9', "/wave")),
        (saved, gesture(b'8', "/bow")),
        (other, gesture(b'7', "/nod")),
    ] {
        manager.entries.insert(
            id,
            Entry {
                asset: Uuid::nil(),
                definition,
            },
        );
        manager.active.insert(id);
    }
    manager.play(saved, gesture(b'8', "/bow"), None);
    let revision = manager.revision;
    manager.replace(
        saved,
        Entry {
            asset: Uuid::from_u128(20),
            definition: gesture(b'9', "/wave"),
        },
    );
    assert!(!manager.is_playing(saved), "the saved gesture's playback stops");
    assert_ne!(manager.revision, revision);
    assert_eq!(manager.active, BTreeSet::from([kept, saved, other]), "no gesture is deactivated");
    assert_eq!(manager.entries[&saved].definition.key, b'9');
    let mut played = BTreeSet::new();
    for _ in 0..64 {
        played.extend(manager.key_trigger(b'9', 0));
    }
    assert_eq!(played, BTreeSet::from([kept, saved]), "either gesture on the shared key plays");
    assert_eq!(manager.key_trigger(b'7', 0), Some(other));
}

/// The keys the active gestures play from, for the toolbar's shortcut
/// window: none of an inactive gesture, of one without a key, nor while
/// gestures are off.
#[test]
fn the_active_gestures_keys_are_listed_while_gestures_are_on() {
    let mut m = Manager::default();
    let entry = |key: u8, mask: u32, trigger: &str| Entry {
        asset: Uuid::nil(),
        definition: Gesture {
            key,
            mask,
            trigger: trigger.into(),
            ..Default::default()
        },
    };
    let (wave, idle, silent) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
    m.entries.insert(wave, entry(0xa5, 4, "/wave"));
    m.entries.insert(idle, entry(0xa6, 0, "/idle"));
    m.entries.insert(silent, entry(KEY_NONE, 0, "/silent"));
    m.active.extend([wave, silent]);
    assert_eq!(m.keys().collect::<Vec<_>>(), [(wave, 0xa5, 4, "/wave")]);
    m.enabled = false;
    assert_eq!(m.keys().count(), 0);
}
