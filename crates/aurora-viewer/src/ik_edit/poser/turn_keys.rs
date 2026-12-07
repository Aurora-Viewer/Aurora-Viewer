//! Q / E, A / D and W / S turn the selected joint while the pointer is over
//! the Poser's window: 1° a press, 10° with Shift, 0.1° with Ctrl, held
//! keys repeating; Ctrl+Q stays Quit. Aurora's own, after Anamnesis's
//! QuaternionEditor hotkeys (Anamnesis/Services/Settings.cs,
//! `QuaternionEditor_Rotate*`).
//!
//!   key   axis      key   axis      key   axis
//!   A     X +       Q     Y +       S     Z +
//!   D     X -       E     Y -       W     Z -
//!
//! Elsewhere the keys walk the avatar and fly the camera as before: the
//! app asks `poser_takes_key` before it moves anything.
use super::*;
use crate::keybinds::Mods;
use winit::keyboard::KeyCode;

/// Degrees a press turns the joint (Anamnesis's steps).
const STEP: f32 = 1.0;
const STEP_FAST: f32 = 10.0;
const STEP_SLOW: f32 = 0.1;

/// The axis (X, Y, Z) and the direction each key turns.
fn turn_of(key: egui::Key) -> Option<(usize, f32)> {
    match key {
        egui::Key::A => Some((0, 1.0)),
        egui::Key::D => Some((0, -1.0)),
        egui::Key::Q => Some((1, 1.0)),
        egui::Key::E => Some((1, -1.0)),
        egui::Key::S => Some((2, 1.0)),
        egui::Key::W => Some((2, -1.0)),
        _ => None,
    }
}

/// The same keys as the app reads them.
fn turn_code(code: KeyCode) -> bool {
    matches!(
        code,
        KeyCode::KeyA | KeyCode::KeyD | KeyCode::KeyQ | KeyCode::KeyE | KeyCode::KeyS | KeyCode::KeyW
    )
}

/// A press's step: none with Alt or with Ctrl and Shift together, which
/// stay the shortcuts' they are.
fn step_of(ctrl: bool, shift: bool, alt: bool) -> Option<f32> {
    match (ctrl, shift, alt) {
        (false, false, false) => Some(STEP),
        (false, true, false) => Some(STEP_FAST),
        (true, false, false) => Some(STEP_SLOW),
        _ => None,
    }
}

impl Editor {
    /// Whether the app leaves the key `code` to the Poser: one of its turn
    /// keys, while it holds them (`turn_keys`, last frame).
    pub fn poser_takes_key(&self, code: KeyCode, mods: Mods) -> bool {
        let quit = code == KeyCode::KeyQ && mods.ctrl;
        self.poser.active && self.poser.turn_keys && turn_code(code) && !quit && step_of(mods.ctrl, mods.shift, mods.alt).is_some()
    }

    /// This frame's turn keys: held while the pointer is over the window,
    /// a joint selected and posing on, no text field nor menu in the way.
    pub(super) fn turn_keys(&mut self, ctx: &egui::Context, rig: &Rig, frame: &Frame) {
        let window = egui::Id::unique(window_id(self.compact_mode()));
        let over = ctx
            .pointer_hover_pos()
            .and_then(|pos| ctx.layer_id_at(pos))
            .is_some_and(|layer| layer.id == window);
        let posing = self.poser.sessions.get(&self.poser.subject).is_some_and(|s| s.enabled);
        self.poser.turn_keys = over
            && posing
            && self.selected.is_some()
            && !self.poser.close_asked
            && !ctx.egui_wants_keyboard_input()
            && !egui::Popup::is_any_open(ctx)
            && ctx.memory(|m| m.top_modal_layer()).is_none();
        if !self.poser.turn_keys {
            return;
        }

        let presses: Vec<_> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match *e {
                    egui::Event::Key {
                        key,
                        pressed: true,
                        repeat,
                        modifiers: m,
                        ..
                    } => {
                        let (axis, sign) = turn_of(key)?;
                        let ctrl = m.command || m.ctrl;
                        // Ctrl+Q quits, wherever the pointer is
                        if key == egui::Key::Q && ctrl {
                            return None;
                        }
                        let step = step_of(ctrl, m.shift, m.alt)?;
                        Some((key, m, repeat, axis, sign * step))
                    }
                    _ => None,
                })
                .collect()
        });
        for (key, modifiers, repeat, axis, degrees) in presses {
            ctx.input_mut(|i| i.consume_key(modifiers, key));
            self.turn_joint(rig, frame, axis, degrees, repeat);
        }
    }

    /// Turns the selected joint `degrees` about `axis`, as its X / Y / Z
    /// sliders do (the joints selected with it and Mirror follow). A held
    /// key's repeats make one undo step with its press.
    pub(super) fn turn_joint(&mut self, rig: &Rig, frame: &Frame, axis: usize, degrees: f32, repeat: bool) {
        let Some(bone) = self.selected else {
            return;
        };
        if repeat {
            self.poser.drag_checkpoint = true;
        }

        // the sliders' rotation, whichever transform the window shows
        let transform = std::mem::replace(&mut self.poser.transform, 0);
        if let Some(mut value) = self.joint_value(rig, frame, bone) {
            value[axis] += degrees;
            self.apply_joint_value(rig, frame, bone, value);
        }
        self.poser.transform = transform;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_key_turns_one_axis_both_ways() {
        let keys = [egui::Key::A, egui::Key::D, egui::Key::Q, egui::Key::E, egui::Key::S, egui::Key::W];
        let turns: Vec<_> = keys.iter().filter_map(|k| turn_of(*k)).collect();
        assert_eq!(turns, vec![(0, 1.0), (0, -1.0), (1, 1.0), (1, -1.0), (2, 1.0), (2, -1.0)]);
        assert_eq!(turn_of(egui::Key::Z), None);
    }

    #[test]
    fn shift_is_fast_ctrl_is_slow_and_other_chords_stay_shortcuts() {
        assert_eq!(step_of(false, false, false), Some(STEP));
        assert_eq!(step_of(false, true, false), Some(STEP_FAST));
        assert_eq!(step_of(true, false, false), Some(STEP_SLOW));
        assert_eq!(step_of(true, true, false), None);
        assert_eq!(step_of(false, false, true), None);
        assert_eq!(step_of(false, true, true), None, "Alt+Shift: the photo mode's chords");
    }

    #[test]
    fn the_app_keeps_the_keys_unless_the_poser_holds_them_and_ctrl_q_quits() {
        let mut editor = Editor {
            poser: State {
                active: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let (plain, ctrl) = (
            Mods::default(),
            Mods {
                ctrl: true,
                ..Default::default()
            },
        );
        assert!(!editor.poser_takes_key(KeyCode::KeyW, plain), "the pointer elsewhere: W walks");

        editor.poser.turn_keys = true;
        assert!(editor.poser_takes_key(KeyCode::KeyW, plain));
        assert!(editor.poser_takes_key(KeyCode::KeyE, ctrl));
        assert!(!editor.poser_takes_key(KeyCode::KeyQ, ctrl), "Ctrl+Q stays Quit");
        assert!(!editor.poser_takes_key(KeyCode::KeyF, plain));
    }
}
