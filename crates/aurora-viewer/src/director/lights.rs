//! The studio lights of a Director's track, and how they change while it
//! plays: a lamp that comes on, a fade to dark, a mood that turns from warm to
//! cold. The track has copies of lights of its own (`snapshot::placed_lights`)
//! and a list of changes on a row of the timeline beside the camera's; the
//! user's own lights are never the ones it changes. A film shows the track's
//! lights and no others.
//!
//! A light has two sides, each on its own: how strong it is and its colour. A
//! change says what some of them become from a moment on, and how long they
//! take to get there; every other side goes on with what it was doing. The
//! first change is the Start: how the lights are when the film begins.
//!
//! Aurora's own: neither the Second Life viewer, Firestorm nor Alchemy has a
//! camera track or a light to place, and no code of theirs is followed here.
//! Nothing of it is sent: these lights exist in this viewer only.

use super::{Director, Mode};
use crate::snapshot::placed_lights::{FrameLight, LightTexture, MAX, PlacedLight, Stage, Stays, TRACK_IDS, Tint, tint_linear, tint_of};
use glam::Vec3;
use std::ops::RangeInclusive;
use uuid::Uuid;

/// The most changes of a track, the Start included: as many as keyframes.
pub const MAX_CHANGES: usize = 200;
/// Two changes set by hand are never closer than this (seconds).
pub const MIN_GAP: f64 = 0.1;
/// A change set by hand is never later than this (seconds), as a keyframe.
const LATEST: f64 = crate::camera::track::MAX_TIME as f64;
/// The playhead this near a change is on it (seconds): its own time is less
/// fine.
const SAME_PLACE: f64 = 0.02;
/// How long a change may take (seconds).
pub const FADE: RangeInclusive<f32> = 0.0..=600.0;
/// How long a new change takes (seconds).
pub const DEFAULT_FADE: f32 = 1.0;
/// A fade is even to the eye, not to the light: it is mixed as a screen's
/// brightness is.
const EVEN: f32 = 2.2;
const WHITE: Tint = Tint::Rgb([255; 3]);

/// How strong a light is: one of its two sides.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Strength {
    pub on: bool,
    /// Kept by a light that is off, for when it comes on again.
    pub brightness: f32,
}

impl Strength {
    fn of(light: &PlacedLight) -> Self {
        Self {
            on: light.on,
            brightness: light.brightness,
        }
    }

    /// The light it gives: none when it is off.
    pub fn level(self) -> f32 {
        if self.on { self.brightness } else { 0.0 }
    }

    /// `share` of the way to `to`, even to the eye.
    fn towards(self, to: Strength, share: f32) -> Strength {
        let (from, level) = (self.level(), to.level());
        if from == level {
            return to;
        }
        let eye = |level: f32| level.max(0.0).powf(1.0 / EVEN);
        let level = (eye(from) + (eye(level) - eye(from)) * share).powf(EVEN);
        Strength {
            on: level > 0.0,
            brightness: level,
        }
    }
}

/// A light's colour: the other side.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Hue {
    /// The nearest there is to `linear` in the middle of a fade.
    tint: Tint,
    linear: Vec3,
}

impl Hue {
    fn of(tint: Tint) -> Self {
        Self {
            tint,
            linear: tint_linear(tint),
        }
    }

    /// `share` of the way to `to`, through the mix of the two colours: no
    /// other hue on the way.
    fn towards(self, to: Hue, share: f32) -> Hue {
        let linear = self.linear.lerp(to.linear, share);
        Hue {
            tint: tint_of(linear),
            linear,
        }
    }
}

/// A side of a light, on its way since the last change that set it.
#[derive(Debug, Clone, Copy)]
struct Way<S> {
    from: S,
    to: S,
    /// The change that set it, when it began, and how long it takes (seconds);
    /// 0 and no time for a side none has set.
    change: usize,
    start: f64,
    seconds: f64,
}

impl<S: Copy> Way<S> {
    fn still(side: S) -> Self {
        Self {
            from: side,
            to: side,
            change: 0,
            start: 0.0,
            seconds: 0.0,
        }
    }

    /// Where it is at `time`: gently out of the one and into the other.
    fn at(&self, time: f64, towards: impl Fn(S, S, f32) -> S) -> S {
        if !self.goes_on(time) {
            return self.to;
        }
        let t = ((time - self.start) / self.seconds).clamp(0.0, 1.0) as f32;
        if t <= 0.0 {
            return self.from;
        }
        towards(self.from, self.to, t * t * (3.0 - 2.0 * t))
    }

    /// Whether its fade is under way at `time`.
    fn goes_on(&self, time: f64) -> bool {
        time < self.start + self.seconds
    }
}

/// The two sides of a light.
#[derive(Debug, Clone, Copy)]
struct Sides {
    strength: Way<Strength>,
    hue: Way<Hue>,
}

impl Sides {
    fn strength(&self, time: f64) -> Strength {
        self.strength.at(time, Strength::towards)
    }

    fn hue(&self, time: f64) -> Hue {
        self.hue.at(time, Hue::towards)
    }
}

/// What a change says of one light, once in a change; None, that side goes on
/// as it was.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightSet {
    /// The light's slot.
    pub light: u8,
    pub strength: Option<Strength>,
    pub tint: Option<Tint>,
}

/// A moment of the lights' row.
#[derive(Debug, Clone, PartialEq)]
pub struct LightChange {
    /// Seconds from the start of the track. (Twice as fine as a keyframe's:
    /// changes pressed together by a shorter span come back where they were.)
    pub time: f64,
    /// Seconds the lights take to become what it says.
    pub fade: f32,
    pub sets: Vec<LightSet>,
}

impl LightChange {
    /// The first change of a track.
    fn start() -> Self {
        Self {
            time: 0.0,
            fade: 0.0,
            sets: Vec::new(),
        }
    }
}

/// The lights of a track.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TrackLights {
    /// By slot, each as it is at the Start.
    lights: Vec<PlacedLight>,
    /// By time; the first is the Start, at 0, without a fade, which sets
    /// nothing: the lights themselves say what they are then.
    changes: Vec<LightChange>,
}

