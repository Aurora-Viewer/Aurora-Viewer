//! Power saving in the frame loop: each frame reads what the system asks
//! (power_state.rs), applies the rule (power_saving.rs) to the frame
//! limiter's cap, and says what it does. A change of the system's state or
//! of the limit it asks for is one line of the log; the first time each
//! reason lowers the rate in the world, a notification says why and where
//! to change it; Preferences › Graphics shows the rate held under its
//! switches while it is. Neither says a limit that lowers nothing: the
//! rule comes last in the limiter's caps, and under a cap no higher (the
//! user's, the background's, gaming mode's) or on a screen no faster it
//! stays silent, its notification kept for the day it does lower the rate.
//! Autotune is given the held rate like any other cap (`held_to`): it does
//! not take the lower frame rate for a slow card.
//!
//! Left alone: a headset that presents (the OpenXR frame waiter paces VR,
//! as for the other caps), and a timed run (AURORA_CAPTURE, AURORA_PROFILE),
//! which follows only what the launch variables set
//! (`power_state::current`).

use super::*;
use crate::power_saving::{Limit, Reason, Wants, cap, cooling, last_hot, limit, lowering};
use crate::power_state::State;

#[derive(Debug, Default)]
pub(super) struct PowerSaving {
    /// The system's state at the frame before, for the log.
    state: Option<State>,
    /// When the computer last ran hot (`power_saving::last_hot`).
    last_hot: Option<Instant>,
    /// The limit asked for now, for the log.
    limit: Option<Limit>,
    /// The reasons the user was told of in this session.
    told_low_power: bool,
    told_heat: bool,
    /// The limit lowers the frame rate now (`Held::limit`).
    lowers: bool,
}

impl PowerSaving {
    /// The session ended, and its notifications went with it: the next one
    /// is told again.
    pub(super) fn session_ended(&mut self) {
        self.told_low_power = false;
        self.told_heat = false;
    }

    /// Power saving lowers the frame rate now: frame generation rests
    /// meanwhile (app.rs `frame_generation_allowed`).
    pub(super) fn lowers(&self) -> bool {
        self.lowers
    }
}

/// `AURORA_HEAT_LIMIT=0|1`: the heat limit's switch for this launch, for a
/// test. Read here and never written to the settings, which every viewer
/// on the computer shares: Preferences keeps showing the user's own choice.
fn heat_limit_forced() -> Option<bool> {
    static FORCED: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *FORCED.get_or_init(|| std::env::var("AURORA_HEAT_LIMIT").ok().map(|v| v.trim() != "0"))
}

/// What one frame gives power saving.
#[derive(Debug, Clone, Copy)]
pub(super) struct Frame {
    /// The frame limiter's cap (0 = none) from everything else: the user's,
    /// the background's, gaming mode's.
    pub cap: f32,
    /// The rate the frames are shown at without power saving (0 =
    /// unlimited): that cap, and the screen's under vertical sync.
    pub shown: f32,
    pub wants: Wants,
    pub state: State,
    /// A run that counts or measures its frames.
    pub timed: bool,
    /// A headset presents.
    pub headset: bool,
    pub in_world: bool,
    pub now: Instant,
}

/// What power saving makes of a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Held {
    /// The frame limiter's cap (0 = none) under power saving.
    pub cap: f32,
    /// The limit Preferences shows.
    pub limit: Option<Limit>,
    /// The limit to tell the user of now.
    pub tell: Option<Limit>,
}

