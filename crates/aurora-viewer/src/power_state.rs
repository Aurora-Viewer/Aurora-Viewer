//! What the system asks of its programs to save energy and to cool down:
//! Low Power Mode, which the user turns on to make a battery last, and the
//! thermal state, which says how hot the computer runs before the system
//! slows every program to cool it. macOS reports both to each process
//! (`NSProcessInfo.lowPowerModeEnabled` and `thermalState`: Foundation
//! alone, the same two properties on Apple's other systems). The frame
//! limiter follows them (app/power_saving.rs). On a system that reports
//! neither, nothing is asked: `State::default()`.
//!
//! macOS posts a notification when either changes
//! (`NSProcessInfoPowerStateDidChangeNotification` and
//! `NSProcessInfoThermalStateDidChangeNotification`), on a thread of its
//! own. The observers store the new values in two atomics, so a frame reads
//! the state with two loads and never calls into Foundation. Apple's thermal
//! states: nominal, fair (slightly raised, the fans may be heard), serious
//! (high: the fans at full speed, performance may suffer) and critical (the
//! system needs to cool down, programs keep to what the user needs to
//! interact).
//!
//! `AURORA_LOW_POWER_MODE` and `AURORA_THERMAL_STATE` set either for one
//! launch, on every system (docs/TESTING.md): the power saving is shown and
//! tested without draining a battery or heating a computer, and a test on a
//! laptop in Low Power Mode can ask for the full rate. Never saved.

/// The thermal state, coolest first: the order is compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Thermal {
    #[default]
    Nominal,
    Fair,
    Serious,
    Critical,
}

impl Thermal {
    /// From `NSProcessInfoThermalState`'s raw value (0 to 3). A state hotter
    /// than those of today reads critical, anything else nominal.
    #[cfg(any(target_os = "macos", test))]
    fn from_raw(raw: isize) -> Self {
        match raw {
            1 => Thermal::Fair,
            2 => Thermal::Serious,
            3.. => Thermal::Critical,
            _ => Thermal::Nominal,
        }
    }

