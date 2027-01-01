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

pub mod desk;

use super::{Director, Mode};
use crate::snapshot::placed_lights::cloud::Glow;
use crate::snapshot::placed_lights::{
    FrameLight, Kind, LightTexture, MAX, PlacedLight, PlacedLights, Stage, Stays, TRACK_IDS, Tint, mend_brightness, mend_tint, mend_track,
    tint_linear, tint_of,
};
use glam::Vec3;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use std::ops::RangeInclusive;
use uuid::Uuid;

/// The most changes of a track, the Start included: as many as keyframes.
pub const MAX_CHANGES: usize = 200;
/// Two changes set by hand are never closer than this (seconds).
pub const MIN_GAP: f64 = 0.1;
/// A change set by hand is never later than this (seconds), as a keyframe.
const LATEST: f64 = crate::camera::track::MAX_TIME as f64;
/// Nor is one that the camera's row pushes past the last keyframe later than
/// this (seconds), in the track and in its file alike: the ruler goes as far.
const FARTHEST: f64 = 100.0 * LATEST;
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
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Strength {
    pub on: bool,
    /// Kept by a light that is off, for when it comes on again.
    pub brightness: f32,
}

impl Strength {
    pub fn of(light: &PlacedLight) -> Self {
        Self {
            on: light.on,
            brightness: light.brightness,
        }
    }

    /// The light one of type `kind` gives: none when it is off, below 0 for
    /// what it takes.
    pub fn level(self, kind: Kind) -> f32 {
        if self.on { kind.strength(self.brightness) } else { 0.0 }
    }

    /// `share` of the way to `to` for a light of type `kind`, even to the eye
    /// on either side of 0.
    fn towards(self, to: Strength, share: f32, kind: Kind) -> Strength {
        let (from, level) = (self.level(kind), to.level(kind));
        if from == level {
            return to;
        }
        let signed = |level: f32, power: f32| level.signum() * level.abs().powf(power);
        let eye = |level: f32| signed(level, 1.0 / EVEN);
        let level = signed(eye(from) + (eye(level) - eye(from)) * share, EVEN);
        Strength {
            on: level != 0.0,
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

/// The two sides of a light of type `kind`.
#[derive(Debug, Clone, Copy)]
struct Sides {
    kind: Kind,
    strength: Way<Strength>,
    hue: Way<Hue>,
}

impl Sides {
    fn strength(&self, time: f64) -> Strength {
        self.strength.at(time, |from, to, share| from.towards(to, share, self.kind))
    }

    fn hue(&self, time: f64) -> Hue {
        self.hue.at(time, Hue::towards)
    }
}

/// What a change says of one light, once in a change; None, that side goes on
/// as it was.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LightSet {
    /// The light's slot.
    pub light: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength: Option<Strength>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tint: Option<Tint>,
    /// Its colour was on its way before the track began (`begins_at`): it goes
    /// on turning in a light that is dark by then, where a new colour is had at
    /// once.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub under_way: bool,
}

impl LightSet {
    /// `light` is what it says.
    fn give(&self, light: &mut PlacedLight) {
        if let Some(strength) = self.strength {
            (light.on, light.brightness) = (strength.on, strength.brightness);
        }
        if let Some(tint) = self.tint {
            light.tint = tint;
        }
    }
}

/// A moment of the lights' row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LightChange {
    /// Seconds from the start of the track. (Twice as fine as a keyframe's:
    /// changes pressed together by a shorter span come back where they were.)
    pub time: f64,
    /// Seconds the lights take to become what it says.
    pub fade: f32,
    #[serde(default, deserialize_with = "read_each")]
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
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TrackLights {
    /// By slot, each as it is at the Start.
    #[serde(default, deserialize_with = "read_each")]
    lights: Vec<PlacedLight>,
    /// By time; the first is the Start, at 0, without a fade, which sets
    /// nothing: the lights themselves say what they are then.
    #[serde(default, deserialize_with = "read_each")]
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
            kind: light.kind,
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
                    // (a dark light has its new colour at once, and one that
                    // darkens, which shows none: it comes on in it)
                    seconds: if set.under_way || strength.level(light.kind) > 0.0 {
                        seconds
                    } else {
                        0.0
                    },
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
            // (one that darkens has no colour)
            if !light.darkens() {
                frame.light.color *= color;
            }
            frame.light.source_id += TRACK_IDS;
            Some(frame)
        };
        self.at(moment).into_iter().filter_map(shines).collect()
    }

