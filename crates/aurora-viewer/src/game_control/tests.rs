// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llwindow/llgamecontrol.cpp
//     Copyright (C) 2023, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The engine against the LL viewer 26.5's rules (llgamecontrol.cpp,
//! sendGameControlData).

use super::actions::{self, RunLatch};
use super::device::Reading;
use super::engine::{Cursor, Engine, Frame, Packet};
use super::*;
use aurora_net::control;
use std::time::{Duration, Instant};

fn frame(now: Instant, mode: Mode, flags: u32) -> Frame {
    Frame {
        now,
        mode,
        flycam_engaged: false,
        external_flags: flags,
        external_buttons: 0,
        running: false,
        cursor: None,
    }
}

/// A gamepad of the joystick worker with these SDL readings.
fn pad(reading: Reading) -> crate::joystick::Device {
    use crate::joystick::{GamepadButton as B, GamepadStyle};
    let labels = vec![
        B::South,
        B::East,
        B::West,
        B::North,
        B::Select,
        B::Mode,
        B::Start,
        B::LeftStick,
        B::RightStick,
        B::LeftBumper,
        B::RightBumper,
        B::DpadUp,
        B::DpadDown,
        B::DpadLeft,
        B::DpadRight,
    ];
    let mut d = crate::joystick::Device::gamepad(
        "pad".into(),
        "Test pad".into(),
        6,
        [[Some(0), Some(1)], [Some(2), Some(3)]],
        [Some(4), Some(5)],
        GamepadStyle::Xbox,
        labels,
    );
    for i in 0..4 {
        d.axes[i] = if reading.axes[i] < 0 {
            f32::from(reading.axes[i]) / 32768.0
        } else {
            f32::from(reading.axes[i]) / 32767.0
        };
    }
    d.axes[4] = f32::from(reading.axes[4]) / 32767.0;
    d.axes[5] = f32::from(reading.axes[5]) / 32767.0;
    for b in 0..15 {
        d.button(b, reading.buttons & (1 << b) != 0);
    }
    d
}

fn with_pad(e: &mut Engine, s: &Settings, axes: [i16; 6], buttons: u32) {
    e.update_controllers(&[pad(Reading { axes, buttons })], s, true);
}

#[test]
fn the_first_frame_sends_at_once_even_without_a_controller() {
    let s = Settings::default();
    let mut e = Engine::default();
    let t = Instant::now();
    assert!(e.compute(&s, &frame(t, Mode::Avatar, 0)));
    let p = e.packet(t);
    assert_eq!(
        p,
        Packet {
            packet: 0,
            action_mode: 0,
            axes: vec![],
            buttons: None,
            mode_axes: vec![],
            mode_buttons: None,
        }
    );
    // the idle state is repeated after 100 ms, 400 ms, 1.6 s…
    let mut at = t;
    for wait in [100u64, 400, 1600, 6400] {
        assert!(
            !e.compute(&s, &frame(at + Duration::from_millis(wait), Mode::Avatar, 0)),
            "not yet at {wait} ms"
        );
        at += Duration::from_millis(wait) + Duration::from_micros(1);
        assert!(e.compute(&s, &frame(at, Mode::Avatar, 0)), "due after {wait} ms");
        e.packet(at);
    }
    assert_eq!(e.packet(at).packet, 5, "the packet number counts every message");
}

#[test]
fn sending_off_never_sends() {
    let s = Settings {
        send_to_server: false,
        ..Settings::default()
    };
    let mut e = Engine::default();
    assert!(!e.compute(&s, &frame(Instant::now(), Mode::Avatar, 0)));
}