/// When the lights are looked at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Moment {
    /// The playhead there (seconds).
    At(f64),
    /// What a change leads to: once its fade is over, as if nothing came
    /// after it.
    After(usize),
}

/// A light at a moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lit {
    /// In the middle of a fade, its colour is the nearest there is.
    pub light: PlacedLight,
    /// Its colour alone, exact, in linear light.
    pub color: Vec3,
}

impl TrackLights {
    /// Whether the track has no light changes: it shines as if there were no
    /// such thing. One with a Start has some, even without a light left.
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    pub fn lights(&self) -> &[PlacedLight] {
        &self.lights
    }

    pub fn changes(&self) -> &[LightChange] {
        &self.changes
    }

    /// When `moment` is, and the changes that count then: those that have
    /// begun, no further than the one looked at.
    fn begun(&self, moment: Moment) -> (f64, &[LightChange]) {
        let (time, changes) = match moment {
            Moment::At(time) => (time, &self.changes[..]),
            Moment::After(i) => match self.changes.get(i) {
                Some(change) => (change.time + f64::from(change.fade), &self.changes[..=i]),
                None => (0.0, &[][..]),
            },
        };
        (time, &changes[..changes.partition_point(|c| c.time <= time)])
    }

    /// The two sides of `light` after the changes `begun`.
    fn sides(light: &PlacedLight, begun: &[LightChange]) -> Sides {
        let mut sides = Sides {
            strength: Way::still(Strength::of(light)),
            hue: Way::still(Hue::of(light.tint)),
        };
        for (i, change) in begun.iter().enumerate() {
            let Some(set) = change.sets.iter().find(|set| set.light == light.slot) else {
                continue;
            };
            let (start, seconds) = (change.time, f64::from(change.fade));
            let strength = sides.strength(start);
            if let Some(tint) = set.tint {
                sides.hue = Way {
                    from: sides.hue(start),
                    to: Hue::of(tint),
                    change: i,
                    start,
                    // (a dark light has its new colour at once: it comes on in it)
                    seconds: if strength.level() > 0.0 { seconds } else { 0.0 },
                };
            }
            if let Some(to) = set.strength {
                sides.strength = Way {
                    from: strength,
                    to,
                    change: i,
                    start,
                    seconds,
                };
            }
        }
        sides
    }

    /// The lights at `moment`. A side that no fade is changing then has the
    /// very value that was set.
    pub fn at(&self, moment: Moment) -> Vec<Lit> {
        let (time, begun) = self.begun(moment);
        let lit = |light: &PlacedLight| {
            let sides = Self::sides(light, begun);
            let (strength, hue) = (sides.strength(time), sides.hue(time));
            Lit {
                light: PlacedLight {
                    on: strength.on,
                    brightness: strength.brightness,
                    tint: hue.tint,
                    ..*light
                },
                color: hue.linear,
            }
        };
        self.lights.iter().map(lit).collect()
    }

    /// The frame's lights (`PlacedLights::frame_lights`): those that shine on
    /// `stage` at `moment`. In the middle of a fade, a light has the exact
    /// colour, not the nearest a tint can say: it would go by steps.
    pub fn frame_lights(
        &self,
        moment: Moment,
        stage: &Stage,
        beam: u32,
        texture: &dyn Fn(LightTexture) -> Option<Uuid>,
    ) -> Vec<FrameLight> {
        let shines = |lit: Lit| {
            let Lit { light, color } = lit;
            if !light.shines() || !stage.has(&light) {
                return None;
            }
            let white = PlacedLight { tint: WHITE, ..light };
            let space = stage.space(light.stays)?;
            let mut frame = white.frame_light(&space, beam, light.texture.and_then(texture))?;
            frame.light.color *= color;
            frame.light.source_id += TRACK_IDS;
            Some(frame)
        };
        self.at(moment).into_iter().filter_map(shines).collect()
    }
}

/// The row: changes added, moved and taken away, and what the camera's row does
/// to them.
impl TrackLights {
    /// The Start: copies of the lights `around` (`PlacedLights::picture`), which
    /// stay as they are. Nothing without any.
    pub fn begin(&mut self, around: &[PlacedLight]) {
        let own = around.iter().filter(|l| l.stays != Stays::Studio).take(MAX);
        let lights: Vec<_> = (0..)
            .zip(own)
            .map(|(slot, light)| PlacedLight {
                slot,
                keep: false,
                ..*light
            })
            .collect();
        if !lights.is_empty() {
            self.lights = lights;
            self.changes = vec![LightChange::start()];
        }
    }

    /// A change at `time`, which sets nothing yet; None when the track has no
    /// Start or as many as it can have.
    pub fn add(&mut self, time: f64, fade: f32) -> Option<usize> {
        if self.is_empty() || self.changes.len() >= MAX_CHANGES || !time.is_finite() {
            return None;
        }
        let time = time.clamp(0.0, LATEST);
        let i = self.changes.partition_point(|c| c.time <= time);
        self.changes.insert(
            i,
            LightChange {
                time,
                fade,
                sets: Vec::new(),
            },
        );
        Some(i)
    }

    /// The change nearest to `time`, when another cannot be added there.
    pub fn near(&self, time: f64) -> Option<usize> {
        let away = |c: &LightChange| (c.time - time).abs();
        let (i, change) = self.changes.iter().enumerate().min_by(|a, b| away(a.1).total_cmp(&away(b.1)))?;
        (away(change) < MIN_GAP).then_some(i)
    }

    /// Move a change in time, between its neighbours; the Start stays. The
    /// time it has now. Two that a shorter span pressed together are never
    /// parted by force, which would make one pass the other: they come no
    /// closer.
    pub fn set_time(&mut self, i: usize, time: f64) -> f64 {
        let latest = match self.changes.get(i + 1) {
            Some(next) => next.time - MIN_GAP,
            None => LATEST,
        };
        self.moved(i, time, latest, i..=i)
    }

