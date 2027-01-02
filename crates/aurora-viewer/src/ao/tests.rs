// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/ao.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2011, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//   newview/aoengine.cpp, newview/aoengine.h, newview/aoset.cpp
//     Copyright (C) 2011, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//   newview/llinventorybridge.cpp, newview/llvoavatar.cpp,
//   newview/llvoavatar.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

use super::*;
use crate::world::{PlayingAnimation, inventory::Inventory};
use runtime::{Frame, Runtime};
use std::time::{Duration, Instant};

pub(super) fn fixture() -> (Inventory, Set) {
    let mut inv = Inventory::default();
    let id = demo::seed(&mut inv, Uuid::from_u128(1));
    let mut catalog = inventory::Catalog::default();
    catalog.refresh(&mut inv);
    let set = catalog.selected(id).expect("demo AO set").clone();
    (inv, set)
}
pub(super) fn frame(raw: &[PlayingAnimation]) -> Frame<'_> {
    Frame {
        raw,
        moving: false,
        run_hold: None,
        swim_hold: None,
        water_walk_hold: None,
        anchor_hold: None,
        swim_outro: false,
        native_running: false,
        enabled: true,
        mouselook: false,
        on_object: false,
        seat_animations: false,
        underwater: false,
        region: Some(1),
    }
}
pub(super) fn signal(state: State, now: Instant) -> PlayingAnimation {
    PlayingAnimation::from_signal(state.motion(), 1, now, None)
}
pub(super) fn step(set: &Set, state: State, index: usize) -> Uuid {
    set.states[&state].steps[index].members[0].asset
}

#[test]
fn movement_defaults_stay_running_on_region_except_for_special_pose_owners() {
    let now = Instant::now();
    let movement = [
        State::Walking,
        State::Running,
        State::Crouching,
        State::CrouchWalk,
        State::Falling,
        State::FlyingDown,
        State::FlyingUp,
        State::Flying,
        State::FlyingSlow,
        State::Hovering,
        State::TurningLeft,
        State::TurningRight,
    ];
    let raw = [];
    let ordinary = frame(&raw);
    for state in movement {
        assert!(!runtime::stop_region_signal(state, &ordinary), "{state:?}");
    }
    for state in [State::Standing, State::Sitting, State::GroundSit, State::Jumping] {
        assert!(runtime::stop_region_signal(state, &ordinary), "{state:?}");
    }

    // Each special hold decides for itself: the water and anchor holds own
    // the whole pose, the run hold only the fall it bridges, and the native
    // running hand-off nothing.
    let hold = signal(State::Walking, now);
    let mut swim = frame(&raw);
    swim.swim_hold = Some((State::SwimmingForward, hold));
    let mut water_walk = frame(&raw);
    water_walk.water_walk_hold = Some((State::Walking, hold));
    let mut outro = frame(&raw);
    outro.swim_outro = true;
    let mut anchor = frame(&raw);
    anchor.anchor_hold = Some(hold);
    for special in [&swim, &water_walk, &outro, &anchor] {
        for state in movement {
            assert!(runtime::stop_region_signal(state, special), "{state:?}");
        }
    }
    let mut run = frame(&raw);
    run.run_hold = Some(signal(State::Running, now));
    run.native_running = true;
    for state in movement {
        assert_eq!(runtime::stop_region_signal(state, &run), state == State::Falling, "{state:?}");
    }
    let mut native = frame(&raw);
    native.native_running = true;
    for state in movement {
        assert!(!runtime::stop_region_signal(state, &native), "{state:?}");
    }
}

