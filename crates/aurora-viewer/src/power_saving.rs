//! Power saving's rule: the frame rate the viewer keeps to while the system
//! asks its programs for less (power_state.rs). In Low Power Mode, which
//! the user turned on to make a battery last, and while the computer runs
//! hot, before the system slows every program to cool it, the frame limiter
//! holds the loop to a lower rate (app/power_saving.rs applies it). The
//! frame rate is the one lever that costs less energy and heat without
//! touching the picture: nothing of its quality changes, on any setting.
//! Each of the two has its switch and its rate in Preferences › Graphics.
//! Low Power Mode's is on by default: the user asked the system for it.
//! The heat's is experimental and off by default: its rates and its
//! cool-down are a judgement, not measured on a computer that overheats,
//! and a fanless one may sit in the serious state under any long 3D load,
//! where a limit of 30 is a visible change not yet shown to be a gain.
//!
//! - Low Power Mode on: `low_power_fps_limit` (30).
//! - Thermal state serious: `heat_fps_limit` (30). Critical: `CRITICAL_FPS`
//!   at most, the system then asks for what the user needs to interact and
//!   no more.
//! - Fair is the usual state of a computer that draws a 3D world: nothing
//!   is held for it. But a computer that just left the serious state is
//!   only cooler because the rate was held: released at once, the full load
//!   brings the heat back as fast as it left, and the frame rate swings
//!   between the two. So the rate stays held `COOL_DOWN` after the last
//!   serious reading while the state is fair, and is released at once when
//!   it is nominal.
//! - Both at once: the lower rate, and Low Power Mode is the reason given
//!   when they are the same.
//!
//! Pure, with nothing of one system in it: the tests run everywhere, and
//! another system that reports the same two signals only needs its reader.
//! Not in the Second Life viewer, Firestorm or Alchemy: none of them reads
//! either signal.

use crate::power_state::{State, Thermal};
use crate::settings::Settings;
use std::time::{Duration, Instant};

/// The rates Preferences offers for either limit.
pub const LIMIT_MIN: u32 = 10;
pub const LIMIT_MAX: u32 = 120;
/// Frames per second at most in the critical thermal state: the background
/// cap's default rate, at which the interface still answers.
pub const CRITICAL_FPS: u32 = 15;
/// Time the rate stays held after the computer last ran hot, while it is
/// still warm (fair).
const COOL_DOWN: Duration = Duration::from_secs(120);

/// Why the frame rate is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    LowPower,
    Heat,
}

/// The rate power saving holds the frames shown to, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    pub fps: u32,
    pub reason: Reason,
}

/// When the computer last ran hot (serious or critical), kept while it is
/// warm and forgotten once it has cooled: `last` is the value of the frame
/// before.
pub fn last_hot(thermal: Thermal, last: Option<Instant>, now: Instant) -> Option<Instant> {
    match thermal {
        Thermal::Serious | Thermal::Critical => Some(now),
        Thermal::Fair => last,
        Thermal::Nominal => None,
    }
}

/// Whether a warm computer is still cooling down from running hot.
pub fn cooling(thermal: Thermal, last_hot: Option<Instant>, now: Instant) -> bool {
    thermal == Thermal::Fair && last_hot.is_some_and(|hot| now.saturating_duration_since(hot) < COOL_DOWN)
}

/// What the user asks of power saving: the rate of each limit, `None` while
/// its switch is off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wants {
    pub low_power: Option<u32>,
    pub heat: Option<u32>,
}

impl Wants {
    pub fn of(s: &Settings) -> Self {
        Self {
            low_power: s.low_power_fps_cap.then_some(s.low_power_fps_limit),
            heat: s.heat_fps_cap.then_some(s.heat_fps_limit),
        }
    }
}

/// The limit the system's `state` asks for with what the user `wants`,
/// `None` for none; `cooling` as [`cooling`] gives it.
pub fn limit(wants: Wants, state: State, cooling: bool) -> Option<Limit> {
    let low_power = wants.low_power.filter(|_| state.low_power);
    let heat = wants.heat.and_then(|fps| match state.thermal {
        Thermal::Critical => Some(fps.min(CRITICAL_FPS)),
        Thermal::Serious => Some(fps),
        Thermal::Fair if cooling => Some(fps),
        Thermal::Fair | Thermal::Nominal => None,
    });
    match (low_power, heat) {
        (Some(low_power), Some(heat)) if heat < low_power => Some(Limit {
            fps: heat,
            reason: Reason::Heat,
        }),
        (Some(fps), _) => Some(Limit {
            fps,
            reason: Reason::LowPower,
        }),
        (None, Some(fps)) => Some(Limit { fps, reason: Reason::Heat }),
        (None, None) => None,
    }
}