#[test]
fn a_change_goes_out_within_one_region_frame_and_restarts_the_back_off() {
    let s = Settings::default();
    let mut e = Engine::default();
    let t = Instant::now();
    e.compute(&s, &frame(t, Mode::Avatar, 0));
    e.packet(t);
    // a key 10 ms later: due 22.222 ms after it, not before
    let t1 = t + Duration::from_millis(10);
    assert!(!e.compute(&s, &frame(t1, Mode::Avatar, control::AT_POS)));
    assert!(!e.compute(&s, &frame(t1 + Duration::from_millis(22), Mode::Avatar, control::AT_POS)));
    let t2 = t1 + Duration::from_micros(22_223);
    assert!(e.compute(&s, &frame(t2, Mode::Avatar, control::AT_POS)));
    e.packet(t2);
    // the back-off restarted: 100 ms again
    assert!(e.compute(&s, &frame(t2 + Duration::from_micros(100_001), Mode::Avatar, control::AT_POS)));
}

#[test]
fn a_slow_region_slows_the_messages_down() {
    let s = Settings::default();
    let mut e = Engine::default();
    e.set_server_fps(5.0);
    let t = Instant::now();
    e.compute(&s, &frame(t, Mode::Avatar, 0));
    e.packet(t);
    // first resend max(100 ms, 200 ms)
    assert!(!e.compute(&s, &frame(t + Duration::from_millis(150), Mode::Avatar, 0)));
    assert!(e.compute(&s, &frame(t + Duration::from_millis(201), Mode::Avatar, 0)));
    e.set_server_fps(0.0);
    e.set_server_fps(500.0);
}

#[test]
fn keyboard_movement_uses_the_avatar_frame_and_the_walk_or_run_deflection() {
    let s = Settings::default();
    let mut e = Engine::default();
    let t = Instant::now();
    e.compute(&s, &frame(t, Mode::Avatar, control::AT_POS | control::LEFT_NEG | control::UP_NEG));
    assert_eq!(e.state.axes, [-16383, 16383, 0, 0, -16383, 0]);
    // the movement buttons bound in this mode light too
    assert_eq!(
        e.state.buttons,
        (1 << BUTTON_DPAD_UP) | (1 << BUTTON_DPAD_RIGHT) | (1 << BUTTON_EAST)
    );
    assert_eq!(e.state.semantic_axes[..5], [-16383, 16383, 0, 0, -16383]);
    assert_eq!(
        e.state.semantic_buttons,
        (1 << BUTTON_DPAD_UP) | (1 << BUTTON_DPAD_RIGHT) | (1 << BUTTON_EAST)
    );
    let mut f = frame(t, Mode::Avatar, control::AT_POS);
    f.running = true;
    e.compute(&s, &f);
    assert_eq!(e.state.axes[1], 32767);
    // nudge bits are not translated: a tap sends nothing
    e.compute(&s, &frame(t, Mode::Avatar, control::NUDGE_AT_POS));
    assert_eq!(e.state.axes, [0; 6]);
}

#[test]
fn mouselook_turns_from_keys_and_the_controls_pad_use_the_same_packet_axis() {
    use crate::agent::{AgentState, MoveInput};

    let agent = AgentState::default();
    let settings = Settings::default();
    let mut engine = Engine::default();
    let now = Instant::now();
    for (left, amount) in [(true, 16383), (false, -16383)] {
        for mut input in [
            MoveInput {
                turn_left: left,
                turn_right: !left,
                ..Default::default()
            },
            MoveInput {
                pad_yaw: if left { 1.0 } else { -1.0 },
                ..Default::default()
            },
        ] {
            for free_turn in [false, true] {
                input.free_turn = free_turn;
                let flags = agent.control_flags(&input, true);
                engine.compute(&settings, &frame(now, Mode::Mouselook, flags));
                let packet = engine.packet(now);
                // A regular mouselook slide uses LEFTX; a free turn uses RIGHTX.
                let expected = if free_turn { vec![0, 0, amount] } else { vec![amount] };
                assert_eq!(packet.axes, expected);
                assert_eq!(packet.mode_axes, expected);
            }
        }
    }
}

