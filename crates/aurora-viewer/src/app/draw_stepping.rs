// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llagent.cpp, newview/llagent.h, newview/llstartup.cpp,
//   newview/llstartup.h, newview/llviewermessage.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Techwolf Lupindo (the draw distance stepping, ported
//     from Phoenix) and Ansariel Hiller (FS:Ansariel)
//   SpeedRez, which the progressive draw distance is originally based on
//     by Henri Beauchamp
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Progressive draw distance (settings/draw_stepping.rs): started at the
//! first arrival after the login and when a teleport to another region
//! finishes, stepped each frame.
use super::*;
use crate::settings::draw_stepping::{self, Tick};
use std::time::Duration;

impl App {
    fn draw_stepping_interval(&self) -> Duration {
        Duration::from_secs(u64::from(self.settings.draw_distance_stepping_interval))
    }

    /// The login's first arrival, or a teleport to another region finished
    /// (LLStartUp STATE_STARTED, LLAgent::teleportCore).
    pub(super) fn start_draw_stepping(&mut self, why: &str) {
        self.draw_stepping_readback
            .arrived(self.last_render.gpu_read, self.last_render.gpu_timer);
        if let Some(steps) = draw_stepping::begin(&mut self.settings, Instant::now()) {
            log::info!("draw distance stepping ({why}): {} m, up to {} m", steps.step, steps.user);
        }
    }

    /// An arrival, or a region's border crossed (`Stepping::arrived`).
    pub(super) fn draw_stepping_arrived(&mut self) {
        self.draw_stepping_readback
            .arrived(self.last_render.gpu_read, self.last_render.gpu_timer);
        if let Some(steps) = &mut self.settings.draw_stepping {
            steps.arrived(Instant::now());
        }
    }

    /// A new window and renderer (gpu_recovery.rs `replace_renderer`). The
    /// steps read the last frame's statistics before the new renderer draws
    /// its first: they were the old one's. `timed`: the new card has timers.
    pub(super) fn draw_stepping_renderer_replaced(&mut self, timed: bool) {
        self.last_render.gpu_read = 0;
        self.last_render.gpu_timed = false;
        self.draw_stepping_readback.renderer_replaced(timed);
        if let Some(steps) = &mut self.settings.draw_stepping {
            steps.renderer_replaced();
        }
    }

    /// Each frame, before the draw distance is read.
    pub(super) fn step_draw_distance(&mut self) {
        // (the readback is followed even without steps: the first frame of
        // the steps must not take the last measure from before for a new one)
        let load = self.draw_load();
        let Some(steps) = self.settings.draw_stepping else {
            return;
        };
        match draw_stepping::tick(
            steps,
            self.settings.draw_distance,
            self.settings.draw_distance_stepping,
            self.world.teleporting,
            load,
            self.draw_stepping_interval(),
            Instant::now(),
        ) {
            Tick::Wait => {}
            Tick::Hold(next) => self.settings.draw_stepping = Some(next),
            Tick::Step(next, value) => {
                if value < steps.step {
                    let wait = next.ceiling(steps.step).map_or(0, |c| c.hold.as_secs());
                    log::info!(
                        "draw distance stepping: back to {value} m, the frame is too heavy ({} m not tried for {wait} s)",
                        steps.step
                    );
                } else {
                    log::info!("draw distance stepping: {value} m");
                }
                self.settings.draw_stepping = Some(next);
                self.settings.draw_distance = value;
                self.draw_stepping_readback.stepped();
            }
            Tick::End(value) => {
                log::info!("draw distance stepping: done at {value} m");
                self.settings.draw_stepping = None;
                self.settings.draw_distance = value;
            }
        }
    }

    /// The arrival queue and the last finished frame. Absent GPU times stay
    /// absent: a device without timestamps does not pretend the frame was
    /// slow. Only a new measure makes a heavy run, and not a photo's
    /// (`draw_stepping::Readback`). The measure itself says whose it is: it
    /// comes back from the GPU a few frames late, and a photo's job also
    /// waits through frames that are the world's.
    fn draw_load(&mut self) -> draw_stepping::Load {
        let tex = &self.scene.textures.stats;
        let waiting = tex
            .fetching
            .saturating_add(tex.decoding)
            .saturating_add(tex.pending_upload)
            .saturating_add(self.scene.stats.geom_pending);
        let shadow_ms = self
            .last_render
            .gpu_elements
            .map(|elements| elements[aurora_render::GpuElement::ShadowsDepth as usize]);
        let waiting = waiting.min(u32::MAX as usize) as u32;
        self.draw_stepping_readback.load(
            waiting,
            draw_stepping::Measure {
                read: self.last_render.gpu_read,
                timer: self.last_render.gpu_timer,
                at: Instant::now(),
                timed: self.last_render.gpu_timed,
                gpu_ms: self.last_render.gpu_ms,
                shadow_ms,
                photo: self.last_render.gpu_is_photo,
                photo_read: self.last_render.gpu_photo_read,
            },
        )
    }
}