    /// Move a change and all the later ones, each as far from the next as it
    /// was. The time it has now.
    pub fn move_from(&mut self, i: usize, time: f64) -> f64 {
        let last = self.changes.len().saturating_sub(1);
        let latest = match (self.changes.get(i), self.changes.last()) {
            (Some(change), Some(last)) => change.time + LATEST - last.time,
            _ => LATEST,
        };
        self.moved(i, time, latest, i..=last)
    }

    /// The changes `along` moved as change `i` goes to `time`, no later than
    /// `latest` and after the one before it.
    fn moved(&mut self, i: usize, time: f64, latest: f64, along: RangeInclusive<usize>) -> f64 {
        let Some(now) = self.changes.get(i).map(|c| c.time) else {
            return 0.0;
        };
        if i == 0 || !time.is_finite() {
            return now;
        }
        let earliest = (self.changes[i - 1].time + MIN_GAP).min(now);
        let time = time.clamp(earliest, latest.max(now));
        for change in &mut self.changes[along] {
            change.time += time - now;
        }
        self.changes[i].time = time;
        time
    }

    /// How long a change takes; the Start has no fade.
    pub fn set_fade(&mut self, i: usize, fade: f32) {
        if let Some(change) = self.changes.get_mut(i).filter(|_| i > 0 && fade.is_finite()) {
            change.fade = fade.clamp(*FADE.start(), *FADE.end());
        }
    }

    /// Take a change away; the Start only when it is alone, and the lights go
    /// with it. Whether it is gone.
    pub fn remove(&mut self, i: usize) -> bool {
        let there = i < self.changes.len();
        if i > 0 && there {
            self.changes.remove(i);
        } else if self.changes.len() == 1 && there {
            self.clear();
        } else {
            return false;
        }
        true
    }

    /// No lights of its own any more, nor changes.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The span of the camera's track that begins at `from` ends at `after`,
    /// no longer at `before`, and all that comes after it moved along: so do
    /// the changes there, and those inside it keep their place between the two
    /// keyframes. Dragged back, they come back.
    pub(crate) fn span_changed(&mut self, from: f32, before: f32, after: f32) {
        let (from, before, after) = (f64::from(from), f64::from(before), f64::from(after));
        for change in &mut self.changes {
            if change.time >= before {
                change.time += after - before;
            } else if change.time > from {
                change.time = from + (change.time - from) * (after - from) / (before - from);
            }
        }
    }

    /// The whole track lasts `scale` times as long, fades included.
    pub(crate) fn stretched(&mut self, scale: f64) {
        for change in &mut self.changes {
            change.time *= scale;
            change.fade = ((f64::from(change.fade) * scale) as f32).min(*FADE.end());
        }
    }

    /// The track begins at `time` from now on: its first keyframe went, and the
    /// times start again from there. What the lights had become by then is the
    /// new Start, and a fade under way goes on from there, over when it would
    /// have been.
    pub(crate) fn begins_at(&mut self, time: f32) {
        let time = f64::from(time);
        let passed = self.changes.partition_point(|c| c.time <= time);
        if passed == 0 {
            return;
        }
        let lights = self.at(Moment::At(time)).into_iter().map(|lit| lit.light).collect();
        let begun = &self.changes[..passed];
        // what each change is still doing by then, and for how long
        let ways: Vec<_> = self.lights.iter().map(|l| (l.slot, Self::sides(l, begun))).collect();
        let still = |i: usize, set: &LightSet| {
            let (_, sides) = ways.iter().find(|(slot, _)| *slot == set.light)?;
            let set = LightSet {
                strength: set.strength.filter(|_| sides.strength.change == i && sides.strength.goes_on(time)),
                tint: set.tint.filter(|_| sides.hue.change == i && sides.hue.goes_on(time)),
                ..*set
            };
            (set.strength.is_some() || set.tint.is_some()).then_some(set)
        };
        let mut going: Vec<LightChange> = Vec::new();
        for (i, change) in begun.iter().enumerate() {
            let sets: Vec<_> = change.sets.iter().filter_map(|set| still(i, set)).collect();
            if !sets.is_empty() {
                going.push(LightChange {
                    time: change.time - time,
                    fade: change.fade,
                    sets,
                });
            }
        }
        let mut later = self.changes.split_off(passed);
        for change in &mut later {
            change.time -= time;
        }
        // each in its order between the Start and the next change
        let room = later.first().map_or(f64::INFINITY, |c| c.time) / (going.len() + 1) as f64;
        let gap = room.min(MIN_GAP);
        for (i, change) in (1..).zip(&mut going) {
            let end = change.time + f64::from(change.fade);
            change.time = f64::from(i) * gap;
            change.fade = (end - change.time).max(0.0) as f32;
        }
        self.lights = lights;
        self.changes = std::iter::once(LightChange::start()).chain(going).chain(later).collect();
    }
}

/// The change selected, on the strip and in the windows.
impl Director {
    /// The change selected, as long as it is: the playhead moved away lets go
    /// of it, and so does a keyframe selected.
    pub fn light_change(&self) -> Option<usize> {
        let i = self.light?;
        let time = self.track.lights.changes().get(i)?.time;
        let here = (f64::from(self.time) - time).abs() < SAME_PLACE;
        (here && self.mode == Mode::Editing && self.selected.is_none()).then_some(i)
    }

    /// Forget a change that is no longer selected, so that the playhead
    /// passing there again does not take it back. Each frame.
    pub fn settle_light(&mut self) {
        self.light = self.light_change();
    }

    /// Select change `i` and put the playhead on it; no keyframe is selected
    /// any more.
    pub fn select_light(&mut self, i: usize) {
        if let Some(change) = self.track.lights.changes().get(i) {
            self.time = change.time as f32;
            self.light = Some(i);
            self.selected = None;
            self.group.clear();
        }
    }