#[test]
fn the_stick_and_the_keyboard_add_up_on_a_canonical_axis() {
    let s = Settings::default();
    let mut e = Engine::default();
    with_pad(&mut e, &s, [0, -20000, 0, 0, 0, 0], 0);
    e.compute(&s, &frame(Instant::now(), Mode::Avatar, control::AT_POS));
    // stick forward is negative, the W key positive
    assert_eq!(e.state.axes[1], -20000 + 16383);
    // the semantic advance: the inverted stick (+20000) plus the key, held
    // to the i16 range
    assert_eq!(e.state.semantic_axes[1], i16::MAX);
}

/// The Aurora gamepad profile moves the avatar with the same gamepad: scripts
/// get the stick once, not also as the movement keys.
#[test]
fn the_gamepad_profile_does_not_count_as_the_keyboard() {
    let s = Settings::default();
    let now = Instant::now();
    let agent = crate::agent::AgentState::default();
    let mut profile = crate::joystick::Settings::gamepad_defaults();
    profile.enabled = true;
    let mut controller = crate::joystick::Controller::default();
    controller.sample_device(Some(&pad(Reading::default())), &profile, false, false, 0.1);
    let full_right = [i16::MAX, 0, 0, 0, 0, 0];
    let device = pad(Reading {
        axes: full_right,
        buttons: 0,
    });
    let mut motion = controller.sample_device(Some(&device), &profile, false, false, 0.1);

    let keys = crate::agent::MoveInput::default();
    let mut moved = keys;
    motion.apply_avatar(&mut moved);
    assert!(moved.strafe_right, "the profile still moves the avatar");
    let mut e = Engine::default();
    with_pad(&mut e, &s, full_right, 0);
    e.compute(
        &s,
        &frame(
            now,
            Mode::Avatar,
            agent.control_flags(motion.keys_for_scripts(&keys, &moved), false),
        ),
    );
    assert_eq!(e.state.axes, full_right);
    assert_eq!(e.state.buttons, 0, "no D-pad press");

    // a key held with the stick still counts
    let held = crate::agent::MoveInput {
        forward: true,
        ..Default::default()
    };
    e.compute(
        &s,
        &frame(
            now,
            Mode::Avatar,
            agent.control_flags(motion.keys_for_scripts(&held, &moved), false),
        ),
    );
    assert_eq!(e.state.axes[..2], [i16::MAX, 16383]);

    // a 3D mouse only reaches scripts as the movement keys
    motion.gamepad = false;
    let mut e = Engine::default();
    e.compute(
        &s,
        &frame(
            now,
            Mode::Avatar,
            agent.control_flags(motion.keys_for_scripts(&keys, &moved), false),
        ),
    );
    assert_eq!(e.state.axes, [-16383, 0, 0, 0, 0, 0]);
}

#[test]
fn the_semantic_axes_follow_the_default_mapping() {
    let s = Settings::default();
    let mut e = Engine::default();
    with_pad(&mut e, &s, [-10000, -20000, 8000, 6000, 3000, 9000], 0);
    e.compute(&s, &frame(Instant::now(), Mode::Avatar, 0));
    // strafe = -LEFTX, advance = -LEFTY, turn = -RIGHTX, look = RIGHTY,
    // rise = the stronger trigger, right +
    assert_eq!(e.state.semantic_axes[..5], [10000, 20000, -8000, 6000, 9000]);
    assert_eq!(e.state.axes, [-10000, -20000, 8000, 6000, 3000, 9000]);
    let p = e.packet(Instant::now());
    assert_eq!(p.mode_axes.len(), 5);
    // D-pad and face buttons fold into the axes at full deflection
    with_pad(&mut e, &s, [0; 6], (1 << BUTTON_DPAD_LEFT) | (1 << BUTTON_SOUTH));
    e.compute(&s, &frame(Instant::now(), Mode::Avatar, 0));
    assert_eq!(e.state.semantic_axes[..5], [32767, 0, 0, 0, 32767]);
    assert_eq!(e.state.semantic_buttons, (1 << BUTTON_DPAD_LEFT) | (1 << BUTTON_SOUTH));
}

