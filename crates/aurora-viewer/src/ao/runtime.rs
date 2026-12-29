// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/ao.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2011, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//   newview/aoengine.cpp, newview/aoengine.h, newview/aoset.cpp,
//   newview/aoset.h
//     Copyright (C) 2011, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//   newview/llvoavatar.cpp, newview/llvoavatar.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! AOEngine::override / cycle / checkBelowWater / foreignAnimations.
//! Raw simulator signals remain authoritative for movement and transitions;
//! only our rendered pose is remapped, and AgentAnimation broadcasts changes.

use super::*;
use crate::world::PlayingAnimation;
use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

/// Longest the last complete selection is kept while its replacement
/// downloads. A replacement that never loads (a missing or broken asset in
/// the set, retried every 30 s) would otherwise hold a Swimming Up / Down
/// pose for as long as the avatar stays in the water.
const LOADING_HOLD: Duration = Duration::from_secs(3);

/// Longest the AO's walk goes on over a turn signal (`Runtime::hold_walk`).
/// The avatar slides to its stop in a fraction of that; a moving floor, or a
/// push, would hold the walk for good.
const TURN_HOLD: Duration = Duration::from_secs(1);

pub struct Frame<'a> {
    pub raw: &'a [PlayingAnimation],
    /// Our avatar still moves over the ground, on the simulator or on this
    /// screen (`World::own_motion_moving`).
    pub moving: bool,
    /// Movement enhancer's bounded ground-contact grace; never changes raw signals.
    pub run_hold: Option<PlayingAnimation>,
    pub swim_hold: Option<(State, PlayingAnimation)>,
    pub water_walk_hold: Option<(State, PlayingAnimation)>,
    /// Our native Movelock owns a real ground sit, with a verified standing AO.
    pub anchor_hold: Option<PlayingAnimation>,
    /// An authored post-loop water recovery owns the pose until its tail ends.
    pub swim_outro: bool,
    /// Hands a stock run back to ordinary running without a stop/start flicker.
    pub native_running: bool,
    pub enabled: bool,
    pub mouselook: bool,
    pub on_object: bool,
    pub seat_animations: bool,
    pub underwater: bool,
    pub region: Option<u64>,
}

#[derive(Default)]
struct Cursor {
    index: usize,
    signal: Option<Instant>,
    next: Option<Instant>,
    manual: bool,
    choice_changed: bool,
    cycle: Option<Cycle>,
}

impl Cursor {
    /// The entry of a list of `len` (not 0) that plays when its state starts
    /// or its timer ends; `None` for a random cycle, which draws it then.
    fn following(&self, len: usize, cycle: &Cycle) -> Option<usize> {
        let index = self.index.min(len - 1);
        match cycle.cycle && !self.manual {
            true if cycle.random => None,
            true => Some((index + 1) % len),
            false => Some(index),
        }
    }
}

/// The last walk, run or crouch-walk followed (`Runtime::hold_walk`).
struct Gait {
    state: State,
    /// The signal its cycle started with, kept through the turns.
    signal: PlayingAnimation,
    /// When the signal the simulator lists now started.
    listed: Instant,
    /// Since when a turn waits under it.
    turn: Option<Instant>,
}

pub struct Runtime {
    pub current: Option<State>,
    pub paused: bool,
    pub stands: bool,
    set: Uuid,
    region: Option<u64>,
    cursors: HashMap<(State, Uuid), Cursor>,
    choices: HashMap<Uuid, Uuid>,
    choices_changed: bool,
    active: Vec<PlayingAnimation>,
    /// What the set gave for the state itself when `active` was last chosen:
    /// without the typing and Always animations, and the stock motions the AO
    /// adds.
    selection: Vec<Uuid>,
    owned: HashMap<Uuid, Instant>,
    completed: HashSet<Uuid>,
    run_transition: Option<Instant>,
    run_asserted: Option<Instant>,
    assertions: HashMap<Uuid, Instant>,
    preload_key: Option<(Uuid, u64)>,
    preload: VecDeque<Uuid>,
    raw_hold: Option<(State, PlayingAnimation)>,
    suppressed: HashMap<Uuid, PlayingAnimation>,
    restoring: Option<(State, PlayingAnimation, Instant)>,
    anchor_blend: super::anchor_blend::Blend,
    anchor_signal: Option<PlayingAnimation>,
    hold_since: Option<Instant>,
    gait: Option<Gait>,
}