    /// The points of the track's bokeh lights at `moment`
    /// (`PlacedLights::glows`).
    pub fn glows(&self, moment: Moment, stage: &Stage) -> Vec<Glow> {
        let lights = self.at(moment).into_iter().map(|lit| lit.light).collect();
        PlacedLights::of(lights, None).glows(stage, false)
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
                change.time = (change.time + after - before).min(FARTHEST);
            } else if change.time > from {
                change.time = from + (change.time - from) * (after - from) / (before - from);
            }
        }
    }

    /// The whole track lasts `scale` times as long, fades included.
    pub(crate) fn stretched(&mut self, scale: f64) {
        for change in &mut self.changes {
            change.time = (change.time * scale).min(FARTHEST);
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
            let set = LightSet {
                under_way: set.tint.is_some(),
                ..set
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

/// The track's file (`camera::track::TrackFile`).
impl TrackLights {
    /// What a file keeps: all but an image of this PC, which is none elsewhere
    /// (`LightTexture::lasts`): the spot comes back with its round beam.
    pub fn saved(&self) -> Self {
        let mut saved = self.clone();
        for light in &mut saved.lights {
            light.texture = light.texture.filter(LightTexture::lasts);
        }
        saved
    }

    /// More than a track can have of something: what it is.
    pub fn too_many(&self) -> Option<&'static str> {
        if self.lights.len() > MAX {
            Some("studio light count")
        } else if self.changes.len() > MAX_CHANGES {
            Some("light change count")
        } else {
            None
        }
    }

    /// The lights a file holds, which is data from outside: values out of
    /// range brought in, a light that cannot be one left out with what the
    /// changes said of it, the changes in order from a Start. None when there
    /// are too many.
    pub fn mended(mut self) -> Option<Self> {
        if self.too_many().is_some() {
            return None;
        }
        if self.lights.is_empty() && self.changes.is_empty() {
            return Some(self);
        }
        mend_track(&mut self.lights);
        self.changes.retain(|c| c.time.is_finite());
        for change in &mut self.changes {
            change.time = change.time.clamp(0.0, FARTHEST);
            change.fade = if change.fade.is_finite() {
                change.fade.clamp(*FADE.start(), *FADE.end())
            } else {
                DEFAULT_FADE
            };
            let mut said = [false; MAX];
            change.sets.retain_mut(|set| {
                if let Some(strength) = &mut set.strength {
                    strength.brightness = mend_brightness(strength.brightness);
                }
                set.tint = set.tint.map(mend_tint);
                set.under_way &= set.tint.is_some();
                let there = self.lights.iter().any(|l| l.slot == set.light);
                let new = said
                    .get_mut(usize::from(set.light))
                    .is_some_and(|said| !std::mem::replace(said, true));
                there && new && (set.strength.is_some() || set.tint.is_some())
            });
        }
        self.changes.sort_by(|a, b| a.time.total_cmp(&b.time));
        // what was said at 0 is what the lights are at the Start
        let first = self.changes.partition_point(|c| c.time <= 0.0);
        let at_start = self.changes.drain(..first).flat_map(|c| c.sets);
        for set in at_start {
            if let Some(light) = self.lights.iter_mut().find(|l| l.slot == set.light) {
                set.give(light);
            }
        }
        self.changes.insert(0, LightChange::start());
        // (a file without a Start had room for one change more)
        self.changes.truncate(MAX_CHANGES);
        Some(self)
    }
}

/// A list read from a file one by one: what cannot be read (a newer viewer's
/// type of light, or of colour) is left out, the rest is there.
fn read_each<'de, D: Deserializer<'de>, T: DeserializeOwned>(file: D) -> Result<Vec<T>, D::Error> {
    let values = Vec::<serde_json::Value>::deserialize(file)?;
    Ok(values.into_iter().filter_map(|value| serde_json::from_value(value).ok()).collect())
}

#[cfg(test)]
mod tests;