#[test]
fn a_remapped_action_keeps_its_default_bit() {
    let mut s = Settings::default();
    s.set_binding(Mode::Avatar, false, "Jump", "BUTTON_NORTH");
    let mut e = Engine::default();
    with_pad(&mut e, &s, [0; 6], 1 << BUTTON_NORTH);
    e.compute(&s, &frame(Instant::now(), Mode::Avatar, 0));
    assert_eq!(e.state.buttons, 1 << BUTTON_NORTH, "the canonical button is the pressed one");
    assert_eq!(e.state.semantic_buttons, 1 << BUTTON_SOUTH, "the semantic bit is Jump's");
    // an action with no default button sets no bit
    s.set_binding(Mode::Avatar, false, "Fly up", "BUTTON_LEFT_SHOULDER");
    with_pad(&mut e, &s, [0; 6], 1 << BUTTON_LEFT_SHOULDER);
    e.compute(&s, &frame(Instant::now(), Mode::Avatar, 0));
    assert_eq!(e.state.semantic_buttons, 0);
    assert_eq!(e.state.semantic_axes[4], 32767);
}

#[test]
fn the_flycam_takes_no_keyboard_and_packs_seven_axes() {
    let s = Settings::default();
    let mut e = Engine::default();
    with_pad(&mut e, &s, [0, 0, 0, 0, 0, 0], 1 << BUTTON_NORTH);
    let t = Instant::now();
    e.compute(&s, &frame(t, Mode::Flycam, control::AT_POS));
    assert_eq!(e.state.semantic_axes, [0, 0, 0, 0, 0, 0, 32767], "zoom in");
    assert_eq!(e.state.semantic_buttons, 1 << BUTTON_NORTH);
    let p = e.packet(t);
    assert_eq!(p.action_mode, 2);
    assert_eq!(p.mode_axes.len(), 7);
    assert_eq!(p.axes, vec![0, 16383], "the canonical axes keep the keyboard");
}

#[test]
fn the_cursor_mode_carries_the_pointer() {
    let s = Settings::default();
    let mut e = Engine::default();
    let mut f = frame(Instant::now(), Mode::Cursor, control::AT_POS);
    f.cursor = Some(Cursor {
        x: 400,
        y: 300,
        width: 800,
        height: 600,
        left: true,
        right: false,
    });
    with_pad(&mut e, &s, [5000, 0, 0, 0, 0, 0], 0);
    e.compute(&s, &f);
    assert_eq!(e.state.semantic_axes[..6], [5000, 0, 400, 300, 16384, 16384]);
    assert_eq!(
        e.state.semantic_buttons & (1 << BUTTON_LEFT_SHOULDER),
        1 << BUTTON_LEFT_SHOULDER,
        "the real click"
    );
    assert_ne!(e.state.semantic_buttons & (1 << BUTTON_DPAD_UP), 0, "the W key's movement button");
}

#[test]
fn a_mode_change_goes_out_one_region_frame_later() {
    let s = Settings::default();
    let mut e = Engine::default();
    let t = Instant::now();
    e.compute(&s, &frame(t, Mode::Avatar, 0));
    e.packet(t);
    // scheduleImmediateResend: now plus the 22.2 ms floor, before the
    // 100 ms resend
    let t1 = t + Duration::from_millis(30);
    assert!(!e.compute(&s, &frame(t1, Mode::Mouselook, 0)));
    assert!(e.compute(&s, &frame(t1 + Duration::from_millis(23), Mode::Mouselook, 0)));
}

#[test]
fn the_stick_moves_the_avatar_past_an_eighth_and_runs_past_ninety_percent() {
    let s = Settings::default();
    let mut e = Engine::default();
    let mut run = RunLatch::default();
    with_pad(&mut e, &s, [0, -4000, 0, 0, 0, 0], 0);
    e.compute(&s, &frame(Instant::now(), Mode::Avatar, 0));
    assert_eq!(actions::agent_actions(&e, &mut run).control_flags, 0);
    with_pad(&mut e, &s, [0, -31000, 12000, 0, 0, 0], 0);
    e.compute(&s, &frame(Instant::now(), Mode::Avatar, 0));
    let a = actions::agent_actions(&e, &mut run);
    assert_eq!(a.control_flags, control::AT_POS | control::YAW_NEG);
    assert!(a.running);
    assert!((a.yaw + 12000.0 / 32767.0).abs() < 1e-6);
    // the run holds down to 70 %
    with_pad(&mut e, &s, [0, -24000, 0, 0, 0, 0], 0);
    e.compute(&s, &frame(Instant::now(), Mode::Avatar, 0));
    assert!(actions::agent_actions(&e, &mut run).running);
    with_pad(&mut e, &s, [0, -20000, 0, 0, 0, 0], 0);
    e.compute(&s, &frame(Instant::now(), Mode::Avatar, 0));
    assert!(!actions::agent_actions(&e, &mut run).running);
}

