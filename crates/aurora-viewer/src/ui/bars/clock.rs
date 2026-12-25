// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaternearbychat.cpp, newview/fsfloaternearbychat.h
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//   newview/llchatservicehistory.cpp, newview/llchatservicehistory.h,
//   newview/llfloaterimsessiontab.cpp, newview/llfloaterimsessiontab.h,
//   newview/lllogchat.cpp, newview/lllogchat.h, newview/llstartup.cpp,
//   newview/llstartup.h, newview/llstatusbar.cpp, newview/llstatusbar.h,
//   llcommon/lltimer.cpp
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, clock format choice) and Zi
//     Ree (FS:Zi, 12/24-hour clock)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The bars' clock (#453): Second Life time or the computer's local time,
//! which a left click on the clock switches, with or without its seconds,
//! in 12 or 24 hours (`SystemIsland::clock_zone`, `clock_seconds`,
//! `clock_format`). Local time carries its zone's abbreviation (CET in
//! winter, CEST in summer), else its offset (UTC+4). The system island's
//! tooltip gives both times, with how far local time is from SLT.
//!
//! Local time's offset is always the system's own: its time zone data
//! follows the OS updates, while chrono-tz's bundled copy is frozen at its
//! release (#3018: British Columbia left Pacific time for UTC−7 all year on
//! 2026-11-01, which chrono-tz 0.10.4 still gives as PST, UTC−8). The
//! bundled zone only names the offset, when it agrees with the system.
//!
//! SLT is the grid's time, not the computer's: like the Legacy Viewer's
//! `time_corrected` (indra/llcommon/lltimer.cpp), it adds how far the
//! computer's clock is from the login server's `seconds_since_epoch`
//! (`gUTCOffset`, LLStartup's login response handling), which Aurora then
//! refines from the `Date` of the grid's quick replies on Second Life
//! (`grid_reply_date`, #4233). A computer whose
//! clock was set by hand, an hour off to show another zone's time, still
//! shows the right SLT (#3018). Local time stays the computer's own clock,
//! as its menu bar shows it.
//!
//! The Legacy Viewer's status bar shows SLT alone (LLStatusBar::
//! updateClockDisplay); FSStatusBarTimeFormat picks 12 or 24 hours, the
//! seconds and the time zone, by default the format of the viewer's
//! language (24 hours in English and French). Aurora's Auto follows the
//! system's regional format instead, the user's own 12 / 24 hours choice.

use crate::settings::{ClockFormat, ClockZone, SystemIsland};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Mutex, OnceLock};

/// Seconds since the epoch, now.
pub(crate) fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Seconds to add to the computer's clock for the grid's time, from the
/// last login (`set_grid_time`) refined by the grid's replies
/// (`grid_reply_date`); 0 before any login, as in the Legacy Viewer, whose
/// `gUTCOffset` starts at 0 and stays after a logout. The frame reads it
/// alone; the samples behind it live in `GRID_CLOCK`.
static GRID_CORRECTION: AtomicI64 = AtomicI64::new(0);

/// The readings of the grid's clock that `GRID_CORRECTION` comes from,
/// written by the login and the network's threads.
static GRID_CLOCK: Mutex<GridClock> = Mutex::new(GridClock::new());

/// A login starts: the readings of the grid's clock from an earlier
/// session (perhaps on another grid) no longer count, so that this login's
/// own reading applies first (#4233).
pub(crate) fn begin_login() {
    GRID_CLOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .begin_login(std::time::Instant::now());
}

/// Takes the grid's time from a login response's `seconds_since_epoch`
/// (LLStartup: `gUTCOffset = server_utc_time - time(NULL)`); an absent or
/// zero value leaves the correction as it was. A quick reply of the grid
/// read since the login began (`grid_reply_date`: the login's own reply)
/// is closer and stays.
pub(crate) fn set_grid_time(seconds_since_epoch: &str) {
    let Some(login) = grid_correction(seconds_since_epoch, now_unix()) else {
        return;
    };
    let mut clock = GRID_CLOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let correction = clock.login(std::time::Instant::now(), login);
    GRID_CORRECTION.store(correction, Ordering::Relaxed);
    if correction == login {
        log::info!("clock: the grid's time is {correction:+} s from the computer's clock");
    } else {
        log::info!("clock: the grid's time is {correction:+} s from the computer's clock (the login's seconds_since_epoch: {login:+} s)");
    }
}

/// A reply of the grid that tells its clock (aurora_net::caps::send_timed,
/// registered at start with `on_grid_date`): the login, the event queues,
/// the capabilities and the Chat Service history, on Second Life's hosts.
/// The correction follows the quickest reply of the last minutes, logged
/// when it moves.
///
/// The Legacy Viewer reads the grid's clock once, from the login
/// response's `seconds_since_epoch` (LLStartup's login response handling,
/// indra/newview/llstartup.cpp; `time_corrected`, indra/llcommon/
/// lltimer.cpp), and never again. The login server takes that time while
/// it builds its answer, so a slow login counts as a clock difference: -8 s
/// on a freshly synced computer (#4233). The Chat Service history matches a
/// received IM with the grid's row only when its capture is at most 5 s
/// before the row (LL viewer 26.5's receipt window, `chat_log/service/
/// merge.rs`), so Aurora refines the reading from the grid's quick replies,
/// each within a second and a half. What the user sees does not change:
/// the clock and the stamps are only more exact.
pub(crate) fn grid_reply_date(reply: &aurora_net::caps::GridDate<'_>) {
    let at = std::time::Instant::now();
    let Some(date_ms) = http_date_ms(reply.date) else {
        return;
    };
    let reading = GridReading {
        sent_ms: unix_ms(reply.sent),
        received_ms: unix_ms(reply.received),
        round_trip_ms: i64::try_from(reply.round_trip.as_millis()).unwrap_or(i64::MAX),
        date_ms,
        source: reply.source,
    };
    let mut clock = GRID_CLOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some((correction, best)) = clock.reply(at, reading) else {
        return;
    };
    if GRID_CORRECTION.swap(correction, Ordering::Relaxed) != correction {
        log::info!(
            "clock: the grid's time is {correction:+} s from the computer's clock (refined from {}, round trip {:.1} s)",
            match best.source {
                aurora_net::caps::GridReply::Login => "the login's reply",
                aurora_net::caps::GridReply::EventQueue => "an event queue reply",
                aurora_net::caps::GridReply::Capability => "a capability reply",
                aurora_net::caps::GridReply::ChatService => "a Chat Service reply",
            },
            best.round_trip_ms as f64 / 1000.0
        );
    }
}

/// Milliseconds since the epoch of a reading of the computer's clock
/// (negative before 1970).
fn unix_ms(t: std::time::SystemTime) -> i64 {
    match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_millis()).unwrap_or(i64::MAX),
        Err(e) => i64::try_from(e.duration().as_millis()).map_or(i64::MIN, |ms| -ms),
    }
}

