// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llagent.cpp, newview/llagent.h, newview/llviewerinput.cpp,
//   newview/llviewerinput.h, newview/llviewermessage.cpp,
//   newview/llviewermessage.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Controls taken by scripts (llTakeControls): port of
//! LLAgent::processScriptControlChange and leftButtonGrabbed
//! (indra/newview/llagent.cpp, originally LGPL 2.1).
//!
//! The simulator says, in ScriptControlChange, which control bits a script
//! takes or releases, and whether it passes them on to the avatar. The
//! viewer keeps one count per bit and per kind: several scripts can take
//! the same control, and a release only lowers the count, never below
//! zero. The counts last as long as the session (the Legacy Viewer never
//! clears them either).
//!
//! Two kinds of question are asked of the counts, as in the Legacy Viewer:
//! `any` and `left_button_grabbed` (anyControlGrabbed, leftButtonGrabbed)
//! count both kinds, while `is_grabbed`, `forward_grabbed`, `backward_grabbed`,
//! `rotate_grabbed`, `up_grabbed` and `down_grabbed` (isControlGrabbed and the
//! others) count only the controls taken outright: a script that passes its
//! controls on to the avatar does not grab them.

use crate::control;

/// The 32 control bits (TOTAL_CONTROLS).
const BITS: usize = 32;
/// CONTROL_UP's bit.
const UP_BIT: usize = control::UP_POS.trailing_zeros() as usize;
/// The controls Aurora's bridge takes, all at once (bridge.lsl CONTROLS:
/// CONTROL_FWD, BACK, LEFT, RIGHT, UP, DOWN), as the simulator reports them
/// in ScriptControlChange: each horizontal LSL control comes with its nudge
/// flag (FWD = AT_POS | NUDGE_AT_POS…), Up and Down without one. Seen on the
/// grid on 2026-12-03 as 0x78003f, for the pass-on hold and the capture alike.
const BRIDGE_CONTROLS: u32 = control::AT_POS
    | control::AT_NEG
    | control::LEFT_POS
    | control::LEFT_NEG
    | control::UP_POS
    | control::UP_NEG
    | control::NUDGE_AT_POS
    | control::NUDGE_AT_NEG
    | control::NUDGE_LEFT_POS
    | control::NUDGE_LEFT_NEG;

/// How many scripts hold each control bit, taken outright or passed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptControls {
    taken: [u16; BITS],
    passed_on: [u16; BITS],
    /// The viewer asks its own bridge to take the movement controls
    /// outright (its capture modes, set by the app each frame).
    own_capture: bool,
    /// What the outright holders of Up are known to be since the capture
    /// was asked (`OwnUp`).
    own_up: OwnUp,
}

/// Whether the one outright holder of Up can only be the bridge's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OwnUp {
    /// The capture was asked with no outright holder of Up, and nothing
    /// about Up has been counted since.
    Awaited,
    /// Then exactly one outright take, of exactly the bridge's controls.
    Counted,
    /// Anything else: no capture asked, a holder already there when it was
    /// asked, another take or a release of Up since. Every holder is a
    /// script's until the capture is asked again.
    Unknown,
    /// Advanced › Release Keys cleared the holds. Do not infer ownership
    /// until the capture request has been reversed and asked again.
    ReleaseKeys,
}

impl Default for ScriptControls {
    fn default() -> Self {
        ScriptControls {
            taken: [0; BITS],
            passed_on: [0; BITS],
            own_capture: false,
            own_up: OwnUp::Unknown,
        }
    }
}

impl ScriptControls {
    /// One block of ScriptControlChange: `take` adds a holder to every bit
    /// of `controls`, a release removes one.
    pub fn apply(&mut self, take: bool, controls: u32, pass_on: bool) {
        let counts = if pass_on { &mut self.passed_on } else { &mut self.taken };
        for (bit, count) in counts.iter_mut().enumerate() {
            if controls & (1 << bit) == 0 {
                continue;
            }
            *count = if take { count.saturating_add(1) } else { count.saturating_sub(1) };
        }
        if self.own_up == OwnUp::ReleaseKeys {
            return;
        }
        if !take && (controls == u32::MAX || controls == i32::MAX as u32) {
            self.own_up = OwnUp::ReleaseKeys;
            return;
        }
        // The simulator does not say which script a block is from: the one
        // outright holder of Up is the bridge's only when nobody held Up as
        // the capture was asked and the single take since is exactly the
        // bridge's controls. A second take or any release of Up leaves every
        // holder a script's until the capture is asked again.
        if !pass_on && controls & control::UP_POS != 0 {
            self.own_up = match self.own_up {
                OwnUp::Awaited if take && controls == BRIDGE_CONTROLS => OwnUp::Counted,
                // A release that leaves nobody holding Up during the capture
                // (the bridge's watchdog letting go, then taking again once
                // its commands resume) starts over as when it was asked.
                _ if !take && self.own_capture && self.taken[UP_BIT] == 0 => OwnUp::Awaited,
                _ => OwnUp::Unknown,
            };
        }
    }

