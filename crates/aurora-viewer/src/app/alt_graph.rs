// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llwindow/llkeyboardwin32.cpp, llwindow/llkeyboardwin32.h,
//   newview/lltoolfocus.cpp, newview/llviewerwindow.cpp,
//   newview/llviewerwindow.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! AltGr in shortcuts and under the mouse. On a keyboard layout with AltGr
//! (French, German…) Windows types the key as Ctrl + Alt. The Legacy Viewer
//! reads both for shortcuts (LLKeyboardWin32::currentMask,
//! indra/llwindow/llkeyboardwin32.cpp) and its camera gestures
//! (LLToolCamera::handleHover, indra/newview/lltoolfocus.cpp, originally
//! LGPL 2.1). winit hides both modifiers while AltGr is down. Count them
//! back for shortcut capture and use, leaving text/web/media input alone:
//! typing `@` must not run a shortcut (LLViewerWindow::handleKey,
//! indra/newview/llviewerwindow.cpp).

use super::App;
use crate::keybinds::Mods;
use winit::event::{ElementState, KeyEvent};
use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};

/// Whether AltGr is held after this key event: the layout types the right
/// Alt key as AltGraph (on a layout without AltGr it is a plain Alt, which
/// winit already reports); its release, whatever it is typed as, lets go.
fn alt_graph_after(held: bool, logical: &Key, physical: PhysicalKey, pressed: bool) -> bool {
    let alt_graph = *logical == Key::Named(NamedKey::AltGraph);
    if alt_graph || physical == PhysicalKey::Code(KeyCode::AltRight) {
        alt_graph && pressed
    } else {
        held
    }
}

/// Alt and Ctrl as the mouse reads them: AltGr counts as both.
fn mouse_alt_ctrl(alt: bool, ctrl: bool, alt_graph: bool) -> (bool, bool) {
    (alt || alt_graph, ctrl || alt_graph)
}

fn produces_text(logical: &Key, text: Option<&str>) -> bool {
    matches!(logical, Key::Dead(_)) || text.is_some_and(|s| s.chars().any(|c| !c.is_control()))
}

/// Shortcut capture always reads AltGr as Ctrl + Alt, using the existing
/// binding format and conflict checks. A text owner keeps winit's modifiers.
pub(super) fn keyboard_mods(mut mods: Mods, alt_graph: bool, text_owner: bool, capturing: bool) -> Mods {
    if alt_graph && (capturing || !text_owner) {
        mods.ctrl = true;
        mods.alt = true;
    }
    mods
}

/// Recover a Windows Ctrl+Alt character only when the layout changed the
/// unmodified key, for a focused text field (`text_field`). Ordinary Ctrl+Alt
/// keys and control characters stay keys, and so does a chord bound to a
/// shortcut (`bound`): LLViewerWindow::handleKey (llviewerwindow.cpp) lets the
/// character win only for the right Alt alone, and left Ctrl+Alt reaches the
/// menu accelerators (German Ctrl+Alt+M gives µ, and runs the Movement
/// Enhancer there). Ctrl+Alt+2 (@ on a German layout) is not bound.
#[cfg(any(target_os = "windows", test))]
fn ctrl_alt_character<'a>(
    text: Option<&'a str>,
    base: Option<&str>,
    ctrl: bool,
    alt: bool,
    text_field: bool,
    bound: bool,
) -> Option<&'a str> {
    text.filter(|text| {
        text_field && !bound && ctrl && alt && Some(*text) != base && !text.is_empty() && text.chars().all(|c| !c.is_control())
    })
}

/// Whether a Ctrl+Alt chord is a shortcut in the window it was pressed in:
/// one `triggered` runs everywhere, while the key given to Command Search
/// (`command_search`) is one only where the palette opens or closes now
/// (`palette_here`: the viewer's own window, nothing over it that keeps the
/// palette shut, `command_search_reachable`), so elsewhere, a window
/// outside or a modal dialog, it types its character instead of doing
/// nothing; a text field focused there keeps it
/// even while the palette is open in the viewer's window.
#[cfg(any(target_os = "windows", test))]
fn bound_in(triggered: bool, command_search: bool, palette_here: bool) -> bool {
    triggered || (command_search && palette_here)
}

