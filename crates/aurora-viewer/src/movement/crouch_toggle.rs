// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llappviewer.cpp, newview/llappviewer.h, newview/llviewerinput.cpp
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! "Crouch as a toggle" (the Legacy Viewer's FSCrouchToggle: agent_push_down
//! in llviewerinput.cpp and the latch of LLAppViewer::idle, originally LGPL
//! 2.1): a press of the Down key crouches until the next press; jumping or
//! flying lets go. In flight the key descends as usual, and seated it does
//! nothing more than before. Swimming counts as flight: the Legacy Viewer
//! moves underwater by flying, so its latch never holds a swimmer's dive,
//! while Aurora's swim motor is not flight and a tap used to keep diving
//! (and the Swimming Down pose) until the next press. Unlike the Legacy
//! Viewer's per-account FSCrouchToggleStatus, the latch does not outlive the
//! session.

#[derive(Debug, Default)]
pub struct CrouchToggle {
    latched: bool,
    /// The Down key was held on the last frame (presses are edges).
    was_down: bool,
    /// Whether the keyboard's key set the latch, not a gamepad's button.
    latched_by_key: Option<bool>,
}

impl CrouchToggle {
    pub fn latched(&self) -> bool {
        self.latched
    }

    /// The Down input to use this frame, from the keys' `down` and `up`.
    /// `flying` is true in flight and while swimming: there the key descends.
    pub fn apply(&mut self, on: bool, flying: bool, sitting: bool, down: bool, up: bool) -> bool {
        let pressed = down && !self.was_down;
        self.was_down = down;
        if !on || flying || up {
            self.latched = false;
            return down;
        }
        if sitting {
            return down;
        }
        if pressed {
            self.latched = !self.latched;
        }
        self.latched
    }

    /// The keyboard's part of `down`, this frame's result of `apply`: the key
    /// is held, or it set the latch. A gamepad's crouch is not in it, held or
    /// latched (GameControlData carries the gamepad's own button).
    pub fn keyboard_down(&mut self, key: bool, down: bool, sitting: bool) -> bool {
        self.latched_by_key = self.latched.then(|| self.latched_by_key.unwrap_or(key));
        down && (key || (self.latched_by_key == Some(true) && !sitting))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::MoveInput;

    #[test]
    fn latched_crouch_keeps_camera_reset_for_other_movement_axes() {
        let mut crouch = CrouchToggle::default();
        assert!(crouch.apply(true, false, false, true, false));
        for axis in 0..9 {
            let mut input = MoveInput {
                down: crouch.apply(true, false, false, false, false),
                ..Default::default()
            };
            match axis {
                0 => input.forward = true,
                1 => input.back = true,
                2 => input.turn_left = true,
                3 => input.turn_right = true,
                4 => input.strafe_left = true,
                5 => input.strafe_right = true,
                6 => input.up = true,
                7 => input.joystick_yaw = 0.5,
                _ => input.joystick_pitch = -0.5,
            }
            assert!(input.resets_camera(crouch.latched()), "movement axis {axis}");
        }
    }

    #[test]
    fn held_crouch_jump_and_flight_keep_camera_reset() {
        for (on, flying, sitting, down, up) in [
            (false, false, false, true, false),
            (true, true, false, true, false),
            (true, false, true, true, false),
            (true, false, false, false, true),
        ] {
            let mut crouch = CrouchToggle::default();
            let input = MoveInput {
                down: crouch.apply(on, flying, sitting, down, up),
                up,
                ..Default::default()
            };
            assert!(input.resets_camera(crouch.latched()));
        }
    }

    #[test]
    fn a_press_crouches_until_the_next_one() {
        let mut c = CrouchToggle::default();
        assert!(c.apply(true, false, false, true, false), "pressed");
        assert!(c.apply(true, false, false, true, false), "held: no new press");
        assert!(c.apply(true, false, false, false, false), "released: still crouched");
        assert!(!c.apply(true, false, false, true, false), "second press");
        assert!(!c.apply(true, false, false, true, false), "held");
        assert!(!c.apply(true, false, false, false, false));
    }

    #[test]
    fn jumping_or_flying_lets_go_and_flight_descends_as_held() {
        let mut c = CrouchToggle::default();
        c.apply(true, false, false, true, false);
        c.apply(true, false, false, false, false);
        assert!(!c.apply(true, false, false, false, true), "jump");
        assert!(!c.apply(true, false, false, false, false));
        c.apply(true, false, false, true, false);
        c.apply(true, false, false, false, false);
        assert!(!c.apply(true, true, false, false, false), "flying");
        assert!(c.apply(true, true, false, true, false), "held in flight");
        assert!(!c.apply(true, true, false, false, false));
    }

    #[test]
    fn a_tap_while_swimming_dives_only_while_held_and_entering_water_lets_go() {
        let mut c = CrouchToggle::default();
        assert!(c.apply(true, true, false, true, false), "a tap in water dives");
        assert!(!c.apply(true, true, false, false, false), "released: no latched dive");
        // Crouched on the shore, then swimming: the latch does not follow.
        c.apply(true, false, false, true, false);
        assert!(c.apply(true, false, false, false, false));
        assert!(!c.apply(true, true, false, false, false));
        assert!(!c.apply(true, false, false, false, false), "back on land, still let go");
    }

    #[test]
    fn a_gamepads_crouch_is_not_the_keyboards() {
        let mut c = CrouchToggle::default();
        // one frame: (avatar crouches, crouch counts as the keyboard's)
        let mut frame = |on: bool, sitting: bool, key: bool, pad: bool| {
            let down = c.apply(on, false, sitting, key || pad, false);
            (down, c.keyboard_down(key, down, sitting))
        };
        // toggle off: as held
        assert_eq!(frame(false, false, false, true), (true, false));
        assert_eq!(frame(false, false, true, true), (true, true));
        assert_eq!(frame(false, false, false, true), (true, false), "key released, button still held");
        assert_eq!(frame(false, false, false, false), (false, false));
        // latched by the gamepad, let go by the key
        assert_eq!(frame(true, false, false, true), (true, false));
        assert_eq!(frame(true, false, false, false), (true, false), "button released: still crouched");
        assert_eq!(frame(true, false, true, false), (false, false));
        assert_eq!(frame(true, false, false, false), (false, false));
        // latched by the key, let go by the gamepad
        assert_eq!(frame(true, false, true, false), (true, true));
        assert_eq!(frame(true, false, false, false), (true, true));
        assert_eq!(frame(true, true, false, true), (true, false), "seated, the latch is ignored");
        assert_eq!(frame(true, true, false, false), (false, false));
        assert_eq!(frame(true, false, false, true), (false, false));
        assert_eq!(frame(true, false, false, false), (false, false));
        // the next latch of the gamepad is its own again, whatever the key
        // does before the button is released
        assert_eq!(frame(true, false, false, true), (true, false));
        assert_eq!(frame(true, false, true, true), (true, true));
        assert_eq!(frame(true, false, false, false), (true, false));
    }

    #[test]
    fn off_the_key_is_held_as_usual() {
        let mut c = CrouchToggle::default();
        assert!(c.apply(false, false, false, true, false));
        assert!(!c.apply(false, false, false, false, false));
    }
}