    /// Whether the viewer asks its own bridge to take the movement controls
    /// outright (bridge.lsl syncControls, its capture modes). Set before the
    /// simulator's ScriptControlChange for that capture can arrive: the
    /// count of Up holders at that moment is the other scripts'.
    pub fn set_own_capture(&mut self, requested: bool) {
        // Only the simulator's messages change what is known of the holders:
        // a request that ends and starts again before the bridge let go (it
        // drops a superseded release by its sequence number) keeps the
        // bridge's counted hold. Without a request nothing more is awaited.
        if requested && !self.own_capture && self.own_up != OwnUp::Counted {
            self.own_up = if self.taken[UP_BIT] == 0 { OwnUp::Awaited } else { OwnUp::Unknown };
        } else if !requested && matches!(self.own_up, OwnUp::Awaited | OwnUp::ReleaseKeys) {
            self.own_up = OwnUp::Unknown;
        }
        self.own_capture = requested;
    }

    fn held(&self, flag: u32) -> bool {
        let bit = flag.trailing_zeros() as usize;
        bit < BITS && (self.taken[bit] > 0 || self.passed_on[bit] > 0)
    }

    /// Whether a script wants the left button (leftButtonGrabbed): its
    /// mouselook bit in mouselook, the plain one otherwise.
    pub fn left_button_grabbed(&self, mouselook: bool) -> bool {
        self.held(if mouselook {
            control::ML_LBUTTON_DOWN
        } else {
            control::LBUTTON_DOWN
        })
    }

    /// Whether a script took CONTROL_UP without passing it on (upGrabbed).
    /// Automatic fly must not start while this is true (agent_jump).
    pub fn up_grabbed(&self) -> bool {
        self.taken_only(control::UP_POS)
    }

    /// `up_grabbed` without the bridge's own outright hold of Up: only when
    /// the caller confirms the bridge's capture (`bridge_holds`) and the one
    /// holder counted can only be the bridge's (`OwnUp::Counted`). In any
    /// other case every holder is a script's.
    pub fn up_grabbed_by_scripts(&self, bridge_holds: bool) -> bool {
        let own = bridge_holds && self.own_up == OwnUp::Counted && self.taken[UP_BIT] == 1;
        self.taken[UP_BIT] > u16::from(own)
    }

    /// A control bit taken outright (`pass_on` false), ignoring pass-on holds.
    fn taken_only(&self, flag: u32) -> bool {
        let bit = flag.trailing_zeros() as usize;
        bit < BITS && self.taken[bit] > 0
    }

    /// Whether any script holds a control (anyControlGrabbed).
    pub fn any(&self) -> bool {
        self.taken.iter().chain(self.passed_on.iter()).any(|&n| n > 0)
    }

    /// Whether a script took a specific control bit without passing it on
    /// (isControlGrabbed reads only mControlsTakenCount: a pass-on hold does
    /// not count, unlike in `any` and `left_button_grabbed`).
    pub fn is_grabbed(&self, flag: u32) -> bool {
        self.taken_only(flag)
    }

    /// Whether a script took the forward control without passing it on
    /// (forwardGrabbed, mControlsTakenCount only).
    pub fn forward_grabbed(&self) -> bool {
        self.taken_only(control::AT_POS)
    }

    /// Whether a script took the backward control without passing it on
    /// (backwardGrabbed, mControlsTakenCount only).
    pub fn backward_grabbed(&self) -> bool {
        self.taken_only(control::AT_NEG)
    }