impl PowerSaving {
    pub(super) fn frame(&mut self, f: Frame) -> Held {
        if self.state != Some(f.state) {
            if crate::power_state::reported() {
                log::info!(
                    "power state: Low Power Mode {}, thermal state {}",
                    if f.state.low_power { "on" } else { "off" },
                    f.state.thermal.name()
                );
            }
            self.state = Some(f.state);
        }
        // a timed run's state is not the system's (`power_state::current`):
        // its nominal would end a cool-down under way, which the profile
        // switched on and off in a session must not do. The last real
        // reading stays, and time still ends the cool-down.
        if !f.timed {
            self.last_hot = last_hot(f.state.thermal, self.last_hot, f.now);
        }
        let asked = if f.headset {
            None
        } else {
            limit(f.wants, f.state, cooling(f.state.thermal, self.last_hot, f.now))
        };
        if self.limit != asked {
            match asked {
                Some(Limit { fps, reason }) => log::info!("power saving: the frame rate is held to {fps} fps ({reason:?})"),
                None => log::info!("power saving: the frame rate is no longer held"),
            }
            self.limit = asked;
        }
        // said only while it lowers the rate: under a lower cap of the
        // user's it would name a rate the viewer does not draw at, and use
        // up the notification of the day that cap is raised
        let limit = lowering(f.shown, asked);
        if self.lowers != limit.is_some() {
            self.lowers = limit.is_some();
            log::info!(
                "power saving: frame generation {}",
                if self.lowers {
                    "rests while the frame rate is held"
                } else {
                    "is no longer held back"
                }
            );
        }
        // once a session for each reason: a computer that cools down and
        // heats up again would repeat it
        let tell = limit.filter(|_| f.in_world).filter(|limit| {
            let told = match limit.reason {
                Reason::LowPower => &mut self.told_low_power,
                Reason::Heat => &mut self.told_heat,
            };
            !std::mem::replace(told, true)
        });
        Held {
            cap: cap(f.cap, asked),
            limit,
            tell,
        }
    }
}

impl App {
    /// The frame limiter's `cap` (0 = none) under power saving, `shown` the
    /// rate its frames are shown at (`Frame`). `timed`: a run that counts
    /// or measures its frames; `headset`: one presents.
    pub(super) fn power_saving_cap(&mut self, cap_fps: f32, shown: f32, timed: bool, headset: bool) -> f32 {
        let mut wants = Wants::of(&self.settings);
        if let Some(on) = heat_limit_forced() {
            wants.heat = on.then_some(self.settings.heat_fps_limit);
        }
        let held = self.power_saving.frame(Frame {
            cap: cap_fps,
            shown,
            wants,
            state: crate::power_state::current(timed),
            timed,
            headset,
            in_world: self.in_world(),
            now: Instant::now(),
        });
        self.options_ui.power_limit = held.limit;
        if let Some(limit) = held.tell {
            self.power_saving_tell(limit);
        }
        held.cap
    }

