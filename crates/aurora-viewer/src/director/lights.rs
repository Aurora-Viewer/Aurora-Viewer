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

use crate::snapshot::placed_lights::{FrameLight, LightTexture, PlacedLight, Stage, TRACK_IDS, Tint, tint_linear, tint_of};
use glam::Vec3;
use std::ops::RangeInclusive;
use uuid::Uuid;

/// The most changes of a track, the Start included: as many as keyframes.
pub const MAX_CHANGES: usize = 200;
/// Two changes set by hand are never closer than this (seconds).
pub const MIN_GAP: f64 = 0.1;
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

#[cfg(test)]
mod tests {
    use super::*;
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
}