/// Milliseconds since the epoch of an HTTP `Date` (RFC 7231's IMF-fixdate,
/// "Sun, 06 Nov 1994 08:49:37 GMT", which is RFC 2822's form); none when
/// it does not parse.
fn http_date_ms(date: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc2822(date.trim()).ok().map(|d| d.timestamp_millis())
}

/// How long a quick reply counts. Quick replies are rarer than polls in a
/// quiet region (an event waiting, a capability, the Chat Service), so the
/// quickest of ten minutes is kept; a computer clock that jumps is followed
/// before that (`GridClock::reply`).
const GRID_CLOCK_WINDOW: std::time::Duration = std::time::Duration::from_secs(600);
/// Readings kept at most (a session with many regions in view).
const GRID_CLOCK_SAMPLES: usize = 64;
/// A reply more than a day from the login's reading is not the grid's
/// clock (a server's broken clock, a date from elsewhere).
const GRID_CLOCK_ABSURD_MS: i64 = 86_400_000;

/// A quick reply of the grid, all in milliseconds: when its request left
/// and when the reply arrived (the computer's clock), its round trip (the
/// monotonic clock), and the server's `Date` (whole seconds).
#[derive(Debug, Clone, Copy)]
pub(crate) struct GridReading {
    pub(crate) sent_ms: i64,
    pub(crate) received_ms: i64,
    pub(crate) round_trip_ms: i64,
    pub(crate) date_ms: i64,
    pub(crate) source: aurora_net::caps::GridReply,
}

impl GridReading {
    /// The server's clock read `date_ms` + [0, 1 s) at some moment between
    /// `sent_ms` and `received_ms`, so the difference between the clocks
    /// is at least this ...
    fn low(&self) -> i64 {
        self.date_ms - self.received_ms
    }

    /// ... and at most this.
    fn high(&self) -> i64 {
        self.date_ms + 1000 - self.sent_ms
    }

    /// The middle of the two (NTP's estimate, on a round trip whose two
    /// halves are alike).
    fn estimate(&self) -> i64 {
        self.date_ms + 500 - self.sent_ms - (self.received_ms - self.sent_ms) / 2
    }
}

/// A computer-clock reading paired with its monotonic time. An online IM
/// captured before the first quick reply can use that reply's correction
/// only if both clocks remained in step between the two readings (#6215).
#[derive(Debug, Clone, Copy)]
pub(crate) struct ReceiptClock {
    computer_ms: i64,
    at: std::time::Instant,
    correction: i64,
}

impl ReceiptClock {
    pub(crate) fn refined_timestamp(self, first: Self) -> Option<u32> {
        let elapsed_ms = i64::try_from(first.at.checked_duration_since(self.at)?.as_millis()).ok()?;
        let wall_ms = first.computer_ms.checked_sub(self.computer_ms)?;
        if wall_ms.abs_diff(elapsed_ms) > aurora_net::caps::GRID_CLOCK_STEP_TOLERANCE_MS.unsigned_abs() {
            return None;
        }
        let timestamp = self.computer_ms.div_euclid(1000).checked_add(first.correction)?;
        u32::try_from(timestamp).ok().filter(|&t| t > 0 && i32::try_from(t).is_ok())
    }
}

/// Read the correction and its provisional status together, under the
/// same lock as the network's clock updates.
pub(crate) fn capture_history_receipt() -> (std::time::SystemTime, Option<ReceiptClock>) {
    let clock = GRID_CLOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    clock.capture_receipt(
        std::time::SystemTime::now(),
        std::time::Instant::now(),
        GRID_CORRECTION.load(Ordering::Relaxed),
    )
}

/// The first accepted HTTP clock reading of this login, not a later
/// correction after a possible adjustment to the computer's clock.
pub(crate) fn first_history_refinement() -> Option<ReceiptClock> {
    match GRID_CLOCK.try_lock() {
        Ok(clock) => clock.first_refinement(),
        Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner().first_refinement(),
        Err(std::sync::TryLockError::WouldBlock) => None,
    }
}

/// The readings of the grid's clock, like NTP's clock filter: the quick
/// replies of the last minutes, with when each arrived (a monotonic clock,
/// which a computer clock that jumps does not move); the correction is the
/// estimate of the quickest one. The login's `seconds_since_epoch` only
/// serves until a quick reply comes, as in the Legacy Viewer.
#[derive(Debug)]
pub(crate) struct GridClock {
    /// The login's correction, in seconds.
    login: Option<i64>,
    samples: std::collections::VecDeque<(std::time::Instant, GridReading)>,
    /// The last correction quick replies gave; kept when they have left
    /// the window, until the next login.
    refined: Option<i64>,
    first_refinement: Option<ReceiptClock>,
    /// When the current login began: replies to requests sent before
    /// belong to an earlier session.
    since: Option<std::time::Instant>,
}

impl GridClock {
    pub(crate) const fn new() -> Self {
        Self {
            login: None,
            samples: std::collections::VecDeque::new(),
            refined: None,
            first_refinement: None,
            since: None,
        }
    }

    /// A login begins: the readings of the session before are forgotten.
    pub(crate) fn begin_login(&mut self, at: std::time::Instant) {
        self.login = None;
        self.samples.clear();
        self.refined = None;
        self.first_refinement = None;
        self.since = Some(at);
    }

    /// A login's `seconds_since_epoch` correction; the correction in force
    /// after it: the replies' when one of the window still counts (the
    /// login's own reply, read just before), else the login's.
    pub(crate) fn login(&mut self, at: std::time::Instant, correction: i64) -> i64 {
        self.login = Some(correction);
        self.prune(at);
        if self.samples.is_empty() {
            self.refined = None;
            self.first_refinement = None;
        }
        self.refined.unwrap_or(correction)
    }

    /// A reply's reading; none when it cannot refine the clock (a slow or
    /// held reply, the computer's clock set or asleep during it, a request
    /// of an earlier session, a date absurd or out of an `i32`), else the
    /// correction and the reading it comes from.
    ///
    /// A new reading whose bounds do not meet the quickest one's cannot
    /// read the same clocks: the computer's clock jumped (a time sync, a
    /// resume from sleep, a fix by hand). The older readings are dropped
    /// and the new one rules at once. A smaller jump, within the bounds,
    /// is followed once the window has turned over.
    pub(crate) fn reply(&mut self, at: std::time::Instant, reading: GridReading) -> Option<(i64, GridReading)> {
        if !aurora_net::caps::steady_round_trip(reading.round_trip_ms, reading.received_ms - reading.sent_ms) {
            return None;
        }
        let round_trip = std::time::Duration::from_millis(reading.round_trip_ms.unsigned_abs());
        if let Some(since) = self.since
            && at.checked_sub(round_trip).is_none_or(|sent| sent < since)
        {
            return None;
        }
        let estimate = reading.estimate();
        if let Some(login) = self.login
            && estimate.abs_diff(login.saturating_mul(1000)) > GRID_CLOCK_ABSURD_MS.unsigned_abs()
        {
            return None;
        }
        // (gUTCOffset is an S32)
        i32::try_from(rounded_seconds(estimate)).ok()?;
        self.prune(at);
        if let Some(best) = self.best()
            && (reading.high() < best.low() || reading.low() > best.high())
        {
            self.samples.clear();
        }
        if self.samples.len() >= GRID_CLOCK_SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back((at, reading));
        let best = self.best()?;
        let correction = rounded_seconds(best.estimate());
        self.refined = Some(correction);
        self.first_refinement.get_or_insert(ReceiptClock {
            computer_ms: reading.received_ms,
            at,
            correction,
        });
        Some((correction, best))
    }