    /// "Light change": one at the playhead, selected, or the one there is. The
    /// first time, the track takes copies of the lights `around` for its Start.
    /// None when there are none, or no room for another change.
    pub fn add_light_change(&mut self, around: &[PlacedLight]) -> Option<usize> {
        let time = f64::from(self.time);
        if self.track.lights.is_empty() {
            self.track.lights.begin(around);
        }
        let i = match self.track.lights.near(time) {
            Some(i) => i,
            None => {
                // (near the end of the track, a fade that ends with it)
                let left = self.track.duration() - self.time;
                let fade = if left > 0.0 { left.min(DEFAULT_FADE) } else { DEFAULT_FADE };
                self.track.lights.add(time, fade)?
            }
        };
        self.select_light(i);
        Some(i)
    }

    /// When the track's lights are seen: at the playhead, or where the change
    /// selected leads to, for a slider to show what it does.
    pub fn light_moment(&self) -> Moment {
        match self.light_change() {
            Some(i) => Moment::After(i),
            None => Moment::At(f64::from(self.time)),
        }
    }

    /// Delete what is selected: the light change, or every keyframe.
    pub fn remove_selected(&mut self) {
        let Some(i) = self.light_change() else {
            self.remove_selection();
            return;
        };
        if self.track.lights.remove(i) {
            self.light = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::track::Pose;
    use crate::director::{History, Mode, shots};
    use crate::director_montage::{MontagePlayer, Step};
    use crate::snapshot::placed_lights::{Kind, PlacedLights, Stays, is_placed};
    use glam::Quat;

    const ORIGIN: (u32, u32) = (256_000, 256_000);
    /// The world, our avatar in the middle of its region.
    const STAGE: Stage = Stage {
        origin: ORIGIN,
        avatar: (Vec3::new(128.0, 128.0, 24.0), Quat::IDENTITY),
        podium: None,
        near: Vec3::new(124.0, 128.0, 25.0),
        range: 128.0,
    };
    const RED: Tint = Tint::Rgb([255, 0, 0]);
    const BLUE: Tint = Tint::Rgb([0, 0, 255]);

    /// A white light of brightness 1, two metres from its subject.
    fn light(slot: u8) -> PlacedLight {
        PlacedLight {
            slot,
            id: Uuid::from_u128(100 + u128::from(slot)),
            brightness: 1.0,
            tint: Tint::Rgb([255; 3]),
            position: [256_126.0, 256_128.0, 25.0],
            target: [256_128.0, 256_128.0, 25.0],
            ..Default::default()
        }
    }

    fn strength(light: u8, on: bool, brightness: f32) -> LightSet {
        LightSet {
            light,
            strength: Some(Strength { on, brightness }),
            tint: None,
        }
    }

    fn tint(light: u8, tint: Tint) -> LightSet {
        LightSet {
            light,
            strength: None,
            tint: Some(tint),
        }
    }

    fn change(time: f64, fade: f32, sets: &[LightSet]) -> LightChange {
        LightChange {
            time,
            fade,
            sets: sets.to_vec(),
        }
    }

    /// `lights` at the Start, then `changes`.
    fn track(lights: &[PlacedLight], changes: &[LightChange]) -> TrackLights {
        TrackLights {
            lights: lights.to_vec(),
            changes: std::iter::once(change(0.0, 0.0, &[])).chain(changes.iter().cloned()).collect(),
        }
    }

    /// The first light's level and colour at `time`.
    fn seen(lights: &TrackLights, moment: Moment) -> (f32, Vec3) {
        let lit = lights.at(moment)[0];
        (Strength::of(&lit.light).level(), lit.color)
    }

    fn level(lights: &TrackLights, time: f64) -> f32 {
        seen(lights, Moment::At(time)).0
    }

    #[track_caller]
    fn close(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-3, "{a} is not {b}");
    }

    #[track_caller]
    fn same(a: Vec3, b: Vec3) {
        assert!(a.distance(b) < 1e-3, "{a} is not {b}");
    }

    #[test]
    fn a_fade_starts_and_ends_gently_and_looks_even() {
        let dark = track(&[light(0)], &[change(3.0, 2.0, &[strength(0, false, 1.0)])]);
        for (time, expected) in [(0.0, 1.0), (3.0, 1.0), (4.0, 0.2176), (5.0, 0.0), (99.0, 0.0)] {
            close(level(&dark, time), expected);
        }
        // little near either end
        assert!(1.0 - level(&dark, 3.1) < 0.02 && level(&dark, 4.9) < 0.001);
        let off = PlacedLight { on: false, ..light(0) };
        let comes_on = track(&[off], &[change(3.0, 2.0, &[strength(0, true, 1.0)])]);
        close(level(&comes_on, 4.0), 0.2176);
        close(level(&comes_on, 5.0), 1.0);
    }

    #[test]
    fn a_colour_passes_through_the_mix() {
        let start = PlacedLight { tint: RED, ..light(0) };
        let turns = track(&[start], &[change(1.0, 2.0, &[tint(0, BLUE)])]);
        same(seen(&turns, Moment::At(1.0)).1, Vec3::X);
        same(seen(&turns, Moment::At(2.0)).1, Vec3::new(0.5, 0.0, 0.5));
        same(seen(&turns, Moment::At(3.0)).1, Vec3::Z);
        // the light itself has the nearest colour a screen can show
        assert_eq!(turns.at(Moment::At(2.0))[0].light.tint, Tint::Rgb([188, 0, 188]));
    }

    /// Outside a fade, a light has the very values that were set: a
    /// temperature stays one, and what is off keeps its brightness.
    #[test]
    fn a_fade_that_is_over_gives_what_was_set() {
        let warm = Tint::Kelvin(3200.0);
        let lights = track(
            &[light(0)],
            &[change(1.0, 1.0, &[tint(0, warm)]), change(4.0, 1.0, &[strength(0, false, 0.7)])],
        );
        let lit = lights.at(Moment::At(3.0))[0].light;
        assert_eq!((lit.tint, lit.on, lit.brightness), (warm, true, 1.0));
        let lit = lights.at(Moment::At(6.0))[0].light;
        assert_eq!((lit.tint, lit.on, lit.brightness), (warm, false, 0.7));
    }

    #[test]
    fn a_second_change_starts_from_where_the_light_is() {
        let lights = track(
            &[light(0)],
            &[
                change(2.0, 4.0, &[strength(0, false, 1.0)]),
                change(4.0, 1.0, &[strength(0, true, 1.0)]),
            ],
        );
        close(level(&lights, 4.0 - 1e-6), 0.2176);
        close(level(&lights, 4.0), 0.2176);
        close(level(&lights, 5.0), 1.0);
    }

    #[test]
    fn the_two_sides_fade_apart() {
        let start = PlacedLight { tint: RED, ..light(0) };
        let turns = change(1.0, 30.0, &[tint(0, BLUE)]);
        let alone = track(&[start], std::slice::from_ref(&turns));
        let dimmed = track(&[start], &[turns, change(10.0, 1.0, &[strength(0, true, 0.4)])]);
        for time in [5.0, 10.5, 20.0, 31.0] {
            assert_eq!(seen(&dimmed, Moment::At(time)).1, seen(&alone, Moment::At(time)).1, "{time}");
        }
        close(level(&dimmed, 20.0), 0.4);
        close(level(&alone, 20.0), 1.0);
    }

    #[test]
    fn a_dark_light_comes_on_in_its_new_colour() {
        for dark in [
            PlacedLight { on: false, ..light(0) },
            PlacedLight {
                brightness: 0.0,
                ..light(0)
            },
        ] {
            let sets = [LightSet {
                tint: Some(BLUE),
                ..strength(0, true, 1.0)
            }];
            let lights = track(&[dark], &[change(3.0, 2.0, &sets)]);
            let (level, color) = seen(&lights, Moment::At(4.0));
            close(level, 0.2176);
            assert_eq!(color, Vec3::Z);
        }
    }

    #[test]
    fn a_fade_of_nothing_switches_at_once() {
        let both = LightSet {
            tint: Some(BLUE),
            ..strength(0, false, 1.0)
        };
        let lights = track(&[light(0)], &[change(3.0, 0.0, &[both])]);
        assert_eq!(seen(&lights, Moment::At(3.0 - 1e-6)), (1.0, Vec3::ONE));
        assert_eq!(seen(&lights, Moment::At(3.0)), (0.0, Vec3::Z));
    }

    #[test]
    fn what_a_change_leads_to_ignores_the_ones_after_it() {
        let lights = track(
            &[light(0)],
            &[
                change(1.0, 5.0, &[strength(0, true, 0.5)]),
                change(2.0, 1.0, &[tint(0, BLUE)]),
                change(3.0, 0.0, &[strength(0, false, 0.5)]),
            ],
        );
        assert_eq!(seen(&lights, Moment::After(0)), (1.0, Vec3::ONE));
        assert_eq!(seen(&lights, Moment::After(1)), (0.5, Vec3::ONE));
        // the first one's fade is still under way when the second's is over
        let (level, color) = seen(&lights, Moment::After(2));
        assert!(level > 0.5 && level < 1.0, "{level}");
        assert_eq!(color, Vec3::Z);
        assert_eq!(seen(&lights, Moment::After(3)).0, 0.0);
    }

    /// Each light is changed by what is said of it alone.
    #[test]
    fn a_change_leaves_the_other_lights_as_they_are() {
        let lights = track(&[light(0), light(3)], &[change(1.0, 0.0, &[strength(3, false, 1.0)])]);
        let on: Vec<_> = lights.at(Moment::At(2.0)).iter().map(|l| (l.light.slot, l.light.on)).collect();
        assert_eq!(on, [(0, true), (3, false)]);
    }

    #[test]
    fn a_frame_has_the_lights_as_they_are_then() {
        let red = PlacedLight {
            tint: RED,
            kind: Kind::Spot,
            ..light(0)
        };
        let lights = track(
            &[red],
            &[change(1.0, 2.0, &[tint(0, BLUE)]), change(5.0, 0.0, &[strength(0, false, 1.0)])],
        );
        let frame = |time: f64| lights.frame_lights(Moment::At(time), &STAGE, 7, &|_| None);
        // the same light as one of the user's own, at rest
        let own = PlacedLights::of(vec![red], None).frame_lights(&STAGE, 7, false, &|_| None)[0].light;
        let start = frame(0.0)[0].light;
        same(start.color, own.color);
        assert_eq!((start.position, start.radius), (own.position, own.radius));
        assert!(start.projector.is_some());
        // half way, the exact mix, brightness and all
        same(frame(2.0)[0].light.color, own.color.x * Vec3::new(0.5, 0.0, 0.5));
        assert!(frame(5.0).is_empty(), "off, it takes no shadow map");
        let black = track(
            &[PlacedLight {
                tint: Tint::Rgb([0; 3]),
                ..light(0)
            }],
            &[],
        );
        assert!(black.frame_lights(Moment::At(0.0), &STAGE, 7, &|_| None).is_empty());
    }

    /// Its place is in the world: three kilometres away nothing of it shines,
    /// but what stays with the avatar.
    #[test]
    fn a_track_played_elsewhere_lights_nothing_there() {
        let with_us = PlacedLight {
            stays: Stays::Avatar,
            position: [2.0, 0.0, 1.0],
            target: [0.0, 0.0, 1.0],
            ..light(1)
        };
        let lights = track(&[light(0), with_us], &[]);
        let shown = |stage: &Stage| {
            let frame = lights.frame_lights(Moment::At(0.0), stage, 7, &|_| None);
            frame.iter().map(|l| l.light.position).collect::<Vec<_>>()
        };
        assert_eq!(shown(&STAGE).len(), 2);
        let away = Stage {
            origin: (ORIGIN.0 + 3072, ORIGIN.1),
            ..STAGE
        };
        assert_eq!(shown(&away), [Vec3::new(130.0, 128.0, 25.0)]);
    }

    /// A light of the track is not taken for the one of the user's that was
    /// there the frame before (`PointLight::source_id`).
    #[test]
    fn the_ids_of_a_track_are_its_own() {
        let own: Vec<u32> = (0..=u8::MAX).map(|slot| light(slot).source_id()).collect();
        let eight: Vec<_> = (0..8).map(light).collect();
        let frame = track(&eight, &[]).frame_lights(Moment::At(0.0), &STAGE, 7, &|_| None);
        assert_eq!(frame.len(), 8);
        for light in &frame {
            assert!(!own.contains(&light.light.source_id) && is_placed(&light.light));
        }
    }

    fn view(x: f32) -> Pose {
        Pose::from_view(Vec3::new(x, 0.0, 20.0), Vec3::X, Vec3::Z, 1.0)
    }

    /// A track of three keyframes, at 0, 3 and 6 seconds.
    fn three() -> Director {
        let mut d = Director::default();
        for x in [0.0, 10.0, 20.0] {
            d.add_key(view(x));
        }
        d
    }

    /// The same with one light, which dims at 3 s and comes back at 5 s.
    fn lit() -> Director {
        let mut d = three();
        d.track.lights = track(
            &[light(0)],
            &[
                change(3.0, 1.0, &[strength(0, true, 0.5)]),
                change(5.0, 1.0, &[strength(0, true, 1.0)]),
            ],
        );
        d
    }

    fn times(lights: &TrackLights) -> Vec<f64> {
        lights.changes().iter().map(|c| c.time).collect()
    }

    fn fades(lights: &TrackLights) -> Vec<f32> {
        lights.changes().iter().map(|c| c.fade).collect()
    }

    #[track_caller]
    fn at_times(lights: &TrackLights, expected: &[f64]) {
        let times = times(lights);
        let near = times.len() == expected.len() && times.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-3);
        assert!(near, "{times:?} is not {expected:?}");
    }

