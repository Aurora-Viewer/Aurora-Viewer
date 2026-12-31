//! The desk: the lights of a Director's track as a set of studio lights
//! (`PlacedLights`), for the Studio lights window, the handles in the world and
//! the texture picker to work on them as they do on the user's own. They are
//! laid in the place of the user's for as long as something edits them
//! ([`lay`]), then what changed is written in the light change selected, or in
//! the light itself, and the user's own are back as they were ([`clear_away`]).
//!
//! Aurora's own, as the rest of the track's lights.

use super::super::Director;
use super::{LightSet, Moment, Strength, TrackLights};
use crate::snapshot::placed_lights::{MAX, PlacedLight, PlacedLights, Stays};

/// The two sides of a light a change can set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// On or off, and its brightness.
    Strength,
    /// Its colour or its warmth.
    Color,
}

/// What a change sets, for the window to mark it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Marks([[bool; 2]; MAX]);

impl Marks {
    #[cfg(test)]
    pub const NONE: Self = Self([[false; 2]; MAX]);
    #[cfg(test)]
    pub const ALL: Self = Self([[true; 2]; MAX]);

    /// Whether the change sets that side of the light `slot`.
    pub fn get(&self, slot: u8, side: Side) -> bool {
        self.0.get(usize::from(slot)).is_some_and(|sides| sides[side as usize])
    }
}

impl TrackLights {
    /// The lights as they are at `moment`, as a set of studio lights, the one of
    /// slot `open` open in the window.
    pub fn desk(&self, moment: Moment, open: Option<u8>) -> PlacedLights {
        let lights = self.at(moment).into_iter().map(|lit| lit.light).collect();
        PlacedLights::of(lights, open.filter(|slot| self.lights.iter().any(|l| l.slot == *slot)))
    }

    /// Write in change `i` what is different on the desk from `before` to
    /// `after`: a side that was touched, and that one alone, belongs to the
    /// change; anything else is the light's, for the whole track. At the Start,
    /// all of it is what the light is.
    pub fn edit(&mut self, i: usize, before: &PlacedLights, after: &PlacedLights) {
        if i >= self.changes.len() {
            return;
        }
        let same = |a: &PlacedLight, b: &PlacedLight| (a.slot, a.id) == (b.slot, b.id);
        for was in &before.lights {
            match after.lights.iter().find(|now| same(now, was)) {
                Some(now) => self.touch(i, was, now),
                None => self.take_out(was.slot),
            }
        }
        for new in after.lights.iter().filter(|new| !before.lights.iter().any(|was| same(was, new))) {
            self.bring(i, new);
        }
    }

    /// A light of the desk that `was` and is `now`.
    fn touch(&mut self, i: usize, was: &PlacedLight, now: &PlacedLight) {
        let Some(light) = self.lights.iter_mut().find(|l| l.slot == was.slot) else {
            return;
        };
        let (strength, tint) = (Strength::of(now), now.tint);
        let touched = LightSet {
            light: was.slot,
            strength: (strength != Strength::of(was)).then_some(strength),
            tint: (tint != was.tint).then_some(tint),
            under_way: false,
        };
        // (its sides are those of the Start, whatever the desk shows)
        *light = PlacedLight {
            keep: false,
            on: light.on,
            brightness: light.brightness,
            tint: light.tint,
            ..*now
        };
        if i == 0 {
            touched.give(light);
        } else {
            self.say(i, touched);
        }
    }

    /// Change `i` says `more` of a light, beside what it says of it already.
    fn say(&mut self, i: usize, more: LightSet) {
        let Some(change) = self.changes.get_mut(i).filter(|_| more.strength.is_some() || more.tint.is_some()) else {
            return;
        };
        match change.sets.iter_mut().find(|set| set.light == more.light) {
            Some(set) => {
                set.strength = more.strength.or(set.strength);
                if more.tint.is_some() {
                    (set.tint, set.under_way) = (more.tint, more.under_way);
                }
            }
            None => change.sets.push(more),
        }
    }

    /// A light taken out of the whole track. The row stays, without one left
    /// too: a dark film.
    fn take_out(&mut self, slot: u8) {
        self.lights.retain(|l| l.slot != slot);
        for change in &mut self.changes {
            change.sets.retain(|set| set.light != slot);
        }
    }