impl App {
    /// The character a Ctrl+Alt press types in the viewer's own window.
    #[cfg(target_os = "windows")]
    pub(super) fn ctrl_alt_text(&self, key: &KeyEvent) -> Option<String> {
        if self.web_has_focus() || self.media.focus.is_some() {
            return None;
        }
        // a focused text field, not any focused widget (a button reached with
        // Tab, a list): only a text field takes the character
        self.ctrl_alt_text_in(key, self.egui_ctx.text_edit_focused(), true)
    }

    /// The character a Ctrl+Alt press types in the window it was pressed
    /// in, whose text field has the keyboard when `text_field`: the viewer's
    /// own window (`main_window`), or a window outside (`outside_ctrl_alt_text`).
    #[cfg(target_os = "windows")]
    pub(super) fn ctrl_alt_text_in(&self, key: &KeyEvent, text_field: bool, main_window: bool) -> Option<String> {
        use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
        if key.state != ElementState::Pressed || self.options_ui.capture.is_some() {
            return None;
        }
        let bound = match key.physical_key {
            winit::keyboard::PhysicalKey::Code(code) => {
                let input = crate::keybinds::Input::key(crate::keybinds::binding_code(code, &key.logical_key));
                let mods = self.key_mods(key);
                let keys = &self.settings.keybinds;
                // Command Search is left out of `triggered` (it has its own
                // dispatch), but a Ctrl+Alt key given to it is a shortcut too,
                // where the palette opens
                bound_in(
                    keys.triggered(&input, mods).is_some(),
                    self.command_search_enabled() && keys.command_search_key(input, mods),
                    // an open palette closes on its key while it is drawn
                    // (`command_search_input`)
                    main_window && ((self.command_search.is_open() && self.windows_drawn()) || self.command_search_reachable()),
                )
            }
            _ => false,
        };
        let base = key.key_without_modifiers();
        ctrl_alt_character(
            key.text_with_all_modifiers(),
            base.to_text(),
            self.ctrl,
            self.alt,
            text_field,
            bound,
        )
        .map(str::to_owned)
    }

    fn shortcut_text_owner(&self) -> bool {
        self.egui_ctx.egui_wants_keyboard_input() || self.web_has_focus() || self.media.focus.is_some()
    }

    pub(super) fn altgr_text_input(&self, ke: &KeyEvent) -> bool {
        self.alt_graph
            && self.options_ui.capture.is_none()
            && produces_text(&ke.logical_key, ke.text.as_deref())
            && self.shortcut_text_owner()
    }

    pub(super) fn shortcut_mods(&self, mods: Mods) -> Mods {
        keyboard_mods(mods, self.alt_graph, false, false)
    }

    /// Only character-producing AltGr presses yield to a text owner;
    /// AltGr + F9 still runs Ctrl + Alt + F9 while a field is focused.
    pub(super) fn key_mods(&self, ke: &KeyEvent) -> Mods {
        keyboard_mods(
            Mods {
                ctrl: crate::keybinds::control_down(self.ctrl, self.command, false),
                shift: self.shift,
                alt: self.alt,
            },
            self.alt_graph,
            self.altgr_text_input(ke),
            self.options_ui.capture.is_some(),
        )
    }

    /// Native shortcuts and web/media input must not also fire egui's
    /// unmodified key actions. Releases always reach egui to clear holds.
    pub(super) fn altgr_native_key(&self, ke: &KeyEvent) -> bool {
        self.alt_graph
            && ke.state == ElementState::Pressed
            && (self.options_ui.capture.is_some()
                || !self.egui_ctx.egui_wants_keyboard_input()
                || !produces_text(&ke.logical_key, ke.text.as_deref()))
    }

