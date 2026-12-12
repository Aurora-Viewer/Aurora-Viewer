//! Power saving in the frame loop: each frame reads what the system asks
//! (power_state.rs), applies the rule (power_saving.rs) to the frame
//! limiter's cap, and says what it does. A change of the system's state or
//! of the rate held is one line of the log; the first time each reason
//! holds the rate in the world, a notification says why and where to change
//! it; Preferences › Graphics shows the rate held under its switches while
//! it is. Autotune is given the held rate like any other cap (`held_to`):
//! it does not take the lower frame rate for a slow card.
//!
//! Left alone: a headset that presents (the OpenXR frame waiter paces VR,
//! as for the other caps), and a timed run (AURORA_CAPTURE, AURORA_PROFILE),
//! which follows only what the launch variables set
//! (`power_state::current`).

use super::*;
use crate::power_saving::{Limit, Reason, Wants, cap, cooling, last_hot, limit};
use crate::power_state::State;

#[derive(Debug, Default)]
pub(super) struct PowerSaving {
    /// The system's state at the frame before, for the log.
    state: Option<State>,
    /// When the computer last ran hot (`power_saving::last_hot`).
    last_hot: Option<Instant>,
    /// The rate held now.
    limit: Option<Limit>,
    /// The reasons the user was told of in this session.
    told_low_power: bool,
    told_heat: bool,
}

impl PowerSaving {
    /// The session ended, and its notifications went with it: the next one
    /// is told again.
    pub(super) fn session_ended(&mut self) {
        self.told_low_power = false;
        self.told_heat = false;
    }
}

/// `AURORA_HEAT_LIMIT=0|1`: the heat limit's switch for this launch, for a
/// test. Read here and never written to the settings, which every viewer
/// on the computer shares: Preferences keeps showing the user's own choice.
fn heat_limit_forced() -> Option<bool> {
    static FORCED: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *FORCED.get_or_init(|| std::env::var("AURORA_HEAT_LIMIT").ok().map(|v| v.trim() != "0"))
}

impl App {
    /// The frame limiter's `cap` (0 = none) under power saving. `timed`: a
    /// run that counts or measures its frames; `headset`: one presents.
    pub(super) fn power_saving_cap(&mut self, cap_fps: f32, timed: bool, headset: bool) -> f32 {
        let now = Instant::now();
        let state = crate::power_state::current(timed);
        let saving = &mut self.power_saving;
        if saving.state != Some(state) {
            if crate::power_state::reported() {
                log::info!(
                    "power state: Low Power Mode {}, thermal state {}",
                    if state.low_power { "on" } else { "off" },
                    state.thermal.name()
                );
            }
            saving.state = Some(state);
        }
        // a timed run's state is not the system's (`power_state::current`):
        // its nominal would end a cool-down under way, which the profile
        // switched on and off in a session must not do. The last real
        // reading stays, and time still ends the cool-down.
        if !timed {
            saving.last_hot = last_hot(state.thermal, saving.last_hot, now);
        }
        let mut wants = Wants::of(&self.settings);
        if let Some(on) = heat_limit_forced() {
            wants.heat = on.then_some(self.settings.heat_fps_limit);
        }
        let held = if headset {
            None
        } else {
            limit(wants, state, cooling(state.thermal, saving.last_hot, now))
        };
        if saving.limit != held {
            match held {
                Some(Limit { fps, reason }) => log::info!("power saving: the frame rate is held to {fps} fps ({reason:?})"),
                None => log::info!("power saving: the frame rate is no longer held"),
            }
            saving.limit = held;
        }
        self.options_ui.power_limit = held;
        if let Some(held) = held
            && self.in_world()
        {
            self.power_saving_tell(held);
        }
        cap(cap_fps, held)
    }

    /// The notification of a rate held, once a session for each reason: a
    /// computer that cools down and heats up again would repeat it.
    fn power_saving_tell(&mut self, held: Limit) {
        use aurora_i18n::tr;
        let told = match held.reason {
            Reason::LowPower => &mut self.power_saving.told_low_power,
            Reason::Heat => &mut self.power_saving.told_heat,
        };
        if std::mem::replace(told, true) {
            return;
        }
        let body = match held.reason {
            Reason::LowPower => tr!("power-saving-low-power", fps = held.fps),
            Reason::Heat => tr!("power-saving-heat", fps = held.fps),
        };
        self.world.notifications.push(
            crate::world::notifications::Kind::Info,
            tr!("power-saving-title").to_owned(),
            body,
            crate::world::notifications::Data::None,
        );
    }
}