    pub(crate) fn capture_receipt(
        &self,
        computer: std::time::SystemTime,
        at: std::time::Instant,
        correction: i64,
    ) -> (std::time::SystemTime, Option<ReceiptClock>) {
        let provisional = self.first_refinement.is_none().then(|| ReceiptClock {
            computer_ms: unix_ms(computer),
            at,
            correction,
        });
        (corrected(computer, correction), provisional)
    }

    pub(crate) fn first_refinement(&self) -> Option<ReceiptClock> {
        self.first_refinement
    }

    fn prune(&mut self, at: std::time::Instant) {
        self.samples.retain(|&(t, _)| at.saturating_duration_since(t) <= GRID_CLOCK_WINDOW);
    }

    /// The quickest reading, the newest among equals.
    fn best(&self) -> Option<GridReading> {
        self.samples.iter().rev().map(|&(_, r)| r).min_by_key(|r| r.round_trip_ms)
    }
}

/// Milliseconds to the nearest second (a half second up).
fn rounded_seconds(ms: i64) -> i64 {
    ms.saturating_add(500).div_euclid(1000)
}

/// A reading of the computer's clock as the grid's time: the Legacy
/// Viewer's `time_corrected` (indra/llcommon/lltimer.cpp), which stamps the
/// transcripts (LLLogChat::saveHistory) and the live messages the Chat
/// Service history compares with its own rows (LLChatServiceHistory::
/// captureLiveMessage, LL viewer 26.5). A computer a few minutes behind
/// the grid would otherwise see every message twice (#4233).
pub(crate) fn grid_time(computer: std::time::SystemTime) -> std::time::SystemTime {
    corrected(computer, GRID_CORRECTION.load(Ordering::Relaxed))
}

/// `computer` moved by `correction` seconds, unchanged where it would leave
/// the clock's range or does not fit in an `i32` (the Legacy Viewer's
/// `S32 gUTCOffset`, as `grid_correction` gives it). The range of a
/// `SystemTime` is the system's: Windows' stops at 1601, while macOS and
/// Linux reach far enough back that only the `i32` bound refuses an absurd
/// correction there.
fn corrected(computer: std::time::SystemTime, correction: i64) -> std::time::SystemTime {
    if i32::try_from(correction).is_err() {
        return computer;
    }
    let by = std::time::Duration::from_secs(correction.unsigned_abs());
    let moved = if correction >= 0 {
        computer.checked_add(by)
    } else {
        computer.checked_sub(by)
    };
    moved.unwrap_or(computer)
}

/// The grid's time minus `now`, when `seconds_since_epoch` gives one that
/// fits in an `i32`, like the Legacy Viewer's `S32 gUTCOffset`.
fn grid_correction(seconds_since_epoch: &str, now: i64) -> Option<i64> {
    let server = seconds_since_epoch.trim().parse::<i64>().ok().filter(|&t| t > 0)?;
    i32::try_from(server.checked_sub(now)?).ok().map(i64::from)
}

/// The computer's tz database zone (Windows' own zones mapped to IANA
/// names by `iana_time_zone`), read at startup (`read_system_clock`); none
/// when it cannot be read or is not in the database.
static LOCAL_ZONE: OnceLock<Option<chrono_tz::Tz>> = OnceLock::new();

/// Local time's offset and label, worked out once a minute: a daylight
/// saving switch falls on a whole minute, so the label follows it.
struct LocalNow {
    minute: i64,
    offset: i64,
    label: String,
}

static LOCAL_NOW: Mutex<Option<LocalNow>> = Mutex::new(None);

/// Seconds to add to UTC for local time at `unix`, and its label.
fn local(unix: i64) -> (i64, String) {
    let minute = unix.div_euclid(60);
    let Ok(mut now) = LOCAL_NOW.lock() else {
        return local_at(unix);
    };
    match now.as_ref() {
        Some(n) if n.minute == minute => (n.offset, n.label.clone()),
        _ => {
            let (offset, label) = local_at(unix);
            *now = Some(LocalNow {
                minute,
                offset,
                label: label.clone(),
            });
            (offset, label)
        }
    }
}

/// Local time's offset and label at `unix`: the system's offset, named by
/// the zone read at startup when that zone agrees with it.
fn local_at(unix: i64) -> (i64, String) {
    use chrono::{Offset, TimeZone};
    let system = chrono::Local
        .timestamp_opt(unix, 0)
        .single()
        .map(|t| i64::from(t.offset().fix().local_minus_utc()));
    let zone = LOCAL_ZONE.get().copied().flatten().map(|tz| zone_at(tz, unix));
    local_from(system, zone)
}

/// Local time from the system's offset and the bundled zone's offset and
/// label. The system wins: when the bundled rules disagree (a zone changed
/// after chrono-tz's release), its label would be wrong too, so the offset
/// names itself (UTC−7).
fn local_from(system: Option<i64>, zone: Option<(i64, String)>) -> (i64, String) {
    match (system, zone) {
        (Some(offset), Some((zone_offset, label))) if zone_offset == offset => (offset, label),
        (Some(offset), _) => (offset, zone_label(None, offset)),
        (None, Some(zone)) => zone,
        (None, None) => (0, zone_label(None, 0)),
    }
}

/// A zone's offset and label at `unix`.
fn zone_at(tz: chrono_tz::Tz, unix: i64) -> (i64, String) {
    use chrono::{Offset, TimeZone};
    use chrono_tz::OffsetName;
    let Some(utc) = chrono::DateTime::from_timestamp(unix, 0) else {
        return (0, zone_label(None, 0));
    };
    let offset = tz.offset_from_utc_datetime(&utc.naive_utc());
    let secs = i64::from(offset.fix().local_minus_utc());
    (secs, zone_label(offset.abbreviation(), secs))
}

/// What tells local time's zone: its abbreviation when the tz database has
/// a word for it (CET, CEST, IST, EDT), else its offset: "UTC+4",
/// "UTC+5:45", "UTC−3" (the database writes "+04" for many zones, which
/// chrono-tz gives as none).
fn zone_label(abbreviation: Option<&str>, offset: i64) -> String {
    if let Some(word) = abbreviation.filter(|w| w.len() >= 2 && w.chars().all(|c| c.is_ascii_alphabetic())) {
        return word.to_owned();
    }
    if offset == 0 {
        return "UTC".to_owned();
    }
    let sign = if offset > 0 { '+' } else { '−' };
    let minutes = offset.abs() / 60;
    match minutes % 60 {
        0 => format!("UTC{sign}{}", minutes / 60),
        m => format!("UTC{sign}{}:{m:02}", minutes / 60),
    }
}

