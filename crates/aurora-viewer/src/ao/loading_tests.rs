//! What our avatar shows while an animation of the AO downloads. The region is
//! simulated: it echoes what we send, and its own signals come and go.
use super::{runtime::Frame, runtime::Runtime, tests::*, *};
use crate::world::PlayingAnimation;
use std::time::{Duration, Instant};

const FIRST: Uuid = Uuid::from_u128(0x5001);
/// The stands that are not loaded. There are two: a stock stand we start
/// ourselves comes back from the region as a new signal, which moves the list
/// one further.
const LATE: [Uuid; 2] = [Uuid::from_u128(0x5002), Uuid::from_u128(0x5006)];

/// Three stands that take turns. The first entry plays the second one.
fn three_stands(seconds: f32) -> Set {
    let (_, mut set) = fixture();
    let config = set.states.get_mut(&State::Standing).expect("standing");
    config.cycle = Cycle {
        cycle: true,
        random: false,
        seconds,
    };
    config.steps.truncate(2);
    let mut third = config.steps[1].clone();
    third.id = Uuid::from_u128(0x5007);
    config.steps.push(third);
    for (step, id) in config.steps.iter_mut().zip([FIRST, LATE[0], LATE[1]]) {
        step.members.truncate(1);
        step.members[0].asset = id;
    }
    let mut turning = set.states[&State::Walking].clone();
    turning.folder = Uuid::from_u128(0x5003);
    turning.steps.truncate(1);
    turning.steps[0].members.truncate(1);
    turning.steps[0].members[0].asset = Uuid::from_u128(0x5004);
    set.states.insert(State::TurningLeft, turning);
    set
}

struct Rig {
    set: Set,
    runtime: Runtime,
    start: Instant,
    /// What the region lists for us.
    list: Vec<PlayingAnimation>,
    /// Everything sent, with its time.
    sent: Vec<(u64, Uuid, bool)>,
}

impl Rig {
    fn new(set: Set) -> Self {
        Self {
            set,
            runtime: Runtime::default(),
            start: Instant::now(),
            list: Vec::new(),
            sent: Vec::new(),
        }
    }

    /// The first entry into the stand plays `FIRST`, as a saved choice does.
    fn first_stand_first(&mut self) {
        let config = &self.set.states[&State::Standing];
        self.runtime = Runtime::with_choices(HashMap::from([(config.folder, config.steps[0].id)]));
    }

    /// The region's own change of motion: its stock motions end, `state` starts.
    fn region(&mut self, ms: u64, state: Option<State>) {
        self.list.retain(|a| State::from_motion(a.id).is_none());
        self.list
            .extend(state.map(|state| signal(state, self.start + Duration::from_millis(ms))));
    }

