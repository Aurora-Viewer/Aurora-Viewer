//! The light changes of the Director's track in the app (`director::lights`,
//! `ui/director_lights.rs`): what the Studio lights window is told of the track
//! and asks of it, "Light change", and the `AURORA_DEMO_DIRECTOR_LIGHTS` demo.
//! Which lights shine, and how the track's are edited in the place of the
//! user's own, are in `app/placed_lights.rs`.

use super::super::App;
use crate::director::lights::MAX_CHANGES;
use crate::snapshot::placed_lights::{Kind, Orbit, PlacedLight, PlacedLights, Tint};
use crate::ui::viewfinder::placed_lights::{OnTrack, TrackAsk, WINDOW};

impl App {
    /// What the page is told of the Director's track, when its lights are the
    /// ones it is about. (Asked before they are laid there: it counts the user's
    /// own.)
    pub(in crate::app) fn director_on_track(&self) -> Option<OnTrack> {
        let stage = self.placed_on().filter(|_| self.track_lights_on())?;
        let (d, own) = (&self.director.d, &self.snapshots.ui.placed);
        let lights = &d.track.lights;
        let change = d.light_change();
        Some(OnTrack {
            change: change.and_then(|i| Some((i, lights.changes().get(i)?.time))),
            marks: change.map(|i| lights.marks(i)).unwrap_or_default(),
            lights: lights.lights().len(),
            lacking: lights.lacking(own.here(&stage)),
            full: lights.changes().len() >= MAX_CHANGES,
            steps: self.director.steps,
        })
    }

    /// What the page asked of the track, once what it did to the lights is
    /// written there.
    pub(in crate::app) fn director_track_ask(&mut self, ask: TrackAsk) {
        match ask {
            TrackAsk::AddChange => self.director_light_change(),
            TrackAsk::TakeMine => {
                let Some(stage) = self.placed_on() else { return };
                let own = &self.snapshots.ui.placed;
                let lights = &mut self.director.d.track.lights;
                // (when there is no room for all, the nearest that shine first)
                lights.take(&own.picture(&stage));
                lights.take(&own.here(&stage).copied().collect::<Vec<_>>());
            }
            TrackAsk::Unset(slot, side) => {
                if let Some(i) = self.director.d.light_change() {
                    self.director.d.track.lights.unset(i, slot, side);
                }
            }
        }
    }

    /// "Light change" of the Director: one at the playhead, or the one there,
    /// selected and open in the Studio lights window. The first time, the
    /// track takes copies of the lights around.
    pub(in crate::app) fn director_light_change(&mut self) {
        let Some(stage) = self.placed_on().filter(|_| !self.director_restricted()) else {
            return;
        };
        let around = self.snapshots.ui.placed.picture(&stage);
        let d = &mut self.director.d;
        let Some(i) = d.add_light_change(&around) else {
            return;
        };
        let lights = &d.track.lights;
        log::info!(
            "director: light change {i} at {:.1} s, {} lights in the track",
            d.time,
            lights.lights().len()
        );
        // (one is open there from the first change on, to be set)
        let there = |slot: &u8| lights.lights().iter().any(|l| l.slot == *slot);
        if !self.director.light_open.as_ref().is_some_and(there) {
            self.director.light_open = lights.lights().first().map(|l| l.slot);
        }
        self.director_show_lights();
    }

    /// The Studio lights window, before the others.
    pub(in crate::app) fn director_show_lights(&mut self) {
        crate::ui::widgets::show_floater(&self.egui_ctx, WINDOW, &mut self.panels.studio_lights);
    }

