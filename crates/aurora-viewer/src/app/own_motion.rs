// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llagent.cpp, newview/llagent.h, newview/lltoolgun.cpp,
//   newview/lltoolgun.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (RLVa:KB, @temprun check)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Our avatar's movement each frame: Aurora's prediction (own_motion.rs)
//! and the demo's simulated link (demo_link.rs).

use super::*;
use crate::demo::link::{Delivery, DemoLink, Keys};
use crate::own_motion::Intent;

/// LLAgent::getRunning, with the setters' RLVa checks: "Always run" stands on
/// its own, a temporary run (double tap, double click) only while @temprun
/// allows it. @alwaysrun acts on `always_run` itself (`set_always_run`).
fn run_state(always_run: bool, temporary: bool, temprun_blocked: bool) -> bool {
    always_run || (temporary && !temprun_blocked)
}

/// Whether a change of @temprun must reach the simulator: a double-tap run
/// it ended (clearTempRun), or the autopilot's run, which it masks or gives
/// back without the autopilot changing.
pub(super) fn temprun_resync(ended_double_tap: bool, changed: bool, autopilot_run: bool) -> bool {
    ended_double_tap || (changed && autopilot_run)
}

impl App {
    /// The run state the simulator was told (SetAlwaysRun): "Always run",
    /// a double-tap run, the run to a double-clicked point, or the touch
    /// stick's at its rim.
    pub(super) fn running(&self) -> bool {
        run_state(
            self.always_run,
            self.temp_run.is_some() || self.touch.running || self.autopilot.as_ref().is_some_and(|a| a.run),
            self.world.rlva.has("temprun"),
        )
    }

    /// What SetAlwaysRun carries (LLAgent::sendWalkRun): `running`, a
    /// joystick run or a game controller's; `send_from` masks it while VR
    /// walking overrides it. Whatever ends its own run sends this, so that
    /// the run another input still asks for goes on.
    pub(super) fn walk_run(&self) -> bool {
        self.running() || self.joystick.running || self.game_control.running
    }

    /// Offline with AURORA_DEMO_LINK: the keys go to the stand-in simulator
    /// and its reports come back through the world, as on a grid.
    pub(super) fn drive_demo_link(&mut self, mouselook: bool, dt: f32) {
        let Some(cfg) = self.demo_link_cfg.clone() else {
            return;
        };
        let now = Instant::now();
        let keys = Keys {
            input: self.input,
            yaw: self.world.agent.yaw,
            flying: self.world.agent.flying,
            automatic_land: self.settings.automatic_land,
            running: self.running(),
            mouselook,
        };
        let (position, yaw) = (self.world.agent.position, self.world.agent.yaw);
        let half_height = self
            .world
            .objects
            .index_of_uuid(&self.world.agent_id)
            .and_then(|i| self.world.objects.get(i))
            .map_or(0.84, |o| 0.5 * o.scale.z);
        let link = self
            .demo_link
            .get_or_insert_with(|| DemoLink::new(cfg, position, yaw, half_height, now));
        link.probe(now, &keys.input, position);
        link.follow_viewer(self.world.agent.seated, position);
        for delivery in link.frame(now, keys, dt) {
            match delivery {
                Delivery::Event(ev, received) => {
                    if let Some(e) = self.world.apply_received(*ev, received) {
                        self.on_app_event(e);
                    }
                }
                Delivery::Landed if self.settings.automatic_land => self.world.agent.flying = false,
                Delivery::Landed => {}
            }
        }
        self.world.predict_agent(1.0, 0.0);
    }