    /// A light more, dark until change `i`; as many as can shine at once, those
    /// out of view included.
    fn bring(&mut self, i: usize, new: &PlacedLight) {
        let taken = self.lights.iter().any(|l| l.slot == new.slot);
        if taken || self.lights.len() >= MAX || usize::from(new.slot) >= MAX {
            return;
        }
        self.lights.push(PlacedLight {
            keep: false,
            on: new.on && i == 0,
            ..*new
        });
        self.lights.sort_by_key(|l| l.slot);
        if i > 0 {
            self.say(
                i,
                LightSet {
                    light: new.slot,
                    strength: Some(Strength::of(new)),
                    tint: None,
                    under_way: false,
                },
            );
        }
    }

    /// Change `i` leaves that side of the light `slot` as it was before it.
    pub fn unset(&mut self, i: usize, slot: u8, side: Side) {
        let Some(change) = self.changes.get_mut(i) else {
            return;
        };
        for set in change.sets.iter_mut().filter(|set| set.light == slot) {
            match side {
                Side::Strength => set.strength = None,
                Side::Color => (set.tint, set.under_way) = (None, false),
            }
        }
        change.sets.retain(|set| set.strength.is_some() || set.tint.is_some());
    }

    /// What change `i` sets.
    pub fn marks(&self, i: usize) -> Marks {
        let mut marks = Marks::default();
        for set in self.changes.get(i).into_iter().flat_map(|c| &c.sets) {
            if let Some(sides) = marks.0.get_mut(usize::from(set.light)) {
                *sides = [set.strength.is_some(), set.tint.is_some()];
            }
        }
        marks
    }

    /// Whether `own`, a light of the user's, is one the track could copy and has
    /// not: they are the same light by its id.
    fn lacks(&self, own: &PlacedLight) -> bool {
        own.stays != Stays::Studio && !self.lights.iter().any(|l| l.id == own.id)
    }

    /// How many of the user's `own` lights are not in the track.
    pub fn lacking<'a>(&self, own: impl Iterator<Item = &'a PlacedLight>) -> usize {
        own.filter(|light| self.lacks(light)).count()
    }

    /// "Take mine": copies of those of the user's `own` lights that are not in
    /// the track, for the whole of it. How many had no room.
    pub fn take(&mut self, own: &[PlacedLight]) -> usize {
        let mut left_out = 0;
        for light in own {
            if !self.lacks(light) {
                continue;
            }
            let free = (0..MAX as u8).find(|slot| self.lights.iter().all(|l| l.slot != *slot));
            match free {
                Some(slot) => self.bring(0, &PlacedLight { slot, ..*light }),
                None => left_out += 1,
            }
        }
        left_out
    }
}

/// What is on the desk while something edits the track's lights.
pub struct Laid {
    /// The user's own lights, put aside.
    own: PlacedLights,
    /// The track's as they were laid, and the change they are edited for.
    before: PlacedLights,
    change: Option<usize>,
}

/// The track's lights in the place of the user's own (`placed`), as they are at
/// the playhead or as the change selected makes them, the one of slot `open`
/// open. [`clear_away`] must follow, whatever is done in between.
#[must_use]
pub fn lay(d: &Director, open: Option<u8>, placed: &mut PlacedLights) -> Laid {
    let before = d.track.lights.desk(d.light_moment(), open);
    Laid {
        own: std::mem::replace(placed, before.clone()),
        before,
        change: d.light_change(),
    }
}

/// What was done to them written in the change they were laid for, as long as it
/// is the one selected (without one they are only looked at), and the user's own
/// back in their place. `open` is the light the window shows now.
pub fn clear_away(laid: Laid, d: &mut Director, open: &mut Option<u8>, placed: &mut PlacedLights) {
    let after = std::mem::replace(placed, laid.own);
    if let Some(i) = laid.change.filter(|i| d.light_change() == Some(*i)) {
        d.track.lights.edit(i, &laid.before, &after);
    }
    // (one that found no room in the track is not there to be shown)
    let there = |slot: &u8| d.track.lights.lights.iter().any(|l| l.slot == *slot);
    *open = after.selected.filter(there);
}