/// Offset of the time zone at an absolute UTC instant. Directory event
/// timestamps already come from the grid and only need this conversion.
pub(crate) fn offset(zone: ClockZone, unix: i64) -> i64 {
    match zone {
        ClockZone::Slt => crate::world::chat_log::format::pacific_offset_hours(unix) * 3600,
        ClockZone::Local => local(unix).0,
    }
}

/// Apply the login correction only to readings of the computer's clock
/// displayed in SLT, like time_corrected() in the Legacy Viewer.
pub(crate) fn clock_timestamp(zone: ClockZone, computer: i64) -> i64 {
    timestamp_with_correction(zone, computer, GRID_CORRECTION.load(Ordering::Relaxed))
}

fn timestamp_with_correction(zone: ClockZone, computer: i64, correction: i64) -> i64 {
    match zone {
        ClockZone::Slt => computer.saturating_add(correction),
        ClockZone::Local => computer,
    }
}

/// The time a left click on the clock switches to.
pub(crate) fn next(zone: ClockZone) -> ClockZone {
    match zone {
        ClockZone::Slt => ClockZone::Local,
        ClockZone::Local => ClockZone::Slt,
    }
}

/// Whether the system's regional format writes 12 hours, read at startup
/// (`read_system_clock`); 24 hours until then or when it cannot be read.
static SYSTEM_12H: OnceLock<bool> = OnceLock::new();

/// Reads the system's 12 / 24 hours and time zone once, at startup, off
/// the frames.
pub(crate) fn read_system_clock() {
    SYSTEM_12H.get_or_init(|| {
        let twelve = system_pattern_is_12h();
        log::info!("clock: the system's regional format writes {} hours", if twelve { 12 } else { 24 });
        twelve
    });
    LOCAL_ZONE.get_or_init(|| match iana_time_zone::get_timezone() {
        Ok(name) => match name.parse::<chrono_tz::Tz>() {
            Ok(tz) => {
                log::info!("clock: local time zone {name}");
                Some(tz)
            }
            Err(_) => {
                log::warn!("clock: local time zone {name} is not in the tz database, its offset shown instead");
                None
            }
        },
        Err(e) => {
            log::warn!("clock: local time zone unknown ({e}), its offset shown instead");
            None
        }
    });
}