/// Whether a replaced stock signal is stopped on the simulator, decided for
/// each special hold. The Legacy Viewer stops no default motion on the region
/// while it plays an override (`LLVOAvatar::startMotion`,
/// indra/newview/llvoavatar.cpp), except once at `AOEngine::enable`
/// (aoengine.cpp). Aurora keeps that for ordinary movement, which also avoids
/// OpenSimulator resetting a stopped movement default to STAND, and for the
/// turns: once their stock turn was stopped, Second Life could end the turn
/// without sending STAND, and the AO kept playing its turn until the avatar
/// moved. A turn that ends without STAND goes back to the stand the AO
/// stopped (see `update`). Its own choices on top: a replaced stand is
/// stopped (the stock sit is not, see `steady` in `update`), and so is the
/// movement a special hold owns:
/// - swimming, water walking, a water recovery and the anchored ground sit
///   own the whole pose, so their stock flight / walk is stopped;
/// - the run hold bridges a brief loss of ground contact: only the stock fall
///   it hides is stopped, its own run stays on the region;
/// - the native running hand-off owns no stop at all.
pub(super) fn stop_region_signal(state: State, frame: &Frame<'_>) -> bool {
    let movement = matches!(
        state,
        State::Walking
            | State::Running
            | State::Crouching
            | State::CrouchWalk
            | State::Falling
            | State::FlyingDown
            | State::FlyingUp
            | State::Flying
            | State::FlyingSlow
            | State::Hovering
            | State::TurningLeft
            | State::TurningRight
    );
    !movement
        || frame.swim_hold.is_some()
        || frame.water_walk_hold.is_some()
        || frame.swim_outro
        || frame.anchor_hold.is_some()
        || (frame.run_hold.is_some() && state == State::Falling)
}

/// Whether the set has an animation for a state. The catalogue keeps empty
/// groups, and a nil asset never plays (`Runtime::state_assets`).
fn replaces(set: Option<&Set>, state: State) -> bool {
    set.and_then(|s| s.animation_config(state)).is_some_and(|c| {
        let steps = c.steps.iter().flat_map(|s| &s.members);
        let tracks = c.tracks.iter().flat_map(|t| &t.members);
        steps.chain(tracks).any(|a| !a.asset.is_nil())
    })
}

impl Default for Runtime {
    fn default() -> Self {
        Self {
            current: None,
            paused: false,
            stands: true,
            set: Uuid::nil(),
            region: None,
            cursors: HashMap::new(),
            choices: HashMap::new(),
            choices_changed: false,
            active: Vec::new(),
            selection: Vec::new(),
            owned: HashMap::new(),
            completed: HashSet::new(),
            run_transition: None,
            run_asserted: None,
            assertions: HashMap::new(),
            preload_key: None,
            preload: VecDeque::new(),
            raw_hold: None,
            suppressed: HashMap::new(),
            restoring: None,
            anchor_blend: Default::default(),
            anchor_signal: None,
            hold_since: None,
            gait: None,
        }
    }
}

/// Folds this frame's animation changes into the ones held back while
/// `World::awaiting_own_animations`: the last change of each animation wins,
/// stops before starts as `Runtime::update_with_easing` orders them.
pub fn hold_changes(held: &mut Vec<(Uuid, bool)>, changes: Vec<(Uuid, bool)>) {
    for (id, start) in changes {
        held.retain(|(other, _)| *other != id);
        held.push((id, start));
    }
    held.sort_by_key(|(_, start)| *start);
}

impl Runtime {
    pub fn with_choices(choices: HashMap<Uuid, Uuid>) -> Self {
        Self {
            choices,
            ..Self::default()
        }
    }

    /// Local extension of AOSet's session cursors: persist inventory identities,
    /// so a reordered list still restores the same animation or group.
    pub fn take_choices(&mut self, set: Option<&Set>) -> Option<HashMap<Uuid, Uuid>> {
        if !self.choices_changed {
            return None;
        }
        let set = set?;
        self.choices_changed = false;
        let mut changed = false;
        for ((state, slot), cursor) in &mut self.cursors {
            if !cursor.choice_changed {
                continue;
            }
            let Some(config) = set.animation_config(*state) else { continue };
            let id = if *slot == config.folder {
                config.steps.get(cursor.index).map(|s| s.id)
            } else {
                config
                    .tracks
                    .iter()
                    .find(|t| t.id == *slot)
                    .and_then(|t| t.members.get(cursor.index))
                    .map(|a| a.link)
            };
            cursor.choice_changed = false;
            if let Some(id) = id.filter(|id| !id.is_nil())
                && !slot.is_nil()
            {
                changed |= self.choices.insert(*slot, id) != Some(id);
            }
        }
        changed.then(|| self.choices.clone())
    }

    fn restore_choices(&mut self, set: &Set) {
        for state in State::ALL {
            let Some(config) = set.animation_config(state) else { continue };
            self.restore_slot(state, config.folder, config.steps.iter().map(|s| s.id));
            for track in &config.tracks {
                self.restore_slot(state, track.id, track.members.iter().map(|a| a.link));
            }
        }
    }

    fn restore_slot(&mut self, state: State, slot: Uuid, mut entries: impl Iterator<Item = Uuid>) {
        let Some(saved) = self.choices.get(&slot) else { return };
        let index = entries.position(|id| id == *saved).unwrap_or(0);
        let cursor = self.cursors.entry((state, slot)).or_insert(Cursor {
            index,
            manual: true,
            ..Default::default()
        });
        // An editor acknowledgement can select a newly created group before
        // the refreshed inventory reaches this frame's persistence step.
        if cursor.manual && cursor.choice_changed {
            return;
        }
        if cursor.index != index {
            cursor.index = index;
            cursor.manual = true;
        }
    }