#[test]
fn a_toggle_fires_once_per_press() {
    let s = Settings::default();
    let mut e = Engine::default();
    let mut run = RunLatch::default();
    let t = Instant::now();
    with_pad(&mut e, &s, [0; 6], 1 << BUTTON_START);
    e.compute(&s, &frame(t, Mode::Avatar, 0));
    assert_eq!(actions::agent_actions(&e, &mut run).misc, actions::TOGGLE_MOUSELOOK);
    e.compute(&s, &frame(t, Mode::Avatar, 0));
    assert_eq!(actions::agent_actions(&e, &mut run).misc, 0, "held, not pressed again");
}

#[test]
fn flycam_inputs_sum_axes_and_buttons() {
    let s = Settings::default();
    let mut e = Engine::default();
    with_pad(
        &mut e,
        &s,
        [-16384, 0, 0, 0, 0, 32767],
        (1 << BUTTON_SOUTH) | (1 << BUTTON_RIGHT_SHOULDER),
    );
    e.compute(&s, &frame(Instant::now(), Mode::Flycam, 0));
    let f = actions::flycam_inputs(&e, true);
    assert!((f.channels[0] - 16384.0 / 32767.0).abs() < 1e-4, "truck: inverted left x");
    assert!((f.channels[4] - 1.0).abs() < 1e-6, "boom up: right trigger");
    assert!((f.channels[6] + 1.0).abs() < 1e-6, "zoom out");
    assert_eq!(f.modifiers, actions::FLYCAM_ORBIT);
    assert_eq!(actions::flycam_inputs(&e, false), actions::FlycamInputs::default());
}

#[test]
fn an_unfocused_viewer_reads_no_controller() {
    let s = Settings::default();
    let mut e = Engine::default();
    e.update_controllers(
        &[pad(Reading {
            axes: [0, -30000, 0, 0, 0, 0],
            buttons: 1,
        })],
        &s,
        false,
    );
    e.compute(&s, &frame(Instant::now(), Mode::Avatar, 0));
    assert_eq!(e.state.axes, [0; 6]);
    assert_eq!(e.state.buttons, 0);
    assert!(e.enabled(), "still connected");
}

#[test]
fn the_active_input_is_a_button_first_then_an_axis_past_half() {
    let s = Settings::default();
    let mut e = Engine::default();
    with_pad(&mut e, &s, [0, 20000, 0, 0, 0, 0], 0);
    e.compute(&s, &frame(Instant::now(), Mode::Avatar, 0));
    assert_eq!(e.active_input(), Some(engine::ActiveInput::Axis(1, 1)));
    with_pad(&mut e, &s, [0, 20000, 0, 0, 0, 0], 1 << 3);
    e.compute(&s, &frame(Instant::now(), Mode::Avatar, 0));
    assert_eq!(e.active_input(), Some(engine::ActiveInput::Button(3)));
}

#[test]
fn settings_round_trip_and_stay_small_by_default() {
    let s = Settings::default();
    let json = serde_json::to_string(&s).expect("serialize");
    assert!(!json.contains("axes"), "the defaults are not written out: {json}");
    let mut changed = s.clone();
    changed.set_axis_invert(Mode::Flycam, "Tilt up/down", true);
    changed.flycam.speed_factor = 7.0;
    changed.sanitize();
    assert_eq!(changed.flycam.speed_factor, SPEED_FACTOR_MAX);
    let back: Settings = serde_json::from_str(&serde_json::to_string(&changed).expect("serialize")).expect("parse");
    assert_eq!(back, changed);
    assert!(back.axis_invert(Mode::Flycam, "Tilt up/down"));
    assert!(back.axis_invert(Mode::Flycam, "Pan left/right"), "the other defaults stay");
}