    fn update(&mut self, ms: u64, missing: &[Uuid], edit: impl Fn(&mut Frame<'_>)) -> Vec<Uuid> {
        let now = self.start + Duration::from_millis(ms);
        let raw = self.list.clone();
        let mut frame = frame(&raw);
        edit(&mut frame);
        let (pose, commands) = self.runtime.update(Some(&self.set), frame, now, |id| !missing.contains(id), |_| 0);
        for (id, start) in commands {
            self.sent.push((ms, id, start));
            self.list.retain(|a| a.id != id);
            if start {
                self.list.push(PlayingAnimation::from_signal(id, 1, now, None));
            }
        }
        pose.iter().map(|a| a.id).filter(|id| !missing.contains(id)).collect()
    }

    /// When the stock motion of `state` was started or stopped by us.
    fn sent_for(&self, state: State) -> Vec<(u64, bool)> {
        let sent = self.sent.iter().filter(|(_, id, _)| *id == state.motion());
        sent.map(|(ms, _, start)| (*ms, *start)).collect()
    }
}

fn late(pose: &[Uuid]) -> bool {
    pose.iter().any(|id| LATE.contains(id))
}

fn stands(pose: &[Uuid]) -> bool {
    late(pose) || pose.contains(&FIRST) || pose.contains(&State::Standing.motion())
}

#[test]
fn a_stand_still_loading_after_a_walk_leaves_the_stock_stand_on() {
    // it arrives within LOADING_HOLD, after it, or never
    for ready in [Some(2000), Some(5000), None] {
        let mut rig = Rig::new(three_stands(0.0));
        rig.region(0, Some(State::Walking));
        rig.update(0, &LATE, |_| {});
        rig.region(100, Some(State::Standing));
        for ms in (100..8000).step_by(100) {
            let loaded = ready.is_some_and(|at| ms >= at);
            let pose = rig.update(ms, if loaded { &[] } else { &LATE }, |_| {});
            assert!(stands(&pose), "ready {ready:?}: no stand at {ms} ms");
            assert_eq!(late(&pose), loaded, "ready {ready:?}, {ms} ms");
            assert_eq!(pose.contains(&State::Standing.motion()), !loaded, "ready {ready:?}, {ms} ms");
        }
        let stopped: Vec<_> = ready.map(|at| (at, false)).into_iter().collect();
        assert_eq!(rig.sent_for(State::Standing), stopped, "the region's stand stops once ours plays");
    }
}

#[test]
fn a_stand_still_loading_after_a_turn_brings_the_stock_stand_back() {
    // the AO stopped the stock stand, and Second Life ends the turn without it
    for ready in [Some(2000), Some(5000), None] {
        let mut rig = Rig::new(three_stands(0.0));
        rig.first_stand_first();
        rig.region(0, Some(State::Standing));
        assert!(rig.update(0, &LATE, |_| {}).contains(&FIRST));
        rig.update(100, &LATE, |_| {});
        rig.region(200, Some(State::TurningLeft));
        rig.update(200, &LATE, |_| {});
        rig.region(500, None);
        for ms in (500..8000).step_by(100) {
            let loaded = ready.is_some_and(|at| ms >= at);
            let pose = rig.update(ms, if loaded { &[] } else { &LATE }, |_| {});
            assert!(stands(&pose), "ready {ready:?}: no stand at {ms} ms");
            assert_eq!(late(&pose), loaded, "ready {ready:?}, {ms} ms");
        }
        let mut sent = vec![(0, false), (500, true)];
        sent.extend(ready.map(|at| (at, false)));
        assert_eq!(rig.sent_for(State::Standing), sent, "ready {ready:?}");
    }
}

#[test]
fn another_animation_that_is_loaded_does_not_count_as_the_stand() {
    // an Always animation plays all along; a typing one ends during the wait
    let mut set = three_stands(0.0);
    let always = Uuid::from_u128(0x5005);
    let mut config = set.states[&State::Typing].clone();
    config.steps[0].members[0].asset = always;
    set.states.insert(State::Always, config);
    let typing = step(&set, State::Typing, 0);
    let mut rig = Rig::new(set);
    rig.region(0, Some(State::Walking));
    rig.update(0, &LATE, |_| {});
    rig.region(100, Some(State::Standing));
    let at = rig.start;
    rig.list.push(signal(State::Typing, at));
    for ms in (100..5000).step_by(100) {
        if ms == 1000 {
            rig.list.retain(|a| a.id != State::Typing.motion());
        }
        let pose = rig.update(ms, &LATE, |_| {});
        assert!(stands(&pose), "no stand at {ms} ms");
        assert!(pose.contains(&always), "{ms} ms");
        assert_eq!(pose.contains(&typing), ms < 1000, "typing ends on time, {ms} ms");
    }
}

#[test]
fn a_cycle_keeps_the_loaded_stand_for_the_hold_then_the_stock_one() {
    let mut rig = Rig::new(three_stands(6.0));
    rig.first_stand_first();
    rig.region(0, Some(State::Standing));
    for ms in (0..18000).step_by(100) {
        let pose = rig.update(ms, &LATE, |_| {});
        assert!(stands(&pose), "no stand at {ms} ms");
        // the second stand is due at 6 s and its hold ends at 9 s; the third
        // one follows for 6 s, then the first again
        assert_eq!(pose.contains(&FIRST), !(9000..15100).contains(&ms), "{ms} ms");
    }
    assert_eq!(rig.sent_for(State::Standing), [(0, false), (9000, true), (15100, false)]);
}

#[test]
fn states_that_follow_each_other_while_the_stand_loads_never_leave_the_avatar_bare() {
    let mut rig = Rig::new(three_stands(0.0));
    let walk = step(&rig.set, State::Walking, 0);
    rig.region(0, Some(State::Walking));
    rig.update(0, &LATE, |_| {});
    for ms in (100..6000).step_by(100) {
        match ms {
            100 | 1000 => rig.region(ms, Some(State::Standing)),
            800 => rig.region(ms, Some(State::Walking)),
            _ => {}
        }
        // (none of the stands is loaded here)
        let pose = rig.update(ms, &[FIRST, LATE[0], LATE[1]], |_| {});
        let walking = (800..1000).contains(&ms);
        assert!(if walking { pose.contains(&walk) } else { stands(&pose) }, "{ms} ms: {pose:?}");
    }
    assert_eq!(rig.sent_for(State::Standing), []);
}

#[test]
fn switching_the_ao_off_while_the_stand_loads_leaves_the_stock_stand() {
    let mut rig = Rig::new(three_stands(0.0));
    rig.region(0, Some(State::Walking));
    rig.update(0, &LATE, |_| {});
    rig.region(100, Some(State::Standing));
    for ms in (100..5000).step_by(100) {
        let pose = rig.update(ms, &LATE, |frame| frame.enabled = ms < 1000);
        assert!(stands(&pose), "no stand at {ms} ms");
    }
    assert!(rig.sent.contains(&(1000, LATE[0], false)), "our stand is taken back");
    assert_eq!(rig.sent_for(State::Standing), []);
}

#[test]
fn a_sit_still_loading_keeps_the_regions_own_sit() {
    let mut set = three_stands(0.0);
    set.sits = true;
    let sit = step(&set, State::Sitting, 0);
    let mut rig = Rig::new(set);
    rig.region(0, Some(State::Sitting));
    for ms in (0..5000).step_by(100) {
        let pose = rig.update(ms, &[sit], |frame| frame.on_object = true);
        assert!(pose.contains(&State::Sitting.motion()), "no sit at {ms} ms");
    }
}

#[test]
fn a_swim_still_loading_keeps_the_regions_own_motion() {
    let mut rig = Rig::new(three_stands(0.0));
    let float = step(&rig.set, State::Floating, 0);
    let swim = (State::Floating, signal(State::Floating, rig.start));
    rig.region(0, Some(State::Hovering));
    for ms in (0..5000).step_by(100) {
        let pose = rig.update(ms, &[float], |frame| frame.swim_hold = Some(swim));
        assert!(pose.contains(&State::Hovering.motion()), "nothing in the water at {ms} ms");
    }
}