    /// Exercise capture and the real command dispatcher without a grid or
    /// changing the demo's saved bindings: AURORA_DEMO_OPTIONS=shortcuts:altgr.
    pub(super) fn demo_altgr_shortcuts(&mut self) {
        if !self.demo || self.frame_count != 600 || std::env::var("AURORA_DEMO_OPTIONS").as_deref() != Ok("shortcuts:altgr") {
            return;
        }
        use crate::keybinds::{Action, Binding, Input};
        use crate::ui::options::{Capture, Page};
        self.demo_release_keyboard();
        let bindings = self.settings.keybinds.clone();
        let modifiers = (self.ctrl, self.alt, self.shift, self.alt_graph);
        let input = Input::key(KeyCode::F9);
        for (slot, shift) in [false, true].into_iter().enumerate() {
            (self.ctrl, self.alt, self.shift, self.alt_graph) = (false, false, shift, true);
            self.options_ui.capture = Some(Capture::Binding(Action::DevToolbox, slot));
            if let Some(captured) = self.options_ui.capture_key(KeyCode::F9, true, false) {
                self.finish_capture(captured);
            }
            let expected = Binding::captured(
                input.clone(),
                Mods {
                    ctrl: true,
                    alt: true,
                    shift,
                },
            );
            let captured = self.settings.keybinds.get(Action::DevToolbox)[slot].as_ref() == Some(&expected);
            self.panels.dev_toolbox = false;
            self.on_input(input.clone(), true);
            self.on_input(input.clone(), false);
            log::info!(
                "demo altgr shortcuts: slot={slot} shift={shift} captured={captured} opened={}",
                self.panels.dev_toolbox
            );
        }
        self.settings.keybinds = bindings;
        self.settings.save();
        (self.ctrl, self.alt, self.shift, self.alt_graph) = modifiers;
        self.options_ui.open(Page::Shortcuts, 4);
        self.options_ui.query = crate::keybinds::label(Action::DevToolbox).into();
    }

    /// Every key event of the window, before anything can take it.
    pub(super) fn track_alt_graph(&mut self, ke: &KeyEvent) {
        self.alt_graph = alt_graph_after(self.alt_graph, &ke.logical_key, ke.physical_key, ke.state == ElementState::Pressed);
    }

    /// Alt and Ctrl for the mouse's camera gestures and the cursor over the
    /// world. In mouselook AltGr stays a character key: it does not free the
    /// cursor (cursor_hold.rs).
    pub(super) fn mouse_alt_ctrl(&self) -> (bool, bool) {
        mouse_alt_ctrl(self.alt, self.ctrl, self.alt_graph && !self.camera.mouselook())
    }