#[cfg(test)]
mod tests {
    use super::super::tests::{BLUE, RED, STAGE, change, light, strength, three, times, tint, track};
    use super::super::{Lit, MAX_CHANGES};
    use super::*;
    use crate::snapshot::placed_lights::{Kind, Tint};
    use glam::Vec3;

    /// A red light that turns blue from 1 s to 5 s, and a second one; the
    /// change at 3 s, which sets nothing yet, is selected.
    fn selected() -> Director {
        let mut d = three();
        let red = PlacedLight { tint: RED, ..light(0) };
        d.track.lights = track(&[red, light(1)], &[change(1.0, 4.0, &[tint(0, BLUE)]), change(3.0, 1.0, &[])]);
        d.select_light(2);
        d
    }

    /// The user's own lights: another one, and the first of the track's as it
    /// was copied, open.
    fn own() -> PlacedLights {
        let mut own = PlacedLights::of(vec![light(0), PlacedLight { keep: true, ..light(5) }], Some(5));
        own.only = true;
        own
    }

    /// `work` done on the desk, with the window's light `open`.
    fn edited(d: &mut Director, open: &mut Option<u8>, work: impl FnOnce(&mut PlacedLights)) {
        let mut placed = own();
        let laid = lay(d, *open, &mut placed);
        work(&mut placed);
        clear_away(laid, d, open, &mut placed);
        assert_eq!(placed, own(), "the user's own are as they were");
    }

    fn sets(d: &Director, i: usize) -> Vec<LightSet> {
        d.track.lights.changes()[i].sets.clone()
    }

    fn lit(d: &Director, slot: u8) -> Lit {
        let lights = d.track.lights.at(d.light_moment());
        *lights.iter().find(|l| l.light.slot == slot).expect("there")
    }

    #[test]
    fn only_what_was_touched_belongs_to_the_change() {
        let mut d = selected();
        let color = lit(&d, 0).color;
        assert!(color.x > 0.0 && color.z > 0.0, "on its way: {color}");
        edited(&mut d, &mut None, |desk| desk.light_mut(0).expect("there").brightness = 0.5);
        assert_eq!(sets(&d, 2), [strength(0, true, 0.5)]);
        assert_eq!(lit(&d, 0).color, color, "it goes on turning");
        // then its colour too, beside the strength
        edited(&mut d, &mut None, |desk| {
            desk.light_mut(0).expect("there").tint = Tint::Kelvin(3200.0)
        });
        let both = LightSet {
            tint: Some(Tint::Kelvin(3200.0)),
            ..strength(0, true, 0.5)
        };
        assert_eq!(sets(&d, 2), [both]);
        // and the other light, switched off: it keeps its brightness
        edited(&mut d, &mut None, |desk| desk.light_mut(1).expect("there").on = false);
        assert_eq!(sets(&d, 2), [both, strength(1, false, 1.0)]);
        assert_eq!(sets(&d, 1), [tint(0, BLUE)], "no other change is touched");
        assert!(d.track.lights.lights().iter().all(|l| l.on && l.brightness == 1.0));
    }

    #[test]
    fn a_desk_left_alone_changes_nothing() {
        let mut d = selected();
        for time in [None, Some(0.0), Some(2.0), Some(3.5)] {
            if let Some(time) = time {
                d.time = time;
            }
            let before = d.clone();
            let mut open = Some(1);
            edited(&mut d, &mut open, |_| {});
            assert_eq!((&d, open), (&before, Some(1)), "{time:?}");
        }
    }

    /// Without a change selected there is nothing to write in.
    #[test]
    fn a_desk_only_to_look_at_writes_nothing() {
        let mut d = selected();
        d.time = 2.0;
        let before = d.clone();
        edited(&mut d, &mut None, |desk| desk.light_mut(0).expect("there").brightness = 0.1);
        assert_eq!(d, before);
    }