    /// The notification of a rate held.
    fn power_saving_tell(&mut self, held: Limit) {
        use aurora_i18n::tr;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::power_state::Thermal;

    const LOW_POWER: Option<Limit> = Some(Limit {
        fps: 30,
        reason: Reason::LowPower,
    });

    /// A frame in the world with Low Power Mode on and its limit at 30,
    /// under the cap of everything else and at the rate it is shown at.
    fn frame(cap: f32, shown: f32) -> Frame {
        Frame {
            cap,
            shown,
            wants: Wants {
                low_power: Some(30),
                heat: None,
            },
            state: State {
                low_power: true,
                thermal: Thermal::Nominal,
            },
            timed: false,
            headset: false,
            in_world: true,
            now: Instant::now(),
        }
    }

    fn said(held: Held) -> (Option<Limit>, Option<Limit>) {
        (held.limit, held.tell)
    }

    #[test]
    fn a_limit_above_the_user_s_cap_is_said_once_it_lowers_the_rate() {
        let mut saving = PowerSaving::default();
        // a cap of 20: the viewer stays at 20, and 30 is not announced
        assert_eq!(
            saving.frame(frame(20.0, 20.0)),
            Held {
                cap: 20.0,
                limit: None,
                tell: None
            }
        );
        // the cap raised to 60 while Low Power Mode is still on: the limit
        // lowers it now, and its notification was kept for then
        assert_eq!(
            saving.frame(frame(60.0, 60.0)),
            Held {
                cap: 30.0,
                limit: LOW_POWER,
                tell: LOW_POWER
            }
        );
        // once a session
        assert_eq!(said(saving.frame(frame(60.0, 60.0))), (LOW_POWER, None));
        saving.session_ended();
        assert_eq!(said(saving.frame(frame(60.0, 60.0))), (LOW_POWER, LOW_POWER));
    }

    /// Frame generation rests while the limit lowers the rate, and no
    /// longer: under a cap of the user's no higher the limit lowers nothing
    /// and holds nothing back, and Low Power Mode turned off frees it.
    #[test]
    fn the_limit_lowers_the_rate_only_while_it_is_the_lower_one() {
        let mut saving = PowerSaving::default();
        assert!(!saving.lowers());
        saving.frame(frame(60.0, 60.0));
        assert!(saving.lowers(), "30 under a cap of 60");
        saving.frame(frame(20.0, 20.0));
        assert!(!saving.lowers(), "the user's 20 is the lower");
        saving.frame(frame(0.0, 0.0));
        assert!(saving.lowers(), "no cap at all");
        let mut off = frame(60.0, 60.0);
        off.state.low_power = false;
        saving.frame(off);
        assert!(!saving.lowers(), "Low Power Mode off");
    }

    #[test]
    fn a_cap_at_the_limit_s_own_rate_leaves_it_unsaid() {
        let mut saving = PowerSaving::default();
        assert_eq!(
            saving.frame(frame(30.0, 30.0)),
            Held {
                cap: 30.0,
                limit: None,
                tell: None
            }
        );
    }

    #[test]
    fn the_background_s_and_gaming_mode_s_lower_rates_leave_the_limit_unsaid() {
        let mut saving = PowerSaving::default();
        // behind another window at 15, then stepped back for a game at 5
        for other in [15.0, 5.0] {
            assert_eq!(
                saving.frame(frame(other, other)),
                Held {
                    cap: other,
                    limit: None,
                    tell: None
                }
            );
        }
        // back in front, without a cap of the user's
        assert_eq!(
            saving.frame(frame(0.0, 0.0)),
            Held {
                cap: 30.0,
                limit: LOW_POWER,
                tell: LOW_POWER
            }
        );
    }

    #[test]
    fn a_screen_no_faster_than_the_limit_leaves_it_unsaid() {
        let at_60 = Some(Limit {
            fps: 60,
            reason: Reason::LowPower,
        });
        let frame = |shown| Frame {
            wants: Wants {
                low_power: Some(60),
                heat: None,
            },
            ..frame(0.0, shown)
        };
        let mut saving = PowerSaving::default();
        // vertical sync on a 60 Hz screen already shows 60 at most
        assert_eq!(
            saving.frame(frame(59.94)),
            Held {
                cap: 60.0,
                limit: None,
                tell: None
            }
        );
        assert_eq!(said(saving.frame(frame(120.0))), (at_60, at_60));
    }

    #[test]
    fn a_limit_is_shown_before_the_world_and_told_in_it() {
        let mut saving = PowerSaving::default();
        let login = Frame {
            in_world: false,
            ..frame(0.0, 0.0)
        };
        assert_eq!(said(saving.frame(login)), (LOW_POWER, None));
        assert_eq!(said(saving.frame(frame(0.0, 0.0))), (LOW_POWER, LOW_POWER));
    }

    #[test]
    fn each_reason_is_told_once() {
        let heat = Some(Limit {
            fps: 25,
            reason: Reason::Heat,
        });
        let hot = Frame {
            wants: Wants {
                low_power: Some(30),
                heat: Some(25),
            },
            state: State {
                low_power: true,
                thermal: Thermal::Serious,
            },
            ..frame(0.0, 0.0)
        };
        let mut saving = PowerSaving::default();
        assert_eq!(said(saving.frame(frame(0.0, 0.0))), (LOW_POWER, LOW_POWER));
        assert_eq!(said(saving.frame(hot)), (heat, heat));
        assert_eq!(said(saving.frame(hot)), (heat, None));
        // a cap under both: neither is said
        assert_eq!(
            said(saving.frame(Frame {
                cap: 20.0,
                shown: 20.0,
                ..hot
            })),
            (None, None)
        );
    }

    #[test]
    fn a_headset_that_presents_is_left_alone() {
        let mut saving = PowerSaving::default();
        let headset = Frame {
            headset: true,
            ..frame(90.0, 90.0)
        };
        assert_eq!(
            saving.frame(headset),
            Held {
                cap: 90.0,
                limit: None,
                tell: None
            }
        );
    }
}