    /// Runs a mouse button's handler with AltGr counted as Ctrl + Alt (the
    /// deferred click keeps them with its other modifiers), then gives the
    /// keyboard its own modifiers back.
    pub(super) fn with_mouse_mods(&mut self, handler: impl FnOnce(&mut Self)) {
        let keys = (self.alt, self.ctrl);
        let mouse = self.mouse_alt_ctrl();
        (self.alt, self.ctrl) = mouse;
        handler(self);
        // (unless the handler set them itself, as a demo does)
        if (self.alt, self.ctrl) == mouse {
            (self.alt, self.ctrl) = keys;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keybinds::{Action, Binding, Input, KeyBindings};
    use crate::ui::options::{Capture, OptionsUi};
    use std::collections::HashSet;

    const ALT_RIGHT: PhysicalKey = PhysicalKey::Code(KeyCode::AltRight);

    #[test]
    fn altgr_is_held_from_its_press_to_its_release() {
        let altgr = Key::Named(NamedKey::AltGraph);
        assert!(alt_graph_after(false, &altgr, ALT_RIGHT, true));
        // (the key repeats while held)
        assert!(alt_graph_after(true, &altgr, ALT_RIGHT, true));
        assert!(!alt_graph_after(true, &altgr, ALT_RIGHT, false));
        // a release typed otherwise still lets go
        assert!(!alt_graph_after(true, &Key::Named(NamedKey::Alt), ALT_RIGHT, false));
    }

    #[test]
    fn right_alt_without_altgr_and_other_keys_are_not_altgr() {
        // a layout without AltGr: winit already reports right Alt as Alt
        assert!(!alt_graph_after(false, &Key::Named(NamedKey::Alt), ALT_RIGHT, true));
        // the characters typed with AltGr leave it held
        let at = Key::Character("@".into());
        assert!(alt_graph_after(true, &at, PhysicalKey::Code(KeyCode::KeyQ), true));
        assert!(alt_graph_after(true, &at, PhysicalKey::Code(KeyCode::KeyQ), false));
        assert!(!alt_graph_after(false, &at, PhysicalKey::Code(KeyCode::KeyQ), true));
    }

    #[test]
    fn altgr_reads_as_ctrl_alt_under_the_mouse() {
        // AltGr + drag orbits, AltGr + Shift pans (ToolMode::from_mods)
        assert_eq!(mouse_alt_ctrl(false, false, true), (true, true));
        assert_eq!(mouse_alt_ctrl(false, false, false), (false, false));
        assert_eq!(mouse_alt_ctrl(true, false, false), (true, false));
        assert_eq!(mouse_alt_ctrl(true, true, false), (true, true));
    }

    #[test]
    fn altgr_keeps_existing_shortcuts_and_text_modifiers() {
        for ctrl in [false, true] {
            for alt in [false, true] {
                for shift in [false, true] {
                    let raw = Mods { ctrl, alt, shift };
                    for text_owner in [false, true] {
                        assert_eq!(keyboard_mods(raw, false, text_owner, false), raw);
                        assert_eq!(keyboard_mods(raw, true, true, false), raw, "text/web/media owns the keyboard");
                        let expected = Mods {
                            ctrl: true,
                            alt: true,
                            shift,
                        };
                        assert_eq!(keyboard_mods(raw, true, false, false), expected);
                        assert_eq!(keyboard_mods(raw, true, text_owner, true), expected, "capture reads Ctrl+Alt");
                    }
                }
            }
        }
    }

    #[test]
    fn altgr_characters_and_dead_keys_yield_to_text_but_function_keys_keep_their_shortcuts() {
        for text in ["@", "€", "{", "}", "\\"] {
            let logical = Key::Character(text.into());
            assert!(produces_text(&logical, Some(text)));
            let mods = keyboard_mods(Mods::default(), true, produces_text(&logical, Some(text)), false);
            assert_eq!(mods, Mods::default(), "{text} belongs to the focused field");
        }
        assert!(produces_text(&Key::Dead(Some('^')), None));
        assert!(!produces_text(&Key::Named(NamedKey::Enter), Some("\r")));
        let f9 = Key::Named(NamedKey::F9);
        assert!(!produces_text(&f9, None));
        let mods = keyboard_mods(Mods::default(), true, produces_text(&f9, None), false);
        assert!(mods.ctrl && mods.alt, "a field does not prevent AltGr+F9");
    }

    #[test]
    fn altgr_captures_the_same_binding_and_conflicts_as_ctrl_alt() {
        for slot in 0..2 {
            for shift in [false, true] {
                let mut options = OptionsUi::default();
                options.capture = Some(Capture::Binding(Action::DevToolbox, slot));
                assert_eq!(options.capture_key(KeyCode::AltRight, true, false), None);
                let input = options.capture_key(KeyCode::F9, true, false).flatten().expect("captured F9");
                let mods = keyboard_mods(
                    Mods {
                        shift,
                        ..Default::default()
                    },
                    true,
                    true,
                    options.capture.is_some(),
                );
                assert!(options.take_capture() == Some(Capture::Binding(Action::DevToolbox, slot)));
                let captured = Binding::captured(input.clone(), mods);
                let ctrl_alt = Binding::captured(
                    input,
                    Mods {
                        ctrl: true,
                        alt: true,
                        shift,
                    },
                );
                assert_eq!(captured, ctrl_alt);
                let mut keys = KeyBindings::default();
                keys.set(Action::DevToolbox, slot, Some(captured));
                assert!(keys.users(&ctrl_alt).contains(&Action::DevToolbox));
                let saved = serde_json::to_vec(&keys).expect("save synthetic shortcuts");
                let loaded: KeyBindings = serde_json::from_slice(&saved).expect("reload synthetic shortcuts");
                assert_eq!(loaded.get(Action::DevToolbox)[slot], Some(ctrl_alt));
                assert_eq!(loaded.triggered(&Input::key(KeyCode::F9), mods), Some(Action::DevToolbox));
            }
        }
    }

    #[test]
    fn altgr_runs_every_existing_ctrl_alt_binding_with_the_same_priority() {
        let keys = KeyBindings::default();
        for (_, slots) in &keys.map {
            for binding in slots.iter().flatten().filter(|b| b.ctrl && b.alt) {
                let raw = Mods {
                    shift: binding.shift,
                    ..Default::default()
                };
                let altgr = keyboard_mods(raw, true, false, false);
                let ctrl_alt = Mods {
                    ctrl: true,
                    alt: true,
                    shift: binding.shift,
                };
                assert_eq!(keys.triggered(&binding.input, altgr), keys.triggered(&binding.input, ctrl_alt));
                let down = HashSet::from([binding.input.clone()]);
                for action in crate::keybinds::all_actions() {
                    assert_eq!(keys.held(action, &down, altgr), keys.held(action, &down, ctrl_alt), "{action:?}");
                }
            }
        }
        let down = HashSet::from([Input::key(KeyCode::ArrowUp)]);
        let mods = keyboard_mods(Mods::default(), true, false, false);
        assert!(keys.held(Action::CamOrbitOver, &down, mods));
        assert!(!keys.held(Action::Forward, &down, mods), "the camera keeps the arrow from walking");
    }

    #[test]
    fn an_altgr_command_never_leaves_its_key_held_after_releasing_altgr() {
        let mut keys = KeyBindings::default();
        let input = Input::key(KeyCode::ArrowUp);
        let mods = keyboard_mods(Mods::default(), true, false, false);
        keys.set(Action::DevToolbox, 0, Some(Binding::captured(input.clone(), mods)));
        let mut down = HashSet::new();
        assert_eq!(keys.update_held_input(&mut down, &input, true, mods), Some(Action::DevToolbox));
        assert!(
            !keys.held(Action::Forward, &down, Mods::default()),
            "AltGr released before the arrow"
        );
        assert_eq!(keys.update_held_input(&mut down, &input, false, Mods::default()), None);
        assert!(down.is_empty());
    }
}

#[cfg(test)]
mod ctrl_alt_text_tests {
    use super::{bound_in, ctrl_alt_character};
    #[test]
    fn iso_ctrl_alt_text_recovers_layout_symbols_without_typing_shortcuts() {
        // (text field focused, chord not bound)
        let ch = |text, base, ctrl, alt| ctrl_alt_character(text, base, ctrl, alt, true, false);
        assert_eq!(ch(Some("@"), Some("2"), true, true), Some("@"));
        assert_eq!(ch(Some("€"), Some("e"), true, true), Some("€"));
        assert_eq!(ch(Some("2"), Some("2"), true, true), None);
        assert_eq!(ch(Some("\u{3}"), Some("c"), true, true), None);
        assert_eq!(ch(Some("@"), Some("2"), true, false), None);
        assert_eq!(ch(None, Some("2"), true, true), None);
        // a focused widget that is not a text field (a button reached with
        // Tab, a list) takes no character: the chord stays a key
        assert_eq!(ctrl_alt_character(Some("@"), Some("2"), true, true, false, false), None);
        // a chord bound to a shortcut runs it, as the Legacy Viewer's left
        // Ctrl+Alt reaches its accelerators (German Ctrl+Alt+M: µ)
        assert_eq!(ctrl_alt_character(Some("µ"), Some("m"), true, true, true, true), None);
    }

    #[test]
    fn a_command_search_key_is_a_shortcut_only_where_the_palette_opens() {
        assert!(bound_in(true, false, false), "another shortcut runs in every window");
        assert!(bound_in(false, true, true));
        assert!(
            !bound_in(false, true, false),
            "no palette here (a window outside, a modal over the viewer): no shortcut"
        );
        assert!(!bound_in(false, false, true));
        // German Ctrl+Alt+Q (@) given to Command Search: the viewer's own
        // window opens the palette, a window outside types @
        let typed = |main_window| ctrl_alt_character(Some("@"), Some("q"), true, true, true, bound_in(false, true, main_window));
        assert_eq!(typed(true), None);
        assert_eq!(typed(false), Some("@"));
    }
}