/// The `limit` when it lowers the rate the frames are shown at without it
/// (`shown`, 0 = unlimited), which is when there is something to say: under
/// a cap no higher (the user's, the background's, gaming mode's) or on a
/// screen no faster, the viewer already draws fewer for another reason.
pub fn lowering(shown: f32, limit: Option<Limit>) -> Option<Limit> {
    limit.filter(|limit| shown < 1.0 || (limit.fps as f32) < shown)
}

/// The frame limiter's cap (0 = none) under power saving's `limit`: the
/// lower of the two.
pub fn cap(cap: f32, limit: Option<Limit>) -> f32 {
    match limit {
        Some(limit) if cap >= 1.0 => cap.min(limit.fps as f32),
        Some(limit) => limit.fps as f32,
        None => cap,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(low_power: bool, thermal: Thermal) -> State {
        State { low_power, thermal }
    }

    /// The limit with the settings `s`.
    fn ask(s: &Settings, state: State, cooling: bool) -> Option<Limit> {
        limit(Wants::of(s), state, cooling)
    }

    fn held(fps: u32, reason: Reason) -> Option<Limit> {
        Some(Limit { fps, reason })
    }

    const STATES: [Thermal; 4] = [Thermal::Nominal, Thermal::Fair, Thermal::Serious, Thermal::Critical];

    /// The settings with the heat's limit turned on too.
    fn both_on() -> Settings {
        Settings {
            heat_fps_cap: true,
            ..Default::default()
        }
    }

    #[test]
    fn low_power_mode_s_limit_is_on_by_default_and_the_heat_s_is_not() {
        let s = Settings::default();
        assert!(s.low_power_fps_cap);
        assert!(!s.heat_fps_cap);
        assert_eq!((s.low_power_fps_limit, s.heat_fps_limit), (30, 30));
        // so a hot computer holds nothing until the user turns it on
        for thermal in STATES {
            assert_eq!(ask(&s, state(false, thermal), true), None, "{thermal:?}");
        }
        assert_eq!(ask(&s, state(true, Thermal::Critical), true), held(30, Reason::LowPower));
    }

    #[test]
    fn nothing_is_held_while_the_system_asks_for_nothing() {
        let s = both_on();
        assert_eq!(ask(&s, State::default(), false), None);
        assert_eq!(ask(&s, state(false, Thermal::Fair), false), None);
    }

    #[test]
    fn low_power_mode_holds_its_rate_in_every_thermal_state() {
        let s = Settings {
            low_power_fps_limit: 45,
            heat_fps_cap: false,
            ..Default::default()
        };
        for thermal in STATES {
            assert_eq!(ask(&s, state(true, thermal), true), held(45, Reason::LowPower), "{thermal:?}");
        }
    }

    #[test]
    fn heat_holds_its_rate_from_serious_and_15_at_most_when_critical() {
        let s = Settings {
            heat_fps_limit: 40,
            ..both_on()
        };
        assert_eq!(ask(&s, state(false, Thermal::Serious), false), held(40, Reason::Heat));
        assert_eq!(ask(&s, state(false, Thermal::Critical), false), held(CRITICAL_FPS, Reason::Heat));
        // a rate set under 15 is kept when critical
        let low = Settings {
            heat_fps_limit: 10,
            ..both_on()
        };
        assert_eq!(ask(&low, state(false, Thermal::Critical), false), held(10, Reason::Heat));
    }

    #[test]
    fn a_warm_computer_stays_held_only_while_it_cools_down() {
        let s = both_on();
        assert_eq!(ask(&s, state(false, Thermal::Fair), true), held(30, Reason::Heat));
        assert_eq!(ask(&s, state(false, Thermal::Fair), false), None);
        // cooled: released whatever the cool-down says
        assert_eq!(ask(&s, state(false, Thermal::Nominal), true), None);
    }

    #[test]
    fn each_switch_turns_its_own_limit_off() {
        let hot_and_saving = state(true, Thermal::Critical);
        let no_low_power = Settings {
            low_power_fps_cap: false,
            ..both_on()
        };
        assert_eq!(ask(&no_low_power, hot_and_saving, false), held(CRITICAL_FPS, Reason::Heat));
        assert_eq!(ask(&no_low_power, state(true, Thermal::Nominal), false), None);
        let no_heat = Settings {
            heat_fps_cap: false,
            ..Default::default()
        };
        assert_eq!(ask(&no_heat, hot_and_saving, true), held(30, Reason::LowPower));
        assert_eq!(ask(&no_heat, state(false, Thermal::Critical), true), None);
        let neither = Settings {
            low_power_fps_cap: false,
            heat_fps_cap: false,
            ..Default::default()
        };
        for thermal in STATES {
            assert_eq!(ask(&neither, state(true, thermal), true), None, "{thermal:?}");
        }
    }

    #[test]
    fn both_at_once_hold_the_lower_rate_and_name_low_power_mode_when_equal() {
        let s = Settings {
            low_power_fps_limit: 30,
            heat_fps_limit: 30,
            ..both_on()
        };
        assert_eq!(ask(&s, state(true, Thermal::Serious), false), held(30, Reason::LowPower));
        assert_eq!(ask(&s, state(true, Thermal::Critical), false), held(CRITICAL_FPS, Reason::Heat));
        let cooler_first = Settings {
            low_power_fps_limit: 20,
            heat_fps_limit: 60,
            ..both_on()
        };
        assert_eq!(ask(&cooler_first, state(true, Thermal::Serious), false), held(20, Reason::LowPower));
        let heat_first = Settings {
            low_power_fps_limit: 60,
            heat_fps_limit: 20,
            ..both_on()
        };
        assert_eq!(ask(&heat_first, state(true, Thermal::Serious), false), held(20, Reason::Heat));
    }

    #[test]
    fn the_last_hot_reading_is_kept_while_warm_and_forgotten_once_cool() {
        let start = Instant::now();
        let later = start + Duration::from_secs(10);
        assert_eq!(last_hot(Thermal::Serious, None, start), Some(start));
        assert_eq!(last_hot(Thermal::Critical, Some(start), later), Some(later));
        assert_eq!(last_hot(Thermal::Fair, Some(start), later), Some(start));
        assert_eq!(last_hot(Thermal::Fair, None, later), None);
        assert_eq!(last_hot(Thermal::Nominal, Some(start), later), None);
    }

    #[test]
    fn the_cool_down_ends_two_minutes_after_the_last_hot_reading() {
        let hot = Instant::now();
        let before = hot + COOL_DOWN - Duration::from_secs(1);
        assert!(cooling(Thermal::Fair, Some(hot), hot));
        assert!(cooling(Thermal::Fair, Some(hot), before));
        assert!(!cooling(Thermal::Fair, Some(hot), hot + COOL_DOWN));
        // never ran hot, or no longer warm
        assert!(!cooling(Thermal::Fair, None, before));
        assert!(!cooling(Thermal::Nominal, Some(hot), before));
        // (the hot states hold the rate by themselves)
        assert!(!cooling(Thermal::Serious, Some(hot), before));
    }

    #[test]
    fn a_hot_spell_holds_the_rate_until_the_computer_has_cooled() {
        let s = both_on();
        let start = Instant::now();
        let mut last = None;
        let mut at = |thermal, secs| {
            let now = start + Duration::from_secs(secs);
            last = last_hot(thermal, last, now);
            ask(&s, state(false, thermal), cooling(thermal, last, now))
        };
        assert_eq!(at(Thermal::Fair, 0), None);
        assert_eq!(at(Thermal::Serious, 10), held(30, Reason::Heat));
        assert_eq!(at(Thermal::Serious, 60), held(30, Reason::Heat));
        // warm again: held for two minutes after the last serious reading
        assert_eq!(at(Thermal::Fair, 70), held(30, Reason::Heat));
        assert_eq!(at(Thermal::Fair, 179), held(30, Reason::Heat));
        assert_eq!(at(Thermal::Fair, 180), None);
        // hot again, then cool: released at once
        assert_eq!(at(Thermal::Serious, 200), held(30, Reason::Heat));
        assert_eq!(at(Thermal::Nominal, 210), None);
        assert_eq!(at(Thermal::Fair, 220), None);
    }

    #[test]
    fn a_limit_lowers_only_a_higher_rate() {
        let low_power = held(30, Reason::LowPower);
        assert_eq!(lowering(60.0, None), None);
        // nothing else holds the frames, or holds them higher
        assert_eq!(lowering(0.0, low_power), low_power);
        assert_eq!(lowering(60.0, low_power), low_power);
        assert_eq!(lowering(30.5, low_power), low_power);
        // the same rate or a lower one
        assert_eq!(lowering(30.0, low_power), None);
        assert_eq!(lowering(20.0, low_power), None);
        assert_eq!(lowering(1.0, low_power), None);
    }

    #[test]
    fn the_cap_is_the_lower_of_the_user_s_and_power_saving_s() {
        let low_power = held(30, Reason::LowPower);
        // no limit: the cap as it is, none included
        assert_eq!(cap(60.0, None), 60.0);
        assert_eq!(cap(0.0, None), 0.0);
        // no cap (0): the limit alone
        assert_eq!(cap(0.0, low_power), 30.0);
        assert_eq!(cap(60.0, low_power), 30.0);
        // a lower cap stays: the background's, gaming mode's
        assert_eq!(cap(15.0, low_power), 15.0);
        assert_eq!(cap(5.0, held(CRITICAL_FPS, Reason::Heat)), 5.0);
    }
}