    /// Whether a script took yaw left or right without passing it on
    /// (rotateGrabbed, mControlsTakenCount only).
    pub fn rotate_grabbed(&self) -> bool {
        self.taken_only(control::YAW_POS) || self.taken_only(control::YAW_NEG)
    }

    /// Whether a script took the down/crouch control without passing it on
    /// (downGrabbed, mControlsTakenCount only).
    pub fn down_grabbed(&self) -> bool {
        self.taken_only(control::UP_NEG)
    }
}

/// The left-button bits as `send_agent_update` sends them: while Alt or
/// Ctrl is held a press reads as a release, so that moving the camera with
/// Alt never fires a script.
pub fn mask_left_button(flags: u32, alt_or_ctrl: bool) -> u32 {
    if !alt_or_ctrl {
        return flags;
    }
    (flags & !(control::LBUTTON_DOWN | control::ML_LBUTTON_DOWN)) | control::LBUTTON_UP | control::ML_LBUTTON_UP
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_follow_takes_and_releases_per_kind() {
        let mut c = ScriptControls::default();
        assert!(!c.left_button_grabbed(true));
        // a weapon takes the mouselook button, passed on to the avatar
        c.apply(true, control::ML_LBUTTON_DOWN | control::ML_LBUTTON_UP, true);
        assert!(c.left_button_grabbed(true));
        assert!(!c.left_button_grabbed(false));
        // a second script takes it outright
        c.apply(true, control::ML_LBUTTON_DOWN, false);
        // the first one releases: the second still holds it
        c.apply(false, control::ML_LBUTTON_DOWN | control::ML_LBUTTON_UP, true);
        assert!(c.left_button_grabbed(true));
        c.apply(false, control::ML_LBUTTON_DOWN, false);
        assert!(!c.left_button_grabbed(true));
        assert!(!c.any());
    }

    #[test]
    fn a_release_never_goes_below_zero() {
        let mut c = ScriptControls::default();
        c.apply(false, control::LBUTTON_DOWN, false);
        c.apply(false, control::LBUTTON_DOWN, false);
        c.apply(true, control::LBUTTON_DOWN, false);
        assert!(c.left_button_grabbed(false));
        assert!(!c.left_button_grabbed(true));
    }

    #[test]
    fn the_button_bits_are_the_legacy_viewers() {
        assert_eq!(control::LBUTTON_DOWN, 0x1000_0000);
        assert_eq!(control::LBUTTON_UP, 0x2000_0000);
        assert_eq!(control::ML_LBUTTON_DOWN, 0x4000_0000);
        assert_eq!(control::ML_LBUTTON_UP, 0x8000_0000);
    }

    #[test]
    fn alt_or_ctrl_turns_presses_into_releases() {
        let pressed = control::AT_POS | control::ML_LBUTTON_DOWN;
        assert_eq!(mask_left_button(pressed, false), pressed);
        assert_eq!(
            mask_left_button(pressed, true),
            control::AT_POS | control::LBUTTON_UP | control::ML_LBUTTON_UP
        );
        // held without a click: the release bits go out all the same
        assert_eq!(
            mask_left_button(control::AT_POS, true),
            control::AT_POS | control::LBUTTON_UP | control::ML_LBUTTON_UP
        );
    }

    /// Every movement query with the control it reads: the Legacy Viewer's
    /// forwardGrabbed & co read mControlsTakenCount alone.
    fn movement_queries() -> [(&'static str, u32, fn(&ScriptControls) -> bool); 6] {
        [
            ("forward", control::AT_POS, ScriptControls::forward_grabbed),
            ("backward", control::AT_NEG, ScriptControls::backward_grabbed),
            ("rotate (yaw left)", control::YAW_POS, ScriptControls::rotate_grabbed),
            ("rotate (yaw right)", control::YAW_NEG, ScriptControls::rotate_grabbed),
            ("up", control::UP_POS, ScriptControls::up_grabbed),
            ("down", control::UP_NEG, ScriptControls::down_grabbed),
        ]
    }

    #[test]
    fn movement_controls_grabbed_detection() {
        let mut c = ScriptControls::default();
        for (name, flag, grabbed) in movement_queries() {
            assert!(!grabbed(&c), "{name}: nothing taken");
            assert!(!c.is_grabbed(flag), "{name}: nothing taken (is_grabbed)");
        }

        // A vehicle script takes forward and yaw controls outright
        c.apply(true, control::AT_POS | control::YAW_POS, false);
        assert!(c.forward_grabbed());
        assert!(c.rotate_grabbed());
        assert!(!c.backward_grabbed());
        assert!(!c.up_grabbed());
        assert!(!c.down_grabbed());

        // Release forward: yaw stays grabbed
        c.apply(false, control::AT_POS, false);
        assert!(!c.forward_grabbed());
        assert!(c.rotate_grabbed());
    }

    #[test]
    fn a_pass_on_hold_does_not_grab_a_movement_control() {
        for (name, flag, grabbed) in movement_queries() {
            let mut c = ScriptControls::default();

            // taken with pass_on TRUE (a HUD that only listens): not grabbed,
            // so the camera keys keep their meaning
            c.apply(true, flag, true);
            assert!(!grabbed(&c), "{name}: passed on only");
            assert!(!c.is_grabbed(flag), "{name}: passed on only (is_grabbed)");

            // the two kinds are still held for the questions that count both
            assert!(c.any(), "{name}: a pass-on hold still counts for any");

            // taken outright as well: grabbed
            c.apply(true, flag, false);
            assert!(grabbed(&c), "{name}: taken outright");
            assert!(c.is_grabbed(flag), "{name}: taken outright (is_grabbed)");

            // released outright: the pass-on hold alone does not grab it
            c.apply(false, flag, false);
            assert!(!grabbed(&c), "{name}: outright hold released, pass-on hold left");
            assert!(!c.is_grabbed(flag), "{name}: outright hold released (is_grabbed)");

            c.apply(false, flag, true);
            assert!(!grabbed(&c), "{name}: everything released");
            assert!(!c.any(), "{name}: everything released (any)");
        }
    }

    #[test]
    fn a_pass_on_hold_still_counts_for_the_left_button_and_any() {
        // leftButtonGrabbed and anyControlGrabbed count both kinds
        let mut c = ScriptControls::default();
        c.apply(true, control::LBUTTON_DOWN, true);
        assert!(c.left_button_grabbed(false));
        assert!(c.any());
        // ... while the movement queries and isControlGrabbed do not
        assert!(!c.is_grabbed(control::LBUTTON_DOWN));
    }

    #[test]
    fn one_grabbed_movement_control_leaves_the_others_free() {
        for (name, flag, _) in movement_queries() {
            let mut c = ScriptControls::default();
            c.apply(true, flag, false);
            for (other, other_flag, grabbed) in movement_queries() {
                let same_query = other_flag == flag || (name.starts_with("rotate") && other.starts_with("rotate"));
                assert_eq!(grabbed(&c), same_query, "{name} taken, {other} asked");
            }
        }
    }

    #[test]
    fn up_grabbed_only_counts_pass_on_false() {
        let mut c = ScriptControls::default();
        assert!(!c.up_grabbed());
        c.apply(true, control::UP_POS, true);
        assert!(!c.up_grabbed(), "pass_on still lets automatic fly");
        c.apply(true, control::UP_POS, false);
        assert!(c.up_grabbed());
        c.apply(false, control::UP_POS, false);
        assert!(!c.up_grabbed());
    }

    /// The bridge's capture, as bridge.lsl takes it.
    const BRIDGE: u32 = BRIDGE_CONTROLS;
    /// Another script's outright hold of Up (a vehicle's controls).
    const VEHICLE: u32 = control::AT_POS | control::AT_NEG | control::UP_POS | control::UP_NEG | control::YAW_POS | control::YAW_NEG;

    /// The simulator's mask for the bridge's controls, as logged on the grid
    /// (2026-12-03): the capture arrives as one message that releases the
    /// pass-on hold and takes the same mask outright.
    #[test]
    fn the_bridge_s_capture_as_the_simulator_sends_it_is_recognised() {
        assert_eq!(BRIDGE, 0x0078_003f);
        let mut c = ScriptControls::default();
        c.apply(true, 0x0078_003f, true); // the bridge's hold at attach
        assert!(!c.up_grabbed());
        c.set_own_capture(true);
        c.apply(false, 0x0078_003f, true);
        c.apply(true, 0x0078_003f, false);
        assert!(c.up_grabbed(), "the Second Life viewer's upGrabbed sees it");
        assert!(!c.up_grabbed_by_scripts(true), "but it is the bridge's own");
        // the capture ends the same way back
        c.set_own_capture(false);
        c.apply(false, 0x0078_003f, false);
        c.apply(true, 0x0078_003f, true);
        assert!(!c.up_grabbed() && !c.up_grabbed_by_scripts(true));
    }

    /// The bridge's watchdog lets go during a capture and takes again: once
    /// nobody holds Up, its next take is recognised as at the start, and a
    /// script's take in between is not (#3827).
    #[test]
    fn a_capture_taken_again_after_a_release_to_nobody_is_recognised() {
        let mut c = ScriptControls::default();
        c.set_own_capture(true);
        c.apply(true, BRIDGE, false);
        assert!(!c.up_grabbed_by_scripts(true));
        c.apply(false, BRIDGE, false); // the watchdog lets go
        assert!(!c.up_grabbed());
        c.set_own_capture(true); // still asked, every frame
        c.apply(true, BRIDGE, false); // and takes again
        assert!(c.up_grabbed() && !c.up_grabbed_by_scripts(true), "the bridge's own again");
        // a vehicle's take after a release to nobody is a script's
        c.apply(false, BRIDGE, false);
        c.apply(true, VEHICLE, false);
        assert!(c.up_grabbed_by_scripts(true));
        // and a release that leaves a holder keeps every holder a script's
        let mut c = ScriptControls::default();
        c.set_own_capture(true);
        c.apply(true, BRIDGE, false);
        c.apply(true, VEHICLE, false);
        c.apply(false, BRIDGE, false);
        assert!(c.up_grabbed_by_scripts(true), "the vehicle still holds Up");
        c.apply(true, BRIDGE, false);
        assert!(c.up_grabbed_by_scripts(true));
    }

    /// The request ends and starts again before the bridge lets go (it drops
    /// the superseded release): the bridge's counted hold stays its own.
    /// Only a control change from the simulator makes it a script's (#3827).
    #[test]
    fn a_request_toggled_before_the_bridge_lets_go_keeps_its_hold() {
        let mut c = ScriptControls::default();
        c.set_own_capture(true);
        c.apply(true, BRIDGE, false);
        c.set_own_capture(false);
        assert!(
            c.up_grabbed_by_scripts(false),
            "no capture confirmed: the Second Life viewer's upGrabbed"
        );
        c.set_own_capture(true);
        assert!(!c.up_grabbed_by_scripts(true), "still the bridge's own");
        // a script's take meanwhile makes every holder a script's
        c.apply(true, VEHICLE, false);
        assert!(c.up_grabbed_by_scripts(true));
        // a take while nothing is asked is never awaited
        let mut c = ScriptControls::default();
        c.set_own_capture(true);
        c.set_own_capture(false);
        c.apply(true, BRIDGE, false);
        c.set_own_capture(true);
        assert!(c.up_grabbed_by_scripts(true), "taken before the request: a script's");
    }

    /// The bridge's take alone: its hold is left out while its capture is
    /// confirmed, and only then.
    #[test]
    fn the_bridge_s_take_alone_is_left_out() {
        let mut c = ScriptControls::default();
        assert!(!c.up_grabbed_by_scripts(true) && !c.up_grabbed_by_scripts(false));
        c.set_own_capture(true);
        assert!(!c.up_grabbed_by_scripts(true), "nobody holds Up yet");
        c.apply(true, BRIDGE, false);
        assert!(c.up_grabbed() && c.up_grabbed_by_scripts(false), "capture not confirmed");
        assert!(!c.up_grabbed_by_scripts(true), "the bridge's own hold");
        c.set_own_capture(true); // asked again on the next frame: no change
        assert!(!c.up_grabbed_by_scripts(true));
        // a pass-on holder never counts
        c.apply(true, control::UP_POS, true);
        assert!(!c.up_grabbed_by_scripts(true));
        // the capture ends and the bridge lets go
        c.set_own_capture(false);
        c.apply(false, BRIDGE, false);
        assert!(!c.up_grabbed());
        c.apply(true, VEHICLE, false);
        assert!(c.up_grabbed_by_scripts(true), "a later script's hold is not the bridge's");
    }

    /// A script already holding Up when the capture is asked blocks for the
    /// whole capture, whatever arrives after.
    #[test]
    fn a_script_holding_up_before_the_capture_keeps_blocking() {
        for bridge_shaped in [VEHICLE, BRIDGE] {
            let mut c = ScriptControls::default();
            c.apply(true, bridge_shaped, false);
            c.set_own_capture(true);
            assert!(c.up_grabbed_by_scripts(true), "ack before the bridge's take");
            c.apply(true, BRIDGE, false);
            assert!(c.up_grabbed_by_scripts(true), "after the bridge's take");
            // that script lets go: still unknown until the capture is asked again
            c.apply(false, bridge_shaped, false);
            assert!(c.up_grabbed_by_scripts(true));
            c.set_own_capture(false);
            c.apply(false, BRIDGE, false);
            c.set_own_capture(true);
            c.apply(true, BRIDGE, false);
            assert!(!c.up_grabbed_by_scripts(true), "a fresh capture with the bridge alone");
        }
    }

    /// Another script's take during the capture, before the bridge's own,
    /// with the acknowledgement already in: blocked at every step.
    #[test]
    fn another_take_before_the_bridge_s_take_blocks_at_every_step() {
        let mut c = ScriptControls::default();
        c.set_own_capture(true);
        c.apply(true, VEHICLE, false);
        assert!(c.up_grabbed_by_scripts(true), "the other take, the bridge's still on its way");
        c.apply(true, BRIDGE, false);
        assert!(c.up_grabbed_by_scripts(true), "both counted");
        c.apply(false, VEHICLE, false);
        assert!(c.up_grabbed_by_scripts(true), "a release during the capture is not attributed");
    }

    /// The acknowledgement before both takes: nobody holds Up (nothing to
    /// block), then each take is checked as it comes.
    #[test]
    fn an_acknowledgement_before_both_takes() {
        for (first, second) in [(BRIDGE, VEHICLE), (VEHICLE, BRIDGE)] {
            let mut c = ScriptControls::default();
            c.set_own_capture(true);
            assert!(!c.up_grabbed_by_scripts(true));
            c.apply(true, first, false);
            assert_eq!(c.up_grabbed_by_scripts(true), first != BRIDGE, "{first:#x} first");
            c.apply(true, second, false);
            assert!(c.up_grabbed_by_scripts(true), "two holders");
        }
    }

    /// The bridge's take never arrives: another script's take is never
    /// taken for it, and a bridge-shaped take that is not the bridge's is
    /// unmasked as soon as the bridge's own arrives.
    #[test]
    fn a_missing_bridge_take_never_frees_another_script_s_hold() {
        let mut c = ScriptControls::default();
        c.set_own_capture(true);
        c.apply(true, VEHICLE, false);
        assert!(c.up_grabbed_by_scripts(true));
        c.apply(true, control::UP_POS, false);
        assert!(c.up_grabbed_by_scripts(true));
        // the one ambiguity left: a script taking exactly the bridge's
        // controls before the bridge's own take arrives
        let mut c = ScriptControls::default();
        c.set_own_capture(true);
        c.apply(true, BRIDGE, false);
        c.apply(true, BRIDGE, false);
        assert!(c.up_grabbed_by_scripts(true), "the second take unmasks it");
    }

    /// Advanced › Release Keys does not let a later script-shaped take be
    /// mistaken for the bridge's. A fresh request is needed after the request
    /// has been reversed.
    #[test]
    fn release_keys_keeps_ownership_unknown_until_the_request_is_reversed() {
        for release in [i32::MAX as u32, u32::MAX] {
            let mut c = ScriptControls::default();
            c.set_own_capture(true);
            c.apply(true, BRIDGE, false);
            assert!(!c.up_grabbed_by_scripts(true));
            c.apply(false, release, false);
            c.apply(false, release, true);
            c.apply(true, BRIDGE, false);
            assert!(c.up_grabbed_by_scripts(true), "Release Keys leaves the next hold a script's");
            c.set_own_capture(true);
            c.apply(false, BRIDGE, false);
            c.apply(true, BRIDGE, false);
            assert!(c.up_grabbed_by_scripts(true), "still unknown while the request stays asked");
            c.set_own_capture(false);
            c.apply(false, BRIDGE, false);
            c.set_own_capture(true);
            c.apply(true, BRIDGE, false);
            assert!(!c.up_grabbed_by_scripts(true), "a fresh capture starts clean");
        }
    }
}