    pub fn anchor_prepared(&self, region: Option<u64>) -> bool {
        self.region == region && self.anchor_blend.prepared()
    }
    pub fn suppressed_locomotion(&self) -> Option<PlayingAnimation> {
        self.raw_hold
            .map(|(_, signal)| signal)
            .filter(|a| self.suppressed.contains_key(&a.id))
    }
    /// Bound speculative asset requests per frame. The catalogue's inventory
    /// revision rebuilds the queue only when assignments may have changed.
    pub fn prefetch(&mut self, set: Option<&Set>, revision: u64, mut load: impl FnMut(&Uuid)) {
        let key = set.map(|s| (s.id, revision));
        if self.preload_key != key {
            self.preload_key = key;
            if let Some(set) = set {
                self.restore_choices(set);
            }
            self.preload.clear();
            let mut seen = HashSet::new();
            if let Some(set) = set {
                for state in State::ALL {
                    if let Some(config) = set.animation_config(state) {
                        self.preload.extend(
                            config
                                .steps
                                .iter()
                                .flat_map(|s| &s.members)
                                .chain(config.tracks.iter().flat_map(|t| &t.members))
                                .map(|a| a.asset)
                                .filter(|id| !id.is_nil() && seen.insert(*id)),
                        );
                    }
                }
            }
        }
        for _ in 0..4 {
            let Some(id) = self.preload.pop_front() else { break };
            load(&id);
        }
    }

    pub fn selected_animations<'a>(&'a self, set: &'a Set, state: State) -> impl Iterator<Item = &'a Animation> {
        let config = set.animation_config(state);
        let main = config
            .and_then(|c| c.steps.get(self.index(state, c.folder)))
            .into_iter()
            .flat_map(|s| &s.members);
        let tracks = config
            .into_iter()
            .flat_map(|c| &c.tracks)
            .filter_map(move |t| t.members.get(self.index(state, t.id)));
        main.chain(tracks).filter(|a| !a.asset.is_nil())
    }

    /// Repair a missing simulator echo only for an active looping clip. A
    /// finished one-shot must never be replayed merely because it disappeared.
    pub fn reconcile_loops(&mut self, raw: &[PlayingAnimation], now: Instant, mut looping: impl FnMut(&Uuid) -> bool) -> Vec<(Uuid, bool)> {
        let mut changes = Vec::new();
        for active in &self.active {
            let id = active.id;
            if !raw.iter().any(|a| a.id == id)
                && self
                    .assertions
                    .get(&id)
                    .is_some_and(|last| now.saturating_duration_since(*last) >= Duration::from_secs(2))
                && looping(&id)
            {
                self.assertions.insert(id, now);
                changes.push((id, true));
            }
        }
        changes
    }

    pub fn index(&self, state: State, slot: Uuid) -> usize {
        self.cursors.get(&(state, slot)).map_or(0, |c| c.index)
    }
    /// When the list of `slot` switches to its next entry on its timer, if
    /// it does (the AO window's countdown).
    pub fn next_switch(&self, state: State, slot: Uuid) -> Option<Instant> {
        self.cursors.get(&(state, slot)).and_then(|c| c.next)
    }

    pub fn choose(&mut self, state: State, slot: Uuid, index: usize) {
        let c = self.cursors.entry((state, slot)).or_default();
        c.index = index;
        c.next = None;
        c.manual = true;
        c.choice_changed = true;
        self.choices_changed = true;
    }
    /// AOEngine::cycle(CyclePrevious / CycleNext): step the main list of
    /// `state` by hand, wrapping at both ends. Like its resetTimer, the
    /// state's automatic cycle restarts from the chosen animation.
    pub fn step(&mut self, set: &Set, state: State, forward: bool) -> bool {
        let Some(config) = set.animation_config(state) else { return false };
        let len = config.steps.len();
        if len < 2 {
            return false;
        }
        let index = self.index(state, config.folder).min(len - 1);
        let index = if forward { (index + 1) % len } else { (index + len - 1) % len };
        self.choose(state, config.folder, index);
        true
    }
    /// Whether the AO plays `id` on our avatar now (the AO window's preview
    /// leaves these out of what it lays its entry over).
    pub fn plays(&self, id: &Uuid) -> bool {
        self.active.iter().any(|a| a.id == *id)
    }