#[test]
fn binding_an_input_frees_it_from_the_other_actions_of_the_mode() {
    let mut s = Settings::default();
    s.bind_exclusive(Mode::Avatar, false, "Crouch", "BUTTON_SOUTH");
    let b = s.buttons(Mode::Avatar);
    assert_eq!(b["Crouch"], "BUTTON_SOUTH");
    assert_eq!(b["Jump"], BUTTON_NONE, "South drives one action");
    assert_eq!(s.buttons(Mode::Mouselook)["Jump"], "BUTTON_SOUTH", "the other modes keep theirs");
    // clearing an action frees nothing else
    s.bind_exclusive(Mode::Avatar, true, "Turn left/right", AXIS_NONE);
    let a = s.axes(Mode::Avatar);
    assert_eq!(a["Turn left/right"], AXIS_NONE);
    assert_eq!(a["Zoom +/-"], AXIS_NONE);
    assert_eq!(a["Strafe left/right"], "AXIS_LEFTX");
}

#[test]
fn restore_defaults_resets_the_mode_but_not_whether_it_is_on() {
    let mut s = Settings::default();
    s.bind_exclusive(Mode::Flycam, false, "Orbit", "BUTTON_SOUTH");
    s.bind_exclusive(Mode::Avatar, false, "Jump", "BUTTON_NORTH");
    s.flycam.speed_factor = 2.0;
    s.flycam.enabled = false;
    s.flycam_allow_roll = true;
    s.flycam_crosshair = true;
    s.flycam_hide_cursor = false;
    s.restore_mode_defaults(Mode::Flycam);
    assert_eq!(
        s.flycam,
        ModeMapping {
            enabled: false,
            ..Default::default()
        }
    );
    assert!(!s.flycam_allow_roll && !s.flycam_crosshair && s.flycam_hide_cursor);
    assert_eq!(s.buttons(Mode::Avatar)["Jump"], "BUTTON_NORTH", "the other modes keep theirs");
}

#[test]
fn every_default_binding_has_its_row_in_the_preferences() {
    // (seated, LL's list keeps the avatar's movement bindings out of sight:
    // they still drive a vehicle)
    for mode in Mode::ALL.into_iter().filter(|m| *m != Mode::Captive) {
        let axes: Vec<&str> = mappings::axis_choices(mode).iter().map(|a| a.label()).collect();
        for (label, input) in mappings::default_axes(mode) {
            assert!(input == AXIS_NONE || axes.contains(&label.as_str()), "{mode:?} axis {label}");
        }
        let buttons: Vec<&str> = mappings::button_choices(mode).iter().map(|a| a.label()).collect();
        for (label, input) in mappings::default_buttons(mode) {
            assert!(input == BUTTON_NONE || buttons.contains(&label.as_str()), "{mode:?} button {label}");
        }
    }
}

#[test]
fn cursor_up_moves_the_pointer_up_the_screen() {
    let mut s = Settings::default();
    s.bind_exclusive(Mode::Cursor, false, "Cursor up", "BUTTON_DPAD_UP");
    s.bind_exclusive(Mode::Cursor, false, "Cursor right", "BUTTON_DPAD_RIGHT");
    let mut e = Engine::default();
    let mut run = RunLatch::default();
    with_pad(&mut e, &s, [0; 6], (1 << BUTTON_DPAD_UP) | (1 << BUTTON_DPAD_RIGHT));
    e.compute(&s, &frame(Instant::now(), Mode::Cursor, 0));
    let a = actions::agent_actions(&e, &mut run);
    assert_eq!((a.mouse_dx, a.mouse_dy), (1.0, -1.0), "screen y grows downwards");
    assert_eq!(a.control_flags, 0, "the D-pad no longer walks");
}

