//! Our teleport arrivals' effect (`crate::arrival`): each teleport that
//! sets our avatar down starts it, the frame ticks it once, and the scene
//! draws it (`scene/arrival/`). With the effect off (None) nothing runs: a
//! teleport leaves it idle.

use super::*;
use crate::arrival::{Arrival, Effect, Show};
use crate::scene::arrival::SceneProbe;

/// What the effect keeps between the frame's steps.
#[derive(Default)]
pub(super) struct ArrivalState {
    arrival: Arrival,
    /// The world's teleport arrivals already seen.
    seen: u32,
    /// Our avatar moves by our hand this frame (the controls sent).
    pub(super) moved: bool,
    /// What the effect shows this frame.
    show: Option<Show>,
    /// AURORA_DEMO_DROP_POD with AURORA_CAPTURE: the effect's clock, the
    /// captures still to take when it started and its time then
    /// (`effect_now`).
    capture_clock: Option<(usize, Instant)>,
}

/// The step of the effect's clock a capture while the demo captures.
const CAPTURE_STEP: f64 = 1.0 / 30.0;

impl App {
    /// The effect's time this frame: the clock's, except in the demo's
    /// captures (AURORA_DEMO_DROP_POD with AURORA_CAPTURE), where it steps
    /// `CAPTURE_STEP` for each picture written, whatever the frames take:
    /// a picture is read back a frame or two after it is asked for, and
    /// written to the next file of the list, so the pictures are evenly
    /// spaced in the effect only on a clock of their own. Before the first
    /// capture the clock stands still.
    fn effect_now(&mut self) -> Instant {
        let now = Instant::now();
        let left = match &self.capture {
            Some((files, _)) if self.demo && crate::demo::drop_pod::mode().is_some() => files.len(),
            _ => return now,
        };
        let (at_start, base) = *self.arrival.capture_clock.get_or_insert((left, now));
        base + Duration::from_secs_f64(at_start.saturating_sub(left) as f64 * CAPTURE_STEP)
    }

    /// Once a frame, after the controls: a new teleport arrival starts the
    /// effect; the effect hides or shows our avatar and shakes the view.
    pub(super) fn update_arrival(&mut self) {
        // (AURORA_DEMO_DROP_POD: on for the scenario's teleports)
        let effect = if self.demo && crate::demo::drop_pod::mode().is_some() {
            Effect::named(crate::arrival::drop_pod::ID).unwrap_or_default()
        } else {
            Effect::for_launch(self.settings.arrival_effect)
        };
        let in_world = self.in_world();
        let now = self.effect_now();
        let arrivals = self.world.teleport_arrivals;
        let st = &mut self.arrival;
        let new_arrival = arrivals != st.seen;
        st.seen = arrivals;
        if new_arrival && effect != Effect::NONE && in_world {
            st.arrival.teleported(effect, now);
            log::info!("arrival effect: {} after a teleport", effect.id());
        }
        st.show = None;
        if st.arrival.idle() {
            self.scene.arrival_hidden = None;
            return;
        }
        if effect == Effect::NONE || !in_world {
            // turned off, or the session ended: our avatar shows as it is
            st.arrival.cancel();
            self.scene.arrival_hidden = None;
            self.scene.rez.release_own_arrival();
            return;
        }
        let covered = matches!(self.screen, Screen::Loading { .. }) || self.tp_overlay.as_ref().is_some_and(|o| o.end.is_none());
        let moved = st.moved || self.world.agent.is_sitting();
        let probe = SceneProbe {
            scene: &self.scene,
            world: &self.world,
            eye: self.camera.position,
        };
        let frame = st.arrival.tick(now, covered, moved, self.settings.reduce_motion, &probe);
        let own = self.world.objects.index_of_uuid(&self.world.agent_id);
        self.scene.arrival_hidden = if frame.hide_own { own } else { None };
        if frame.hide_own {
            self.scene.rez.hold_own_arrival();
        }
        if frame.reveal {
            self.scene.rez.release_own_arrival();
            log::info!(
                "arrival effect: our avatar shows{}",
                if frame.show.is_some() { " (during the effect)" } else { "" }
            );
        }
        st.show = frame.show;
        if let Some((x, y)) = frame.shake {
            // added to the region restart's own (update_region_restart sets
            // the shake afresh each frame, before this)
            self.camera.shake += self.camera.pan_offset(x, y);
        }
    }

    /// The effect's draws this frame (`scene/arrival/`).
    pub(super) fn arrival_frame(&mut self, renderer: &mut aurora_render::Renderer) {
        let accent = egui::Rgba::from(self.palette.violet);
        self.scene
            .arrival_effects
            .update(renderer, self.arrival.show.as_ref(), [accent.r(), accent.g(), accent.b()]);
    }

    /// The effect's particles, in the frame's.
    pub(super) fn arrival_particles(&mut self) {
        let Some(show) = &self.arrival.show else {
            return;
        };
        if self.settings.world_overlays.hide_particles {
            return;
        }
        let c = self.palette.violet;
        let limit = (self.settings.max_particles as usize / 8).min(160);
        self.scene
            .arrival_effects
            .particles(&mut self.scene.lists.particles, show, [c.r(), c.g(), c.b()], limit);
    }
}