    pub fn finished(&mut self, id: Uuid) {
        if self.owned.contains_key(&id) {
            self.completed.insert(id);
            self.active.retain(|a| a.id != id);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn pick(
        &mut self,
        state: State,
        slot: Uuid,
        len: usize,
        cycle: &Cycle,
        signal: Instant,
        now: Instant,
        roll: &mut impl FnMut(usize) -> usize,
    ) -> Option<(usize, bool)> {
        if len == 0 {
            return None;
        }
        let c = self.cursors.entry((state, slot)).or_default();
        c.index = c.index.min(len - 1);
        let entered = c.signal != Some(signal);
        let timeout = c.next.is_some_and(|t| now >= t);
        if entered || timeout {
            c.index = c.following(len, cycle).unwrap_or_else(|| roll(len) % len);
        }
        let changed = entered || timeout || c.manual;
        self.choices_changed |= changed;
        c.choice_changed |= changed;
        let config_changed = c.cycle.as_ref() != Some(cycle);
        if changed || config_changed {
            c.signal = Some(signal);
            c.next = if cycle.cycle && cycle.seconds.is_finite() && cycle.seconds > 0.0 {
                now.checked_add(Duration::from_secs_f32(cycle.seconds.clamp(0.01, 86400.0)))
            } else {
                None
            };
            c.manual = false;
            c.cycle = Some(cycle.clone());
        }
        Some((c.index, changed))
    }

    /// Whether the AO has something to play for a state that has yet to start.
    /// It only looks: the cursors move when the state starts (`pick`). What a
    /// random cycle will draw is not known, so there every entry must play.
    fn will_play(&self, set: Option<&Set>, state: State) -> bool {
        let Some(config) = set.and_then(|s| s.animation_config(state)) else {
            return false;
        };
        let entry_plays = |slot, cycle: &Cycle, len: usize, plays: &dyn Fn(usize) -> bool| {
            let first = Cursor::default();
            let cursor = self.cursors.get(&(state, slot)).unwrap_or(&first);
            len > 0 && cursor.following(len, cycle).map_or_else(|| (0..len).all(plays), plays)
        };
        entry_plays(config.folder, &config.cycle, config.steps.len(), &|i| {
            config.steps[i].members.iter().any(|a| !a.asset.is_nil())
        }) || config
            .tracks
            .iter()
            .any(|t| entry_plays(t.id, &t.cycle, t.members.len(), &|i| !t.members[i].asset.is_nil()))
    }

    /// The state to play for the one the simulator lists. It lists a walk or
    /// a turn, never both, and swaps them as the keys change. The avatar is
    /// still moving then, so the AO's walk stays until it has stopped:
    /// dropped at once, the avatar slid on in its turn. The same where
    /// Aurora's movement lays the keys' walk over the list
    /// (`Locomotion::overlay`) and the answer to an earlier turn arrives
    /// after it. A walk that comes back goes on where it was, without another
    /// step of its cycle.
    ///
    /// Aurora's own: Firestorm's `AOEngine::override` (aoengine.cpp) changes
    /// its override with every signal. Any state but a turn still wins at once.
    fn hold_walk(
        &mut self,
        set: Option<&Set>,
        frame: &Frame<'_>,
        primary: Option<(State, PlayingAnimation)>,
        now: Instant,
    ) -> Option<(State, PlayingAnimation)> {
        let gait = self.gait.take();
        let (state, signal) = primary?;
        match state {
            State::Walking | State::Running | State::CrouchWalk => {
                let mut gait = gait
                    .filter(|g| g.state == state && (g.turn.is_some() || g.listed == signal.continuous_start))
                    .unwrap_or(Gait {
                        state,
                        signal,
                        listed: signal.continuous_start,
                        turn: None,
                    });
                gait.listed = signal.continuous_start;
                gait.turn = None;
                let signal = gait.signal;
                self.gait = Some(gait);
                Some((state, signal))
            }
            State::TurningLeft | State::TurningRight if frame.enabled && !self.paused && !frame.on_object => {
                let held = gait.filter(|g| replaces(set, g.state)).and_then(|mut g| {
                    let since = *g.turn.get_or_insert(now);
                    let walking = frame.moving || frame.raw.iter().any(|a| a.id == g.signal.id);
                    (walking && now.saturating_duration_since(since) < TURN_HOLD).then_some(g)
                });
                self.gait = held;
                self.gait.as_ref().map(|g| (g.state, g.signal)).or(primary)
            }
            _ => primary,
        }
    }

    fn state_assets(
        &mut self,
        set: &Set,
        state: State,
        signal: Instant,
        now: Instant,
        roll: &mut impl FnMut(usize) -> usize,
        desired: &mut Vec<Uuid>,
    ) {
        let Some(config) = set.animation_config(state) else {
            return;
        };
        if let Some((index, changed)) = self.pick(state, config.folder, config.steps.len(), &config.cycle, signal, now, roll) {
            if changed {
                for a in &config.steps[index].members {
                    self.completed.remove(&a.asset);
                }
            }
            desired.extend(config.steps[index].members.iter().map(|a| a.asset).filter(|id| !id.is_nil()));
        }
        for track in &config.tracks {
            if let Some((index, changed)) = self.pick(state, track.id, track.members.len(), &track.cycle, signal, now, roll) {
                let asset = track.members[index].asset;
                if changed {
                    self.completed.remove(&asset);
                }
                if !asset.is_nil() {
                    desired.push(asset);
                }
            }
        }
    }

    /// The stock stand the AO stopped on the region, if any.
    fn stopped_stand(&self) -> Option<PlayingAnimation> {
        self.suppressed
            .values()
            .find(|signal| State::from_motion(signal.id) == Some(State::Standing))
            .copied()
    }

    #[cfg(test)]
    pub fn update(
        &mut self,
        set: Option<&Set>,
        frame: Frame<'_>,
        now: Instant,
        ready: impl FnMut(&Uuid) -> bool,
        roll: impl FnMut(usize) -> usize,
    ) -> (Vec<PlayingAnimation>, Vec<(Uuid, bool)>) {
        self.update_with_easing(set, frame, now, ready, |_| Some(Duration::ZERO), roll)
    }

    pub fn update_with_easing(
        &mut self,
        set: Option<&Set>,
        frame: Frame<'_>,
        now: Instant,
        mut ready: impl FnMut(&Uuid) -> bool,
        mut ease_in: impl FnMut(&Uuid) -> Option<Duration>,
        mut roll: impl FnMut(usize) -> usize,
    ) -> (Vec<PlayingAnimation>, Vec<(Uuid, bool)>) {
        let previous_state = self.current;
        let selected = set.map_or(Uuid::nil(), |s| s.id);
        let same_set = self.set == selected;
        if self.set != selected {
            self.cursors.clear();
            self.completed.clear();
            self.set = selected;
            if let Some(set) = set {
                self.restore_choices(set);
            }
        }
        let reassert = frame.region != self.region;
        self.region = frame.region;
        if reassert {
            self.anchor_blend = Default::default();
            self.anchor_signal = None;
            self.gait = None;
            self.raw_hold = None;
            self.suppressed.clear();
            self.restoring = None;
        }
        self.restoring = self.restoring.filter(|_| !frame.on_object);
        let mut primary = frame
            .raw
            .iter()
            .filter_map(|a| {
                let state = State::from_motion(a.id)?;
                (state != State::Typing && !STAND_VARIANTS.contains(&a.id)).then_some((state, *a))
            })
            .max_by_key(|(state, a)| (a.continuous_start, *state as usize));
        // Standing variants accompany stand; never steal the locomotion state.
        if primary.is_none() {
            primary = frame
                .raw
                .iter()
                .find(|a| STAND_VARIANTS.contains(&a.id))
                .map(|a| (State::Standing, *a));
        }
        if let Some((state, mut signal)) = primary {
            if self.suppressed.contains_key(&signal.id)
                && let Some((_, old)) = self.raw_hold.filter(|(old_state, old)| *old_state == state && old.id == signal.id)
            {
                signal.continuous_start = old.continuous_start;
            }
            self.restoring = None;
            primary = Some((state, signal));
        } else {
            // Our own default-animation stop echo must not erase the state
            // that selected the AO. A new stock signal still takes precedence.
            primary = self
                .raw_hold
                .filter(|(_, signal)| self.suppressed.contains_key(&signal.id) && !frame.on_object)
                .or_else(|| {
                    self.restoring
                        .filter(|(_, _, sent)| now.saturating_duration_since(*sent) < Duration::from_secs(2))
                        .map(|(state, signal, _)| (state, signal))
                })
                // A turn stays on the region (`stop_region_signal`), so its end
                // can empty the list while the avatar still slides: the turn
                // stays the state while its hold lasts, for `hold_walk` to keep
                // the walk under it. The update where the hold runs out goes
                // on to the stand below, never back to the turn.
                .or_else(|| {
                    let held =
                        (self.gait.as_ref().and_then(|g| g.turn)).is_some_and(|since| now.saturating_duration_since(since) < TURN_HOLD);
                    self.raw_hold.filter(|(state, _)| {
                        matches!(state, State::TurningLeft | State::TurningRight) && held && frame.moving && !frame.on_object
                    })
                })
                // Second Life can end a turn without listing again the stand
                // the AO stopped: go back to that stand.
                .or_else(|| {
                    self.raw_hold
                        .filter(|(state, _)| matches!(state, State::TurningLeft | State::TurningRight) && !frame.on_object)
                        .and_then(|_| self.stopped_stand())
                        .map(|signal| (State::Standing, signal))
                });
        }
        self.raw_hold = primary;
        let turn = primary;
        primary = self.hold_walk(set, &frame, primary, now);
        // the turn that waits under the walk, and the walk shown for it
        let waiting = turn
            .zip(primary)
            .map(|((turn, _), (walk, _))| (turn, walk))
            .filter(|(turn, walk)| turn != walk);
        if let Some(signal) = frame.run_hold {
            primary = Some((State::Running, signal));
        }
        if let Some((state, signal)) = frame.swim_hold {
            // Swim states share stock UUIDs with flight; keep the explicit state.
            primary = Some((state, signal));
        }
        if let Some(hold) = frame.water_walk_hold {
            primary = Some(hold);
        }
        if let Some(signal) = frame.anchor_hold {
            let signal = *self.anchor_signal.get_or_insert_with(|| {
                // Keep an existing stand's cycle/phase when the anchor takes
                // over. A new clock here used to cycle it at each sit echo.
                let start = set
                    .and_then(|s| s.animation_config(State::Standing))
                    .and_then(|c| self.cursors.get(&(State::Standing, c.folder)))
                    .and_then(|c| c.signal)
                    .filter(|_| previous_state == Some(State::Standing))
                    .unwrap_or(signal.continuous_start);
                PlayingAnimation::from_signal(State::Standing.motion(), 0, start, None)
            });
            primary = Some((State::Standing, signal));
        } else {
            self.anchor_signal = None;
        }
        self.current = primary.map(|(state, _)| state);
        let mut desired = Vec::new();
        let mut remap = Vec::new();
        let mut states = HashSet::new();
        let running = (frame.anchor_hold.is_some() || (frame.enabled && !self.paused)) && !frame.swim_outro;
        if let Some(set) = set.filter(|_| running) {
            if let Some((base, a)) = primary {
                let state = if frame.underwater {
                    let swim = match base {
                        State::Hovering => Some(State::UnderwaterFloating),
                        State::Flying | State::FlyingSlow => Some(State::UnderwaterSwimming),
                        State::FlyingUp => Some(State::SwimmingUp),
                        State::FlyingDown => Some(State::SwimmingDown),
                        _ => None,
                    };
                    swim.filter(|s| {
                        set.animation_config(*s)
                            .is_some_and(|c| !c.steps.is_empty() || !c.tracks.is_empty())
                    })
                    .unwrap_or(base)
                } else {
                    base
                };
                self.current = Some(state);
                let allowed = match base {
                    State::Standing => frame.anchor_hold.is_some() || (self.stands && !(set.mouselook && frame.mouselook)),
                    State::TurningRight | State::TurningLeft => self.stands,
                    State::Sitting => set.sits && !(set.smart && frame.seat_animations),
                    State::GroundSit => !frame.on_object,
                    _ => true,
                };
                if allowed {
                    let start = desired.len();
                    self.state_assets(set, state, a.continuous_start, now, &mut roll, &mut desired);
                    if desired.len() > start {
                        states.insert(state);
                        remap.push((base, desired[start..].to_vec()));
                        if base == State::Sitting {
                            // The base sit under the override (AOEngine::override,
                            // aoengine.cpp) goes in first: the scene puts the
                            // motion started last in front, and at equal
                            // priority the front one wins its joints. Started
                            // after the override, the base sit took the legs
                            // of a set's sit (#5767).
                            desired.insert(start, SIT_GENERIC);
                        }
                    }
                }
            }
            if let Some(a) = frame.raw.iter().find(|a| a.id == State::Typing.motion()) {
                let start = desired.len();
                self.state_assets(set, State::Typing, a.continuous_start, now, &mut roll, &mut desired);
                if desired.len() > start {
                    states.insert(State::Typing);
                    remap.push((State::Typing, desired[start..].to_vec()));
                }
            }
            // Always is independent of the locomotion state and its timers.
            let signal = self
                .cursors
                .get(&(State::Always, Uuid::nil()))
                .and_then(|c| c.signal)
                .unwrap_or(now);
            self.cursors.entry((State::Always, Uuid::nil())).or_default().signal = Some(signal);
            self.state_assets(set, State::Always, signal, now, &mut roll, &mut desired);
            states.insert(State::Always);
        }
        if !running
            && !frame.swim_outro
            && let Some(set) = set
            && let Some((state, signal)) = frame.swim_hold.filter(|(state, _)| state.swimming())
        {
            // Active swimming owns its slots even when the regular AO
            // is off/paused. Broadcast through the same AgentAnimation owner.
            self.state_assets(set, state, signal.continuous_start, now, &mut roll, &mut desired);
            states.insert(state);
            remap.push((state, desired.clone()));
        }
        let run_assets = remap
            .iter()
            .find(|(state, _)| *state == State::Running)
            .map(|(_, assets)| assets.as_slice())
            .unwrap_or_default();
        if let Some((state, _)) = frame.water_walk_hold {
            let replacement = remap.iter().find(|(base, _)| *base == state);
            if !replacement.is_some_and(|(_, assets)| assets.iter().any(&mut ready)) {
                desired.push(state.motion());
            }
        }
        let handoff = frame.native_running && self.active.iter().any(|a| a.id == State::Running.motion());
        let fallback_run = (frame.run_hold.is_some() || handoff) && !run_assets.iter().any(&mut ready);
        if fallback_run {
            // This belongs to the enhancer even when Aurora AO is disabled.
            // AgentAnimation makes the standard run visible to other viewers.
            desired.push(State::Running.motion());
        }
        let fall = frame
            .raw
            .iter()
            .filter(|a| a.id == State::Falling.motion())
            .map(|a| a.continuous_start)
            .max();
        let run_reassert = frame.run_hold.is_some()
            && ((fall.is_some() && fall != self.run_transition)
                || self
                    .run_asserted
                    .is_some_and(|last| now.saturating_duration_since(last) >= Duration::from_millis(500)));
        self.run_transition = frame.run_hold.and(fall);
        if frame.run_hold.is_none() {
            self.run_asserted = None;
        }
        let mut seen = HashSet::new();
        desired.retain(|id| seen.insert(*id) && !self.completed.contains(id));
        let water_loop = |state| {
            matches!(
                state,
                Some(
                    State::Floating
                        | State::SwimmingForward
                        | State::UnderwaterSwimming
                        | State::UnderwaterFloating
                        | State::SwimmingUp
                        | State::SwimmingDown
                )
            )
        };
        let holding = same_set
            && !self.active.is_empty()
            && !desired.is_empty()
            && (previous_state == self.current || (water_loop(previous_state) && water_loop(self.current)))
            && desired.iter().any(|id| !ready(id))
            // Only a selection that plays is worth keeping. One that is still
            // loading itself leaves the stock motion on until it is there, an
            // Aurora choice: Firestorm and Alchemy never start the stock motion
            // of a state they override (LLVOAvatar::startMotion).
            && self.active.iter().any(|a| self.selection.contains(&a.id) && ready(&a.id));
        // Each change of state gets its own LOADING_HOLD: two water
        // transitions in a row do not share one.
        let fresh = previous_state != self.current;
        self.hold_since = holding.then(|| if fresh { now } else { self.hold_since.unwrap_or(now) });
        let holding = holding
            && self
                .hold_since
                .is_some_and(|since| now.saturating_duration_since(since) < LOADING_HOLD);
        if holding {
            // Keep the last complete selection while a cycle/continuous swim
            // replacement downloads. Network and local selection change together.
            desired = self.active.iter().map(|a| a.id).collect();
        } else {
            let state = remap.iter().filter(|(base, _)| *base != State::Typing);
            self.selection = state.flat_map(|(_, assets)| assets).copied().collect();
        }
        let manual_seat = frame.on_object || (frame.anchor_hold.is_none() && frame.raw.iter().any(|a| a.id == State::GroundSit.motion()));
        let protect = frame.anchor_hold.is_some() || (running && !manual_seat && frame.swim_hold.is_none());
        if protect {
            let candidate = remap.first().map(|(_, ids)| ids.as_slice()).unwrap_or_default();
            let phase = if frame.anchor_hold.is_some() {
                super::anchor_blend::Pose::Anchored
            } else if self.current == Some(State::Standing) {
                super::anchor_blend::Pose::Standing
            } else {
                super::anchor_blend::Pose::Moving
            };
            desired.extend(
                self.anchor_blend
                    .update(phase, candidate, &self.active, frame.raw, now, &mut ease_in),
            );
        } else {
            self.anchor_blend = Default::default();
        }
        seen.clear();
        desired.retain(|id| seen.insert(*id));
        let mut commands = Vec::new();
        for a in &self.active {
            if !desired.contains(&a.id) {
                commands.push((a.id, false));
            }
        }
        let previous = std::mem::take(&mut self.active);
        for id in desired {
            let old = previous.iter().find(|a| a.id == id);
            let is_run = frame.run_hold.is_some() && (run_assets.contains(&id) || (fallback_run && id == State::Running.motion()));
            let missing_run = is_run && !frame.raw.iter().any(|a| a.id == id);
            if old.is_none() || reassert || (is_run && run_reassert && (fall.is_some() || missing_run)) {
                commands.push((id, true));
                self.assertions.insert(id, now);
                if is_run {
                    self.run_asserted = Some(now);
                }
            }
            self.active.push(PlayingAnimation::from_signal(id, 0, now, old));
            self.owned.insert(id, now);
        }
        self.assertions.retain(|id, _| self.active.iter().any(|a| a.id == *id));
        self.owned.retain(|id, seen| {
            if self.active.iter().any(|a| a.id == *id) || frame.raw.iter().any(|a| a.id == *id) {
                *seen = now;
                true
            } else {
                now.saturating_duration_since(*seen) < Duration::from_secs(2)
            }
        });
        // Stock fallbacks also belong to the simulator. Releasing our hold
        // must not hide a later ordinary stand, walk, run or jump as an echo.
        for state in [
            State::Standing,
            State::Walking,
            State::Running,
            State::Crouching,
            State::CrouchWalk,
            State::Jumping,
            State::Falling,
        ] {
            if !self.active.iter().any(|a| a.id == state.motion()) {
                self.owned.remove(&state.motion());
            }
        }
        let loaded: Vec<_> = self.active.iter().copied().filter(|a| ready(&a.id)).collect();
        let held_pose = frame.run_hold.is_some() && loaded.iter().any(|a| run_assets.contains(&a.id) || a.id == State::Running.motion());
        let walking_pose = frame.water_walk_hold.is_some_and(|(state, _)| {
            loaded.iter().any(|a| a.id == state.motion())
                || remap
                    .iter()
                    .any(|(base, ids)| *base == state && loaded.iter().any(|a| ids.contains(&a.id)))
        });
        let swimming_pose = (frame.swim_hold.is_some()
            && ((holding && water_loop(self.current))
                || remap
                    .iter()
                    .any(|(state, assets)| state.swimming() && loaded.iter().any(|a| assets.contains(&a.id)))))
            || walking_pose;
        let mut pose: Vec<_> = frame
            .raw
            .iter()
            .copied()
            .filter(|a| {
                if self.owned.contains_key(&a.id) {
                    return false;
                }
                if frame.anchor_hold.is_some()
                    && a.id == State::GroundSit.motion()
                    && remap
                        .iter()
                        .any(|(state, assets)| *state == State::Standing && loaded.iter().any(|a| assets.contains(&a.id)))
                {
                    // Mask only the local pose. Keep the original system signal
                    // on the simulator and other viewers for actual sitting.
                    return false;
                }
                let state = State::from_motion(a.id);
                if held_pose
                    && matches!(
                        state,
                        Some(State::Standing | State::Walking | State::Running | State::Falling | State::TurningLeft | State::TurningRight)
                    )
                {
                    return false;
                }
                if swimming_pose
                    && state.is_some_and(|state| {
                        !matches!(
                            state,
                            State::Typing | State::Always | State::Sitting | State::GroundSit | State::Jumping
                        ) && !state.transient()
                    })
                {
                    return false;
                }
                // Preserve LL transition motions and their finish control flags.
                // Retain the stock pose while the replacement is downloading.
                // A replaced jump hides too: LLVOAvatar::startMotion never
                // starts an overridden motion locally, so a low priority AO
                // jump is not masked by the stock one (#1284).
                !state.is_some_and(|s| {
                    let s = waiting.filter(|(turn, _)| *turn == s).map_or(s, |(_, walk)| walk);
                    !s.transient()
                        && ((holding && previous_state == Some(s))
                            || remap
                                .iter()
                                .any(|(base, assets)| *base == s && loaded.iter().any(|a| assets.contains(&a.id))))
                }) && !(a.id == SIT_FEMALE
                    && remap
                        .iter()
                        .any(|(base, assets)| *base == State::Sitting && loaded.iter().any(|a| assets.contains(&a.id))))
            })
            .collect();
        pose.extend(loaded);
        // Stop a replaced stand on the region for observers too (an Aurora
        // choice: Firestorm leaves it running), rather than depending
        // on upload priorities; ordinary movement defaults and the turns stay
        // on the region unless a special hold owns them (`stop_region_signal`).
        // Keep jump/landing control motions intact (requestStopMotion finish
        // flags).
        // The stock sit stays to the simulator too, as with the Legacy AO:
        // LLVOAvatar::startMotion (indra/newview/llvoavatar.cpp) only starts
        // the override (AOEngine::override, aoengine.cpp), and the
        // simulator's stop of the stock sit, at a stand-up or a teleport,
        // ends it. Stopped by us, its echo looked like the sit ending, and the
        // AO had to hold the sit itself, which a teleport left stuck (#2700).
        let steady = |state| {
            !matches!(
                state,
                State::Jumping
                    | State::PreJumping
                    | State::Typing
                    | State::Sitting
                    | State::GroundSit
                    | State::Landing
                    | State::SoftLanding
                    | State::StandingUp
            )
        };
        // a turn that waits counts as replaced already, where the AO will play
        // its own: the simulator hears the same of it as without the wait
        let replaced = waiting.filter(|(turn, _)| self.stands && self.will_play(set, *turn));
        let overrides = |state| {
            let state = replaced.filter(|(turn, _)| *turn == state).map_or(state, |(_, walk)| walk);
            steady(state)
                && (swimming_pose
                    || (held_pose
                        && matches!(
                            state,
                            State::Standing | State::Walking | State::Running | State::Falling | State::TurningLeft | State::TurningRight
                        ))
                    || (holding && previous_state == Some(state))
                    || remap
                        .iter()
                        .any(|(base, assets)| *base == state && pose.iter().any(|a| assets.contains(&a.id))))
        };
        let mut suppressed = HashMap::new();
        if let Some((state, signal)) = self.raw_hold {
            if overrides(state) && !self.active.iter().any(|a| a.id == signal.id) {
                if stop_region_signal(state, &frame) {
                    let old = self.suppressed.get(&signal.id).copied().unwrap_or_else(|| {
                        commands.push((signal.id, false));
                        signal
                    });
                    suppressed.insert(signal.id, old);
                    self.restoring = None;
                } else {
                    // Left out of `suppressed`: a signal a special hold stopped
                    // earlier is forgotten without a START of the stock motion,
                    // as AOEngine::enable (aoengine.cpp) only ever stops them.
                    // A hold that flickers must not send START / STOP pairs.
                    self.restoring = None;
                }
            } else if self.suppressed.contains_key(&signal.id) {
                commands.push((signal.id, true));
                self.restoring = Some((state, signal, now));
            }
        }
        for signal in frame.raw {
            if let Some(state) = State::from_motion(signal.id)
                && overrides(state)
                && !self.active.iter().any(|a| a.id == signal.id)
                && stop_region_signal(state, &frame)
            {
                if self
                    .suppressed
                    .get(&signal.id)
                    .is_none_or(|old| old.sequence_start != signal.sequence_start)
                {
                    commands.push((signal.id, false));
                }
                suppressed.insert(signal.id, *signal);
            }
        }
        // Remember the stand the AO stopped through the ground movement the
        // region keeps playing (a walk can come before the turn), for the
        // turn's end above. Also while the region still lists that stand
        // before our stop's echo: the turn leaves it out of the loop above.
        if self.raw_hold.is_some_and(|(state, _)| {
            matches!(
                state,
                State::Walking | State::Running | State::Crouching | State::CrouchWalk | State::TurningLeft | State::TurningRight
            )
        }) && let Some(stand) = self.stopped_stand()
        {
            suppressed.entry(stand.id).or_insert(stand);
        }
        self.suppressed = suppressed;
        if let Some((_, signal, _)) = self.restoring
            && !pose.iter().any(|a| a.id == signal.id)
        {
            pose.push(signal);
        }
        commands.sort_by_key(|(_, start)| *start);
        let mut unique_changes = HashSet::new();
        commands.retain(|change| unique_changes.insert(*change));
        // Re-entering after an observed stop restarts its cycle. An active
        // swim context must keep its cursor with the ordinary AO off too, so
        // a finished non-looping entry/exit clip cannot restart every frame.
        for ((state, _), cursor) in &mut self.cursors {
            if !states.contains(state) {
                cursor.signal = None;
                cursor.next = None;
            }
        }
        (pose, commands)
    }
}