    #[test]
    fn a_slider_shows_what_it_was_set_to() {
        let mut d = selected();
        for (on, brightness, tint) in [(true, 0.37, Tint::Kelvin(2875.0)), (false, 0.0, Tint::Rgb([1, 2, 3]))] {
            edited(&mut d, &mut None, |desk| {
                let light = desk.light_mut(0).expect("there");
                (light.on, light.brightness, light.tint) = (on, brightness, tint);
            });
            let shown = d.track.lights.desk(d.light_moment(), Some(0));
            let light = shown.lights[0];
            assert_eq!((light.on, light.brightness, light.tint), (on, brightness, tint));
            assert_eq!(shown.selected, Some(0));
        }
        assert_eq!(d.track.lights.desk(d.light_moment(), Some(6)).selected, None, "no such light");
    }

    #[test]
    fn the_place_and_the_type_are_for_the_whole_track() {
        let mut d = selected();
        let place = [256_120.0, 256_128.0, 27.0];
        edited(&mut d, &mut None, |desk| {
            let light = desk.light_mut(0).expect("there");
            (light.kind, light.position, light.reach) = (Kind::Spot, place, 7.0);
        });
        let light = d.track.lights.lights()[0];
        assert_eq!((light.kind, light.position, light.reach), (Kind::Spot, place, 7.0));
        // (the change is on the way from red to blue: that is not what it is)
        assert_eq!((light.tint, light.on, light.brightness), (RED, true, 1.0));
        assert_eq!(sets(&d, 2), []);
        // what it stays with, too
        edited(&mut d, &mut None, |desk| desk.stay(&STAGE, 0, Stays::Avatar));
        assert_eq!(d.track.lights.lights()[0].stays, Stays::Avatar);
    }

    /// At the Start, everything is what the light is.
    #[test]
    fn the_start_says_what_the_lights_are() {
        let mut d = selected();
        d.select_light(0);
        edited(&mut d, &mut None, |desk| {
            let light = desk.light_mut(0).expect("there");
            (light.brightness, light.tint, light.keep) = (0.2, Tint::Kelvin(4000.0), true);
        });
        let light = d.track.lights.lights()[0];
        assert_eq!((light.brightness, light.tint, light.keep), (0.2, Tint::Kelvin(4000.0), false));
        assert_eq!(sets(&d, 0), []);
    }

    #[test]
    fn the_bin_takes_a_light_out_of_every_change() {
        let mut d = selected();
        edited(&mut d, &mut None, |desk| desk.light_mut(1).expect("there").on = false);
        let mut open = Some(0);
        edited(&mut d, &mut open, |desk| desk.remove(0));
        let left: Vec<_> = d.track.lights.lights().iter().map(|l| l.slot).collect();
        assert_eq!((left, open), (vec![1], None));
        assert_eq!((sets(&d, 1), sets(&d, 2)), (vec![], vec![strength(1, false, 1.0)]));
        // the last one gone, the row stays: a dark film
        edited(&mut d, &mut None, |desk| desk.remove(1));
        assert!(d.track.lights.lights().is_empty() && !d.track.lights.is_empty());
        assert_eq!(times(&d.track.lights), [0.0, 1.0, 3.0]);
        assert!(d.track.lights.frame_lights(d.light_moment(), &STAGE, 7, &|_| None).is_empty());
    }

    #[test]
    fn a_light_added_is_dark_until_its_change() {
        let add = |desk: &mut PlacedLights| desk.add(&STAGE, STAGE.near, Vec3::new(128.0, 128.0, 25.0));
        let mut d = selected();
        let mut open = None;
        edited(&mut d, &mut open, |desk| assert_eq!(add(desk), Some(2)));
        assert_eq!(open, Some(2), "open in the window");
        let light = d.track.lights.lights()[2];
        assert!(!light.on && light.brightness > 0.0);
        assert_eq!(sets(&d, 2), [strength(2, true, light.brightness)]);
        assert!(lit(&d, 2).light.on);
        // at the Start, it is there from the start
        d.select_light(0);
        edited(&mut d, &mut open, |desk| assert_eq!(add(desk), Some(3)));
        assert!(d.track.lights.lights()[3].on);
        // eight at most, wherever they are: these are out of view
        let away = PlacedLight {
            position: [0.0; 3],
            target: [2.0, 0.0, 0.0],
            ..light
        };
        d.track.lights = track(&[0, 1, 2, 3, 4, 5, 6, 7].map(|slot| PlacedLight { slot, ..away }), &[]);
        let before = d.track.lights.clone();
        edited(&mut d, &mut open, |desk| assert!(add(desk).is_some()));
        assert_eq!((&d.track.lights, open), (&before, None));
    }