    #[test]
    fn the_first_press_makes_the_start_and_a_change_in_one_step() {
        let mut d = three();
        let mut history = History::default();
        history.observe(&d, true);
        d.select(1);
        let around = [PlacedLight { keep: true, ..light(5) }, light(9)];
        assert_eq!(d.add_light_change(&around), Some(1));
        at_times(&d.track.lights, &[0.0, 3.0]);
        assert_eq!(fades(&d.track.lights), [0.0, DEFAULT_FADE]);
        assert_eq!((d.light_change(), d.selected), (Some(1), None));
        // the track's own copies: the same lights, numbered from the first
        let copies: Vec<_> = d.track.lights.lights().iter().map(|l| (l.slot, l.id, l.keep)).collect();
        assert_eq!(copies, [(0, around[0].id, false), (1, around[1].id, false)]);
        history.observe(&d, true);
        assert!(history.undo(&mut d));
        assert!(d.track.lights.is_empty() && !history.can_undo());
        // at the start of the track: the Start alone
        let mut d = three();
        d.select(0);
        assert_eq!(d.add_light_change(&around), Some(0));
        at_times(&d.track.lights, &[0.0]);
        // no light around, none to change
        let mut d = three();
        assert_eq!(d.add_light_change(&[]), None);
        assert!(d.track.lights.is_empty());
    }