#[test]
fn only_a_stick_updates_the_run() {
    let s = Settings::default();
    let mut e = Engine::default();
    let mut run = RunLatch::default();
    with_pad(&mut e, &s, [0; 6], 1 << BUTTON_DPAD_UP);
    e.compute(&s, &frame(Instant::now(), Mode::Avatar, 0));
    assert!(!actions::agent_actions(&e, &mut run).analog_movement, "a D-pad walk");
    with_pad(&mut e, &s, [0, -20000, 0, 0, 0, 0], 0);
    e.compute(&s, &frame(Instant::now(), Mode::Avatar, 0));
    assert!(actions::agent_actions(&e, &mut run).analog_movement);
}

/// What the controller does to the view in a second and the pitch flags the
/// region gets, through the agent's own update.
fn looked(e: &Engine) -> (f32, u32) {
    let mut i = crate::agent::MoveInput::default();
    actions::agent_actions(e, &mut RunLatch::default()).turn_view(&mut i, 1.0, 1.0);
    let mut agent = crate::agent::AgentState::default();
    agent.update(&i, true, 0.1, 3.0);
    (
        agent.pitch,
        agent.control_flags(&i, true) & (control::PITCH_POS | control::PITCH_NEG),
    )
}

/// LLAgent::propagate gives the stick's value to LLAgent::pitch, where a
/// positive angle turns the view down: the right stick pushed up looks up,
/// and the region hears PITCH_NEG.
#[test]
fn the_right_stick_pushed_up_looks_up() {
    let mut s = Settings::default();
    let mut e = Engine::default();
    let t = Instant::now();
    let mut look = |s: &Settings, mode: Mode, y: i16| {
        with_pad(&mut e, s, [0, 0, 0, y, 0, 0], 0);
        e.compute(s, &frame(t, mode, 0));
        looked(&e)
    };
    for mode in [Mode::Avatar, Mode::Mouselook, Mode::Captive, Mode::Cursor] {
        let (up, flags) = look(&s, mode, -32768);
        assert!(up > 0.1, "{mode:?}: {up}");
        assert_eq!(flags, control::PITCH_NEG, "{mode:?}: up");
        let (down, flags) = look(&s, mode, 32767);
        assert!(down < -0.1, "{mode:?}: {down}");
        assert_eq!(flags, control::PITCH_POS, "{mode:?}: down");
        let (half, _) = look(&s, mode, -16384);
        assert!((0.4 * up..0.6 * up).contains(&half), "{mode:?}: half as fast, {half}");
        assert_eq!(look(&s, mode, 0), (0.0, 0), "{mode:?}: at rest");
    }
    // "Invert" next to Look up/down turns it round
    s.set_axis_invert(Mode::Mouselook, "Look up/down", true);
    assert!(look(&s, Mode::Mouselook, -32768).0 < -0.1, "inverted: up looks down");
}

/// The buttons look where their names say, and against each other or the
/// stick they cancel out.
#[test]
fn the_look_buttons_look_where_they_say() {
    let mut s = Settings::default();
    s.bind_exclusive(Mode::Mouselook, false, "Look up", "BUTTON_SOUTH");
    s.bind_exclusive(Mode::Mouselook, false, "Look down", "BUTTON_EAST");
    let mut e = Engine::default();
    let t = Instant::now();
    let mut look = |buttons: u32, y: i16| {
        with_pad(&mut e, &s, [0, 0, 0, y, 0, 0], buttons);
        e.compute(&s, &frame(t, Mode::Mouselook, 0));
        looked(&e).0
    };
    assert!(look(1, 0) > 0.1, "Look up");
    assert!(look(2, 0) < -0.1, "Look down");
    assert_eq!(look(3, 0), 0.0, "both");
    assert!(look(1, -32768) > 0.1, "Look up and the stick up");
    assert_eq!(look(1, 32767), 0.0, "Look up against the stick down");
}