    #[test]
    fn unset_goes_back_to_what_came_before() {
        let mut d = selected();
        let before = lit(&d, 0);
        let marks = |d: &Director| {
            let marks = d.track.lights.marks(2);
            [Side::Strength, Side::Color].map(|side| marks.get(0, side))
        };
        assert_eq!(marks(&d), [false, false]);
        edited(&mut d, &mut None, |desk| {
            let light = desk.light_mut(0).expect("there");
            (light.on, light.tint) = (false, RED);
        });
        assert_eq!(marks(&d), [true, true]);
        assert!(!d.track.lights.marks(2).get(1, Side::Color) && !d.track.lights.marks(2).get(99, Side::Color));
        d.track.lights.unset(2, 0, Side::Color);
        assert_eq!(marks(&d), [true, false]);
        assert_eq!(lit(&d, 0).color, before.color);
        d.track.lights.unset(2, 0, Side::Strength);
        assert_eq!(lit(&d, 0), before);
        assert_eq!(sets(&d, 2), []);
        // what is not there cannot go
        d.track.lights.unset(99, 0, Side::Color);
        d.track.lights.unset(0, 3, Side::Strength);
    }

    #[test]
    fn take_mine_copies_what_the_track_lacks() {
        let mut lights = selected().track.lights;
        lights.edit(
            0,
            &lights.clone().desk(Moment::After(0), None),
            &PlacedLights::of(vec![light(1)], None),
        );
        let own: Vec<_> = [1, 4, 9]
            .map(|slot| PlacedLight { keep: true, ..light(slot) })
            .into_iter()
            .chain([PlacedLight {
                stays: Stays::Studio,
                ..light(20)
            }])
            .collect();
        assert_eq!(lights.lacking(own.iter()), 2);
        assert_eq!(lights.take(&own), 0);
        // in the numbers that are free, on from the Start, no longer kept
        let there: Vec<_> = lights.lights().iter().map(|l| (l.slot, l.id, l.on, l.keep)).collect();
        assert_eq!(
            there,
            [
                (0, own[1].id, true, false),
                (1, own[0].id, true, false),
                (2, own[2].id, true, false)
            ]
        );
        assert_eq!((lights.lacking(own.iter()), lights.take(&own)), (0, 0));
        assert_eq!(lights.lights().len(), 3, "never twice");
        let many: Vec<_> = (30..40).map(light).collect();
        assert_eq!(lights.take(&many), 5);
        assert_eq!((lights.lights().len(), lights.lacking(many.iter())), (MAX, 5));
    }

    #[test]
    fn a_change_that_goes_meanwhile_writes_nothing() {
        let dims = |desk: &mut PlacedLights| desk.light_mut(0).expect("there").brightness = 0.1;
        let ways: [fn(&mut Director); 4] = [
            |d| d.remove_selected(),
            |d| d.load(selected().track),
            |d| d.clear(),
            |d| d.time = 5.5,
        ];
        for goes in ways {
            let mut d = selected();
            let mut placed = own();
            let laid = lay(&d, None, &mut placed);
            dims(&mut placed);
            goes(&mut d);
            let after = d.clone();
            clear_away(laid, &mut d, &mut None, &mut placed);
            assert_eq!((d, placed), (after, own()));
        }
    }

    /// No index of a change, nor any light, makes it panic.
    #[test]
    fn a_change_that_is_not_there_is_not_edited() {
        let mut lights = selected().track.lights;
        let before = lights.clone();
        let desk = lights.desk(Moment::After(MAX_CHANGES), None);
        assert_eq!(desk.lights.len(), 2);
        lights.edit(MAX_CHANGES, &desk, &PlacedLights::default());
        assert_eq!(lights, before);
        assert_eq!(lights.marks(MAX_CHANGES), Marks::default());
    }
}