    #[test]
    fn pressing_where_a_change_is_selects_it() {
        let mut d = lit();
        d.time = 3.05;
        assert_eq!(d.add_light_change(&[]), Some(1));
        assert_eq!((d.light_change(), d.time), (Some(1), 3.0));
        at_times(&d.track.lights, &[0.0, 3.0, 5.0]);
        // between two others: in its place, and only then
        d.time = 4.0;
        assert_eq!(d.add_light_change(&[]), Some(2));
        at_times(&d.track.lights, &[0.0, 3.0, 4.0, 5.0]);
        assert_eq!(d.track.lights.changes()[2].sets, [], "it changes nothing yet");
    }

    #[test]
    fn the_two_hundred_and_first_is_refused() {
        let mut d = three();
        d.track.lights.begin(&[light(0)]);
        for i in 1..MAX_CHANGES {
            assert_eq!(d.track.lights.add(i as f64, 1.0), Some(i));
        }
        let full = d.track.lights.clone();
        d.time = 0.5;
        assert_eq!(d.add_light_change(&[]), None);
        assert_eq!(d.track.lights, full);
        // on one there is, it still selects it
        d.time = 5.0;
        assert_eq!(d.add_light_change(&[]), Some(5));
    }

    #[test]
    fn a_new_fade_ends_with_the_track() {
        let fade = |time: f32| {
            let mut d = three();
            d.track.set_duration(8.0);
            d.time = time;
            let i = d.add_light_change(&[light(0)]).expect("room");
            d.track.lights.changes()[i].fade
        };
        close(fade(7.6), 0.4);
        // past the end it does not play anyway, until the track goes on
        for time in [2.0, 8.0, 30.0] {
            assert_eq!(fade(time), DEFAULT_FADE, "{time}");
        }
    }

    #[test]
    fn a_change_moves_between_its_neighbours() {
        let mut lights = lit().track.lights;
        assert_eq!(lights.set_time(1, 4.0), 4.0);
        assert!((lights.set_time(1, 9.0) - (5.0 - MIN_GAP)).abs() < 1e-9);
        assert!((lights.set_time(1, -9.0) - MIN_GAP).abs() < 1e-9);
        assert_eq!(lights.set_time(2, 1e9), f64::from(crate::camera::track::MAX_TIME));
        let before = lights.clone();
        lights.set_time(1, f64::NAN);
        assert_eq!(lights.set_time(0, 2.0), 0.0, "the film begins with the Start");
        assert_eq!(lights.set_time(9, 2.0), 0.0);
        assert_eq!(lights, before);
        // three pressed closer than that by a shorter span: none passes another
        let mut close = track(
            &[light(0)],
            &[change(1.0, 0.0, &[]), change(1.02, 0.0, &[]), change(1.04, 0.0, &[])],
        );
        for time in [0.0, 1.03, 5.0] {
            close.set_time(2, time);
            assert!(times(&close).is_sorted_by(|a, b| a < b), "{time}: {:?}", times(&close));
        }
    }