    /// Offline, any prim of the demo can be sat on, and stood up from, as on
    /// a grid (the demo's own answers only knew two seats). With the
    /// simulated link the answers come back one round trip later. True when
    /// the command was answered here.
    pub(super) fn demo_sit_command(&mut self, cmd: &NetCommand) -> bool {
        match cmd {
            NetCommand::RequestSit { target, .. } => {
                // the demo's own seats keep their answer without the link
                let own = [970, 986].map(crate::demo::action_id).contains(target);
                if own && self.demo_link.is_none() {
                    return false;
                }
                let Some(seat) = self.demo_seat_root(target) else {
                    return false;
                };
                let Some(o) = self.world.objects.get(seat) else {
                    return false;
                };
                let (local_id, full_id, position, size) = (o.key.local_id, o.full_id, o.position, o.scale);
                log::info!("demo sit: on {local_id} at {position:.1?}");
                self.demo_seat = Some((position, size));
                let mut events = crate::demo::sit_on_prim(local_id, full_id, size);
                if demo_sit_tp_ao() {
                    // A seat without a sit animation of its own: the
                    // simulator plays the stock sit, which the AO overrides,
                    // and keeps what the agent asked for.
                    for ev in &mut events {
                        if let NetEvent::AvatarAnimations { anims, .. } = ev {
                            anims.retain(|(id, _)| *id != crate::demo::SEAT_ANIM);
                            anims.push((crate::ao::State::Sitting.motion(), 1));
                            anims.extend(self.demo_requested_animations());
                        }
                    }
                }
                self.demo_answer(events);
                true
            }
            NetCommand::OneShotControl(f) if f & control::STAND_UP != 0 => {
                if let Some((position, size)) = self.demo_seat.take() {
                    log::info!("demo sit: standing up");
                    self.demo_answer(crate::demo::stand_from_prim(position, size));
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    /// AURORA_DEMO_SIT_TP=local|region: at frame 300 our avatar sits on the
    /// nearest prim of the plaza, at frame 420 it teleports from the seat,
    /// in the region or to another one; at frame 700 the log says whether
    /// it still sits (the stale seat of a teleport, LLAgent::teleportCore).
    /// `ao-local|ao-region`: the same with the demo's AO on (frame 240), the
    /// seat playing the stock sit that the AO overrides (issue #2700).
    pub(super) fn demo_sit_teleport(&mut self) {
        if !self.demo || !matches!(self.frame_count, 240 | 300 | 420 | 700) {
            return;
        }
        let Ok(mode) = std::env::var("AURORA_DEMO_SIT_TP") else {
            return;
        };
        let ao = demo_sit_tp_ao();
        let mode = mode.trim().trim_start_matches("ao-");
        let me = self.world.agent.position;
        match self.frame_count {
            240 if ao => {
                crate::ao::demo::assets(&mut self.scene);
                crate::ao::demo::inventory_services(&mut self.world, true);
                let selected = crate::ao::demo::seed(&mut self.world.inventory, self.world.agent_id);
                self.settings.ao.accounts.insert(
                    self.world.agent_id,
                    crate::ao::Account {
                        enabled: true,
                        selected,
                        ..Default::default()
                    },
                );
            }
            240 => {}
            300 => self.demo_sit_on_nearest_prim(),
            420 => {
                log::info!("demo sit tp: before the teleport, seated {}", self.world.agent.seated);
                let (x, y) = (me.x - 6.0, me.y - 4.0);
                let to = Vec3::new(x, y, crate::demo::floor_at(x, y) + 0.9);
                let region = if mode == "region" {
                    aurora_i18n::tr!("app-aurora-elsewhere")
                } else {
                    aurora_i18n::tr!("common-aurora-demo")
                };
                self.teleport_to_location(region.into(), to);
            }
            _ => {
                let parent = self
                    .world
                    .objects
                    .index_of_uuid(&self.world.agent_id)
                    .and_then(|i| self.world.objects.get(i))
                    .map_or(0, |o| o.parent_id);
                let drawn = self.world.animations_of(&self.world.agent_id);
                log::info!(
                    "demo sit tp: arrived, seated {}, parent {parent}, seat animation {}, AO state {:?}, AO sit cover {}",
                    self.world.agent.seated,
                    drawn.iter().any(|a| a.id == crate::demo::SEAT_ANIM),
                    self.ao_runtime.current,
                    drawn.iter().any(|a| a.id == crate::ao::SIT_GENERIC)
                );
            }
        }
    }

    /// Offline: our avatar sits on the nearest small prim of the plaza
    /// (AURORA_DEMO_SIT_TP, AURORA_DEMO_STAND_FLY=object).
    pub(super) fn demo_sit_on_nearest_prim(&mut self) {
        let me = self.world.agent.position;
        let seat = self
            .world
            .objects
            .iter()
            .filter(|(_, o)| o.parent_id == 0 && !o.is_avatar() && !o.is_tree() && o.attachment_point() == 0)
            .filter(|(_, o)| Some(o.key.region) == self.world.main_region && o.scale.max_element() < 4.0)
            .min_by(|a, b| a.1.position.distance(me).total_cmp(&b.1.position.distance(me)))
            .map(|(_, o)| o.full_id);
        if let (Some(target), Some(handle)) = (seat, self.world.main_region) {
            self.send(NetCommand::RequestSit {
                handle,
                target,
                offset: Vec3::ZERO,
            });
        }
    }

    /// The demo simulator's side of a teleport from one of its seats: it
    /// unseats the avatar and stops the sit animation, but sends no update
    /// with the avatar's new parent (as a simulator whose updates after the
    /// teleport are terse ones): the viewer must get off by itself.
    pub(super) fn demo_unseat_on_teleport(&mut self) {
        if self.demo_seat.take().is_some() {
            log::info!("demo sit: the simulator unseats us for the teleport");
            let mut anims = vec![(crate::demo::IDLE_ANIM, 1)];
            if demo_sit_tp_ao() {
                // What the agent asked for (its AO's) stays playing.
                anims.extend(self.demo_requested_animations());
            }
            self.demo_answer(vec![NetEvent::AvatarAnimations {
                avatar: crate::demo::DEMO_AGENT,
                anims,
                sources: Vec::new(),
            }]);
        }
    }

    /// Our avatar's animations that the agent asked for (AgentAnimation),
    /// which the demo's simulator keeps when its own state changes: all but
    /// its stock states and the demo's idle and seat animations.
    fn demo_requested_animations(&self) -> Vec<(uuid::Uuid, i32)> {
        self.world
            .animations
            .get(&self.world.agent_id)
            .into_iter()
            .flatten()
            .filter(|a| crate::ao::State::from_motion(a.id).is_none() && a.id != crate::demo::IDLE_ANIM && a.id != crate::demo::SEAT_ANIM)
            .map(|a| (a.id, a.sequence))
            .collect()
    }

    /// The root prim of `target` when it is a prim of the scene (not an
    /// avatar nor something one wears).
    fn demo_seat_root(&self, target: &uuid::Uuid) -> Option<usize> {
        let mut idx = self.world.objects.index_of_uuid(target)?;
        for _ in 0..16 {
            let o = self.world.objects.get(idx)?;
            if o.is_avatar() {
                return None;
            }
            if o.parent_id == 0 {
                return Some(idx);
            }
            idx = self.world.objects.parent_of(o)?;
        }
        None
    }

    /// The demo simulator's answer: through the simulated link when there is
    /// one, at once otherwise.
    fn demo_answer(&mut self, events: Vec<NetEvent>) {
        if let Some(link) = &mut self.demo_link {
            link.reply(Instant::now(), events);
            return;
        }
        for ev in events {
            if let Some(e) = self.world.apply(ev) {
                self.on_app_event(e);
            }
        }
    }

    /// `AURORA_DEMO_LINK=…,trace`, or `AURORA_OWN_MOTION_TRACE=1` on a grid
    /// (only the frames where our avatar moves or a correction is left):
    /// one line per frame with the keys, the drawn position, the
    /// simulator's, the lead, the correction left, the camera and the drawn
    /// animations, then the flight, the simulator's velocity and the drawn
    /// velocity, to read a start, a stop, a take-off or a landing.
    pub(super) fn trace_own_motion(&self) {
        static GRID: std::sync::OnceLock<Option<Instant>> = std::sync::OnceLock::new();
        let grid = *GRID.get_or_init(|| std::env::var_os("AURORA_OWN_MOTION_TRACE").map(|_| Instant::now()));
        let a = &self.world.agent;
        let (offset, lead) = a.drawn_offsets();
        let t = match (self.demo_link.as_ref().filter(|l| l.cfg.trace), grid) {
            (Some(link), _) => link.elapsed(),
            (None, Some(start)) => {
                let still = a.drawn_velocity().length() < 0.05
                    && a.velocity.length() < 0.05
                    && lead == Vec3::ZERO
                    && offset.length() < 0.001
                    && !self.world.agent.prediction.keys_held();
                if !a.predicting() || still {
                    return;
                }
                start.elapsed().as_secs_f64()
            }
            (None, None) => return,
        };
        let anims: Vec<String> = self
            .world
            .animations_of(&self.world.agent_id)
            .iter()
            .map(|p| p.id.to_string()[..8].to_string())
            .collect();
        log::info!(
            "demo link trace: t={:.4} keys={} pos={:.4} {:.4} {:.4} server={:.4} {:.4} lead={:.4} {:.4} offset={:.4} {:.4} {:.4} cam={:.4} {:.4} {:.4} at={:.4} {:.4} {:.4} anims={} fly={} server_z={:.4} lead_z={:.4} svel={:.3} {:.3} {:.3} dvel={:.3} {:.3} {:.3}",
            t,
            self.input.forward,
            a.position.x,
            a.position.y,
            a.position.z,
            a.predicted_position().x,
            a.predicted_position().y,
            lead.x,
            lead.y,
            offset.x,
            offset.y,
            offset.z,
            self.camera.position.x,
            self.camera.position.y,
            self.camera.position.z,
            self.camera.target.x,
            self.camera.target.y,
            self.camera.target.z,
            anims.join(","),
            a.flying,
            a.predicted_position().z,
            lead.z,
            a.velocity.x,
            a.velocity.y,
            a.velocity.z,
            a.drawn_velocity().x,
            a.drawn_velocity().y,
            a.drawn_velocity().z
        );
    }

    /// Aurora's movement of our avatar for this frame (Preferences › Aurora
    /// › Movement): the lead the keys still on their way give it, kept on
    /// the land, and the walk or stop of the keys over the simulator's
    /// signals. Off (the default), or offline without the simulated link,
    /// or during a teleport: the simulator's motion alone, as in Firestorm.
    pub(super) fn update_own_prediction(&mut self, mouselook: bool, dt: f32) {
        let now = Instant::now();
        let link = self.demo_link.as_ref().map(|l| l.cfg.clone());
        let wanted = link.as_ref().and_then(|c| c.prediction).unwrap_or(self.settings.predict_own_motion);
        // Flying in mouselook, the region moves the avatar along the camera's
        // pitch (the body rotation it receives, LLToolGun / gAgent.pitch); the
        // intent and its calibration only know level motion, so the lead steps
        // aside and the simulator's motion alone is drawn, as in the Legacy Viewer
        let pitched_flight = self.world.agent.follows_camera_pitch(mouselook);
        let on = wanted && (!self.demo || link.is_some()) && self.world.movement_complete && !self.world.teleporting && !pitched_flight;
        self.world.agent.set_predicting(on);
        let rtt = match &link {
            Some(c) => c.ping,
            None => self.net.stats.ping_avg_ms.load(std::sync::atomic::Ordering::Relaxed) as f32 / 1000.0,
        };
        let intent = if on {
            let flags = self.autopilot_controls(self.world.agent.control_flags(&self.input, mouselook));
            Intent::from_flags(flags, self.world.agent.yaw, self.running())
        } else {
            None
        };
        self.world.agent.step_prediction(intent, rtt, dt, now);
        if self.input.stop {
            self.world.agent.prediction.brake();
        }
        self.world.constrain_agent_lead();
        // a local start or stop waits this long for the simulator's signal
        self.world
            .update_own_locomotion(intent, rtt + 0.6, now, self.ao_runtime.suppressed_locomotion());
        if self.world.agent.prediction.calibration.take_changed()
            && self
                .own_motion_logged
                .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_secs(5))
        {
            log::info!("own motion learned: {}", self.world.agent.prediction.calibration.learned());
            self.own_motion_logged = Some(now);
        }
    }
}

/// `AURORA_DEMO_SIT_TP=ao-local|ao-region` (`App::demo_sit_teleport`).
fn demo_sit_tp_ao() -> bool {
    std::env::var("AURORA_DEMO_SIT_TP").is_ok_and(|m| m.trim().starts_with("ao-"))
}

#[cfg(test)]
mod tests {
    use super::{run_state, temprun_resync};

    #[test]
    fn temprun_stops_a_temporary_run_and_leaves_always_run_alone() {
        assert!(run_state(false, true, false));
        assert!(!run_state(false, true, true), "@temprun refuses a double tap or double click run");
        assert!(run_state(true, false, true), "@temprun does not stop Always run");
        assert!(run_state(true, true, true));
        assert!(!run_state(false, false, false));
    }

    #[test]
    fn a_change_of_temprun_reaches_the_simulator_only_with_a_run_to_change() {
        assert!(temprun_resync(true, true, false), "a double-tap run it ended");
        assert!(temprun_resync(false, true, true), "an autopilot run it masks or gives back");
        assert!(!temprun_resync(false, true, false), "nothing was running");
        assert!(!temprun_resync(false, false, true), "no change");
    }
}