    /// `AURORA_DEMO_DIRECTOR_LIGHTS=<seconds>|edit|around`, with
    /// `AURORA_DEMO_DIRECTOR`: three lights around our avatar, a warm one before
    /// it, a violet one behind it, and a cool spot that comes on at 3 s over
    /// 1.5 s; all of them go out from 7 s on, over 2 s. The playhead is put at
    /// `<seconds>`, or on the change at 3 s with the Studio lights window open
    /// (`edit`). `around`: the three lights are the user's own, and the track has
    /// no light changes. With `AURORA_DEMO_PLACED_LIGHTS`, its lights are there in
    /// the place of these three: the last one comes on at 3 s.
    pub(super) fn director_lights_demo(&mut self) {
        let Ok(asked) = std::env::var("AURORA_DEMO_DIRECTOR_LIGHTS") else {
            return;
        };
        let at = asked.trim().parse::<f32>().ok().filter(|t| t.is_finite() && *t >= 0.0);
        if at.is_none() && !matches!(asked.as_str(), "edit" | "around") {
            log::warn!("AURORA_DEMO_DIRECTOR_LIGHTS={asked}: expected a time in seconds, edit or around");
            return;
        }
        let Some(view) = self.placed_view() else { return };
        let warm = PlacedLight {
            brightness: 0.6,
            tint: Tint::Kelvin(2900.0),
            ..Default::default()
        };
        let behind = PlacedLight {
            tint: Tint::Rgb([150, 60, 255]),
            ..warm
        };
        let spot = PlacedLight {
            kind: Kind::Spot,
            brightness: 1.5,
            tint: Tint::Kelvin(9000.0),
            beam: 40.0,
            ..warm
        };
        let own = &mut self.snapshots.ui.placed;
        let none = own.here(&view.stage).next().is_none();
        let three = [(warm, 40.0, 15.0), (behind, 160.0, 25.0), (spot, -50.0, 30.0)];
        for (like, around, height) in three.into_iter().filter(|_| none) {
            if own.add(&view.stage, view.eye, view.subject).is_some()
                && let Some(light) = own.current()
                && let Some(space) = view.stage.space(light.stays)
            {
                *light = PlacedLight {
                    slot: light.slot,
                    id: light.id,
                    position: light.position,
                    target: light.target,
                    ..like
                };
                let distance = 3.0;
                light.set_orbit(Orbit { around, height, distance }, space.store(view.eye));
            }
        }
        if asked == "around" {
            log::info!("director demo: {} studio lights around, none in the track", own.lights.len());
            return;
        }
        let selected = (self.director.d.selected, self.director.d.time);
        let last = |on: bool| {
            move |lights: &mut [PlacedLight]| {
                if let Some(light) = lights.last_mut() {
                    light.on = on;
                }
            }
        };
        self.director_demo_change(0.0, 0.0, last(false));
        self.director_demo_change(3.0, 1.5, last(true));
        self.director_demo_change(7.0, 2.0, |lights| lights.iter_mut().for_each(|l| l.on = false));
        // (the user's own are out of the way: what is lit is the track's)
        self.snapshots.ui.placed = PlacedLights::default();
        let d = &mut self.director.d;
        match at {
            Some(time) => (d.selected, d.time) = (None, time),
            None if asked == "edit" => {
                d.select_light(1);
                self.director.light_open = self.director.d.track.lights.lights().last().map(|l| l.slot);
                self.director_show_lights();
            }
            None => (d.selected, d.time) = selected,
        }
        let lights = &self.director.d.track.lights;
        let changes: Vec<_> = lights.changes().iter().map(|c| (c.time, c.fade, c.sets.len())).collect();
        log::info!(
            "director demo: {} lights in the track, changes {changes:.1?}",
            lights.lights().len()
        );
    }

    /// A light change of the demo's track at `time`, over `fade` seconds, as if
    /// `edit` was done in the Studio lights window.
    fn director_demo_change(&mut self, time: f32, fade: f32, edit: impl FnOnce(&mut [PlacedLight])) {
        let Some(stage) = self.placed_on() else { return };
        let around = self.snapshots.ui.placed.picture(&stage);
        let d = &mut self.director.d;
        d.time = time;
        let Some(i) = d.add_light_change(&around) else { return };
        d.track.lights.set_fade(i, fade);
        self.placed_desk(|app| edit(&mut app.snapshots.ui.placed.lights));
    }
}