    #[test]
    fn the_later_ones_move_along() {
        let mut lights = lit().track.lights;
        assert_eq!(lights.move_from(1, 4.5), 4.5);
        at_times(&lights, &[0.0, 4.5, 6.5]);
        lights.move_from(1, -5.0);
        at_times(&lights, &[0.0, MIN_GAP, 2.0 + MIN_GAP]);
        let most = f64::from(crate::camera::track::MAX_TIME);
        lights.move_from(1, 1e9);
        at_times(&lights, &[0.0, most - 2.0, most]);
        let before = lights.clone();
        lights.move_from(0, 3.0);
        lights.move_from(1, f64::INFINITY);
        assert_eq!(lights, before);
    }

    #[test]
    fn a_fade_is_set_within_its_bounds() {
        let mut lights = lit().track.lights;
        for (asked, got) in [(2.5, 2.5), (-1.0, 0.0), (1e9, 600.0), (f32::NAN, 600.0)] {
            lights.set_fade(1, asked);
            assert_eq!(lights.changes()[1].fade, got);
        }
        lights.set_fade(0, 2.0);
        assert_eq!(lights.changes()[0].fade, 0.0);
    }

    #[test]
    fn moving_a_keyframe_moves_no_light() {
        let mut d = lit();
        let lights = d.track.lights.clone();
        d.track.set_time(1, 2.0);
        d.track.set_time(2, 9.0);
        d.track.move_times(&[(1, 2.0), (2, 9.0)], 1.0);
        d.track.even_speed();
        d.track.shift(Vec3::splat(256.0));
        d.remove(1);
        d.remove(1);
        assert_eq!(d.track.lights, lights);
    }

    #[test]
    fn a_shorter_span_squeezes_its_changes_and_gives_them_back() {
        let mut d = three();
        let fade = |time| change(time, 0.7, &[strength(0, true, 0.5)]);
        d.track.lights = track(&[light(0)], &[1.0, 3.5, 4.5, 5.9, 6.0, 7.0].map(fade));
        let start = d.track.lights.clone();
        let spans: Vec<f32> = (0..200).map(|i| 3.0 - 2.9 * i as f32 / 199.0).collect();
        for seconds in spans.iter().chain(spans.iter().rev()) {
            d.track.set_span(2, *seconds);
            let times = times(&d.track.lights);
            assert!(times.is_sorted_by(|a, b| a < b), "{seconds}: {times:?}");
            // before the span, still; the third of its way through it; with the
            // keyframe at its end, and after it
            let end = f64::from(d.track.duration());
            for (i, expected) in [(1, 1.0), (2, 3.0 + (end - 3.0) / 6.0), (5, end), (6, end + 1.0)] {
                assert!((times[i] - expected).abs() < 1e-3, "{seconds}: {times:?}");
            }
        }
        at_times(&d.track.lights, &times(&start));
        assert_eq!(fades(&d.track.lights), fades(&start));
    }

    #[test]
    fn the_whole_track_stretched_takes_the_fades_along() {
        let mut d = lit();
        let start = d.track.lights.clone();
        d.track.set_duration(12.0);
        at_times(&d.track.lights, &[0.0, 6.0, 10.0]);
        assert_eq!(fades(&d.track.lights), [0.0, 2.0, 2.0]);
        for seconds in [40.0, 0.7, 3.0, 6.0] {
            d.track.set_duration(seconds);
        }
        at_times(&d.track.lights, &times(&start));
        close(fades(&d.track.lights)[1], 1.0);
        // no further than a fade may take
        d.track.lights.set_fade(1, 500.0);
        d.track.set_duration(12.0);
        assert_eq!(d.track.lights.changes()[1].fade, *FADE.end());
    }

    #[test]
    fn without_its_first_keyframe_the_track_starts_as_the_lights_had_become() {
        let mut d = three();
        d.track.set_time(2, 9.0);
        d.track.set_time(1, 4.0);
        let dark = change(2.0, 4.0, &[strength(0, false, 1.0)]);
        let gone = change(1.0, 0.5, &[tint(0, BLUE)]);
        let later = change(8.0, 1.0, &[strength(0, true, 1.0)]);
        d.track.lights = track(&[light(0)], &[gone, dark, later]);
        let before = d.track.lights.clone();
        d.remove(0);
        let lights = &d.track.lights;
        at_times(lights, &[0.0, MIN_GAP, 4.0]);
        assert_eq!(lights.changes()[0], change(0.0, 0.0, &[]));
        // blue, as it had become, on the way to the dark, and there in time
        assert_eq!(seen(lights, Moment::At(0.0)).1, Vec3::Z);
        close(level(lights, 0.0), 0.2176);
        assert!(level(lights, 1.0) < 0.2 && level(lights, 1.0) > 0.0);
        assert_eq!(level(lights, 2.0), 0.0);
        for time in [2.5, 4.5, 7.0] {
            close(level(lights, time), level(&before, time + 4.0));
        }
    }

    /// Two fades under way and a change right after the cut: each keeps its
    /// place in the order.
    #[test]
    fn fades_under_way_keep_their_order_before_the_next_change() {
        let mut d = three();
        d.track.set_time(2, 9.0);
        d.track.set_time(1, 4.0);
        let over = change(3.5, 9.0, &[strength(1, true, 0.2), tint(0, BLUE)]);
        let soon = change(4.05, 1.0, &[strength(0, true, 1.0)]);
        d.track.lights = track(
            &[light(0), light(1)],
            &[
                change(1.0, 9.0, &[strength(0, true, 0.5)]),
                change(2.0, 9.0, &[strength(1, false, 1.0)]),
                over,
                soon,
            ],
        );
        d.remove(0);
        // (the second one's side was taken over by the third)
        at_times(&d.track.lights, &[0.0, 0.05 / 3.0, 0.1 / 3.0, 0.05]);
        let sets: Vec<_> = d.track.lights.changes().iter().map(|c| c.sets.len()).collect();
        assert_eq!(sets, [0, 1, 2, 1]);
        for (change, end) in d.track.lights.changes()[1..3].iter().zip([6.0, 8.5]) {
            assert!((change.time + f64::from(change.fade) - end).abs() < 1e-3, "{change:?}");
        }
    }