    /// The name the log and `AURORA_THERMAL_STATE` use.
    pub fn name(self) -> &'static str {
        match self {
            Thermal::Nominal => "nominal",
            Thermal::Fair => "fair",
            Thermal::Serious => "serious",
            Thermal::Critical => "critical",
        }
    }

    /// The level as a counter value (the raw `NSProcessInfoThermalState`
    /// order, coolest first), for the profile timeline's counter track.
    pub fn level(self) -> u8 {
        match self {
            Thermal::Nominal => 0,
            Thermal::Fair => 1,
            Thermal::Serious => 2,
            Thermal::Critical => 3,
        }
    }

    fn named(name: &str) -> Option<Self> {
        [Thermal::Nominal, Thermal::Fair, Thermal::Serious, Thermal::Critical]
            .into_iter()
            .find(|t| t.name() == name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct State {
    pub low_power: bool,
    pub thermal: Thermal,
}

impl State {
    /// The state's counter values for the profile timeline: the thermal
    /// level and Low Power Mode as 1 or 0.
    pub fn counters(self) -> (f64, f64) {
        (f64::from(self.thermal.level()), if self.low_power { 1.0 } else { 0.0 })
    }
}

/// What the launch variables set, each on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Forced {
    low_power: Option<bool>,
    thermal: Option<Thermal>,
}

impl Forced {
    /// From the values of `AURORA_LOW_POWER_MODE` (`1` or `0`) and
    /// `AURORA_THERMAL_STATE` (a state's name). A value that is neither is
    /// ignored and named in `bad`.
    fn parse(low_power: Option<&str>, thermal: Option<&str>, bad: &mut Vec<String>) -> Self {
        let low_power = low_power.and_then(|v| match v {
            "1" => Some(true),
            "0" => Some(false),
            _ => {
                bad.push(format!("AURORA_LOW_POWER_MODE={v}"));
                None
            }
        });
        let thermal = thermal.and_then(|v| {
            let state = Thermal::named(v);
            if state.is_none() {
                bad.push(format!("AURORA_THERMAL_STATE={v}"));
            }
            state
        });
        Self { low_power, thermal }
    }

    fn over(self, system: State) -> State {
        State {
            low_power: self.low_power.unwrap_or(system.low_power),
            thermal: self.thermal.unwrap_or(system.thermal),
        }
    }
}

fn forced() -> Forced {
    static FORCED: std::sync::OnceLock<Forced> = std::sync::OnceLock::new();
    *FORCED.get_or_init(|| {
        let mut bad = Vec::new();
        let forced = Forced::parse(
            std::env::var("AURORA_LOW_POWER_MODE").ok().as_deref(),
            std::env::var("AURORA_THERMAL_STATE").ok().as_deref(),
            &mut bad,
        );
        for value in bad {
            log::warn!("power state: {value} is not a value of that variable, ignored");
        }
        forced
    })
}

#[cfg(test)]
thread_local! {
    /// Tests: `reported` answers this on this thread, whatever the system.
    pub(crate) static REPORTED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Whether this launch has a power state to follow: the system reports one
/// (macOS), or a launch variable sets one. Without it Preferences leaves the
/// power saving out: its switches would do nothing.
pub fn reported() -> bool {
    #[cfg(test)]
    if let Some(reported) = REPORTED.get() {
        return reported;
    }
    cfg!(target_os = "macos") || forced() != Forced::default()
}

/// The state now: the system's, with what the launch variables set over it.
/// A `timed` run (AURORA_CAPTURE, AURORA_PROFILE) counts or measures its
/// frames: it leaves the system's state out, so that a screenshot or a
/// measurement is the same on a hot computer or in Low Power Mode, and
/// follows the variables alone.
pub fn current(timed: bool) -> State {
    let system = if timed { State::default() } else { system() };
    forced().over(system)
}

/// The system's state as it is, with what the launch variables set over
/// it, whatever the run: the profile timeline's counters show the real
/// state (a run that throttled mid-recording must read hot in its
/// trace), even though the limiter leaves the system state out of a
/// timed run ([`current`]).
pub fn trace_state() -> State {
    forced().over(system())
}

/// What the system reports; nothing asked where it reports neither.
fn system() -> State {
    #[cfg(target_os = "macos")]
    {
        apple::state()
    }
    #[cfg(not(target_os = "macos"))]
    {
        State::default()
    }
}

#[cfg(target_os = "macos")]
mod apple {
    use super::{State, Thermal};
    use block2::RcBlock;
    use objc2_foundation::{
        NSNotification, NSNotificationCenter, NSProcessInfo, NSProcessInfoPowerStateDidChangeNotification,
        NSProcessInfoThermalStateDidChangeNotification,
    };
    use std::ptr::NonNull;
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

    static LOW_POWER: AtomicBool = AtomicBool::new(false);
    static THERMAL: AtomicIsize = AtomicIsize::new(0);

    /// Reads both from Foundation, on any thread (`NSProcessInfo` is thread
    /// safe). One read at a time: the two notifications come on the system's
    /// own threads, and of two reads that overlapped the older could store
    /// last and stay until the next change. The frame's loads take no lock.
    fn read() {
        static READING: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _one = READING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let info = NSProcessInfo::processInfo();
        LOW_POWER.store(info.isLowPowerModeEnabled(), Ordering::Relaxed);
        THERMAL.store(info.thermalState().0, Ordering::Relaxed);
    }

    /// The system's state, as its last notification left it. The first call
    /// reads, starts the observers, then reads again: Foundation posts the
    /// thermal notification only to a process that read `thermalState`
    /// before it registered (NSProcessInfo.h), and a change between the
    /// registration and the second read is not missed.
    pub fn state() -> State {
        static WATCH: std::sync::Once = std::sync::Once::new();
        WATCH.call_once(|| {
            read();
            let changed = RcBlock::new(|_: NonNull<NSNotification>| read());
            let center = NSNotificationCenter::defaultCenter();
            // SAFETY: the two names are Foundation's own constants, valid for
            // the life of the process.
            let names = unsafe {
                [
                    NSProcessInfoPowerStateDidChangeNotification,
                    NSProcessInfoThermalStateDidChangeNotification,
                ]
            };
            for name in names {
                // SAFETY: no sender object is given and no queue, so the
                // block runs on the thread that posts; it captures nothing
                // and only stores into atomics, which any thread may do.
                // The center copies the block and keeps the observer it
                // returns until the process ends: the two are never
                // removed, so the returned object needs no keeping.
                drop(unsafe { center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &changed) });
            }
            read();
        });
        State {
            low_power: LOW_POWER.load(Ordering::Relaxed),
            thermal: Thermal::from_raw(THERMAL.load(Ordering::Relaxed)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(low_power: Option<&str>, thermal: Option<&str>) -> (Forced, Vec<String>) {
        let mut bad = Vec::new();
        let forced = Forced::parse(low_power, thermal, &mut bad);
        (forced, bad)
    }

    #[test]
    fn the_thermal_states_are_ordered_from_cool_to_hot() {
        assert!(Thermal::Nominal < Thermal::Fair);
        assert!(Thermal::Fair < Thermal::Serious);
        assert!(Thermal::Serious < Thermal::Critical);
        assert_eq!(Thermal::default(), Thermal::Nominal);
    }

    #[test]
    fn the_raw_thermal_states_are_those_of_foundation() {
        assert_eq!(Thermal::from_raw(0), Thermal::Nominal);
        assert_eq!(Thermal::from_raw(1), Thermal::Fair);
        assert_eq!(Thermal::from_raw(2), Thermal::Serious);
        assert_eq!(Thermal::from_raw(3), Thermal::Critical);
        // a hotter state a later system may add, and a value that is none
        assert_eq!(Thermal::from_raw(4), Thermal::Critical);
        assert_eq!(Thermal::from_raw(-1), Thermal::Nominal);
    }

    #[test]
    fn a_thermal_state_is_named_as_the_variable_writes_it() {
        for state in [Thermal::Nominal, Thermal::Fair, Thermal::Serious, Thermal::Critical] {
            assert_eq!(Thermal::named(state.name()), Some(state));
        }
        assert_eq!(Thermal::named("hot"), None);
        assert_eq!(Thermal::named("Serious"), None);
    }

    #[test]
    fn the_launch_variables_set_each_signal_on_its_own() {
        assert_eq!(parse(None, None), (Forced::default(), Vec::new()));
        let (forced, bad) = parse(Some("1"), None);
        assert_eq!((forced.low_power, forced.thermal), (Some(true), None));
        assert!(bad.is_empty());
        let (forced, bad) = parse(Some("0"), Some("critical"));
        assert_eq!((forced.low_power, forced.thermal), (Some(false), Some(Thermal::Critical)));
        assert!(bad.is_empty());
    }

    #[test]
    fn a_wrong_value_is_ignored_and_named() {
        let (forced, bad) = parse(Some("yes"), Some("hot"));
        assert_eq!(forced, Forced::default());
        assert_eq!(bad, ["AURORA_LOW_POWER_MODE=yes", "AURORA_THERMAL_STATE=hot"]);
    }

    #[test]
    fn the_counter_values_are_the_thermal_level_and_low_power_as_a_flag() {
        assert_eq!(State::default().counters(), (0.0, 0.0));
        assert_eq!(
            State {
                low_power: true,
                thermal: Thermal::Serious,
            }
            .counters(),
            (2.0, 1.0)
        );
        assert_eq!(
            State {
                low_power: false,
                thermal: Thermal::Critical,
            }
            .counters(),
            (3.0, 0.0)
        );
        // the levels keep the state's order
        assert_eq!(
            [Thermal::Nominal, Thermal::Fair, Thermal::Serious, Thermal::Critical].map(Thermal::level),
            [0, 1, 2, 3]
        );
    }

    #[test]
    fn a_forced_signal_replaces_the_system_s_and_leaves_the_other() {
        let system = State {
            low_power: true,
            thermal: Thermal::Serious,
        };
        assert_eq!(Forced::default().over(system), system);
        let full_rate = Forced {
            low_power: Some(false),
            thermal: Some(Thermal::Nominal),
        };
        assert_eq!(full_rate.over(system), State::default());
        let hot = Forced {
            low_power: None,
            thermal: Some(Thermal::Critical),
        };
        assert_eq!(
            hot.over(State::default()),
            State {
                low_power: false,
                thermal: Thermal::Critical,
            }
        );
    }
}