/// Windows: the user's short time format (Control Panel › Region), such as
/// "HH:mm" or "h:mm tt".
#[cfg(windows)]
fn system_pattern_is_12h() -> bool {
    use windows_sys::Win32::Globalization::{GetLocaleInfoEx, LOCALE_SSHORTTIME};
    let mut buf = [0u16; 80];
    // SAFETY: a null locale name is LOCALE_NAME_USER_DEFAULT; the buffer and
    // its length in UTF-16 units are ours and live for the call
    let n = unsafe { GetLocaleInfoEx(std::ptr::null(), LOCALE_SSHORTTIME, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 1 {
        return false;
    }
    windows_pattern_is_12h(&String::from_utf16_lossy(&buf[..n as usize - 1]))
}

/// Linux: the time format of LC_TIME (LC_ALL, LC_TIME, LANG), read through
/// a locale object of our own, without touching the process's locale.
#[cfg(target_os = "linux")]
fn system_pattern_is_12h() -> bool {
    // SAFETY: newlocale gets a NUL-terminated empty name (the environment's
    // locale) and no base; nl_langinfo_l reads that locale, whose string is
    // copied before freelocale releases it
    unsafe {
        let loc = libc::newlocale(libc::LC_TIME_MASK, c"".as_ptr(), std::ptr::null_mut());
        if loc.is_null() {
            return false;
        }
        let fmt = libc::nl_langinfo_l(libc::T_FMT, loc);
        let pattern = if fmt.is_null() {
            String::new()
        } else {
            std::ffi::CStr::from_ptr(fmt).to_string_lossy().into_owned()
        };
        libc::freelocale(loc);
        posix_pattern_is_12h(&pattern)
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn system_pattern_is_12h() -> bool {
    false
}

/// Whether a Windows time pattern writes 12 hours: `h` (12) rather than
/// `H` (24), or the AM / PM marker `t`, outside quoted text. Tested on
/// every system, read on Windows.
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_pattern_is_12h(pattern: &str) -> bool {
    let mut quoted = false;
    for c in pattern.chars() {
        match c {
            '\'' => quoted = !quoted,
            'h' | 't' if !quoted => return true,
            'H' if !quoted => return false,
            _ => {}
        }
    }
    false
}

/// Whether a strftime pattern (LC_TIME's T_FMT) writes 12 hours: %I, %l,
/// %r or %p rather than %H, %k or %T. Tested on every system, read on
/// Linux.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn posix_pattern_is_12h(pattern: &str) -> bool {
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        if c == '%' {
            // the flags and widths of GNU strftime before the conversion
            let conv = chars
                .by_ref()
                .find(|c| !matches!(c, '-' | '_' | '0' | '^' | '#' | 'E' | 'O' | '1'..='9'));
            match conv {
                Some('I' | 'l' | 'r' | 'p' | 'P') => return true,
                Some('H' | 'k' | 'T' | 'R') => return false,
                _ => {}
            }
        }
    }
    false
}

/// Whether the clock writes 12 hours.
fn twelve_hours(format: ClockFormat) -> bool {
    match format {
        ClockFormat::Auto => SYSTEM_12H.get().copied().unwrap_or(false),
        ClockFormat::H12 => true,
        ClockFormat::H24 => false,
    }
}

/// Whether the chat's times are written in 12 hours this frame: the
/// clock's format, published once per UI frame by the app
/// (`set_chat_format`). The Legacy Viewer's chat follows Use24HourClock
/// (FSFloaterNearbyChat's appendTime, LLFloaterIMSessionTab::appendTime);
/// Aurora's chat follows the bars' clock, its one 12 / 24 hours setting.
/// 24 hours until the first frame.
static CHAT_12H: AtomicBool = AtomicBool::new(false);

/// Publishes the clock's format for the chat's times (once per UI frame).
pub(crate) fn set_chat_format(format: ClockFormat) {
    CHAT_12H.store(twelve_hours(format), Ordering::Relaxed);
}

/// Whether the chat's times are written in 12 hours.
pub(crate) fn chat_twelve_hours() -> bool {
    CHAT_12H.load(Ordering::Relaxed)
}

/// Whether the clock shows local time this frame, published once per UI
/// frame by the app (`set_zone`): the event times of Search follow it
/// (#1754). SLT until the first frame.
static ZONE_LOCAL: AtomicBool = AtomicBool::new(false);

/// Publishes the clock's zone for the times shown elsewhere (once per UI
/// frame).
pub(crate) fn set_zone(zone: ClockZone) {
    ZONE_LOCAL.store(zone == ClockZone::Local, Ordering::Relaxed);
}

/// The clock's zone, as last published.
pub(crate) fn zone() -> ClockZone {
    if ZONE_LOCAL.load(Ordering::Relaxed) {
        ClockZone::Local
    } else {
        ClockZone::Slt
    }
}

/// What names `zone` at `unix`: "SLT", or local time's abbreviation or
/// offset ("CET", "UTC+4"), like the clock writes it.
pub(crate) fn zone_name(zone: ClockZone, unix: i64) -> String {
    match zone {
        ClockZone::Slt => "SLT".to_owned(),
        ClockZone::Local => local(unix).1,
    }
}

/// "14:05", "14:05:09", "2:05 PM" or "2:05:09 PM", at `offset` seconds
/// from UTC.
fn hours(unix: i64, offset: i64, seconds: bool, twelve: bool) -> String {
    let t = (unix + offset).rem_euclid(86400);
    let (h, m, s) = (t / 3600, (t / 60) % 60, t % 60);
    let secs = if seconds { format!(":{s:02}") } else { String::new() };
    hour_text(h, m, &secs, twelve)
}

/// "14:05" or "2:05 PM" for the hour `h` (0–23) and minute `m`, with
/// `secs` (":09" or nothing) after the minutes.
pub(crate) fn hour_text(h: i64, m: i64, secs: &str, twelve: bool) -> String {
    if twelve {
        let marker = if h < 12 {
            aurora_i18n::tr!("ui-bars-clock-am")
        } else {
            aurora_i18n::tr!("ui-bars-clock-pm")
        };
        let h12 = match h % 12 {
            0 => 12,
            h => h,
        };
        // the marker's place is the language's: after in English, before
        // in Japanese (time_ampm of panel_status_bar.xml, xui/ja)
        aurora_i18n::tr!("ui-bars-clock-twelve-hours", time = format!("{h12}:{m:02}{secs}"), marker = marker)
    } else {
        format!("{h:02}:{m:02}{secs}")
    }
}

/// A whole hour, short, for a graph's axis: "4 PM" in 12 hours (the
/// language's marker in its place), "16:00" in 24.
pub(crate) fn hour_short(h: i64, twelve: bool) -> String {
    if twelve {
        let marker = if h < 12 {
            aurora_i18n::tr!("ui-bars-clock-am")
        } else {
            aurora_i18n::tr!("ui-bars-clock-pm")
        };
        let h12 = match h % 12 {
            0 => 12,
            h => h,
        };
        aurora_i18n::tr!("ui-bars-clock-twelve-hours", time = h12.to_string(), marker = marker)
    } else {
        format!("{h:02}:00")
    }
}

/// The time of `unix` as the clock writes it (its zone, 12 or 24 hours),
/// without seconds nor zone: when the session's places were reached.
pub(crate) fn time_of(s: SystemIsland, unix: i64) -> String {
    let unix = clock_timestamp(s.clock_zone, unix);
    hours(unix, offset(s.clock_zone, unix), false, twelve_hours(s.clock_format))
}

/// The clock's text, now: the time and SLT, or local time and its zone.
pub(crate) fn text(s: SystemIsland) -> String {
    let unix = clock_timestamp(s.clock_zone, now_unix());
    let (offset, label) = match s.clock_zone {
        ClockZone::Slt => (offset(ClockZone::Slt, unix), "SLT".to_owned()),
        ClockZone::Local => local(unix),
    };
    format!("{} {label}", hours(unix, offset, s.clock_seconds, twelve_hours(s.clock_format)))
}

/// `secs` to the nearest whole minute: the grid's correction carries the
/// login's few seconds of latency, which the distance from SLT leaves out.
fn round_to_minute(secs: i64) -> i64 {
    (secs + 30).div_euclid(60) * 60
}

/// How far a time `diff` seconds from SLT is: "SLT +9 h", "SLT −8 h",
/// "SLT +5 h 30", "SLT" when they are the same.
fn from_slt(diff: i64) -> String {
    if diff == 0 {
        return "SLT".to_owned();
    }
    let sign = if diff > 0 { '+' } else { '−' };
    let minutes = diff.abs() / 60;
    match minutes % 60 {
        0 => format!("SLT {sign}{} h", minutes / 60),
        m => format!("SLT {sign}{} h {m:02}", minutes / 60),
    }
}

/// The tooltip's rows: SLT, then local time with how far it is from SLT.
pub(crate) fn tip_values(s: SystemIsland) -> [String; 2] {
    let unix = now_unix();
    let grid = clock_timestamp(ClockZone::Slt, unix);
    let slt = offset(ClockZone::Slt, grid);
    let (local, label) = local(unix);
    let twelve = twelve_hours(s.clock_format);
    [
        format!("{} SLT", hours(grid, slt, s.clock_seconds, twelve)),
        format!(
            "{} {label} ({})",
            hours(unix, local, s.clock_seconds, twelve),
            from_slt(round_to_minute(local - slt + (unix - grid)))
        ),
    ]
}

/// The Legacy bars' tooltip over the clock: both times, then what a click
/// does.
pub(crate) fn hover_text(s: SystemIsland) -> String {
    use aurora_i18n::tr;
    let [slt, local] = tip_values(s);
    format!(
        "{}: {slt}\n{}: {local}\n{}",
        tr!("ui-bars-tip-slt"),
        tr!("ui-bars-tip-local"),
        tr!("ui-bars-clock-click-hint")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_switches_slt_and_local_time() {
        assert_eq!(next(ClockZone::Slt), ClockZone::Local);
        assert_eq!(next(ClockZone::Local), ClockZone::Slt);
    }

    #[test]
    fn hours_in_24_and_12_hours() {
        // 2026-01-15 22:05:09 UTC
        let unix = 1_768_514_709;
        // the catalogue's markers: the tests run in the system language
        // ("AM" / "PM" in English and French, 午前 / 午後 in Japanese)
        let (am, pm) = (aurora_i18n::tr!("ui-bars-clock-am"), aurora_i18n::tr!("ui-bars-clock-pm"));
        // and their place: after the hour, before it in Japanese (午後10:05)
        let twelve =
            |time: &str, marker: &str| aurora_i18n::tr!("ui-bars-clock-twelve-hours", time = time.to_owned(), marker = marker.to_owned());
        assert_eq!(
            aurora_i18n::tr_in!("ja", "ui-bars-clock-twelve-hours", time = "10:05", marker = "午後"),
            "午後10:05"
        );
        assert_eq!(
            aurora_i18n::tr_in!("en", "ui-bars-clock-twelve-hours", time = "10:05", marker = "PM"),
            "10:05 PM"
        );
        assert_eq!(hours(unix, 0, true, false), "22:05:09");
        assert_eq!(hours(unix, 0, false, false), "22:05");
        assert_eq!(hours(unix, 0, false, true), twelve("10:05", pm));
        assert_eq!(hours(unix, 0, true, true), twelve("10:05:09", pm));
        // in January SLT is PST, UTC-8
        let slt = offset(ClockZone::Slt, unix);
        assert_eq!(hours(unix, slt, false, false), "14:05");
        assert_eq!(hours(unix, slt, false, true), twelve("2:05", pm));
        // midnight and noon
        assert_eq!(hours(unix, 2 * 3600 - 5 * 60 - 9, false, true), twelve("12:00", am));
        assert_eq!(hours(unix, -10 * 3600 - 5 * 60 - 9, false, true), twelve("12:00", pm));
        // a positive offset past midnight wraps
        assert_eq!(hours(unix, 3 * 3600, false, false), "01:05");
        assert_eq!(hours(unix, 3 * 3600, false, true), twelve("1:05", am));
    }

    #[test]
    fn slt_follows_daylight_saving_time() {
        // 2026-07-15 12:00 UTC: PDT, UTC-7
        assert_eq!(offset(ClockZone::Slt, 1_784_116_800), -7 * 3600);
        // 2026-01-15: PST, UTC-8
        assert_eq!(offset(ClockZone::Slt, 1_768_478_400), -8 * 3600);
    }

    #[test]
    fn distance_from_slt() {
        assert_eq!(from_slt(0), "SLT");
        assert_eq!(from_slt(9 * 3600), "SLT +9 h");
        assert_eq!(from_slt(-3 * 3600), "SLT −3 h");
        assert_eq!(from_slt(13 * 3600 + 1800), "SLT +13 h 30");
        assert_eq!(from_slt(-(3600 + 2700)), "SLT −1 h 45");
    }

    /// The zone's word in summer and winter, a word all year, the offset
    /// where the tz database only has numbers, and without a zone.
    #[test]
    fn local_time_zone_labels() {
        // 2026-07-15 and 2026-01-15, 12:00 UTC
        let (summer, winter) = (1_784_116_800, 1_768_478_400);
        assert_eq!(zone_at(chrono_tz::Europe::Paris, summer), (7200, "CEST".to_owned()));
        assert_eq!(zone_at(chrono_tz::Europe::Paris, winter), (3600, "CET".to_owned()));
        assert_eq!(zone_at(chrono_tz::Asia::Kolkata, summer), (19800, "IST".to_owned()));
        assert_eq!(zone_at(chrono_tz::America::New_York, winter), (-18000, "EST".to_owned()));
        // "+04", "+0545", "-03" in the database
        assert_eq!(zone_at(chrono_tz::Asia::Dubai, summer), (14400, "UTC+4".to_owned()));
        assert_eq!(zone_at(chrono_tz::Asia::Kathmandu, winter), (20700, "UTC+5:45".to_owned()));
        assert_eq!(zone_at(chrono_tz::America::Sao_Paulo, summer), (-10800, "UTC−3".to_owned()));
        assert_eq!(zone_at(chrono_tz::UTC, summer), (0, "UTC".to_owned()));
        // no zone, or a label that is not a word
        assert_eq!(zone_label(None, 19800), "UTC+5:30");
        assert_eq!(zone_label(None, -12600), "UTC−3:30");
        assert_eq!(zone_label(Some("+03"), 10800), "UTC+3");
        assert_eq!(zone_label(Some(""), 0), "UTC");
    }

    /// The system's offset wins over the bundled zone's (#3018), whose
    /// label is kept only when both agree.
    #[test]
    fn local_time_follows_the_systems_offset() {
        // 2026-11-10 22:33:56 UTC, the reporter's Terminal time
        let unix = 1_794_350_036;
        let bundled = zone_at(chrono_tz::America::Vancouver, unix);
        // the system's data: British Columbia on UTC−7 since 2026-11-01
        assert_eq!(local_from(Some(-7 * 3600), Some(bundled.clone())), (-7 * 3600, "UTC−7".to_owned()));
        assert_eq!(
            local_from(Some(-8 * 3600), Some((-8 * 3600, "PST".to_owned()))),
            (-8 * 3600, "PST".to_owned())
        );
        assert_eq!(local_from(Some(3600), None), (3600, "UTC+1".to_owned()));
        assert_eq!(local_from(None, Some(bundled.clone())), bundled);
        assert_eq!(local_from(None, None), (0, "UTC".to_owned()));
        // SLT stays US Pacific: UTC−8 after the first Sunday of November
        assert_eq!(offset(ClockZone::Slt, unix), -8 * 3600);
    }

    /// A computer clock reading becomes the grid's time, either way, and
    /// stays put where the correction would leave the clock's range
    /// (time_corrected; #4233: a computer 133 s behind the grid).
    #[test]
    fn a_computer_reading_takes_the_grids_time() {
        use std::time::{Duration, UNIX_EPOCH};
        let computer = UNIX_EPOCH + Duration::from_secs(1_794_350_036);
        assert_eq!(corrected(computer, 133), computer + Duration::from_secs(133));
        assert_eq!(corrected(computer, -3600), computer - Duration::from_secs(3600));
        assert_eq!(corrected(computer, 0), computer);
        // the bounds of an i32 still move it
        let bound = Duration::from_secs(i32::MAX.unsigned_abs().into());
        assert_eq!(corrected(computer, i32::MAX.into()), computer + bound);
        // beyond an i32, on every system (macOS and Linux reach i64::MIN s)
        assert_eq!(corrected(computer, i64::from(i32::MAX) + 1), computer);
        assert_eq!(corrected(computer, i64::from(i32::MIN) - 1), computer);
        assert_eq!(corrected(computer, i64::MIN), computer);
        assert_eq!(corrected(computer, i64::MAX), computer);
    }

    /// SLT follows the grid's clock, not a computer clock set by hand
    /// (#3018: a Mac on Los Angeles time set one hour ahead to show
    /// British Columbia's time).
    #[test]
    fn slt_follows_the_grids_time() {
        // the grid's 2026-11-10 22:33:56 UTC, the computer one hour ahead
        let grid = 1_794_350_036;
        let computer = grid + 3600;
        let correction = grid_correction(&grid.to_string(), computer).expect("a server time");
        assert_eq!(correction, -3600);
        // 14:33 SLT, as the Legacy Viewer shows, not the computer's 15:33
        let corrected = timestamp_with_correction(ClockZone::Slt, computer, correction);
        assert_eq!(corrected, grid);
        assert_eq!(timestamp_with_correction(ClockZone::Local, computer, correction), computer);
        assert_eq!(hours(corrected, offset(ClockZone::Slt, corrected), false, false), "14:33");
        // The directory gives UTC directly. Its start and end use the zone at each instant.
        assert_eq!(crate::ui::search::event_hours(grid, 60, ClockZone::Slt), "14:33–15:33");
        // no correction before a login, or with no usable server time
        assert_eq!(offset(ClockZone::Slt, grid), -8 * 3600);
        assert_eq!(grid_correction("", computer), None);
        assert_eq!(grid_correction("0", computer), None);
        assert_eq!(grid_correction("soon", computer), None);
        assert_eq!(grid_correction(" 1794350036 ", grid), Some(0));
        // the login's latency stays out of the distance from SLT
        assert_eq!(from_slt(round_to_minute(3600 - 2)), "SLT +1 h");
        assert_eq!(from_slt(round_to_minute(-3600 + 20)), "SLT −1 h");
        assert_eq!(from_slt(round_to_minute(5)), "SLT");
    }

    /// A server time far outside the `i32` range leaves the correction as
    /// it was, so SLT cannot overflow.
    #[test]
    fn grid_correction_stays_in_the_i32_range() {
        let computer = 1_794_350_036;
        assert_eq!(grid_correction(&i64::MAX.to_string(), computer), None);
        assert_eq!(grid_correction(&(i64::MAX - 1).to_string(), computer), None);
        let largest = computer + i64::from(i32::MAX);
        assert_eq!(grid_correction(&largest.to_string(), computer), Some(i64::from(i32::MAX)));
        assert_eq!(grid_correction(&(largest + 1).to_string(), computer), None);
        assert_eq!(grid_correction(&i64::MAX.to_string(), -1), None);
    }

    /// The computer's clock in the tests, in ms: 2026-11-10 22:33:56 UTC.
    const T: i64 = 1_794_350_036_000;

    /// A reply whose request left at `sent` (ms after `T`, the computer's
    /// clock) and took `round_trip` ms, the server stamping its `Date` at
    /// `stamp` (ms after `T`, the computer's clock) on a clock `offset` ms
    /// from the computer's, cut to the second.
    fn reply(sent: i64, round_trip: i64, stamp: i64, offset: i64) -> GridReading {
        GridReading {
            sent_ms: T + sent,
            received_ms: T + sent + round_trip,
            round_trip_ms: round_trip,
            date_ms: (T + stamp + offset).div_euclid(1000) * 1000,
            source: aurora_net::caps::GridReply::EventQueue,
        }
    }

    /// #4233 on Second Life: a held event queue poll (25 s) never moves
    /// the correction, whether the server stamps its `Date` as the request
    /// arrives (which gave -21 s on the grid) or as the reply leaves; with
    /// only held polls in the window the last correction stays.
    #[test]
    fn held_polls_never_move_the_correction() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let mut clock = GridClock::new();
        assert_eq!(clock.login(t0, 0), 0);
        for stamp in [0, 25_000] {
            assert!(clock.reply(t0 + Duration::from_secs(25), reply(0, 25_000, stamp, 0)).is_none());
        }
        assert!(
            clock
                .reply(t0, reply(0, aurora_net::caps::GRID_CLOCK_MAX_ROUND_TRIP_MS + 1, 0, 0))
                .is_none()
        );
        assert!(clock.samples.is_empty());
        // a quick reply, then ten minutes and more of held polls
        assert_eq!(clock.reply(t0, reply(0, 300, 100, 1_200)).map(|(c, _)| c), Some(1));
        for minute in 1..=15 {
            let at = t0 + Duration::from_secs(60 * minute);
            let sent = 60_000 * minute as i64;
            assert!(clock.reply(at, reply(sent, 25_000, sent, 1_200)).is_none());
        }
        assert_eq!(clock.refined, Some(1));
        // a login with no quick reply left in the window takes its own
        // reading, as the Legacy Viewer does
        assert_eq!(clock.login(t0 + Duration::from_secs(900), -3), -3);
    }

    /// A quick reply moves the correction to the middle of its bounds; a
    /// slower one that agrees with it leaves it, a quicker one takes over.
    #[test]
    fn a_quick_reply_moves_the_correction_to_its_midpoint() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let mut clock = GridClock::new();
        assert_eq!(clock.login(t0, 0), 0);
        // the grid 2.3 s ahead: Date T + 2 s, bounds [1.6 s, 3 s]
        let quick = reply(0, 400, 150, 2_300);
        assert_eq!((quick.low(), quick.high(), quick.estimate()), (1_600, 3_000, 2_300));
        let (correction, best) = clock.reply(t0, quick).expect("a quick reply");
        assert_eq!((correction, best.round_trip_ms), (2, 400));
        // 1.5 s, stamped late: its own estimate is 2.75 s
        let slower = reply(10_000, 1_500, 11_500, 2_300);
        assert_eq!(rounded_seconds(slower.estimate()), 3);
        let (correction, best) = clock.reply(t0 + Duration::from_secs(10), slower).expect("a reply");
        assert_eq!((correction, best.round_trip_ms), (2, 400));
        let quicker = reply(20_000, 100, 20_050, 2_300);
        let (correction, best) = clock.reply(t0 + Duration::from_secs(20), quicker).expect("a reply");
        assert_eq!((correction, best.round_trip_ms), (2, 100));
        assert_eq!(rounded_seconds(-500), 0);
        assert_eq!(rounded_seconds(-501), -1);
        assert_eq!(rounded_seconds(1_499), 1);
    }

    /// #4233: a slow login read the grid's clock 8 s early on a synced
    /// computer; the quick replies bring it back to 0, the login's own
    /// reply included when it came first.
    #[test]
    fn a_slow_logins_reading_is_refined_by_quick_replies() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let login = grid_correction("1794350036", 1_794_350_044).expect("a server time");
        assert_eq!(login, -8);
        let mut clock = GridClock::new();
        assert_eq!(clock.login(t0, login), -8);
        assert_eq!(
            clock.reply(t0 + Duration::from_secs(5), reply(0, 300, 100, 0)).map(|(c, _)| c),
            Some(0)
        );
        // the login's own reply (1.2 s) is read before the login is handled
        let mut clock = GridClock::new();
        let mut own = reply(0, 1_200, 900, 0);
        own.source = aurora_net::caps::GridReply::Login;
        assert_eq!(clock.reply(t0, own).map(|(c, _)| c), Some(0));
        assert_eq!(clock.login(t0, login), 0);
    }

    /// The computer's clock set forward or back by more than a reading's
    /// bounds is followed at once; a smaller change once the window has
    /// turned over.
    #[test]
    fn a_computer_clock_that_jumps_is_followed() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut clock = GridClock::new();
        clock.login(t0, 0);
        let first = reply(0, 300, 100, 0);
        assert_eq!((first.low(), first.high()), (-300, 1_000));
        assert_eq!(clock.reply(t0, first).map(|(c, _)| c), Some(0));
        // 10 s forward: the grid is now 10 s behind the computer
        let jumped = reply(60_000, 800, 60_400, -10_000);
        assert!(jumped.high() < first.low());
        assert_eq!(clock.reply(t0 + s(60), jumped).map(|(c, _)| c), Some(-10));
        assert_eq!(clock.samples.len(), 1);
        // 30 s back
        assert_eq!(
            clock.reply(t0 + s(70), reply(70_000, 900, 70_100, 20_000)).map(|(c, _)| c),
            Some(20)
        );
        // 0.9 s: within the quickest reading's bounds, followed once it is
        // out of the window
        let mut clock = GridClock::new();
        clock.login(t0, 0);
        clock.reply(t0, first);
        assert_eq!(clock.reply(t0 + s(60), reply(60_000, 1_000, 60_500, 900)).map(|(c, _)| c), Some(0));
        assert_eq!(GRID_CLOCK_WINDOW, s(600));
        assert_eq!(
            clock.reply(t0 + s(601), reply(601_000, 1_000, 601_500, 900)).map(|(c, _)| c),
            Some(1)
        );
    }

    /// The computer's clock set (a time sync stepping it, a fix by hand)
    /// or the computer asleep while a request was in flight: its reading
    /// mixes two clocks and is ignored, where it would have undone a right
    /// correction as a jump.
    #[test]
    fn a_reading_across_a_clock_step_or_a_sleep_is_ignored() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let mut clock = GridClock::new();
        assert_eq!(clock.reply(t0, reply(0, 300, 100, 0)).map(|(c, _)| c), Some(0));
        // stepped 10 s forward 0.1 s into a 0.3 s request
        let mut stepped = reply(60_000, 300, 60_100, 0);
        stepped.received_ms += 10_000;
        assert!(clock.reply(t0 + Duration::from_secs(60), stepped).is_none());
        // asleep a minute: the monotonic clock saw 0.3 s
        let mut slept = reply(120_000, 300, 120_100, 0);
        slept.received_ms += 60_000;
        assert!(clock.reply(t0 + Duration::from_secs(120), slept).is_none());
        assert_eq!((clock.samples.len(), clock.refined), (1, Some(0)));
        // a step within the tolerance moves nothing that matters
        let mut slewed = reply(180_000, 300, 180_100, 0);
        slewed.received_ms += aurora_net::caps::GRID_CLOCK_STEP_TOLERANCE_MS;
        assert_eq!(clock.reply(t0 + Duration::from_secs(180), slewed).map(|(c, _)| c), Some(0));
    }

    /// Each login starts from its own reading: the readings of the session
    /// before (Second Life at 0) do not carry over to the next one (a grid
    /// 120 s ahead whose hosts give none), nor do replies to requests sent
    /// before the login began; the login's own reply does count.
    #[test]
    fn a_new_login_starts_from_its_own_reading() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut clock = GridClock::new();
        clock.begin_login(t0);
        assert_eq!(clock.login(t0 + s(1), 0), 0);
        assert_eq!(clock.reply(t0 + s(5), reply(4_700, 300, 4_800, 0)).map(|(c, _)| c), Some(0));
        clock.begin_login(t0 + s(60));
        // a late reply of the earlier session, sent before
        assert!(
            clock
                .reply(t0 + s(60) + Duration::from_millis(500), reply(59_000, 1_500, 59_500, 0))
                .is_none()
        );
        assert_eq!(clock.login(t0 + s(61), 120), 120);
        // back on Second Life after a slow login: its own reply rules
        clock.begin_login(t0 + s(120));
        let mut own = reply(120_000, 800, 120_400, 0);
        own.source = aurora_net::caps::GridReply::Login;
        assert_eq!(clock.reply(t0 + s(121), own).map(|(c, _)| c), Some(0));
        assert_eq!(clock.login(t0 + s(122), -8), 0);
    }

    /// Readings that are not the grid's clock leave it alone: more than a
    /// day from the login's, out of an i32, a date that does not parse.
    #[test]
    fn absurd_grid_readings_are_ignored() {
        use std::time::Instant;
        let t0 = Instant::now();
        let mut clock = GridClock::new();
        assert_eq!(clock.login(t0, -3_600), -3_600);
        let day = GRID_CLOCK_ABSURD_MS;
        assert!(clock.reply(t0, reply(0, 0, 0, -3_600_000 + day + 1_000)).is_none());
        assert!(clock.reply(t0, reply(0, 0, 0, -3_600_000 - day - 1_000)).is_none());
        // a day off at most still counts (a clock fixed by hand)
        assert_eq!(clock.reply(t0, reply(0, 0, 0, -2_500)).map(|(c, _)| c), Some(-2));
        let mut far = GridClock::new();
        assert!(far.reply(t0, reply(0, 0, 0, (i64::from(i32::MAX) + 1) * 1000)).is_none());
        assert!(far.samples.is_empty());
        assert_eq!(http_date_ms(""), None);
        assert_eq!(http_date_ms("yesterday"), None);
        assert_eq!(http_date_ms("1794350036"), None);
    }

    /// An HTTP `Date` header (RFC 7231's IMF-fixdate) and the computer's
    /// clock, in milliseconds.
    #[test]
    fn http_dates_and_clock_readings() {
        use std::time::{Duration, UNIX_EPOCH};
        assert_eq!(http_date_ms("Sun, 06 Nov 1994 08:49:37 GMT"), Some(784_111_777_000));
        assert_eq!(http_date_ms(" Tue, 10 Nov 2026 22:33:56 GMT "), Some(1_794_350_036_000));
        assert_eq!(http_date_ms("Tue, 10 Nov 2026 22:33:56 +0000"), Some(1_794_350_036_000));
        assert_eq!(unix_ms(UNIX_EPOCH + Duration::from_millis(1_794_350_036_250)), 1_794_350_036_250);
        assert_eq!(unix_ms(UNIX_EPOCH - Duration::from_millis(1_500)), -1_500);
    }

    /// Windows short time patterns of a few regional formats.
    #[test]
    fn windows_regional_patterns() {
        // en-US, en-AU, ko-KR (tt before the hours), zh-TW
        for twelve in ["h:mm tt", "h:mm tt", "tt h:mm", "tt hh:mm"] {
            assert!(windows_pattern_is_12h(twelve), "{twelve}");
        }
        // fr-FR, de-DE, en-GB, ja-JP, a quoted literal with an h in it
        for twenty_four in ["HH:mm", "HH:mm", "HH:mm", "H:mm", "HH'h'mm", "H 'heures' mm"] {
            assert!(!windows_pattern_is_12h(twenty_four), "{twenty_four}");
        }
        assert!(!windows_pattern_is_12h(""));
    }

    /// LC_TIME's T_FMT of a few glibc locales.
    #[test]
    fn posix_time_patterns() {
        // en_US, en_AU, a %l without padding, a flagged %-I
        for twelve in ["%r", "%I:%M:%S %p", "%l:%M:%S %P", "%-I:%M %p"] {
            assert!(posix_pattern_is_12h(twelve), "{twelve}");
        }
        // C, fr_FR, de_DE, %k, %R, literal percents
        for twenty_four in ["%H:%M:%S", "%T", "%H:%M:%S", "%k:%M", "%R", "%%I %H"] {
            assert!(!posix_pattern_is_12h(twenty_four), "{twenty_four}");
        }
        assert!(!posix_pattern_is_12h(""));
    }
}