    #[test]
    fn the_start_goes_last() {
        let mut lights = lit().track.lights;
        assert!(!lights.remove(0) && !lights.remove(9));
        assert_eq!(lights.changes().len(), 3);
        assert!(lights.remove(1) && lights.remove(1));
        assert!(!lights.is_empty());
        assert!(lights.remove(0));
        assert_eq!(lights, TrackLights::default(), "the lights go with it");
    }

    #[test]
    fn what_is_selected_is_what_is_removed() {
        let mut d = lit();
        d.select_light(1);
        d.remove_selected();
        at_times(&d.track.lights, &[0.0, 5.0]);
        assert_eq!((d.track.len(), d.light), (3, None));
        d.remove_selected();
        assert_eq!((d.track.len(), d.track.lights.changes().len()), (3, 2), "nothing selected");
        d.select(1);
        d.remove_selected();
        assert_eq!((d.track.len(), d.track.lights.changes().len()), (2, 2));
        d.select_light(0);
        d.remove_selected();
        assert_eq!(d.track.lights.changes().len(), 2, "the Start goes last");
    }

    #[test]
    fn clearing_takes_the_lights_and_a_shot_leaves_them() {
        let mut d = lit();
        let lights = d.track.lights.clone();
        let shot = shots::Shot {
            replace: true,
            ..shots::Shot::new(shots::Kind::DollyZoom)
        };
        let here = shots::Here {
            view: view(0.0),
            centre: Vec3::new(9.0, 0.0, 20.0),
            on_target: false,
        };
        let made = shots::make(&shot, &here).expect("shot");
        shots::lay(&mut d, &shot, &made, None).expect("laid");
        assert_eq!((d.track.len(), &d.track.lights), (2, &lights));
        d.select_light(1);
        d.clear();
        assert!(d.track.is_empty() && d.track.lights.is_empty());
        assert_eq!(d.light, None);
    }

    #[test]
    fn one_thing_is_selected_at_a_time() {
        let ways: [(&str, fn(&mut Director)); 5] = [
            ("select", |d| d.select(1)),
            ("toggle", |d| d.toggle(1)),
            ("extend_to", |d| d.extend_to(1)),
            ("focus", |d| d.focus(1)),
            ("add_key", |d| {
                d.add_key(view(40.0));
            }),
        ];
        for (way, select) in ways {
            let mut d = lit();
            d.select(0);
            d.toggle(2);
            d.select_light(1);
            assert_eq!((d.light_change(), d.selection()), (Some(1), vec![]), "{way}");
            // (the second keyframe is where that change is)
            select(&mut d);
            assert_eq!(d.light_change(), None, "{way}");
            d.settle_light();
            assert_eq!(d.light, None, "{way}");
        }
    }

    #[test]
    fn the_playhead_moved_away_lets_go_of_the_change() {
        let mut d = lit();
        d.select_light(1);
        d.time += 0.01;
        d.settle_light();
        assert_eq!(d.light_change(), Some(1), "that is the same place");
        d.time = 3.5;
        assert_eq!(d.light_change(), None);
        d.settle_light();
        d.time = 3.0;
        assert_eq!(d.light_change(), None, "and coming back does not take it again");
        // a change that is not there is none
        d.select_light(7);
        assert_eq!((d.light, d.time), (None, 3.0));
    }

    #[test]
    fn the_playhead_gives_the_light_once_it_moves() {
        let mut d = lit();
        d.start_delay = 1.0;
        d.select_light(1);
        assert_eq!(d.light_moment(), Moment::After(1));
        assert!(d.play());
        assert_eq!(d.light_moment(), Moment::At(3.0), "the light the playback starts from");
        d.tick(1.5);
        d.tick(1.0);
        assert_eq!(d.light_moment(), Moment::At(4.0));
        d.tick(9.0);
        assert!(d.playing());
        assert_eq!(d.light_moment(), Moment::At(6.0), "the last light is held with the last view");
        d.stop();
        d.select_light(1);
        d.scrub(3.0);
        assert_eq!(d.light_moment(), Moment::At(3.0));
        d.settle_light();
        d.end_scrub();
        assert_eq!(d.light_moment(), Moment::At(3.0));
    }

    #[test]
    fn another_track_lets_go_of_the_change() {
        let other = lit().track;
        // loaded: its Start is where the playhead is, and is not selected
        let mut d = lit();
        d.select_light(0);
        d.load(other.clone());
        assert_eq!((d.light, d.light_change()), (None, None));
        // undone and done again: what was selected then
        let mut d = lit();
        let mut history = History::default();
        history.observe(&d, true);
        d.time = 5.5;
        history.observe(&d, true);
        assert_eq!(d.add_light_change(&[]), Some(3));
        history.observe(&d, true);
        history.undo(&mut d);
        assert_eq!((d.light, d.track.lights.changes().len()), (None, 3));
        history.redo(&mut d);
        assert_eq!(d.light_change(), Some(3));
        // a montage: none in its shots, and the one there was once it is over
        d.select_light(1);
        let shots = vec![("A".to_owned(), other.clone()), ("B".to_owned(), other)];
        let mut player = MontagePlayer::start(&mut d, shots).expect("a montage");
        assert_eq!(d.light, None);
        d.start_delay = 0.0;
        assert!(d.play());
        d.light = Some(2);
        d.tick(99.0);
        assert_eq!(player.after_tick(&mut d, 6.0, 0.0), Step::Cut(1));
        assert_eq!((d.light, d.mode), (None, Mode::Playing { wait: 0.0, hold: None }));
        player.finish(&mut d);
        assert_eq!(d.light_change(), Some(1));
    }
}