#[test]
fn ao_choices_survive_settings_restart_reordering_groups_tracks_and_inactive_states() {
    let (_, mut set) = fixture();
    let config = set.states.get_mut(&State::Standing).expect("standing");
    config.cycle = Cycle::default();
    config.steps[1].group = true;
    let member = config.steps[0].members[0].clone();
    config.steps[1].members.push(member);
    let track_id = Uuid::new_v4();
    config.tracks.push(Track {
        id: track_id,
        name: "Independent".into(),
        cycle: Cycle::default(),
        members: config.steps.iter().map(|s| s.members[0].clone()).collect(),
    });
    let standing_folder = config.folder;
    let group = config.steps[1].id;
    let track_link = config.tracks[0].members[1].link;
    let walking = set.states.get_mut(&State::Walking).expect("walking");
    let mut extra = walking.steps[0].clone();
    extra.id = Uuid::new_v4();
    walking.steps.push(extra);
    let walking_folder = walking.folder;
    let walk = walking.steps[1].id;
    let now = Instant::now();
    let raw = [signal(State::Standing, now)];
    let mut runtime = Runtime::default();
    runtime.update(Some(&set), frame(&raw), now, |_| true, |_| 0);
    runtime.choose(State::Standing, standing_folder, 1);
    runtime.choose(State::Standing, track_id, 1);
    runtime.choose(State::Walking, walking_folder, 1);
    let account_id = Uuid::new_v4();
    let mut settings = crate::settings::Settings::default();
    settings.ao.accounts.insert(
        account_id,
        Account {
            enabled: true,
            selected: set.id,
            mini_open: true,
            animations: runtime.take_choices(Some(&set)).expect("new selection"),
            set_order: Vec::new(),
        },
    );
    assert!(
        runtime.take_choices(Some(&set)).is_none(),
        "unchanged frames never queue another save"
    );
    settings.ao.preview_hidden = true;
    let saved = serde_json::to_string(&settings).expect("settings");
    let restored: crate::settings::Settings = serde_json::from_str(&saved).expect("restart");
    assert!(restored.ao.preview_hidden, "the hidden preview survives a restart");
    let older: Settings = serde_json::from_str(r#"{"accounts":{}}"#).expect("a file without the choice");
    assert!(!older.preview_hidden, "the preview is shown until it is hidden");
    let account = &restored.ao.accounts[&account_id];
    assert_eq!(account.animations[&standing_folder], group);
    assert_eq!(account.animations[&track_id], track_link);
    assert_eq!(account.animations[&walking_folder], walk);
    assert!(account.mini_open, "the mini window preference survives a restart");
    let standing = set.states.get_mut(&State::Standing).expect("standing");
    standing.steps.swap(0, 1);
    standing.tracks[0].members.swap(0, 1);
    let mut runtime = Runtime::with_choices(account.animations.clone());
    let (pose, _) = runtime.update(Some(&set), frame(&raw), now, |_| true, |_| 0);
    assert_eq!(runtime.index(State::Standing, standing_folder), 0, "group restored by identity");
    assert_eq!(runtime.index(State::Standing, track_id), 0, "track restored by link");
    assert_eq!(runtime.index(State::Walking, walking_folder), 1, "inactive choice restored too");
    for animation in &set.states[&State::Standing].steps[0].members {
        assert!(pose.iter().any(|a| a.id == animation.asset), "whole group still plays");
    }
}

#[test]
fn ao_saved_choice_is_used_before_cycling_and_survives_set_switches_and_loading() {
    let (_, mut set) = fixture();
    let state = State::Standing;
    let config = set.states.get_mut(&state).expect("standing");
    config.cycle = Cycle {
        cycle: true,
        random: false,
        seconds: 5.0,
    };
    let folder = config.folder;
    let chosen = config.steps[0].id;
    let mut runtime = Runtime::with_choices(HashMap::from([(folder, chosen)]));
    let now = Instant::now();
    let raw = [signal(state, now)];
    let (pose, _) = runtime.update(Some(&set), frame(&raw), now, |_| true, |_| 0);
    assert!(
        pose.iter().any(|a| a.id == step(&set, state, 0)),
        "first frame retains the saved stand"
    );
    runtime.update(Some(&set), frame(&raw), now + Duration::from_secs(6), |_| true, |_| 0);
    let choices = runtime.take_choices(Some(&set)).expect("timed cycle changed choice");
    assert_eq!(choices[&folder], set.states[&state].steps[1].id);
    let other_set = Set::new("Another set".into());
    runtime.update(Some(&other_set), frame(&raw), now, |_| true, |_| 0);
    runtime.update(Some(&set), frame(&raw), now, |_| true, |_| 0);
    assert_eq!(runtime.index(state, folder), 1, "set re-entry retains the latest choice");
    set.states.get_mut(&state).expect("standing").steps.swap(0, 1);
    runtime.prefetch(Some(&set), 1, |_| {});
    runtime.update(Some(&set), frame(&raw), now, |_| true, |_| 0);
    assert_eq!(runtime.index(state, folder), 0, "live reordering also follows the saved identity");
    runtime.choose(state, folder, 1);
    runtime.prefetch(Some(&set), 2, |_| {});
    assert_eq!(
        runtime.index(state, folder),
        1,
        "inventory refresh preserves a pending editor choice"
    );
    set.states.get_mut(&state).expect("standing").steps.swap(0, 1);
    let mut incomplete = set.clone();
    incomplete.states.clear();
    let mut runtime = Runtime::with_choices(choices);
    runtime.update(Some(&incomplete), frame(&raw), now, |_| true, |_| 0);
    runtime.prefetch(Some(&set), 2, |_| {});
    runtime.update(Some(&set), frame(&raw), now, |_| true, |_| 0);
    assert_eq!(runtime.index(state, folder), 1, "restore after inventory finishes loading");
}

#[test]
fn ao_missing_saved_animation_falls_back_and_old_account_settings_still_load() {
    let (_, mut set) = fixture();
    let config = set.states.get_mut(&State::Standing).expect("standing");
    config.cycle = Cycle::default();
    let folder = config.folder;
    let mut runtime = Runtime::with_choices(HashMap::from([(folder, Uuid::new_v4())]));
    let now = Instant::now();
    let raw = [signal(State::Standing, now)];
    let (pose, _) = runtime.update(Some(&set), frame(&raw), now, |_| true, |_| 0);
    assert!(pose.iter().any(|a| a.id == step(&set, State::Standing, 0)));
    let account: Account = serde_json::from_str(r#"{"enabled":true}"#).expect("old account");
    assert!(account.enabled && account.animations.is_empty());
}

#[test]
fn stock_jump_covers_the_pose_until_the_ao_jump_is_loaded() {
    let (_, set) = fixture();
    let asset = step(&set, State::Jumping, 0);
    let now = Instant::now();
    let raw = [signal(State::Jumping, now)];
    let mut r = Runtime::default();
    let (pose, commands) = r.update(Some(&set), frame(&raw), now, |id| *id != asset, |_| 0);
    assert!(pose.contains(&raw[0]));
    assert!(commands.contains(&(asset, true)));
    let (pose, commands) = r.update(Some(&set), frame(&raw), now + Duration::from_millis(100), |_| true, |_| 0);
    assert!(pose.iter().any(|a| a.id == asset));
    assert!(!pose.contains(&raw[0]));
    assert!(!commands.iter().any(|(id, _)| *id == raw[0].id));
}

#[test]
fn native_movelock_uses_standing_cycles_without_stopping_the_constrained_sit() {
    let (_, set) = fixture();
    let mut r = Runtime::default();
    let now = Instant::now();
    let raw = [signal(State::GroundSit, now)];
    for elapsed in [0, 7, 14] {
        let mut f = frame(&raw);
        f.anchor_hold = Some(signal(State::Standing, now));
        let (pose, changes) = r.update(Some(&set), f, now + Duration::from_secs(elapsed), |_| true, |_| 0);
        assert_eq!(r.current, Some(State::Standing));
        assert!(pose.iter().any(|a| {
            set.states[&State::Standing]
                .steps
                .iter()
                .any(|s| s.members.iter().any(|m| m.asset == a.id))
        }));
        assert!(!pose.contains(&raw[0]));
        assert!(!changes.iter().any(|(id, _)| *id == State::GroundSit.motion()));
    }
    let raw = [signal(State::Walking, now + Duration::from_secs(15))];
    let (_, changes) = r.update(Some(&set), frame(&raw), now + Duration::from_secs(15), |_| true, |_| 0);
    assert_eq!(r.current, Some(State::Walking));
    assert!(changes.contains(&(step(&set, State::Walking, 0), true)));
}

#[test]
fn native_movelock_idle_waits_for_coasting_then_prepares_before_sitting() {
    use crate::movement::movelock::{Controller, Frame as LockFrame};
    for state in [State::Walking, State::Running] {
        let (_, set) = fixture();
        let t = Instant::now();
        let mut lock = Controller::default();
        let mut ao = Runtime::default();
        let mut echoes: Vec<PlayingAnimation> = Vec::new();
        let mut seated = false;
        for ms in [0, 100, 300, 700, 950, 1000, 1100, 1400, 1600, 1800, 2000] {
            let now = t + Duration::from_millis(ms);
            let moving = ms < 1000;
            let command = lock.update(
                LockFrame {
                    requested: true,
                    region: Some(1),
                    available: true,
                    voluntary: ms == 0,
                    moving,
                    travel: crate::movement::movelock::Travel::Ready,
                    pose_ready: true,
                    pose_warm: ao.anchor_prepared(Some(1)),
                    ground_sit: seated,
                    on_object: false,
                },
                now,
            );
            if command == Some(aurora_net::control::SIT_ON_GROUND) {
                assert!(ms >= 1800, "sitting still waits for echoed/eased standing coverage");
                seated = true;
            }
            // Even a late locomotion signal cannot preempt the prepared sit.
            let mut raw = vec![signal(if seated { State::GroundSit } else { state }, t)];
            raw.extend_from_slice(&echoes);
            let mut f = frame(&raw);
            f.anchor_hold = lock.standing_since(seated).map(|since| signal(State::Standing, since));
            let (pose, changes) = ao.update_with_easing(Some(&set), f, now, |_| true, |_| Some(Duration::from_millis(400)), |_| 0);
            if moving {
                assert_eq!(ao.current, Some(state), "retain locomotion after key release at {ms} ms");
                assert!(pose.iter().any(|a| a.id == step(&set, state, 0)));
                assert!(
                    !set.states[&State::Standing]
                        .steps
                        .iter()
                        .any(|s| { s.members.iter().any(|m| changes.contains(&(m.asset, true))) }),
                    "no premature standing broadcast to observers"
                );
                assert!(!seated);
            } else {
                assert_eq!(ao.current, Some(State::Standing));
            }
            for (id, start) in changes {
                if State::from_motion(id).is_some() {
                    continue;
                }
                if start && !echoes.iter().any(|a| a.id == id) {
                    echoes.push(PlayingAnimation::from_signal(id, 1, now, None));
                } else if !start {
                    echoes.retain(|a| a.id != id);
                }
            }
        }
        assert!(seated);
    }
}

#[test]
fn native_movelock_keeps_verified_standing_until_stand_up_is_acknowledged() {
    let (_, mut set) = fixture();
    set.mouselook = true;
    let now = Instant::now();
    let raw = [signal(State::GroundSit, now)];
    let mut r = Runtime::default();
    let mut f = frame(&raw);
    f.anchor_hold = Some(signal(State::Standing, now));
    r.update(Some(&set), f, now, |_| true, |_| 0);
    r.paused = true;
    r.stands = false;
    let mut f = frame(&raw);
    f.anchor_hold = Some(signal(State::Standing, now));
    f.enabled = false;
    f.mouselook = true;
    let (pose, changes) = r.update(Some(&set), f, now + Duration::from_millis(50), |_| true, |_| 0);
    assert!(pose.iter().any(|a| {
        set.states[&State::Standing]
            .steps
            .iter()
            .any(|s| s.members.iter().any(|m| m.asset == a.id))
    }));
    assert!(!pose.contains(&raw[0]));
    assert!(changes.is_empty(), "no restart or system sit stop while waiting for stand-up");
    let mut f = frame(&[]);
    f.enabled = false;
    let (pose, changes) = r.update(Some(&set), f, now + Duration::from_millis(100), |_| true, |_| 0);
    assert!(pose.is_empty());
    assert!(changes.iter().any(|(_, start)| !start));
}

#[test]
fn native_movelock_preserves_the_stand_cycle_and_broadcasts_walk_before_stopping_its_cover() {
    let (_, set) = fixture();
    let t = Instant::now();
    let at = |ms| t + Duration::from_millis(ms);
    let mut r = Runtime::default();
    let stock = signal(State::Standing, t);
    let (_, changes) = r.update_with_easing(
        Some(&set),
        frame(&[stock]),
        t,
        |_| true,
        |_| Some(Duration::from_millis(400)),
        |_| 0,
    );
    let stand = changes.iter().find(|(_, start)| *start).expect("stand start").0;
    let echo = PlayingAnimation::from_signal(stand, 1, at(100), None);
    let raw = [stock, echo];
    let mut f = frame(&raw);
    f.anchor_hold = Some(signal(State::Standing, at(1000)));
    let (_, changes) = r.update_with_easing(Some(&set), f, at(1000), |_| true, |_| Some(Duration::from_millis(400)), |_| 0);
    assert!(r.anchor_prepared(Some(1)));
    assert!(!r.anchor_prepared(Some(2)), "a different region cannot reuse the old preparation");
    assert!(changes.is_empty(), "taking ownership must not cycle or restart the existing stand");
    let sit = signal(State::GroundSit, at(1250));
    let raw = [sit, echo];
    let mut f = frame(&raw);
    f.anchor_hold = Some(signal(State::Standing, at(1000)));
    let (_, changes) = r.update_with_easing(Some(&set), f, at(1250), |_| true, |_| Some(Duration::from_millis(400)), |_| 0);
    assert!(changes.is_empty(), "the native sit echo must not change the standing group");
    let walking = signal(State::Walking, at(2000));
    let (pose, changes) = r.update_with_easing(
        Some(&set),
        frame(&[walking, echo]),
        at(2000),
        |_| true,
        |_| Some(Duration::from_millis(800)),
        |_| 0,
    );
    let walk = step(&set, State::Walking, 0);
    assert!(changes.contains(&(walk, true)));
    assert!(!changes.contains(&(stand, false)));
    assert!(
        pose.iter().any(|a| a.id == stand),
        "the observer and owner retain the same full cover"
    );
    let walk_echo = PlayingAnimation::from_signal(walk, 1, at(2100), None);
    let (_, changes) = r.update_with_easing(
        Some(&set),
        frame(&[walking, echo, walk_echo]),
        at(3049),
        |_| true,
        |_| Some(Duration::from_millis(800)),
        |_| 0,
    );
    assert!(
        !changes.contains(&(stand, false)),
        "wait for the incoming clip's complete easing after its echo"
    );
    let (pose, changes) = r.update_with_easing(
        Some(&set),
        frame(&[walking, echo, walk_echo]),
        at(3050),
        |_| true,
        |_| Some(Duration::from_millis(800)),
        |_| 0,
    );
    assert!(changes.contains(&(stand, false)));
    assert!(!pose.iter().any(|a| a.id == stand));
    assert!(pose.iter().any(|a| a.id == walk));
}

#[test]
fn water_walk_uses_ordinary_ao_states_and_broadcasts_their_replacements() {
    let (_, set) = fixture();
    let now = Instant::now();
    let mut r = Runtime::default();
    for state in [State::Standing, State::Walking, State::Running, State::Crouching, State::CrouchWalk] {
        let fall = signal(State::Falling, now);
        let mut f = frame(std::slice::from_ref(&fall));
        f.water_walk_hold = Some((state, signal(state, now)));
        let (pose, commands) = r.update(Some(&set), f, now, |_| true, |_| 0);
        // The demo stand list cycles on entry, just like an ordinary stand.
        let asset = step(&set, state, if state == State::Standing { 1 } else { 0 });
        assert_eq!(r.current, Some(state));
        assert!(pose.iter().any(|a| a.id == asset));
        assert!(!pose.contains(&fall));
        assert!(commands.contains(&(asset, true)));
    }
}

#[test]
fn water_walk_without_ao_owns_stock_states_then_releases_them_immediately() {
    let now = Instant::now();
    for state in [
        State::Standing,
        State::Walking,
        State::Running,
        State::Crouching,
        State::CrouchWalk,
        State::Jumping,
    ] {
        let mut r = Runtime::default();
        let fall = signal(State::Falling, now);
        let stock = signal(state, now);
        let mut f = frame(std::slice::from_ref(&fall));
        f.enabled = false;
        f.water_walk_hold = Some((state, stock));
        let (pose, commands) = r.update(None, f, now, |_| true, |_| 0);
        assert!(pose.iter().any(|a| a.id == stock.id));
        assert!(!pose.contains(&fall));
        assert!(commands.contains(&(stock.id, true)));
        let mut f = frame(std::slice::from_ref(&stock));
        f.enabled = false;
        let (pose, commands) = r.update(None, f, now + Duration::from_millis(50), |_| true, |_| 0);
        assert!(pose.contains(&stock), "normal simulator locomotion resumes immediately");
        assert!(commands.contains(&(stock.id, false)));
    }
}

#[test]
fn water_walk_jump_fall_replacements_and_stock_fallback_release_native_signals() {
    let (_, mut set) = fixture();
    let now = Instant::now();
    for state in [State::Jumping, State::Falling] {
        // Give both airborne states an ordinary inventory replacement.
        set.states.insert(state, set.states[&State::Running].clone());
        for enabled in [false, true] {
            let mut r = Runtime::default();
            let raw = [signal(State::Walking, now)];
            let mut f = frame(&raw);
            f.enabled = enabled;
            f.water_walk_hold = Some((state, signal(state, now)));
            let (pose, commands) = r.update(Some(&set), f, now, |_| true, |_| 0);
            let asset = if enabled { step(&set, state, 0) } else { state.motion() };
            assert!(pose.iter().any(|a| a.id == asset));
            assert!(commands.contains(&(asset, true)));
            assert!(!pose.contains(&raw[0]));
            let native = [signal(state, now + Duration::from_millis(50))];
            let mut f = frame(&native);
            f.enabled = false;
            let (pose, commands) = r.update(None, f, now + Duration::from_millis(50), |_| true, |_| 0);
            assert!(pose.contains(&native[0]), "{state:?} resumes after releasing the water hold");
            assert!(commands.contains(&(asset, false)));
        }
    }
}

#[test]
fn water_walk_jump_suppresses_native_fall_through_descent_and_releases_on_contact_or_disable() {
    let (_, mut set) = fixture();
    set.states.insert(State::Jumping, set.states[&State::Running].clone());
    let now = Instant::now();
    for enabled in [false, true] {
        for land in [false, true] {
            let mut movement = crate::movement::water_walk::Runtime::default();
            let mut physical = crate::movement::Frame {
                position: glam::Vec3::new(40.0, 124.0, 20.9),
                velocity: glam::Vec3::ZERO,
                height: 1.8,
                water: Some(20.0),
                water_contact: None,
                ground: Some(16.0),
                flying: false,
                can_fly: false,
                fly_locked: false,
                seated: false,
                suspended: false,
                locked: false,
                bridge_ready: true,
                running: false,
                obstacle: false,
                landing: None,
                on_ground: false,
                jumping: false,
            };
            let input = crate::agent::MoveInput {
                up: true,
                ..Default::default()
            };
            movement.update(true, &physical, &crate::agent::MoveInput::default(), now);
            let mut ao = Runtime::default();
            let asset = if enabled {
                step(&set, State::Jumping, 0)
            } else {
                State::Jumping.motion()
            };
            for (ms, lift, velocity) in [
                (0, 0.0, 8.0),
                (125, 0.9, 6.4),
                (625, 2.5, 0.0),
                (1000, 1.6, -4.8),
                (1125, 0.9, -6.4),
            ] {
                let time = now + Duration::from_millis(ms);
                physical.position.z = 20.9 + lift;
                physical.velocity.z = velocity;
                movement.update(true, &physical, &input, time);
                let hold = movement.signal(time).expect("jump owns the entire supported arc");
                assert_eq!(hold.0, State::Jumping);
                assert_eq!(hold.1.continuous_start, now);
                // Repeated simulator fall signals must stay hidden locally
                // and stopped for observers, including below the apex.
                let raw = [signal(State::Falling, time)];
                let mut f = frame(&raw);
                f.enabled = enabled;
                f.water_walk_hold = Some(hold);
                let (pose, commands) = ao.update(Some(&set), f, time, |_| true, |_| 0);
                let jump = pose.iter().find(|a| a.id == asset).expect("jump pose");
                assert_eq!(jump.continuous_start, now);
                assert!(!pose.contains(&raw[0]));
                assert!(!commands.contains(&(raw[0].id, true)));
                if ms == 0 {
                    assert!(commands.contains(&(raw[0].id, false)));
                }
            }
            let time = now + Duration::from_millis(1400);
            if land {
                physical.position.z = 20.9;
                physical.velocity.z = 0.0;
            }
            movement.update(land, &physical, &input, time);
            let hold = movement.signal(time);
            assert_eq!(hold.map(|(s, _)| s), land.then_some(State::Standing));
            let raw = [signal(State::Falling, time)];
            let mut f = frame(&raw);
            f.enabled = false;
            f.water_walk_hold = hold;
            let (pose, commands) = ao.update(Some(&set), f, time, |_| true, |_| 0);
            assert!(!pose.iter().any(|a| a.id == asset));
            assert!(commands.contains(&(asset, false)));
            if land {
                assert!(pose.iter().any(|a| a.id == State::Standing.motion()));
                assert!(!pose.contains(&raw[0]));
            } else {
                assert!(pose.contains(&raw[0]), "ordinary falling resumes after disabling water support");
                assert!(commands.contains(&(raw[0].id, true)));
            }
        }
    }
}

#[test]
fn a_standalone_cannonball_slot_works_with_regular_ao_and_swimming_disabled() {
    let (_, mut set) = fixture();
    let config = set.states[&State::Running].clone();
    let asset = config.steps[0].members[0].asset;
    set.states.clear();
    set.states.insert(State::WaterCannonball, config);
    assert!(!set.swimming_ready());
    let now = Instant::now();
    let fall = signal(State::Falling, now);
    let mut f = frame(std::slice::from_ref(&fall));
    f.enabled = false;
    f.swim_hold = Some((State::WaterCannonball, signal(State::WaterCannonball, now)));
    let (pose, commands) = Runtime::default().update(Some(&set), f, now, |_| true, |_| 0);
    assert!(pose.iter().any(|a| a.id == asset));
    assert!(!pose.contains(&fall));
    assert!(commands.contains(&(asset, true)));
}

#[test]
fn enhanced_run_keeps_the_selected_ao_course_across_brief_fall_signals() {
    let (_, set) = fixture();
    let now = Instant::now();
    let run = signal(State::Running, now);
    let raw = [run];
    let mut runtime = Runtime::default();
    let mut f = frame(&raw);
    f.run_hold = Some(run);
    runtime.update(Some(&set), f, now, |_| true, |_| 0);
    let asset = step(&set, State::Running, 0);
    let gesture = PlayingAnimation::from_signal(Uuid::from_u128(907), 1, now, None);
    let fall = signal(State::Falling, now + Duration::from_millis(50));
    let land = signal(State::Landing, now + Duration::from_millis(60));
    let raw = [fall, land, gesture];
    let mut f = frame(&raw);
    f.run_hold = Some(run);
    let (pose, commands) = runtime.update(Some(&set), f, now + Duration::from_millis(100), |_| true, |_| 0);
    assert_eq!(runtime.current, Some(State::Running));
    assert!(pose.iter().any(|a| a.id == asset));
    assert!(!pose.iter().any(|a| a.id == fall.id));
    assert!(pose.contains(&gesture));
    assert!(pose.contains(&land), "landing must still finish simulator-controlled transitions");
    assert!(!commands.contains(&(asset, false)));
    assert_eq!(raw[0], fall, "the authoritative raw signals stay unchanged");
    runtime.update(Some(&set), frame(&[fall]), now + Duration::from_millis(350), |_| true, |_| 0);
    assert_eq!(runtime.current, Some(State::Falling));
}

#[test]
fn enhanced_run_without_aurora_ao_broadcasts_the_standard_course_then_releases_it() {
    let now = Instant::now();
    let run = signal(State::Running, now);
    let fall = signal(State::Falling, now);
    let gesture = PlayingAnimation::from_signal(Uuid::from_u128(908), 1, now, None);
    let raw = [fall, gesture];
    let mut runtime = Runtime::default();
    let mut f = frame(&raw);
    f.enabled = false;
    f.run_hold = Some(run);
    let (pose, commands) = runtime.update(None, f, now, |_| true, |_| 0);
    assert!(pose.iter().any(|a| a.id == run.id));
    assert!(!pose.contains(&fall));
    assert!(pose.contains(&gesture));
    assert!(commands.contains(&(run.id, true)));
    assert!(!commands.iter().any(|(id, _)| *id == gesture.id));
    let mut f = frame(&raw);
    f.enabled = false;
    let (pose, commands) = runtime.update(None, f, now + Duration::from_millis(300), |_| true, |_| 0);
    assert!(pose.contains(&fall));
    assert!(commands.contains(&(run.id, false)));
}

#[test]
fn disabling_the_boost_during_native_running_does_not_stop_its_stock_course() {
    let now = Instant::now();
    let run = signal(State::Running, now);
    let raw = [run];
    let mut runtime = Runtime::default();
    let mut f = frame(&raw);
    f.enabled = false;
    f.run_hold = Some(run);
    runtime.update(None, f, now, |_| true, |_| 0);
    let mut f = frame(&raw);
    f.enabled = false;
    f.native_running = true;
    let (pose, commands) = runtime.update(None, f, now + Duration::from_millis(100), |_| true, |_| 0);
    assert!(pose.iter().any(|a| a.id == run.id));
    assert!(!commands.contains(&(run.id, false)));
    let mut f = frame(&[]);
    f.enabled = false;
    let (_, commands) = runtime.update(None, f, now + Duration::from_millis(200), |_| true, |_| 0);
    assert!(commands.contains(&(run.id, false)));
    let mut f = frame(&raw);
    f.enabled = false;
    f.native_running = true;
    let (pose, commands) = runtime.update(None, f, now + Duration::from_millis(300), |_| true, |_| 0);
    assert!(
        pose.contains(&run),
        "a later native run must not be mistaken for an old override echo"
    );
    assert!(commands.is_empty());
}

#[test]
fn enhanced_run_uses_stock_fallback_until_the_ao_asset_loads_and_reasserts_only_on_a_new_fall() {
    let (_, set) = fixture();
    let now = Instant::now();
    let run = signal(State::Running, now);
    let asset = step(&set, State::Running, 0);
    let mut runtime = Runtime::default();
    let mut f = frame(&[]);
    f.run_hold = Some(run);
    let (pose, commands) = runtime.update(Some(&set), f, now, |id| *id == run.id, |_| 0);
    assert!(pose.iter().any(|a| a.id == run.id));
    assert!(commands.contains(&(run.id, true)));
    let fall = signal(State::Falling, now + Duration::from_millis(80));
    let raw = [fall];
    let mut f = frame(&raw);
    f.run_hold = Some(run);
    let (pose, commands) = runtime.update(Some(&set), f, now + Duration::from_millis(100), |_| true, |_| 0);
    assert!(pose.iter().any(|a| a.id == asset));
    assert!(commands.contains(&(run.id, false)));
    assert!(commands.contains(&(asset, true)));
}

fn fetched_folder(inv: &mut Inventory, parent: Uuid, id: Uuid, name: &str) {
    use crate::world::inventory::{FetchState, Folder};
    inv.folders.insert(
        id,
        Folder {
            info: aurora_net::inventory::InvFolder {
                id,
                parent,
                name: name.into(),
                type_default: if parent.is_nil() { 8 } else { -1 },
                version: 1,
                ..Default::default()
            },
            children: Vec::new(),
            items: Vec::new(),
            state: FetchState::Fetched,
            library: false,
        },
    );
    if let Some(parent) = inv.folders.get_mut(&parent) {
        parent.children.push(id);
    }
}

/// `#Aurora/Aurora AO`, `#Firestorm/#AO`, or Alchemy's root, plus one Walking link.
fn ao_tree(inv: &mut Inventory, source: inventory::Source) -> (Uuid, Uuid) {
    let root = Uuid::from_u128(0xa0_0000_0000_0001);
    inv.root = root;
    fetched_folder(inv, Uuid::nil(), root, "Inventory");
    let (brand, ao_name) = match source {
        inventory::Source::Native => (Uuid::from_u128(0xa0_0000_0000_0002), inventory::FOLDER),
        inventory::Source::Legacy => (Uuid::from_u128(0xa0_0000_0000_0003), "#AO"),
        inventory::Source::Alchemy => (Uuid::from_u128(0xa0_0000_0000_0004), inventory::ALCHEMY_FOLDER),
    };
    let brand_name = match source {
        inventory::Source::Native => "#Aurora",
        inventory::Source::Legacy => "#Firestorm",
        inventory::Source::Alchemy => inventory::ALCHEMY_FOLDER,
    };
    let ao = if source == inventory::Source::Alchemy {
        fetched_folder(inv, root, brand, brand_name);
        brand
    } else {
        fetched_folder(inv, root, brand, brand_name);
        let ao = Uuid::from_u128(0xa0_0000_0000_0010);
        fetched_folder(inv, brand, ao, ao_name);
        ao
    };
    let set = Uuid::from_u128(0xa0_0000_0000_0011);
    let walking = Uuid::from_u128(0xa0_0000_0000_0012);
    fetched_folder(inv, ao, set, "Day");
    fetched_folder(inv, set, walking, "Walking");
    let anim = Uuid::from_u128(0xa0_0000_0000_0020);
    let link = Uuid::from_u128(0xa0_0000_0000_0021);
    inv.add_items(vec![
        aurora_net::inventory::InvItem {
            id: anim,
            parent: root,
            name: "Walk".into(),
            asset_type: 20,
            inv_type: 19,
            asset_id: Uuid::from_u128(0xa0_0000_0000_0099),
            ..Default::default()
        },
        aurora_net::inventory::InvItem {
            id: link,
            parent: walking,
            name: "Walk".into(),
            desc: "0".into(),
            asset_type: 24,
            inv_type: 19,
            asset_id: anim,
            ..Default::default()
        },
    ]);
    (brand, set)
}

fn rename_server(inv: &mut Inventory, id: Uuid, name: &str) {
    let mut info = inv.folders.get(&id).expect("folder").info.clone();
    info.name = name.into();
    info.version = -1;
    inv.server_updated(vec![info], Vec::new());
}

#[test]
fn a_renamed_brand_folder_keeps_the_ao_sets() {
    for source in [inventory::Source::Native, inventory::Source::Legacy, inventory::Source::Alchemy] {
        let mut inv = Inventory::default();
        let (brand, set) = ao_tree(&mut inv, source);
        let mut catalog = inventory::Catalog::default();
        catalog.refresh_source(&mut inv, source);
        assert_eq!(catalog.sets.len(), 1, "{source:?} loaded");
        assert_eq!(catalog.selected(set).map(|s| s.id), Some(set), "{source:?} selected");

        let original = inv.folders[&brand].info.name.clone();
        rename_server(&mut inv, brand, &format!("{original} (Unavailable)"));
        assert!(
            inv.folders[&brand].info.name.ends_with("(Unavailable)"),
            "{source:?} rename applied"
        );
        catalog.refresh_source(&mut inv, source);
        assert!(!catalog.loading, "{source:?} still fetched");
        assert_eq!(catalog.sets.len(), 1, "{source:?} renamed");
        assert_eq!(catalog.selected(set).map(|s| s.id), Some(set), "{source:?} selection kept");

        rename_server(&mut inv, brand, &original);
        catalog.refresh_source(&mut inv, source);
        assert_eq!(catalog.sets.len(), 1, "{source:?} restored");

        catalog.reload(&mut inv);
        catalog.refresh_source(&mut inv, source);
        assert_eq!(catalog.sets.len(), 1, "{source:?} reload by name");
        assert_eq!(catalog.selected(set).map(|s| s.id), Some(set));

        rename_server(&mut inv, brand, &format!("{original} (Unavailable)"));
        catalog.reload(&mut inv);
        catalog.refresh_source(&mut inv, source);
        assert!(catalog.sets.is_empty(), "{source:?} reload while renamed");
    }
}

#[test]
fn a_renamed_ao_root_keeps_the_set() {
    for source in [inventory::Source::Native, inventory::Source::Legacy] {
        let mut inv = Inventory::default();
        let (_brand, set) = ao_tree(&mut inv, source);
        let mut catalog = inventory::Catalog::default();
        catalog.refresh_source(&mut inv, source);
        let root = catalog.root.expect("ao root");
        let original = inv.folders[&root].info.name.clone();
        rename_server(&mut inv, root, &format!("{original} (Unavailable)"));
        catalog.refresh_source(&mut inv, source);
        assert_eq!(catalog.sets.len(), 1, "{source:?}");
        assert_eq!(catalog.selected(set).map(|s| s.id), Some(set), "{source:?}");
    }
}

/// Folders queued by a mutation, as (parent, name).
fn queued_folders(change: &aurora_net::inventory::operations::Mutation) -> Vec<(Uuid, String)> {
    change
        .operations
        .iter()
        .filter_map(|op| match op {
            aurora_net::inventory::operations::Operation::Folder { parent, name, .. } => Some((*parent, name.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn creating_a_set_while_the_brand_is_renamed_queues_no_second_brand() {
    // With the AO root loaded.
    let mut inv = Inventory::default();
    let (brand, set) = ao_tree(&mut inv, inventory::Source::Native);
    let mut catalog = inventory::Catalog::default();
    catalog.refresh(&mut inv);
    let ao = catalog.root.expect("ao root");
    rename_server(&mut inv, brand, "#Aurora (Unavailable)");
    catalog.refresh(&mut inv);
    let mut night = catalog.selected(set).expect("set").clone();
    night.name = "Night".into();
    let (change, _) = inventory::create(&inv, &catalog, &night).expect("create");
    let queued = queued_folders(&change);
    assert!(!queued.iter().any(|(_, name)| name == "#Aurora"), "{queued:?}");
    assert!(queued.contains(&(ao, "Night".into())), "{queued:?}");

    // With the brand alone: the AO root goes into the renamed brand.
    let mut inv = Inventory::default();
    let root = Uuid::from_u128(0xb0_0000_0000_0001);
    let brand = Uuid::from_u128(0xb0_0000_0000_0002);
    inv.root = root;
    fetched_folder(&mut inv, Uuid::nil(), root, "Inventory");
    fetched_folder(&mut inv, root, brand, "#Aurora");
    let mut catalog = inventory::Catalog::default();
    catalog.refresh(&mut inv);
    assert_eq!(catalog.native_brand(), Some(brand));
    rename_server(&mut inv, brand, "#Aurora (Unavailable)");
    catalog.refresh(&mut inv);
    assert_eq!(catalog.native_brand(), Some(brand));
    let (change, _) = inventory::create(&inv, &catalog, &night).expect("create");
    let queued = queued_folders(&change);
    assert!(!queued.iter().any(|(_, name)| name == "#Aurora"), "{queued:?}");
    assert!(queued.contains(&(brand, inventory::FOLDER.into())), "{queued:?}");
}

#[test]
fn the_requested_ao_root_name_wins_over_a_kept_old_root() {
    let mut inv = Inventory::default();
    let (brand, set) = ao_tree(&mut inv, inventory::Source::Native);
    let mut catalog = inventory::Catalog::default();
    catalog.refresh(&mut inv);
    let old = catalog.root.expect("ao root");
    // A stale cache showed only `#Aurora/AO`.
    rename_server(&mut inv, old, inventory::OLD_FOLDER);
    catalog.refresh(&mut inv);
    assert_eq!(catalog.root, Some(old));
    assert_eq!(catalog.selected(set).map(|s| s.id), Some(set));
    // The brand's next snapshot also lists `Aurora AO`: it is authoritative,
    // and bootstrap must not rename `AO` into a second one.
    let native = Uuid::from_u128(0xa0_0000_0000_0030);
    fetched_folder(&mut inv, brand, native, inventory::FOLDER);
    inv.generation += 1;
    catalog.refresh(&mut inv);
    assert_eq!(catalog.root, Some(native));
    assert!(catalog.sets.is_empty());
}

#[test]
fn an_ao_folder_deleted_elsewhere_is_not_kept() {
    for deleted in ["ao root", "brand"] {
        let mut inv = Inventory::default();
        let (brand, _set) = ao_tree(&mut inv, inventory::Source::Native);
        let mut catalog = inventory::Catalog::default();
        catalog.refresh(&mut inv);
        assert_eq!(catalog.sets.len(), 1);
        // A parent snapshot without the folder replaces its children; the
        // folder's own record stays behind with its old parent.
        let parent = if deleted == "brand" { inv.root } else { brand };
        let kept: Vec<_> = inv.folders[&parent]
            .children
            .iter()
            .filter(|id| **id != brand && Some(**id) != catalog.root)
            .map(|id| inv.folders[id].info.clone())
            .collect();
        inv.apply(vec![aurora_net::inventory::FolderContents {
            folder_id: parent,
            owner_id: Uuid::nil(),
            version: 2,
            folders: kept,
            items: Vec::new(),
        }]);
        catalog.refresh(&mut inv);
        assert!(catalog.root.is_none(), "{deleted}");
        assert!(catalog.sets.is_empty(), "{deleted}");
    }
}

#[test]
fn inventory_round_trip_preserves_firestorm_options_and_originals() {
    let (mut inv, mut set) = fixture();
    assert!(set.default && set.sits && set.smart);
    let original = set.states[&State::Standing].steps[0].members[0].original;
    let original_item = inv.items[&original].clone();
    set.name = "Renamed".into();
    set.mouselook = true;
    let change = inventory::save_set(&inv, &set).expect("rename");
    crate::world::inventory::actions::demo_mutate(&mut inv, Uuid::from_u128(1), change).expect("mutation");
    let mut catalog = inventory::Catalog::default();
    catalog.refresh(&mut inv);
    assert_eq!(catalog.selected(set.id).expect("reloaded"), &set);
    let link = set.states[&State::Standing].steps[0].id;
    let change = inventory::remove(&inv, link).expect("remove link");
    crate::world::inventory::actions::demo_mutate(&mut inv, Uuid::from_u128(1), change).expect("mutation");
    assert!(!inv.items.contains_key(&link));
    assert_eq!(inv.items[&original].asset_id, original_item.asset_id);
}

#[test]
fn import_aliases_groups_and_invalid_lines_without_losing_valid_entries() {
    let (inv, _) = fixture();
    let note =
        "# comment\n[Stand.1]Aurora Stand A, Aurora Type|Aurora Stand B\n[Walk.N]Aurora Walk\n[Bad]Nope\n[Running]Missing|Aurora Run\n";
    let (set, warnings) = inventory::import(&inv, demo::NOTECARD, note).expect("import");
    assert_eq!(warnings.len(), 2);
    assert!(set.states[&State::Standing].steps[0].group);
    assert_eq!(set.states[&State::Standing].steps[0].members.len(), 2);
    assert_eq!(set.states[&State::Standing].steps.len(), 2);
    assert_eq!(set.states[&State::Walking].steps.len(), 1);
    assert!(inventory::import(&inv, demo::NOTECARD, "[Unknown]nothing").is_err());
    assert!(inventory::valid_name("Bad:name").is_err());
    assert_eq!(Cycle::parse(&["CTNaN", "CY"]).seconds, 0.0);
}

#[test]
fn cloned_groups_tracks_and_order_round_trip_through_inventory() {
    let (mut inv, mut set) = fixture();
    set.name = "Clone".into();
    set.default = false;
    let config = set.states.get_mut(&State::Standing).expect("state");
    let a = config.steps[0].members[0].clone();
    let b = config.steps[1].members[0].clone();
    config.steps[0].group = true;
    config.steps[0].name = "Together".into();
    config.steps[0].members.push(b.clone());
    config.tracks.push(Track {
        id: Uuid::new_v4(),
        name: "Independent".into(),
        cycle: Cycle {
            cycle: true,
            random: true,
            seconds: 3.0,
        },
        members: vec![a, b],
    });
    let mut catalog = inventory::Catalog::default();
    catalog.refresh(&mut inv);
    let (change, id) = inventory::create(&inv, &catalog, &set).expect("create");
    assert!(change.copies.is_empty());
    crate::world::inventory::actions::demo_mutate(&mut inv, Uuid::from_u128(1), change).expect("mutation");
    catalog.refresh(&mut inv);
    let loaded = catalog.selected(id).expect("clone");
    let config = &loaded.states[&State::Standing];
    assert_eq!(config.steps[0].members.len(), 2);
    assert_eq!(config.tracks[0].cycle.seconds, 3.0);
    let change = inventory::editor::reorder(
        &inv,
        loaded,
        State::Standing,
        inventory::editor::List::Main,
        config.steps[0].id,
        config.steps[1].id,
        true,
    )
    .expect("reorder");
    crate::world::inventory::actions::demo_mutate(&mut inv, Uuid::from_u128(1), change).expect("mutation");
    catalog.refresh(&mut inv);
    assert_eq!(
        catalog.selected(id).expect("clone").states[&State::Standing].steps[1].name,
        "Together"
    );
}

#[test]
fn locomotion_changes_stop_owned_and_replaced_system_animations_and_preserve_gestures() {
    let (_, set) = fixture();
    let mut runtime = Runtime::default();
    let now = Instant::now();
    let gesture = PlayingAnimation::from_signal(Uuid::from_u128(900), 1, now, None);
    let stand = signal(State::Standing, now);
    let raw = [stand, gesture];
    let (pose, cmd) = runtime.update(Some(&set), frame(&raw), now, |_| true, |_| 0);
    let standing = step(&set, State::Standing, 1);
    assert_eq!(cmd, vec![(stand.id, false), (standing, true)]);
    assert!(pose.contains(&gesture));
    assert!(!pose.contains(&stand));
    let old = *pose.iter().find(|a| a.id == standing).expect("stand");
    assert!(
        runtime
            .update(Some(&set), frame(&raw), now + Duration::from_secs(1), |_| true, |_| 0)
            .1
            .is_empty()
    );
    let raw = [signal(State::Walking, now + Duration::from_secs(2)), gesture];
    let (_, cmd) = runtime.update(Some(&set), frame(&raw), now + Duration::from_secs(2), |_| true, |_| 0);
    assert_eq!(cmd, vec![(old.id, false), (step(&set, State::Walking, 0), true)]);
    runtime.paused = true;
    let (pose, cmd) = runtime.update(Some(&set), frame(&raw), now + Duration::from_secs(3), |_| true, |_| 0);
    assert_eq!(pose, raw);
    assert_eq!(cmd, vec![(step(&set, State::Walking, 0), false)]);
}

#[test]
fn ordinary_walk_and_run_overrides_leave_region_movement_running() {
    let (_, set) = fixture();
    let now = Instant::now();
    for state in [State::Walking, State::Running] {
        let mut runtime = Runtime::default();
        let mut raw = vec![signal(state, now)];
        let (pose, commands) = runtime.update(Some(&set), frame(&raw), now, |_| true, |_| 0);
        assert!(pose.iter().any(|animation| animation.id == step(&set, state, 0)));
        let mut stopped_default = commands.contains(&(state.motion(), false));
        echo_simulator_commands(&mut raw, &commands, state, now);

        // OpenSimulator changes a default animation to STAND when it receives
        // STOP. Since ordinary walk/run must never be stopped, repeated
        // simulator echoes leave the selected locomotion state intact.
        for elapsed in [100, 1_000, 3_000] {
            let at = now + Duration::from_millis(elapsed);
            let (pose, commands) = runtime.update(Some(&set), frame(&raw), at, |_| true, |_| 0);
            assert_eq!(runtime.current, Some(state));
            assert!(pose.iter().any(|animation| animation.id == step(&set, state, 0)));
            stopped_default |= commands.contains(&(state.motion(), false));
            echo_simulator_commands(&mut raw, &commands, state, at);
        }
        assert!(!stopped_default);
    }
}

#[test]
fn a_turn_ends_with_the_regions_stock_turn_even_without_a_new_stand() {
    // The stock turn stays on the region: when the region ends it, the AO
    // turn ends too. The AO stopped the stock stand before the turn, and
    // Second Life can end the turn without listing STAND again: the AO stand
    // comes back either way.
    let (_, set) = fixture();
    let ao_stand = |pose: &[PlayingAnimation]| {
        pose.iter().any(|animation| {
            set.states[&State::Standing]
                .steps
                .iter()
                .any(|step| step.members.iter().any(|member| member.asset == animation.id))
        })
    };
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    for state in [State::TurningLeft, State::TurningRight] {
        for relisted in [false, true] {
            let mut runtime = Runtime::default();
            let (pose, commands) = runtime.update(Some(&set), frame(&[signal(State::Standing, now)]), now, |_| true, |_| 0);
            assert!(ao_stand(&pose));
            assert!(commands.contains(&(State::Standing.motion(), false)), "the replaced stand stops");
            runtime.update(Some(&set), frame(&[]), at(100), |_| true, |_| 0);
            assert_eq!(runtime.current, Some(State::Standing), "the stop's echo keeps the stand");

            let raw = [signal(state, at(200))];
            let (pose, commands) = runtime.update(Some(&set), frame(&raw), at(200), |_| true, |_| 0);
            assert!(pose.iter().any(|animation| animation.id == step(&set, state, 0)));
            assert!(
                !pose.iter().any(|animation| animation.id == state.motion()),
                "the local AO masks the stock turn"
            );
            assert!(!commands.contains(&(state.motion(), false)), "{state:?} stays on the region");

            let stand = PlayingAnimation::from_signal(State::Standing.motion(), 2, at(700), None);
            let raw: &[PlayingAnimation] = if relisted { &[stand] } else { &[] };
            let (pose, commands) = runtime.update(Some(&set), frame(raw), at(700), |_| true, |_| 0);
            assert_eq!(runtime.current, Some(State::Standing), "{state:?}, STAND listed again: {relisted}");
            assert!(ao_stand(&pose), "{state:?}, STAND listed again: {relisted}");
            assert!(!pose.iter().any(|animation| animation.id == step(&set, state, 0)));
            assert!(commands.contains(&(step(&set, state, 0), false)), "the AO turn stops");
            assert!(
                !commands.contains(&(State::Standing.motion(), true)),
                "the stock stand stays stopped"
            );
            assert_eq!(
                commands.contains(&(State::Standing.motion(), false)),
                relisted,
                "a listed STAND is stopped again"
            );

            // The stand holds through the next empty list too.
            let (pose, _) = runtime.update(Some(&set), frame(&[]), at(800), |_| true, |_| 0);
            assert_eq!(runtime.current, Some(State::Standing));
            assert!(ao_stand(&pose));
        }
    }
}

#[test]
fn a_turn_goes_back_to_the_stopped_stand_after_a_pending_echo_or_a_walk() {
    // The AO keeps the stand it stopped while the region still lists it
    // before the stop's echo, and through ground movement before the turn,
    // so a turn that ends without STAND still goes back to the AO stand.
    let (_, set) = fixture();
    let ao_stand = |pose: &[PlayingAnimation]| {
        pose.iter().any(|animation| {
            set.states[&State::Standing]
                .steps
                .iter()
                .any(|step| step.members.iter().any(|member| member.asset == animation.id))
        })
    };
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    let stand = signal(State::Standing, now);
    let walk = signal(State::Walking, at(100));
    let turn = signal(State::TurningLeft, at(200));
    let pending_echo: &[&[PlayingAnimation]] = &[&[stand], &[stand, turn], &[turn]];
    let walk_first: &[&[PlayingAnimation]] = &[&[stand], &[], &[walk], &[turn]];
    for (case, lists) in [("pending echo", pending_echo), ("walk first", walk_first)] {
        let mut runtime = Runtime::default();
        let mut sent = Vec::new();
        for (index, raw) in lists.iter().enumerate() {
            let (_, commands) = runtime.update(Some(&set), frame(raw), at(100 * index as u64), |_| true, |_| 0);
            sent.extend(commands);
        }
        let (pose, commands) = runtime.update(Some(&set), frame(&[]), at(700), |_| true, |_| 0);
        sent.extend(commands);
        assert_eq!(runtime.current, Some(State::Standing), "{case}");
        assert!(ao_stand(&pose), "{case}");
        assert!(
            !sent.contains(&(State::Standing.motion(), true)),
            "{case}: the stock stand stays stopped"
        );
    }
}

#[test]
fn ordinary_ground_run_with_the_run_hold_leaves_the_stock_run_on_the_region() {
    // A normal run on supported ground: the movement enhancer's run hold and
    // the native running hand-off are both set for the whole run.
    let (_, set) = fixture();
    let now = Instant::now();
    let run = signal(State::Running, now);
    let mut runtime = Runtime::default();
    let mut raw = vec![run];
    let mut stopped_default = false;
    for elapsed in [0, 100, 1_000, 3_000] {
        let at = now + Duration::from_millis(elapsed);
        let mut f = frame(&raw);
        f.run_hold = Some(run);
        f.native_running = true;
        let (pose, commands) = runtime.update(Some(&set), f, at, |_| true, |_| 0);
        assert_eq!(runtime.current, Some(State::Running));
        assert!(pose.iter().any(|animation| animation.id == step(&set, State::Running, 0)));
        assert!(!pose.iter().any(|animation| animation.id == run.id), "the local AO masks stock RUN");
        stopped_default |= commands.contains(&(run.id, false));
        echo_simulator_commands(&mut raw, &commands, State::Running, at);
    }
    assert!(!stopped_default, "a STOP of RUN resets OpenSimulator to STAND");
    assert!(raw.contains(&run), "observers keep the region's run");
}

#[test]
fn a_flickering_run_hold_never_starts_the_stock_fall_again() {
    // Bumpy ground: the run hold comes and goes while the region reports a
    // fall. The fall the hold stopped is forgotten without a START.
    let (_, set) = fixture();
    let now = Instant::now();
    let run = signal(State::Running, now);
    let fall = signal(State::Falling, now + Duration::from_millis(50));
    let mut runtime = Runtime::default();
    let mut f = frame(std::slice::from_ref(&run));
    f.run_hold = Some(run);
    runtime.update(Some(&set), f, now, |_| true, |_| 0);
    let mut raw = vec![fall];
    let mut starts = 0;
    let mut stops = 0;
    for (i, hold) in [true, false, true, false, true].into_iter().enumerate() {
        let at = now + Duration::from_millis(100 + 100 * i as u64);
        let mut f = frame(&raw);
        f.run_hold = hold.then_some(run);
        let (_, commands) = runtime.update(Some(&set), f, at, |_| true, |_| 0);
        starts += commands.iter().filter(|change| **change == (fall.id, true)).count();
        stops += commands.iter().filter(|change| **change == (fall.id, false)).count();
        // Second Life ends a stopped fall without a replacement default.
        for (id, start) in &commands {
            if !*start {
                raw.retain(|animation| animation.id != *id);
            }
        }
    }
    assert_eq!(starts, 0, "no START of a stock motion");
    assert_eq!(stops, 1, "one STOP, not a START / STOP pair per flicker");
}

fn echo_simulator_commands(raw: &mut Vec<PlayingAnimation>, commands: &[(Uuid, bool)], state: State, now: Instant) {
    for (id, start) in commands {
        if *start {
            if *id != state.motion() && !raw.iter().any(|animation| animation.id == *id) {
                raw.push(PlayingAnimation::from_signal(*id, 2, now, None));
            }
        } else if *id == state.motion() {
            // OpenSimulator resets a stopped default movement animation to STAND.
            raw.retain(|animation| animation.id != state.motion() && animation.id != State::Standing.motion());
            raw.push(signal(State::Standing, now));
        } else {
            raw.retain(|animation| animation.id != *id);
        }
    }
}

#[test]
fn timers_sequences_and_region_reassertion_keep_continuous_clocks() {
    let (_, set) = fixture();
    let mut r = Runtime::default();
    let now = Instant::now();
    let mut raw = [signal(State::Standing, now)];
    let (pose, _) = r.update(Some(&set), frame(&raw), now, |_| true, |_| 0);
    raw[0] = PlayingAnimation::from_signal(raw[0].id, 2, now + Duration::from_secs(1), Some(&raw[0]));
    let (same, cmd) = r.update(Some(&set), frame(&raw), now + Duration::from_secs(1), |_| true, |_| 0);
    assert_eq!(
        cmd,
        vec![(State::Standing.motion(), false)],
        "a reasserted default is stopped without restarting the AO"
    );
    assert_eq!(same, pose);
    let mut f = frame(&raw);
    f.region = Some(2);
    let (same, cmd) = r.update(Some(&set), f, now + Duration::from_secs(2), |_| true, |_| 0);
    assert_eq!(same, pose);
    assert_eq!(cmd, vec![(State::Standing.motion(), false), (pose[0].id, true)]);
    let (_, cmd) = r.update(Some(&set), frame(&raw), now + Duration::from_secs(6), |_| true, |_| 0);
    assert!(cmd.contains(&(step(&set, State::Standing, 0), true)));
}

#[test]
fn sits_mouselook_swimming_and_transient_controls_follow_firestorm() {
    let (_, mut set) = fixture();
    let mut r = Runtime::default();
    let now = Instant::now();
    let raw = [signal(State::Sitting, now)];
    let (pose, _) = r.update(Some(&set), frame(&raw), now, |_| true, |_| 0);
    assert!(pose.iter().any(|a| a.id == SIT_GENERIC));
    let mut f = frame(&raw);
    f.on_object = true;
    f.seat_animations = true;
    let (pose, cmd) = r.update(Some(&set), f, now, |_| true, |_| 0);
    assert_eq!(pose, raw);
    assert!(cmd.iter().all(|(_, start)| !start));
    let raw = [signal(State::GroundSit, now)];
    let mut f = frame(&raw);
    f.on_object = true;
    assert_eq!(r.update(Some(&set), f, now, |_| true, |_| 0).0, raw);
    let (pose, _) = r.update(Some(&set), frame(&raw), now, |_| true, |_| 0);
    assert!(pose.contains(&raw[0]), "ground sit drives agent controls");
    set.mouselook = true;
    let raw = [signal(State::Standing, now)];
    let mut f = frame(&raw);
    f.mouselook = true;
    assert_eq!(r.update(Some(&set), f, now, |_| true, |_| 0).0, raw);
    let raw = [signal(State::Flying, now)];
    let mut f = frame(&raw);
    f.underwater = true;
    r.update(Some(&set), f, now, |_| true, |_| 0);
    assert_eq!(r.current, Some(State::UnderwaterSwimming));
}

#[test]
fn unloaded_replacements_keep_stock_pose_even_when_always_is_ready() {
    let (_, mut set) = fixture();
    let mut r = Runtime::default();
    let now = Instant::now();
    set.states.insert(State::Always, set.states[&State::Typing].clone());
    let ready = step(&set, State::Always, 0);
    let raw = [signal(State::Walking, now)];
    let (pose, _) = r.update(Some(&set), frame(&raw), now, |id| *id == ready, |_| 0);
    assert!(pose.contains(&raw[0]));
    assert!(pose.iter().any(|a| a.id == ready));
}

#[test]
fn typing_is_concurrent_and_completed_nonloops_do_not_restart() {
    let (_, set) = fixture();
    let mut r = Runtime::default();
    let now = Instant::now();
    let raw = [signal(State::Walking, now)];
    let walk = step(&set, State::Walking, 0);
    r.update(Some(&set), frame(&raw), now, |_| true, |_| 0);
    r.finished(walk);
    let raw = [raw[0], signal(State::Typing, now + Duration::from_secs(1))];
    let (_, cmd) = r.update(Some(&set), frame(&raw), now + Duration::from_secs(1), |_| true, |_| 0);
    assert_eq!(cmd, vec![(step(&set, State::Typing, 0), true)]);
    let (pose, cmd) = r.update(Some(&set), frame(&raw), now + Duration::from_secs(2), |_| true, |_| 0);
    assert!(cmd.is_empty());
    assert!(!pose.iter().any(|a| a.id == walk));
}

#[test]
fn changing_cycle_options_arms_the_timer_and_pausing_resets_it() {
    let (_, mut set) = fixture();
    let mut r = Runtime::default();
    let now = Instant::now();
    let raw = [signal(State::Standing, now)];
    set.states.get_mut(&State::Standing).expect("state").cycle.cycle = false;
    r.update(Some(&set), frame(&raw), now, |_| true, |_| 0);
    set.states.get_mut(&State::Standing).expect("state").cycle = Cycle {
        cycle: true,
        random: false,
        seconds: 1.0,
    };
    assert!(
        r.update(Some(&set), frame(&raw), now + Duration::from_secs(1), |_| true, |_| 0)
            .1
            .is_empty()
    );
    assert!(
        r.update(Some(&set), frame(&raw), now + Duration::from_secs(2), |_| true, |_| 0)
            .1
            .contains(&(step(&set, State::Standing, 1), true))
    );
    r.stands = false;
    assert!(
        r.update(Some(&set), frame(&raw), now + Duration::from_secs(3), |_| true, |_| 0)
            .1
            .iter()
            .all(|(id, s)| !s || *id == State::Standing.motion())
    );
    r.stands = true;
    assert!(
        r.update(Some(&set), frame(&raw), now + Duration::from_secs(4), |_| true, |_| 0)
            .1
            .contains(&(step(&set, State::Standing, 0), true))
    );
}

#[test]
fn delayed_simulator_echo_cannot_replay_a_stopped_override() {
    let (_, set) = fixture();
    let mut r = Runtime::default();
    let now = Instant::now();
    let raw = [signal(State::Standing, now)];
    let (pose, _) = r.update(Some(&set), frame(&raw), now, |_| true, |_| 0);
    let ao = pose[0];
    let raw = [signal(State::Walking, now + Duration::from_millis(10))];
    r.update(Some(&set), frame(&raw), now + Duration::from_millis(10), |_| true, |_| 0);
    let raw = [raw[0], ao];
    let (pose, cmd) = r.update(Some(&set), frame(&raw), now + Duration::from_millis(100), |_| true, |_| 0);
    assert!(cmd.is_empty());
    assert!(!pose.iter().any(|a| a.id == ao.id));
}

#[test]
fn animation_groups_and_tracks_cycle_independently_of_locomotion() {
    let (_, mut set) = fixture();
    let now = Instant::now();
    let always = set.states[&State::Standing].clone();
    let a = step(&set, State::Standing, 0);
    let b = step(&set, State::Standing, 1);
    let walk = set.states.get_mut(&State::Walking).expect("walk");
    walk.steps[0].members.push(always.steps[0].members[0].clone());
    walk.tracks.push(Track {
        id: Uuid::from_u128(950),
        name: "track".into(),
        cycle: Cycle {
            cycle: true,
            random: false,
            seconds: 1.0,
        },
        members: always.steps.iter().flat_map(|s| s.members.clone()).collect(),
    });
    set.states.insert(State::Always, set.states[&State::Typing].clone());
    let mut r = Runtime::default();
    let raw = [signal(State::Walking, now)];
    let (pose, cmd) = r.update(Some(&set), frame(&raw), now, |_| true, |_| 0);
    assert_eq!(cmd.iter().filter(|(_, start)| *start).count(), 4);
    assert!(!cmd.contains(&(State::Walking.motion(), false)));
    assert!(pose.iter().any(|p| p.id == a));
    assert!(pose.iter().any(|p| p.id == b));
    let (_, cmd) = r.update(Some(&set), frame(&raw), now + Duration::from_secs(1), |_| true, |_| 0);
    assert_eq!(cmd, vec![(b, false)], "the group continues to own the track's new asset");
    let raw = [signal(State::Running, now + Duration::from_secs(2))];
    let (_, cmd) = r.update(Some(&set), frame(&raw), now + Duration::from_secs(2), |_| true, |_| 0);
    assert!(!cmd.contains(&(step(&set, State::Always, 0), false)));
}

#[test]
fn swimming_cycles_follow_the_remapped_state_without_reentering_each_frame() {
    let (_, mut set) = fixture();
    let mut swim = set.states[&State::Standing].clone();
    swim.cycle.seconds = 1.0;
    set.states.insert(State::UnderwaterSwimming, swim);
    let now = Instant::now();
    let raw = [signal(State::Flying, now)];
    let mut r = Runtime::default();
    let mut f = frame(&raw);
    f.underwater = true;
    let (first, _) = r.update(Some(&set), f, now, |_| true, |_| 0);
    let mut f = frame(&raw);
    f.underwater = true;
    let (same, commands) = r.update(Some(&set), f, now + Duration::from_millis(500), |_| true, |_| 0);
    assert_eq!(same, first);
    assert!(commands.is_empty());
    let mut f = frame(&raw);
    f.underwater = true;
    let (_, commands) = r.update(Some(&set), f, now + Duration::from_secs(1), |_| true, |_| 0);
    assert!(commands.contains(&(first[0].id, false)));
    assert!(commands.contains(&(step(&set, State::UnderwaterSwimming, 0), true)));
}

#[test]
fn failed_fetch_is_reported_without_retrying_or_losing_the_loaded_set() {
    let (mut inv, set) = fixture();
    let mut catalog = inventory::Catalog::default();
    catalog.refresh(&mut inv);
    let folder = set.states[&State::Standing].folder;
    inv.folders.get_mut(&folder).expect("folder").state = crate::world::inventory::FetchState::Unknown;
    inv.generation += 1;
    catalog.refresh(&mut inv);
    assert!(catalog.loading && !catalog.failed);
    inv.queue.clear();
    inv.failed(&[folder]); // Fetch failures do not increment the inventory generation.
    catalog.refresh(&mut inv);
    assert!(catalog.failed);
    assert_eq!(catalog.selected(set.id), Some(&set));
    catalog.refresh(&mut inv);
    assert!(inv.queue.is_empty(), "failed fetch must wait for an explicit reload");
    catalog.reload(&mut inv);
    catalog.refresh(&mut inv);
    assert!(!catalog.failed);
    assert!(inv.queue.iter().any(|(id, _)| *id == folder));
}

#[test]
fn locked_operation_targets_are_never_removed_but_stay_editable_like_the_legacy_viewer() {
    let (inv, mut set) = fixture();
    let none = std::collections::HashSet::new();
    set.name = "Renamed".into();
    let rename = inventory::save_set(&inv, &set).expect("rename");
    assert!(inventory::editable(&inv, &rename, &none));
    // LLFolderBridge::isProtected holds a folder in place, not its name nor
    // its contents
    assert!(inventory::editable(&inv, &rename, &std::collections::HashSet::from([set.id])));
    let config = &set.states[&State::Standing];
    let cycle = inventory::save_cycle(&inv, State::Standing, config).expect("cycle");
    assert!(inventory::editable(&inv, &cycle, &std::collections::HashSet::from([config.folder])));
    let a = &config.steps[0].members[0];
    let remove = inventory::remove(&inv, a.link).expect("remove");
    assert!(inventory::editable(&inv, &remove, &none));
    assert!(!inventory::editable(&inv, &remove, &std::collections::HashSet::from([a.link])));
    let add = inventory::add(&inv, &set, State::Walking, a.original, None).expect("add");
    assert!(inventory::editable(&inv, &add, &std::collections::HashSet::from([a.original])));
    assert!(inventory::editable(&inv, &add, &std::collections::HashSet::from([set.id])));
}

#[test]
fn swim_motor_uses_ao_selection_and_broadcasts_it_without_changing_raw_signals() {
    let (_, set) = fixture();
    let now = Instant::now();
    let stand = signal(State::Standing, now);
    let raw = [stand];
    let swim = signal(State::SwimmingForward, now);
    let mut f = frame(&raw);
    f.swim_hold = Some((State::SwimmingForward, swim));
    let mut runtime = Runtime::default();
    let asset = step(&set, State::SwimmingForward, 0);
    let (pose, commands) = runtime.update(Some(&set), f, now, |_| true, |_| 0);
    assert_eq!(runtime.current, Some(State::SwimmingForward));
    assert!(commands.contains(&(asset, true)));
    assert!(pose.iter().any(|a| a.id == asset));
    assert!(!pose.contains(&stand));
    assert_eq!(raw, [stand]);
    let mut f = frame(&raw);
    f.swim_hold = Some((State::SwimmingForward, swim));
    f.enabled = false;
    let (pose, commands) = runtime.update(Some(&set), f, now + Duration::from_millis(100), |_| true, |_| 0);
    assert!(commands.is_empty(), "the swimming owner survives ordinary AO disable");
    assert!(pose.iter().any(|a| a.id == asset));
    assert!(!pose.contains(&stand));
}

#[test]
fn swimming_requires_all_eight_resolved_lists_in_the_selected_aurora_set() {
    let (mut inv, set) = fixture();
    let mut catalog = inventory::Catalog::default();
    catalog.refresh(&mut inv);
    assert!(catalog.swimming_ready(set.id));
    for state in State::CORE_SWIMMING {
        let mut incomplete = set.clone();
        incomplete.states.remove(&state);
        assert_eq!(incomplete.core_swimming_slots(), State::CORE_SWIMMING.len() - 1);
        let mut broken = set.clone();
        broken.states.get_mut(&state).expect("slot").steps[0].members[0].asset = Uuid::nil();
        assert_eq!(broken.core_swimming_slots(), State::CORE_SWIMMING.len() - 1);
    }
    // an original not known yet: the set is not complete, but may be soon
    let original = set.states[&State::CORE_SWIMMING[0]].steps[0].members[0].original;
    inv.items.remove(&original);
    let mut waiting = inventory::Catalog::default();
    waiting.refresh(&mut inv);
    assert!(!waiting.swimming_ready(set.id) && !waiting.settled(set.id));
    // another set selected, with no swimming: nothing to wait for
    let other = Set::new("Another".into());
    waiting.sets.push(other.clone());
    assert!(!waiting.swimming_ready(other.id) && waiting.settled(other.id));
    // the server says it is gone: known, and not ready
    inv.items_missing(vec![original]);
    let mut gone = inventory::Catalog::default();
    gone.refresh(&mut inv);
    assert!(!gone.swimming_ready(set.id) && gone.settled(set.id));
    let empty = Set::new("No swimming".into());
    let id = empty.id;
    catalog.sets.push(empty);
    assert!(!catalog.swimming_ready(id), "another complete set cannot unlock this selection");
    assert!(catalog.settled(id));
    catalog.loading = true;
    assert!(!catalog.swimming_ready(set.id) && !catalog.settled(set.id));
    catalog.loading = false;
    catalog.failed = true;
    assert!(!catalog.swimming_ready(set.id));
}

#[test]
fn adding_to_a_swimming_list_appends_without_replacing_links_or_originals() {
    use crate::world::inventory::actions;
    let (mut inv, set) = fixture();
    let original = set.swimming_animation(State::SwimmingDown).expect("animation").original;
    let old = set.states[&State::Floating].clone();
    let before = format!("{:?}", inv.items[&original]);
    let change = inventory::add(&inv, &set, State::Floating, original, None).expect("append");
    assert!(inventory::editable(&inv, &change, &Default::default()));
    actions::demo_mutate(&mut inv, Uuid::from_u128(1), change).expect("saved");
    let mut catalog = inventory::Catalog::default();
    catalog.refresh(&mut inv);
    let after = catalog.selected(set.id).expect("set");
    assert_eq!(after.states[&State::Floating].folder, old.folder);
    assert_eq!(after.states[&State::Floating].steps.len(), old.steps.len() + 1);
    assert_eq!(after.states[&State::Floating].steps[0], old.steps[0]);
    assert_eq!(format!("{:?}", inv.items[&original]), before);
    assert!(catalog.swimming_ready(set.id));
}

#[test]
fn adding_to_an_ordered_state_sends_only_the_link() {
    use crate::world::inventory::actions;
    use aurora_net::inventory::operations::Operation;
    let (mut inv, set) = fixture();
    let reload = |inv: &mut Inventory| {
        let mut catalog = inventory::Catalog::default();
        catalog.refresh(inv);
        catalog.selected(set.id).expect("set").clone()
    };
    let patches = |ops: &[Operation]| -> Vec<(Uuid, String)> {
        ops.iter()
            .filter_map(|op| match op {
                Operation::Patch { id, body, .. } => {
                    Some((*id, format!("{}{}", body["desc"].to_string_value(), body["name"].to_string_value())))
                }
                _ => None,
            })
            .collect()
    };
    let walk = set.states[&State::Walking].steps[0].members[0].original;
    let change = inventory::add(&inv, &set, State::Standing, walk, None).expect("add");
    actions::demo_mutate(&mut inv, Uuid::from_u128(1), change).expect("saved");
    let mut set = reload(&mut inv);
    let steps = set.states[&State::Standing].steps.clone();
    assert_eq!(steps.iter().map(|s| s.order).collect::<Vec<_>>(), [0, 1, 2]);
    // AOEngine::addAnimation: one link, no rewrite of the stands already there
    let change = inventory::add(&inv, &set, State::Standing, walk, None).expect("add");
    assert!(
        matches!(change.operations.as_slice(), [Operation::Links { links, .. }] if links[0].desc == "3"),
        "{:?}",
        change.operations
    );
    // updateSortOrder rewrites only the entry out of place
    inv.items.get_mut(&steps[2].id).expect("link").desc = "5".into();
    set = reload(&mut inv);
    let change = inventory::add(&inv, &set, State::Standing, walk, None).expect("add");
    let rewritten = patches(&change.operations);
    assert_eq!(rewritten.len(), 1);
    assert_eq!(rewritten[0], (steps[2].id, "2".into()));
    assert!(matches!(change.operations.last(), Some(Operation::Links { links, .. }) if links[0].desc == "3"));
    // the same inside a group, and for the group folder's OR value
    let selected = steps[..2].iter().map(|s| s.id).collect();
    let (change, group) = inventory::editor::combine(&inv, &set, State::Standing, "Together", false, &selected).expect("group");
    let reply = actions::demo_mutate(&mut inv, Uuid::from_u128(1), change).expect("saved");
    set = reload(&mut inv);
    let group = reply.created.get(&group).copied().unwrap_or(group);
    let change = inventory::add(&inv, &set, State::Standing, walk, Some(group)).expect("add to group");
    assert!(
        matches!(change.operations.as_slice(), [Operation::Links { links, .. }] if links[0].desc == "2"),
        "{:?}",
        change.operations
    );
    inv.folders.get_mut(&group).expect("group").info.name = "Together:OR7".into();
    set = reload(&mut inv);
    let change = inventory::add(&inv, &set, State::Standing, walk, None).expect("add");
    let rewritten = patches(&change.operations);
    assert_eq!(rewritten.len(), 2, "{rewritten:?}");
    assert!(rewritten.contains(&(group, "Together:OR1".into())));
}

#[test]
fn every_swimming_context_broadcasts_its_selected_animation_and_hands_back_on_exit() {
    let (_, mut set) = fixture();
    for (index, state) in State::SWIMMING.into_iter().enumerate() {
        set.states.get_mut(&state).expect("slot").steps[0].members[0].asset = Uuid::from_u128(0x123000 + index as u128);
    }
    let now = Instant::now();
    let raw = [signal(State::Falling, now)];
    let mut runtime = Runtime::default();
    runtime.paused = true;
    let mut previous = None;
    for (index, state) in State::SWIMMING.into_iter().enumerate() {
        let time = now + Duration::from_secs(index as u64);
        let mut f = frame(&raw);
        f.enabled = false;
        f.swim_hold = Some((state, signal(state, time)));
        let (pose, commands) = runtime.update(Some(&set), f, time, |_| true, |_| 0);
        let asset = set.swimming_animation(state).expect("selected asset").asset;
        assert!(commands.contains(&(asset, true)));
        if let Some(previous) = previous {
            assert!(commands.contains(&(previous, false)));
        }
        assert_eq!(pose.iter().map(|a| a.id).collect::<Vec<_>>(), vec![asset]);
        previous = Some(asset);
    }
    let mut f = frame(&raw);
    f.enabled = false;
    let (pose, commands) = runtime.update(Some(&set), f, now + Duration::from_secs(10), |_| true, |_| 0);
    assert!(commands.contains(&(previous.expect("last animation"), false)));
    assert_eq!(pose, raw);
}

#[test]
fn completed_water_transition_does_not_loop_with_regular_ao_off_and_replays_on_a_new_entry() {
    let (_, set) = fixture();
    let now = Instant::now();
    let mut runtime = Runtime::default();
    let asset = set.swimming_animation(State::WaterEntry).expect("entry animation").asset;
    let mut f = frame(&[]);
    f.enabled = false;
    let start = signal(State::WaterEntry, now);
    f.swim_hold = Some((State::WaterEntry, start));
    assert!(runtime.update(Some(&set), f, now, |_| true, |_| 0).1.contains(&(asset, true)));
    runtime.finished(asset);
    let mut f = frame(&[]);
    f.enabled = false;
    f.swim_hold = Some((State::WaterEntry, start));
    let (pose, commands) = runtime.update(Some(&set), f, now + Duration::from_millis(500), |_| true, |_| 0);
    assert!(
        commands.is_empty() && pose.is_empty(),
        "a finished transition must not be replayed on the next frame"
    );
    let mut f = frame(&[]);
    f.enabled = false;
    runtime.update(Some(&set), f, now + Duration::from_secs(1), |_| true, |_| 0);
    let mut f = frame(&[]);
    f.enabled = false;
    f.swim_hold = Some((State::WaterEntry, signal(State::WaterEntry, now + Duration::from_secs(2))));
    assert!(
        runtime
            .update(Some(&set), f, now + Duration::from_secs(2), |_| true, |_| 0)
            .1
            .contains(&(asset, true))
    );
}

#[test]
fn optional_water_slots_preserve_old_sets_and_forward_fallbacks() {
    let (_, mut set) = fixture();
    for state in State::SWIMMING.into_iter().filter(|s| !State::CORE_SWIMMING.contains(s)) {
        set.states.remove(&state);
    }
    assert!(set.swimming_ready());
    assert_eq!(set.swimming_slots(), 8);
    let now = Instant::now();
    {
        let state = State::UnderwaterSwimming;
        let mut runtime = Runtime::default();
        let mut f = frame(&[]);
        f.enabled = false;
        f.swim_hold = Some((state, signal(state, now)));
        let (pose, commands) = runtime.update(Some(&set), f, now, |_| true, |_| 0);
        let forward = step(&set, State::SwimmingForward, 0);
        assert!(pose.iter().any(|a| a.id == forward));
        assert!(commands.contains(&(forward, true)));
    }
    for state in State::SWIMMING.into_iter().chain(State::LEGACY_SWIMMING) {
        assert_eq!(State::parse(state.name()), Some(state));
    }
}

#[test]
fn an_authored_water_recovery_stops_the_hold_without_starting_priority_six_swimming() {
    let (_, set) = fixture();
    let now = Instant::now();
    let mut runtime = Runtime::default();
    let mut f = frame(&[]);
    f.swim_hold = Some((State::WaterDiveEntry, signal(State::WaterDiveEntry, now)));
    runtime.update(Some(&set), f, now, |_| true, |_| 0);
    let held = step(&set, State::WaterDiveEntry, 0);
    let mut f = frame(&[]);
    f.swim_outro = true;
    f.swim_hold = Some((State::UnderwaterFloating, signal(State::UnderwaterFloating, now)));
    let (_, commands) = runtime.update(Some(&set), f, now + Duration::from_millis(180), |_| true, |_| 0);
    assert!(commands.contains(&(held, false)));
    assert!(commands.iter().all(|(_, start)| !start));
}

/// Issue #2700: like the Legacy AO (LLVOAvatar::startMotion, then
/// AOEngine::override), ours leaves the stock sit to the simulator and only
/// adds its sit and cover. The simulator's lists decide: a failed teleport
/// keeps the stock sit and the AO's sit; a teleport that unseats us drops the
/// stock sit, which ends the AO's sit with no stock state restored; an
/// arrival list still carrying the stock sit keeps it only while listed. A
/// teleport the simulator started unseats us after the arrival, which is the
/// same list. A new sit afterwards is an ordinary sit.
#[test]
fn the_stock_sit_stays_to_the_simulator_and_its_stop_ends_the_ao_sit() {
    let (_, set) = fixture();
    let now = Instant::now();
    let at = |ms: u64| now + Duration::from_millis(ms);
    let sit_override = step(&set, State::Sitting, 0);
    let seated = |r: &mut Runtime, start: Instant| {
        let raw = [PlayingAnimation::from_signal(State::Sitting.motion(), 1, start, None)];
        let mut f = frame(&raw);
        f.on_object = true;
        let (pose, cmd) = r.update(Some(&set), f, start, |_| true, |_| 0);
        // the base sit starts before the set's sit (#5767)
        assert_eq!(cmd, vec![(SIT_GENERIC, true), (sit_override, true)], "the stock sit is not stopped");
        assert!(
            !pose.iter().any(|a| a.id == State::Sitting.motion()),
            "nor drawn under the AO's sit"
        );
        // the simulator's echo: the stock sit, our sit and its cover
        let echo = [
            raw[0],
            PlayingAnimation::from_signal(sit_override, 2, start + Duration::from_millis(100), None),
            PlayingAnimation::from_signal(SIT_GENERIC, 3, start + Duration::from_millis(100), None),
        ];
        let mut f = frame(&echo);
        f.on_object = true;
        assert!(
            r.update(Some(&set), f, start + Duration::from_millis(100), |_| true, |_| 0)
                .1
                .is_empty()
        );
        assert_eq!(r.current, Some(State::Sitting));
        echo
    };
    let ends_the_sit = |cmd: &[(Uuid, bool)]| {
        cmd.contains(&(sit_override, false))
            && cmd.contains(&(SIT_GENERIC, false))
            && !cmd.contains(&(sit_override, true))
            && !cmd.iter().any(|(id, _)| *id == State::Sitting.motion())
    };

    let mut r = Runtime::default();
    let echo = seated(&mut r, now);
    // a failed teleport: off the seat locally (teleportCore), still seated
    // for the simulator, which keeps listing the stock sit
    assert!(r.update(Some(&set), frame(&echo), at(200), |_| true, |_| 0).1.is_empty());
    assert_eq!(r.current, Some(State::Sitting));
    // the teleport unseats us: the stock sit leaves the list
    let after = [echo[1], echo[2]];
    let (pose, cmd) = r.update(Some(&set), frame(&after), at(3000), |_| true, |_| 0);
    assert!(ends_the_sit(&cmd), "{cmd:?}");
    assert_ne!(r.current, Some(State::Sitting));
    assert!(!pose.iter().any(|a| a.id == sit_override || a.id == SIT_GENERIC));
    // the next walk is an ordinary walk
    let walk = [signal(State::Walking, at(4000))];
    let (_, cmd) = r.update(Some(&set), frame(&walk), at(4000), |_| true, |_| 0);
    assert_eq!(r.current, Some(State::Walking));
    assert!(cmd.contains(&(step(&set, State::Walking, 0), true)));

    // the arrival list still carries the stock sit, then drops it
    let mut r = Runtime::default();
    let echo = seated(&mut r, now);
    let mut f = frame(&echo);
    f.region = Some(2);
    r.update(Some(&set), f, at(3000), |_| true, |_| 0);
    assert_eq!(r.current, Some(State::Sitting), "overridden while listed");
    let after = [echo[1], echo[2]];
    let mut f = frame(&after);
    f.region = Some(2);
    let (_, cmd) = r.update(Some(&set), f, at(3200), |_| true, |_| 0);
    assert!(ends_the_sit(&cmd), "{cmd:?}");
    let mut f = frame(&[]);
    f.region = Some(2);
    r.update(Some(&set), f, at(5000), |_| true, |_| 0);
    assert_ne!(r.current, Some(State::Sitting), "and stays ended");

    // sitting on an object again is an ordinary sit
    let echo = seated(&mut r, at(6000));
    let mut f = frame(&echo);
    f.on_object = true;
    assert!(r.update(Some(&set), f, at(9000), |_| true, |_| 0).1.is_empty());
    assert_eq!(r.current, Some(State::Sitting), "held while the simulator lists it");
}

/// The changes held back after a teleport to another region are sent as
/// their net result: the last change of each animation, stops first.
#[test]
fn held_changes_keep_the_last_change_of_each_animation() {
    let (a, b, c) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
    let mut held = Vec::new();
    runtime::hold_changes(&mut held, vec![(a, false), (b, true)]);
    runtime::hold_changes(&mut held, vec![(b, false), (c, true)]);
    runtime::hold_changes(&mut held, vec![(a, true)]);
    assert_eq!(held, vec![(b, false), (c, true), (a, true)]);
}

/// FloaterAO::handleDragAndDrop takes a selection of animations
/// (ACCEPT_YES_MULTI): one request links them all after the entries already
/// there, in name order; one entry that is not an animation refuses the batch.
#[test]
fn a_dropped_selection_of_animations_is_linked_in_one_request() {
    use crate::world::inventory::actions;
    use aurora_net::inventory::operations::Operation;
    let (mut inv, set) = fixture();
    let mut picked: Vec<Animation> = Vec::new();
    for config in set.states.values() {
        for a in config.steps.iter().flat_map(|s| &s.members) {
            if !picked.iter().any(|p| p.name == a.name) {
                picked.push(a.clone());
            }
        }
    }
    assert!(picked.len() >= 3, "the demo set has several animations");
    let picked = &picked[..3];
    let mut ids: Vec<Uuid> = picked.iter().map(|a| a.original).collect();
    ids.reverse();
    let mut names: Vec<String> = picked.iter().map(|a| a.name.clone()).collect();
    names.sort_by_key(|n| n.to_lowercase());
    let before = set.states[&State::Standing].steps.len();

    // the same entry twice is linked once
    let mut doubled = ids.clone();
    doubled.push(ids[0]);
    let change = inventory::add_many(&inv, &set, State::Standing, &doubled, None).expect("batch");
    let [Operation::Links { parent, links }] = change.operations.as_slice() else {
        panic!("one links request: {:?}", change.operations)
    };
    assert_eq!(*parent, set.states[&State::Standing].folder);
    assert_eq!(links.iter().map(|l| l.name.clone()).collect::<Vec<_>>(), names);
    assert_eq!(
        links.iter().map(|l| l.desc.clone()).collect::<Vec<_>>(),
        (before..before + 3).map(|n| n.to_string()).collect::<Vec<_>>()
    );
    assert!(inventory::editable(&inv, &change, &Default::default()));
    actions::demo_mutate(&mut inv, Uuid::from_u128(1), change).expect("saved");
    let mut catalog = inventory::Catalog::default();
    catalog.refresh(&mut inv);
    let steps = &catalog.selected(set.id).expect("set").states[&State::Standing].steps;
    assert_eq!(steps.len(), before + 3);
    assert_eq!(steps[before..].iter().map(|s| s.name.clone()).collect::<Vec<_>>(), names);

    // a folder, an unknown id or nothing at all: the whole batch is refused
    for refused in [vec![ids[0], set.id], vec![Uuid::from_u128(0xdead), ids[1]], vec![]] {
        let reason = inventory::add_many(&inv, &set, State::Standing, &refused, None).expect_err("refused");
        assert_eq!(reason, aurora_i18n::tr!("ao-not-animation"));
    }

    // a state with no folder yet gets it once, holding the whole batch
    let empty = State::ALL
        .into_iter()
        .find(|s| !set.states.contains_key(s))
        .expect("a state without a folder");
    let change = inventory::add_many(&inv, &set, empty, &ids, None).expect("new state");
    let folders: Vec<Uuid> = change
        .operations
        .iter()
        .filter_map(|op| match op {
            Operation::Folder { id, parent, .. } if *parent == set.id => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(folders.len(), 1, "{:?}", change.operations);
    assert!(matches!(
        change.operations.last(),
        Some(Operation::Links { parent, links }) if *parent == folders[0] && links.len() == 3 && links[0].desc == "0"
    ));
}

/// "Your sets" keeps the order the user dragged, the sets not placed after
/// it by name; a move keeps the whole order as shown.
#[test]
fn the_set_order_is_kept_and_new_sets_follow_by_name() {
    let set = |n: u128, name: &str| Set {
        id: Uuid::from_u128(n),
        name: name.into(),
        sits: false,
        smart: false,
        mouselook: false,
        default: false,
        states: HashMap::new(),
    };
    let sets = [set(1, "Alpha"), set(2, "Beta"), set(3, "Gamma")];
    let mut account = Account::default();
    let names = |a: &Account| a.ordered(&sets).iter().map(|s| s.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&account), ["Alpha", "Beta", "Gamma"], "by name at first");
    let shown: Vec<Uuid> = account.ordered(&sets).iter().map(|s| s.id).collect();
    account.move_set(&shown, 2, 0);
    assert_eq!(names(&account), ["Gamma", "Alpha", "Beta"]);
    // a set made later, and one gone: placed after, by name
    let more = [set(1, "Alpha"), set(3, "Gamma"), set(4, "Delta")];
    let names: Vec<_> = account.ordered(&more).iter().map(|s| s.name.clone()).collect();
    assert_eq!(names, ["Gamma", "Alpha", "Delta"]);
}

/// The demo set with a turn animation (it has none) and a cycling walk.
fn walk_and_turn_set() -> Set {
    let (_, mut set) = fixture();
    let walking = set.states.get_mut(&State::Walking).expect("walk");
    walking.cycle.cycle = true;
    let mut second = walking.steps[0].clone();
    second.id = Uuid::from_u128(0x7004);
    second.members.truncate(1);
    second.members[0].asset = Uuid::from_u128(0x7003);
    walking.steps.push(second);
    let mut turning = walking.clone();
    turning.folder = Uuid::from_u128(0x7001);
    turning.steps.truncate(1);
    turning.steps[0].members.truncate(1);
    turning.steps[0].members[0].asset = Uuid::from_u128(0x7002);
    set.states.insert(State::TurningLeft, turning);
    set
}

/// Second Life swaps the walk for a turn, and maybe back, as the keys change.
/// The drawn avatar (the real `AgentState`, with Firestorm's movement) still
/// slides to its stop, even when the simulator stopped it at once: the AO's
/// walk stays until then, and the turn plays after it.
#[test]
fn the_walk_stays_through_a_turn_signal_until_the_avatar_has_stopped() {
    let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    let with_turn = walk_and_turn_set();
    let mut without_turn = with_turn.clone();
    without_turn.states.remove(&State::TurningLeft);
    for (set, turn_clip) in [(&with_turn, true), (&without_turn, false)] {
        // `back`: when the simulator walks us again, ms after the swap
        for back in [None, Some(67), Some(234)] {
            let case = format!("turn clip {turn_clip}, back {back:?}");
            let base = Instant::now();
            let at = |ms: u64| base + Duration::from_millis(ms);
            let (swap, dt) = (1000, 1.0f32 / 60.0);
            world.agent = Default::default();
            world.agent.set_predicting(false);
            let mut server = glam::Vec3::new(10.0, 10.0, 20.0);
            world
                .agent
                .on_server_update_simulated(server, glam::Vec3::ZERO, glam::Vec3::ZERO, false, true, at(0));
            let mut runtime = Runtime::default();
            let mut listed: Option<PlayingAnimation> = None;
            let mut sent = Vec::new();
            let mut last = world.agent.position;
            let mut walk = None;
            let mut turn_at = None;
            for n in 1..=150 {
                let ms = n * 1000 / 60;
                let walking = ms < swap || back.is_some_and(|b| ms >= swap + b);
                let velocity = glam::Vec3::X * if walking { 3.2 } else { 0.0 };
                server += velocity * dt;
                world
                    .agent
                    .on_server_update_simulated(server, velocity, glam::Vec3::ZERO, false, true, at(ms));
                world.agent.update(&Default::default(), false, dt, 5.0);
                let state = if walking { State::Walking } else { State::TurningLeft };
                if listed.is_none_or(|l| l.id != state.motion()) {
                    listed = Some(PlayingAnimation::from_signal(state.motion(), n as i32, at(ms), None));
                }
                let raw = [listed.expect("a signal")];
                let frame = Frame {
                    moving: world.own_motion_moving(),
                    ..frame(&raw)
                };
                let (pose, commands) = runtime.update(Some(set), frame, at(ms), |_| true, |_| 0);
                let speed = world.agent.position.distance(last) / dt;
                last = world.agent.position;
                let walk = *walk.get_or_insert_with(|| {
                    step(
                        set,
                        State::Walking,
                        runtime.index(State::Walking, set.states[&State::Walking].folder),
                    )
                });
                if ms >= swap {
                    sent.extend(commands);
                    let clip = pose.iter().any(|a| {
                        set.states[&State::Walking]
                            .steps
                            .iter()
                            .any(|s| s.members.iter().any(|m| m.asset == a.id))
                    });
                    assert!(
                        clip || speed < 1.0,
                        "{case}: slides at {speed:.1} m/s, {} ms after the swap",
                        ms - swap
                    );
                    if runtime.current == Some(State::TurningLeft) {
                        turn_at.get_or_insert(ms - swap);
                    }
                }
                if back == Some(67) {
                    assert!(pose.iter().any(|a| a.id == walk), "{case}: the same walk goes on");
                }
            }
            // whether the stock turn is stopped is `stop_region_signal`'s rule
            let stock = (State::TurningLeft.motion(), false);
            assert!(
                sent.iter().filter(|c| **c == stock).count() <= 1 + back.is_some() as usize,
                "{case}: {sent:?}"
            );
            sent.retain(|c| *c != stock);
            match back {
                // back before it had stopped: the walk is not sent again
                Some(67) => assert!(sent.is_empty() && turn_at.is_none(), "{case}: {sent:?}"),
                Some(_) => assert_eq!(runtime.current, Some(State::Walking), "{case}"),
                None => {
                    let turn_at = turn_at.expect("the turn plays once the avatar has stopped");
                    assert!(turn_at < 300, "{case}: the walk went on for {turn_at} ms");
                    let walk = walk.expect("a walk");
                    let mut expected = vec![(walk, false)];
                    if turn_clip {
                        expected.push((step(set, State::TurningLeft, 0), true));
                    }
                    assert_eq!(sent, expected, "{case}: each start and stop once");
                }
            }
        }
    }
}

fn moving(raw: &[PlayingAnimation]) -> Frame<'_> {
    Frame {
        moving: true,
        ..frame(raw)
    }
}

#[test]
fn a_turn_on_the_spot_plays_at_once() {
    let set = walk_and_turn_set();
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    // `moving`: a moving floor carries the avatar
    for (first, moving) in [(None, false), (Some(State::Standing), false), (Some(State::Standing), true)] {
        let mut runtime = Runtime::default();
        let raw = first.map(|state| [signal(state, now)]);
        let raw = raw.as_ref().map_or(&[][..], |raw| &raw[..]);
        runtime.update(Some(&set), Frame { moving, ..frame(raw) }, now, |_| true, |_| 0);
        let raw = [signal(State::TurningLeft, at(100))];
        let (pose, _) = runtime.update(Some(&set), Frame { moving, ..frame(&raw) }, at(100), |_| true, |_| 0);
        assert_eq!(runtime.current, Some(State::TurningLeft));
        assert!(pose.iter().any(|a| a.id == step(&set, State::TurningLeft, 0)));
    }
    // and after a walk, once the avatar has stopped
    let mut runtime = Runtime::default();
    runtime.update(Some(&set), frame(&[signal(State::Walking, now)]), now, |_| true, |_| 0);
    runtime.update(Some(&set), frame(&[signal(State::TurningLeft, at(100))]), at(100), |_| true, |_| 0);
    assert_eq!(runtime.current, Some(State::TurningLeft));
}

#[test]
fn only_a_turn_waits_for_the_moving_avatar() {
    let set = walk_and_turn_set();
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    for walk in [State::Walking, State::Running, State::CrouchWalk] {
        for next in [
            State::Standing,
            State::Crouching,
            State::PreJumping,
            State::Jumping,
            State::Falling,
            State::SoftLanding,
            State::Landing,
            State::Sitting,
            State::GroundSit,
            State::Flying,
            State::Hovering,
        ] {
            // straight from the walk, and while a turn waits
            for turn in [false, true] {
                let mut runtime = Runtime::default();
                runtime.update(Some(&set), moving(&[signal(walk, now)]), now, |_| true, |_| 0);
                if turn {
                    runtime.update(Some(&set), moving(&[signal(State::TurningLeft, at(50))]), at(50), |_| true, |_| 0);
                    assert_eq!(runtime.current, Some(walk), "{walk:?} stays through the turn");
                }
                runtime.update(Some(&set), moving(&[signal(next, at(100))]), at(100), |_| true, |_| 0);
                assert_eq!(runtime.current, Some(next), "{walk:?} > {next:?}, turn {turn}");
            }
        }
        // a seat, another region (a teleport), the AO off or paused
        for case in 0..4 {
            let mut runtime = Runtime::default();
            runtime.update(Some(&set), moving(&[signal(walk, now)]), now, |_| true, |_| 0);
            let raw = [signal(State::TurningLeft, at(50))];
            runtime.paused = case == 3;
            let frame = Frame {
                on_object: case == 0,
                region: Some(if case == 1 { 2 } else { 1 }),
                enabled: case != 2,
                ..moving(&raw)
            };
            runtime.update(Some(&set), frame, at(50), |_| true, |_| 0);
            assert_eq!(runtime.current, Some(State::TurningLeft), "{walk:?}, case {case}");
        }
    }
    // a walk that comes back beside an older stand is still the newest
    let mut runtime = Runtime::default();
    for (ms, raw) in [
        (0, &[signal(State::Walking, now)][..]),
        (50, &[signal(State::TurningLeft, at(50))][..]),
        (100, &[signal(State::Standing, at(60)), signal(State::Walking, at(100))][..]),
    ] {
        runtime.update(Some(&set), moving(raw), at(ms), |_| true, |_| 0);
        assert_eq!(runtime.current, Some(State::Walking), "at {ms} ms");
    }
    // a walk the AO does not replace leaves its turn as before
    let mut set = set;
    set.states.remove(&State::Walking);
    let mut runtime = Runtime::default();
    runtime.update(Some(&set), moving(&[signal(State::Walking, now)]), now, |_| true, |_| 0);
    runtime.update(Some(&set), moving(&[signal(State::TurningLeft, at(50))]), at(50), |_| true, |_| 0);
    assert_eq!(runtime.current, Some(State::TurningLeft));
}

#[test]
fn a_turn_on_a_moving_floor_ends_the_walk_after_a_second() {
    let set = walk_and_turn_set();
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    let mut runtime = Runtime::default();
    runtime.update(Some(&set), moving(&[signal(State::Walking, now)]), now, |_| true, |_| 0);
    for (ms, state) in [(100, State::Walking), (1000, State::Walking), (1150, State::TurningLeft)] {
        runtime.update(Some(&set), moving(&[signal(State::TurningLeft, at(100))]), at(ms), |_| true, |_| 0);
        assert_eq!(runtime.current, Some(state), "at {ms} ms");
    }
}

/// The stock turn stays on the region (#5908): when it ends while the avatar
/// still slides, the walk goes on under it (#6885), and the stand the AO
/// stopped comes back once the avatar has stopped.
#[test]
fn a_turn_that_ends_while_the_avatar_slides_keeps_the_walk_then_the_stand() {
    let set = walk_and_turn_set();
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    let mut runtime = Runtime::default();
    let mut sent = Vec::new();
    for (ms, raw, moving, expected) in [
        (0, &[signal(State::Standing, now)][..], false, State::Standing),
        (100, &[signal(State::Walking, at(100))][..], true, State::Walking),
        (200, &[signal(State::TurningLeft, at(200))][..], true, State::Walking),
        (250, &[][..], true, State::Walking),
        (300, &[][..], false, State::Standing),
        (400, &[][..], false, State::Standing),
    ] {
        let (_, commands) = runtime.update(Some(&set), Frame { moving, ..frame(raw) }, at(ms), |_| true, |_| 0);
        sent.extend(commands);
        assert_eq!(runtime.current, Some(expected), "at {ms} ms");
    }
    assert!(
        !sent.contains(&(State::Standing.motion(), true)),
        "the stock stand stays stopped: {sent:?}"
    );
}

/// The walk kept under a turn that ended mid-slide lasts as long as the
/// turn's hold: the update where the hold runs out goes to the stand, never
/// back to the turn.
#[test]
fn a_turn_held_under_the_walk_ends_on_the_stand_when_its_hold_runs_out() {
    let set = walk_and_turn_set();
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    let mut runtime = Runtime::default();
    for (ms, raw, expected) in [
        (0, &[signal(State::Standing, now)][..], State::Standing),
        (100, &[signal(State::Walking, at(100))][..], State::Walking),
        (200, &[signal(State::TurningLeft, at(200))][..], State::Walking),
        (250, &[][..], State::Walking),
        (1150, &[][..], State::Walking),
        (1200, &[][..], State::Standing),
        (1250, &[][..], State::Standing),
    ] {
        let moving = ms >= 100;
        runtime.update(Some(&set), Frame { moving, ..frame(raw) }, at(ms), |_| true, |_| 0);
        assert_eq!(runtime.current, Some(expected), "at {ms} ms");
    }
}

/// Second Life can end a turn without listing the stand the AO stopped. The
/// avatar keeps an animation of the AO then, also when the turn ended under
/// the walk; and a stand the AO never stopped is never started.
#[test]
fn a_turn_that_ends_under_the_walk_keeps_an_ao_animation() {
    let with_stand = walk_and_turn_set();
    let mut without_stand = with_stand.clone();
    without_stand.states.remove(&State::Standing);
    let mut walk_only = without_stand.clone();
    walk_only.states.remove(&State::TurningLeft);
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    // the last: the AO's stands, and its turns with them, switched off
    for (set, stands, stand) in [
        (&with_stand, true, true),
        (&without_stand, true, false),
        (&walk_only, true, false),
        (&with_stand, false, false),
    ] {
        let mut runtime = Runtime::default();
        runtime.stands = stands;
        let mut sent = Vec::new();
        for (ms, raw, moving) in [
            (0, &[signal(State::Standing, now)][..], false),
            (100, &[signal(State::Walking, at(100))][..], true),
            (200, &[signal(State::TurningLeft, at(200))][..], true),
            (250, &[][..], true),
            (300, &[][..], false),
            (400, &[][..], false),
        ] {
            let (pose, commands) = runtime.update(Some(set), Frame { moving, ..frame(raw) }, at(ms), |_| true, |_| 0);
            sent.extend(commands);
            for stock in [State::Standing, State::TurningLeft] {
                assert!(!sent.contains(&(stock.motion(), true)), "{stock:?} is never started: {sent:?}");
            }
            if ms == 200 {
                assert_eq!(runtime.current, Some(State::Walking));
                assert!(
                    !pose.iter().any(|a| a.id == State::TurningLeft.motion()),
                    "the stock turn is not drawn under the walk"
                );
            }
            if ms >= 200 && stand {
                let clips = runtime.current.and_then(|s| set.states.get(&s)).map(|c| &c.steps);
                assert!(
                    clips.is_some_and(|c| pose.iter().any(|a| c.iter().any(|s| s.members.iter().any(|m| m.asset == a.id)))),
                    "at {ms} ms: the AO's own animation, {:?}",
                    runtime.current
                );
            }
        }
    }
}

/// With Aurora's movement the walk starts with the key, and the answer to a
/// turn pressed just before it arrives later: the walk must not stop for it.
#[test]
fn a_late_turn_does_not_stop_the_walk_the_keys_started() {
    use crate::own_motion::{Locomotion, Moving};
    let set = walk_and_turn_set();
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    let still = Moving {
        flying: false,
        simulator: false,
        drawn: false,
    };
    let walk = Some(State::Walking.motion());
    let stand = signal(State::Standing, now);
    let turn = signal(State::TurningLeft, at(120));
    let walked = PlayingAnimation::from_signal(State::Walking.motion(), 7, at(200), None);
    let mut overlay = Locomotion::default();
    let mut runtime = Runtime::default();
    let mut sent = Vec::new();
    // the key at 100 ms, the turn's answer at 120 (too early for the drawn
    // avatar to be moving yet), the walk's at 200
    for (ms, base, wanted) in [
        (0, &[stand][..], None),
        (100, &[stand][..], walk),
        (120, &[turn][..], walk),
        (150, &[turn][..], walk),
        (200, &[walked][..], walk),
        (250, &[walked][..], walk),
    ] {
        let drawn = overlay.overlay(base, wanted, still, 0.8, at(ms));
        let raw = drawn.as_deref().unwrap_or(base);
        let (_, commands) = runtime.update(Some(&set), frame(raw), at(ms), |_| true, |_| 0);
        if ms > 100 {
            assert_eq!(runtime.current, Some(State::Walking), "at {ms} ms");
            sent.extend(commands);
        }
    }
    // the waiting turn is stopped, as `stop_region_signal` decides
    sent.retain(|c| *c != (State::TurningLeft.motion(), false));
    assert!(sent.is_empty(), "the walk starts once: {sent:?}");
}

/// Aurora's movement, with the keys let go into a turn and maybe pressed
/// again, at several pings: the simulator answers a round trip later, and
/// the avatar never slides without the AO's walk.
#[test]
fn with_aurora_movement_the_walk_stays_until_the_avatar_has_stopped() {
    use crate::own_motion::Intent;
    let set = walk_and_turn_set();
    let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    world.movement_complete = true;
    let me = world.agent_id;
    let (start, off, dt) = (1000, 2000, 1.0f32 / 60.0);
    for ping in [50, 200, 400] {
        for back in [None, Some(67), Some(234)] {
            let case = format!("ping {ping}, back {back:?}");
            let base = Instant::now();
            let at = |ms: u64| base + Duration::from_millis(ms);
            let forward = |ms: u64| (start..off).contains(&ms) || back.is_some_and(|b| ms >= off + b);
            let mut server = glam::Vec3::new(10.0, 10.0, 20.0);
            world.agent = Default::default();
            world.agent.set_predicting(false);
            world.update_own_locomotion(None, 0.0, at(0), None);
            world
                .agent
                .on_server_update_simulated(server, glam::Vec3::ZERO, glam::Vec3::ZERO, false, true, at(0));
            world.agent.set_predicting(true);
            let mut runtime = Runtime::default();
            let mut listed: Option<PlayingAnimation> = None;
            let mut last = world.agent.position;
            let mut sent = Vec::new();
            for n in 1..=210u64 {
                let ms = n * 1000 / 60;
                let answered = ms.saturating_sub(ping);
                let walking = forward(answered);
                let velocity = glam::Vec3::X * if walking { 3.2 } else { 0.0 };
                server += velocity * dt;
                world
                    .agent
                    .on_server_update_simulated(server, velocity, glam::Vec3::ZERO, false, true, at(ms));
                let state = match walking {
                    true => State::Walking,
                    false if answered >= off => State::TurningLeft,
                    false => State::Standing,
                };
                if listed.is_none_or(|l| l.id != state.motion()) {
                    listed = Some(PlayingAnimation::from_signal(state.motion(), n as i32, at(ms), None));
                }
                world.animations.insert(me, listed.into_iter().collect());
                let flags = if forward(ms) { aurora_net::control::AT_POS } else { 0 };
                let intent = Intent::from_flags(flags, 0.0, false);
                let rtt = ping as f32 / 1000.0;
                world.agent.step_prediction(intent, rtt, dt, at(ms));
                world.update_own_locomotion(intent, rtt + 0.6, at(ms), runtime.suppressed_locomotion());
                world.agent.update(&Default::default(), false, dt, 5.0);
                let frame = Frame {
                    moving: world.own_motion_moving(),
                    ..frame(world.own_signals())
                };
                let (pose, commands) = runtime.update(Some(&set), frame, at(ms), |_| true, |_| 0);
                let speed = world.agent.position.distance(last) / dt;
                last = world.agent.position;
                let walk = &set.states[&State::Walking].steps;
                let clip = pose.iter().any(|a| walk.iter().any(|s| s.members.iter().any(|m| m.asset == a.id)));
                assert!(clip || speed < 1.0, "{case}: slides at {speed:.1} m/s, {ms} ms");
                if ms >= off {
                    sent.extend(commands);
                }
            }
            sent.retain(|c| *c != (State::TurningLeft.motion(), false));
            match back {
                Some(67) => assert!(sent.is_empty(), "{case}: the walk is not sent again: {sent:?}"),
                Some(_) => assert_eq!(runtime.current, Some(State::Walking), "{case}"),
                None => assert_eq!(runtime.current, Some(State::TurningLeft), "{case}"),
            }
        }
    }
}

/// `walk_and_turn_set` with one state left with a step and a layer that play
/// nothing: empty, as the catalogue keeps them, or with only nil assets, which
/// it leaves out today but `Runtime::state_assets` skips too.
fn set_with_hollow(state: State, nil_members: bool) -> Set {
    let mut set = walk_and_turn_set();
    let config = set.states.get_mut(&state).expect("the state");
    config.steps.truncate(1);
    let mut members = std::mem::take(&mut config.steps[0].members);
    for member in &mut members {
        member.asset = Uuid::nil();
    }
    members.truncate(nil_members as usize);
    config.steps[0].members = members.clone();
    config.tracks = vec![Track {
        id: Uuid::from_u128(0x7005),
        name: "Layer".into(),
        cycle: Cycle::default(),
        members,
    }];
    set
}

/// A moving walk, a turn 100 ms later, the avatar stopped 100 ms after that:
/// the state the AO follows in the turn, its drawn animations and all it sent.
fn walk_into_a_turn(set: &Set) -> (Option<State>, Vec<PlayingAnimation>, Vec<(Uuid, bool)>) {
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    let mut runtime = Runtime::default();
    let mut sent = Vec::new();
    runtime.update(Some(set), moving(&[signal(State::Walking, now)]), now, |_| true, |_| 0);
    let raw = [signal(State::TurningLeft, at(100))];
    let (pose, commands) = runtime.update(Some(set), moving(&raw), at(100), |_| true, |_| 0);
    sent.extend(commands);
    let state = runtime.current;
    sent.extend(runtime.update(Some(set), frame(&raw), at(200), |_| true, |_| 0).1);
    (state, pose, sent)
}

fn assert_the_turn_plays_at_once(set: &Set) {
    let (state, pose, _) = walk_into_a_turn(set);
    assert_eq!(state, Some(State::TurningLeft), "nothing of the AO's walk to wait for");
    assert!(pose.iter().any(|a| a.id == step(set, State::TurningLeft, 0)));
}

fn assert_the_stock_turn_goes_on(set: &Set) {
    let (state, _, sent) = walk_into_a_turn(set);
    assert_eq!(state, Some(State::Walking), "the AO's walk is held");
    assert!(
        !sent.iter().any(|(id, _)| *id == State::TurningLeft.motion()),
        "nothing replaces the stock turn: {sent:?}"
    );
}

#[test]
fn an_empty_walk_group_does_not_hold_up_the_turn() {
    assert_the_turn_plays_at_once(&set_with_hollow(State::Walking, false));
}

#[test]
fn an_empty_turn_group_does_not_stop_the_stock_turn() {
    assert_the_stock_turn_goes_on(&set_with_hollow(State::TurningLeft, false));
}

#[test]
fn a_group_with_only_nil_assets_counts_as_empty() {
    // both are checked, so that one failure does not hide the other
    let walk = std::panic::catch_unwind(|| assert_the_turn_plays_at_once(&set_with_hollow(State::Walking, true)));
    let turn = std::panic::catch_unwind(|| assert_the_stock_turn_goes_on(&set_with_hollow(State::TurningLeft, true)));
    assert!(walk.is_ok() && turn.is_ok(), "walk {}, turn {}", walk.is_ok(), turn.is_ok());
}

#[test]
fn an_empty_group_beside_a_populated_one_still_counts() {
    // the animation in a step or in a layer, the empty group before or after it
    for (in_track, empty_first) in [(false, true), (false, false), (true, true), (true, false)] {
        let mut set = walk_and_turn_set();
        for state in [State::Walking, State::TurningLeft] {
            let hollow = set_with_hollow(state, false).states.remove(&state).expect("the state");
            let config = set.states.get_mut(&state).expect("the state");
            config.cycle.cycle = false;
            let full = config.steps.remove(0);
            let (empty, layer) = (hollow.steps[0].clone(), hollow.tracks[0].clone());
            let at = empty_first as usize;
            if in_track {
                let full = Track {
                    id: Uuid::from_u128(0x7006),
                    members: full.members,
                    ..layer.clone()
                };
                config.steps = vec![empty];
                config.tracks = vec![layer];
                config.tracks.insert(at, full);
            } else {
                config.steps = vec![empty];
                config.steps.insert(at, full);
                config.tracks = vec![layer];
            }
        }
        let (state, _, sent) = walk_into_a_turn(&set);
        let case = format!("layer {in_track}, empty first {empty_first}");
        assert_eq!(state, Some(State::Walking), "{case}: the walk is held");
        // an empty step that is the one chosen plays nothing, so it stops nothing
        let plays = in_track || !empty_first;
        let full = walk_and_turn_set();
        assert_eq!(
            sent.contains(&(step(&full, State::TurningLeft, 0), true)),
            plays,
            "{case}: the AO's turn plays after the walk: {sent:?}"
        );
        // whether a replaced turn is stopped at all is `stop_region_signal`'s rule
        assert_eq!(
            sent.contains(&(State::TurningLeft.motion(), false)),
            plays && runtime::stop_region_signal(State::TurningLeft, &frame(&[])),
            "{case}: the stock turn is stopped where the AO plays its own: {sent:?}"
        );
    }
}

#[test]
fn an_empty_turn_step_whose_turn_it_is_does_not_stop_the_stock_turn() {
    // the walk plays; the turn has one step that plays and one that is empty
    let off = Cycle::default();
    let next = Cycle {
        cycle: true,
        ..off.clone()
    };
    let random = Cycle {
        random: true,
        ..next.clone()
    };
    // a cycle enters on the step after its cursor, also the first time
    for (case, cycle, empty_first, stopped) in [
        ("no cycle", &off, true, false),
        ("the cycle goes to the empty step", &next, false, false),
        ("the cycle goes to the full step", &next, true, true),
        ("random, the empty step drawn", &random, true, false),
    ] {
        let mut set = walk_and_turn_set();
        let empty = set_with_hollow(State::TurningLeft, false).states[&State::TurningLeft].steps[0].clone();
        let config = set.states.get_mut(&State::TurningLeft).expect("the turn");
        config.cycle = cycle.clone();
        config.steps.truncate(1);
        config.steps.insert(!empty_first as usize, empty);
        let (state, _, sent) = walk_into_a_turn(&set);
        assert_eq!(state, Some(State::Walking), "{case}: the walk is held");
        let turn: Vec<_> = sent.into_iter().filter(|(id, _)| *id == State::TurningLeft.motion()).collect();
        // whether a replaced turn is stopped at all is `stop_region_signal`'s rule
        let stopped = stopped && runtime::stop_region_signal(State::TurningLeft, &frame(&[]));
        let expected = if stopped {
            vec![(State::TurningLeft.motion(), false)]
        } else {
            vec![]
        };
        assert_eq!(turn, expected, "{case}");
    }
}

#[test]
fn a_turn_that_waits_moves_no_cursor() {
    let mut set = walk_and_turn_set();
    let config = set.states.get_mut(&State::TurningLeft).expect("the turn");
    config.cycle = Cycle {
        cycle: true,
        random: true,
        seconds: 1.0,
    };
    let slot = config.folder;
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    let mut runtime = Runtime::default();
    runtime.update(Some(&set), moving(&[signal(State::Walking, now)]), now, |_| true, |_| 0);
    runtime.take_choices(Some(&set));
    let raw = [signal(State::TurningLeft, at(100))];
    for ms in [100, 120, 140] {
        runtime.update(
            Some(&set),
            moving(&raw),
            at(ms),
            |_| true,
            |_| panic!("a roll for a turn that waits"),
        );
        assert_eq!(runtime.current, Some(State::Walking), "the walk is held");
        assert_eq!(runtime.index(State::TurningLeft, slot), 0);
        assert_eq!(runtime.next_switch(State::TurningLeft, slot), None);
        assert_eq!(runtime.take_choices(Some(&set)), None);
    }
}

/// The base sit goes in before the set's sit, so that the scene, which puts
/// the motion started last in front, never lets it take the legs of a sit of
/// the same priority (#5767).
#[test]
fn the_base_sit_starts_before_the_sets_sit() {
    let (_, set) = fixture();
    let mut rt = Runtime::default();
    let now = Instant::now();
    let raw = [PlayingAnimation::from_signal(SIT_FEMALE, 1, now, None)];
    let mut on_object = frame(&raw);
    on_object.on_object = true;
    let (pose, changes) = rt.update(Some(&set), on_object, now, |_| true, |_| 0);
    assert_eq!(rt.current, Some(State::Sitting));
    let sit = step(&set, State::Sitting, 0);
    let order: Vec<_> = pose.iter().map(|a| a.id).collect();
    let base = order.iter().position(|id| *id == SIT_GENERIC).expect("the base sit plays");
    let own = order.iter().position(|id| *id == sit).expect("the set's sit plays");
    assert!(base < own, "the base sit is started first: {order:?}");
    let starts: Vec<_> = changes.iter().filter(|(_, start)| *start).map(|(id, _)| *id).collect();
    assert!(starts.contains(&SIT_GENERIC) && starts.contains(&sit), "{starts:?}");
}
