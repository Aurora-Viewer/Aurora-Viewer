// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/skins/default/xui/en/notifications.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! "Wait for a spot": a teleport refused because the destination region is
//! full offers to wait until the world map shows room, then sends that one
//! teleport again. Aurora's own; no reference viewer has it (they show
//! `FullRegionTryAgain`, "try again in a few moments", and leave the retry to
//! the resident).
//!
//! Kept within the Third Party Viewer policy (no undue load, no way around a
//! region's limit):
//!
//! - it runs only while the resident waits, with Cancel on the card, and
//!   ends with the session, a teleport of their own, an arrival or any
//!   failure that is not "full";
//! - it watches the region through one cheap MapBlockRequest for that
//!   region alone, every `POLL` (its `Agents`), and never sends a
//!   teleport on a guess: only once the map shows fewer avatars than the
//!   count it showed when the region was full (the learned cap), on a
//!   count received after the last attempt;
//! - one teleport at a time, `MAX_ATTEMPTS_PER_MINUTE` at most in any
//!   minute, the refused one included (the simulator's own limit is 6,
//!   `invalid_tport`).
//!
//! A count of 0 teaches a cap of 0, under which nothing is ever sent: a grid
//! whose map leaves `Agents` empty keeps the card on "Checking…" rather than
//! teleporting blindly.
//!
//! [`TeleportWait`] is the state machine (Idle → Prompting → Waiting →
//! Teleporting → Done / Cancelled), driven by the caller's clock and free of
//! the interface; `impl World` below joins it to the session and the card.

use super::{World, notifications};
use aurora_net::{NetCommand, RegionHandle};
use std::collections::VecDeque;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Between two map requests while waiting.
pub const POLL: Duration = Duration::from_secs(20);
/// Teleports sent at most in any `ATTEMPT_WINDOW`, the refused one included.
pub const MAX_ATTEMPTS_PER_MINUTE: usize = 2;
const ATTEMPT_WINDOW: Duration = Duration::from_secs(60);
/// A map count this recent is "the most recent count" when the region says
/// it is full; an older one is asked again.
const FRESH: Duration = Duration::from_secs(20);
/// A teleport we sent that neither arrived nor failed by then (refused by
/// RLVa before it left, lost) gives the turn back to the map.
const IN_FLIGHT_TIMEOUT: Duration = Duration::from_secs(90);

/// The AlertInfo codes of a full region: the Second Life simulator names
/// these notifications (the viewers' code never does), "The region you are
/// attempting to enter is currently full" and "You can't enter this region
/// because the region is full". `NoEnterRegionMaybeFull` ("may be full or
/// restarting soon") is left out: it is not known to be full.
pub const FULL_CODES: [&str; 2] = ["FullRegionTryAgain", "FullRegionCantEnter"];

/// Whether a TeleportFailed says the destination region is full. A
/// structured code decides when the simulator sent one (`code` differs from
/// `reason`: an AlertInfo block, `teleport_failed.rs`); only without one is
/// the reason's text read. A parcel's own limit is not the region's, and the
/// map cannot see it: not offered.
pub fn is_region_full(code: Option<&str>, reason: &str) -> bool {
    if let Some(code) = code {
        if FULL_CODES.iter().any(|c| c.eq_ignore_ascii_case(code)) {
            return true;
        }
        if code != reason {
            return false;
        }
    }
    let r = reason.to_lowercase();
    if r.contains("may be full") || r.contains("parcel") {
        return false;
    }
    r.contains("region is full")
        || r.contains("region is currently full")
        || r.contains("region full")
        || r.contains("simulator is full")
        || r.contains("sim is full")
        || (r.contains("is currently full") && r.contains("region"))
}

/// "MM:SS", "H:MM:SS" from an hour.
pub fn format_waited(waited: Duration) -> String {
    let s = waited.as_secs();
    let (h, m, s) = (s / 3600, (s / 60) % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// The region's grid position (region units) of a handle.
pub fn grid_of(handle: RegionHandle) -> (u16, u16) {
    (((handle >> 32) / 256) as u16, ((handle & 0xFFFF_FFFF) / 256) as u16)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    /// The card asks Wait / Cancel.
    Prompting,
    /// Watching the map for room.
    Waiting,
    /// Our one teleport is under way.
    Teleporting,
    /// Arrived.
    Done,
    Cancelled,
}

/// Why a wait ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    Arrived,
    /// Cancel, or the card closed.
    Cancelled,
    /// Another teleport took over.
    Takeover,
    /// Logout, disconnect, the region or the circuit lost.
    SessionLost,
    /// A retry failed for another reason, reported the usual way.
    OtherFailure,
}

/// What a TeleportFailed means to the wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failed {
    /// Not ours: the usual failure.
    NotOurs,
    /// A full region for a teleport we can send again: ask Wait / Cancel
    /// instead of the usual failure.
    Prompt,
    /// Our retry found it still full: back to watching, no notice.
    StillFull,
    /// Our retry failed otherwise: the wait ends, the usual failure shows.
    Ended,
}

/// A teleport as the resident sent it, which a wait sends again as it was.
#[derive(Debug, Clone)]
struct Sent {
    command: NetCommand,
    grid: (u16, u16),
    at: Instant,
}

#[derive(Debug)]
struct Active {
    phase: Phase,
    command: NetCommand,
    grid: (u16, u16),
    region: String,
    /// The map's count when the region was full.
    cap: Option<u8>,
    /// The next count received becomes the cap.
    cap_pending: bool,
    /// The last count received, and when.
    count: Option<(u8, Instant)>,
    /// When Wait was pressed: the card's clock, never reset by a retry.
    started: Option<Instant>,
    next_poll: Instant,
    /// Our teleports and the refused one, for the rate limit.
    attempts: VecDeque<Instant>,
    /// The last attempt ended (failed): a count must be newer to count.
    last_failure: Instant,
    /// Our teleport was handed out and its send not seen yet.
    own_send_pending: bool,
    in_flight_since: Option<Instant>,
}

#[derive(Debug, Default)]
pub struct TeleportWait {
    /// The resident's last teleport we could send again, until it ends.
    last: Option<Sent>,
    /// The destination's latest map count while `last` is under way.
    last_count: Option<(u8, Instant)>,
    active: Option<Active>,
    /// The card of the wait (0: none).
    pub notification: u64,
    out: Vec<NetCommand>,
}

/// What the card shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub phase: Phase,
    pub region: String,
    pub waited: Duration,
    pub count: Option<u8>,
    pub cap: Option<u8>,
}

fn map_request((x, y): (u16, u16)) -> NetCommand {
    // LLWorldMapMessage::sendMapBlockRequest for one region, as the
    // teleport offers ask theirs (teleport_invites.rs)
    NetCommand::MapBlockRequest {
        min_x: x,
        min_y: y,
        max_x: x,
        max_y: y,
        null_sims: true,
    }
}

impl TeleportWait {
    pub fn phase(&self) -> Phase {
        self.active.as_ref().map_or(Phase::Idle, |a| a.phase)
    }

    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// The map requests and the teleport to send, in order.
    pub fn take_commands(&mut self) -> Vec<NetCommand> {
        std::mem::take(&mut self.out)
    }

    /// The grid position a map count is wanted for.
    pub fn watched(&self) -> Option<(u16, u16)> {
        self.active.as_ref().map(|a| a.grid).or(self.last.as_ref().map(|s| s.grid))
    }

    /// A teleport request leaves. `grid` is its region when known; `actor`
    /// is nil for the resident's own. True when it is our retry.
    pub fn sent(&mut self, command: &NetCommand, actor: Uuid, grid: Option<(u16, u16)>, now: Instant) -> bool {
        if let Some(a) = self.active.as_mut()
            && a.own_send_pending
        {
            a.own_send_pending = false;
            a.in_flight_since = Some(now);
            return true;
        }
        if self.active.is_some() {
            self.stop(Stop::Takeover);
        }
        // a lure cannot be sent again (the server pairs it once,
        // LLTeleportRequestViaLure::canRestartTeleport), and a scripted
        // teleport is not the resident waiting
        let again = matches!(command, NetCommand::TeleportTo { .. } | NetCommand::TeleportHome);
        self.last_count = None;
        self.last = match grid {
            Some(grid) if again && actor.is_nil() => Some(Sent {
                command: command.clone(),
                grid,
                at: now,
            }),
            _ => None,
        };
        false
    }

    /// A map count for the region at `grid` (MapBlockReply `Agents`).
    pub fn map_count(&mut self, grid: (u16, u16), agents: u8, now: Instant) {
        if self.last.as_ref().is_some_and(|s| s.grid == grid) {
            self.last_count = Some((agents, now));
        }
        let Some(a) = self.active.as_mut().filter(|a| a.grid == grid) else {
            return;
        };
        a.count = Some((agents, now));
        if a.cap_pending {
            a.cap_pending = false;
            log::debug!("teleport wait: {} cap learned {agents}", a.region);
            a.cap = Some(agents);
        } else {
            log::debug!("teleport wait: {} has {agents} avatars (cap {:?})", a.region, a.cap);
        }
    }

    /// A TeleportFailed. `region` names the destination for the card.
    pub fn failed(&mut self, full: bool, region: &str, now: Instant) -> Failed {
        if let Some(a) = self.active.as_mut() {
            if a.phase != Phase::Teleporting {
                return Failed::NotOurs;
            }
            if !full {
                log::debug!("teleport wait: {} retry failed otherwise", a.region);
                self.stop(Stop::OtherFailure);
                return Failed::Ended;
            }
            a.phase = Phase::Waiting;
            a.in_flight_since = None;
            a.own_send_pending = false;
            a.last_failure = now;
            // the region is full at the count the map shows now
            match a.count.filter(|(_, at)| now.duration_since(*at) < FRESH) {
                Some((count, _)) => a.cap = Some(count),
                None => {
                    a.cap_pending = true;
                    self.out.push(map_request(a.grid));
                    a.next_poll = now + POLL;
                }
            }
            log::debug!(
                "teleport wait: {} still full, cap {:?}, {} attempts this minute",
                a.region,
                a.cap,
                a.attempts.len()
            );
            return Failed::StillFull;
        }
        let Some(sent) = self.last.take().filter(|_| full) else {
            self.last = None;
            return Failed::NotOurs;
        };
        let fresh = self.last_count.take().filter(|(_, at)| now.duration_since(*at) < FRESH);
        let a = Active {
            phase: Phase::Prompting,
            command: sent.command,
            grid: sent.grid,
            region: region.to_owned(),
            cap: fresh.map(|(c, _)| c),
            cap_pending: fresh.is_none(),
            count: fresh,
            started: None,
            next_poll: now + POLL,
            attempts: VecDeque::from([sent.at]),
            last_failure: now,
            own_send_pending: false,
            in_flight_since: None,
        };
        if a.cap_pending {
            self.out.push(map_request(a.grid));
        }
        log::debug!("teleport wait: {region} is full, cap {:?}: asking", a.cap);
        self.active = Some(a);
        Failed::Prompt
    }

    /// Wait was pressed.
    pub fn accept(&mut self, now: Instant) {
        if let Some(a) = self.active.as_mut().filter(|a| a.phase == Phase::Prompting) {
            a.phase = Phase::Waiting;
            a.started = Some(now);
            a.next_poll = now + POLL;
            log::debug!("teleport wait: waiting for {} (cap {:?})", a.region, a.cap);
        }
    }

    /// Ends the wait, whatever its phase.
    pub fn stop(&mut self, why: Stop) {
        if let Some(a) = self.active.take() {
            let phase = if why == Stop::Arrived { Phase::Done } else { Phase::Cancelled };
            log::debug!("teleport wait: {} {:?} → {phase:?} ({why:?})", a.region, a.phase);
        }
        // the last request is over with its teleport or its session
        if matches!(why, Stop::Arrived | Stop::SessionLost) {
            self.last = None;
        }
    }

    /// The clock: a map request when due, and our teleport once the map
    /// shows room.
    pub fn tick(&mut self, now: Instant) {
        let Some(a) = self.active.as_mut() else {
            return;
        };
        match a.phase {
            Phase::Teleporting => {
                let since = a.in_flight_since.unwrap_or(a.last_failure);
                if now.duration_since(since) >= IN_FLIGHT_TIMEOUT {
                    log::debug!("teleport wait: {} teleport gave no answer, watching again", a.region);
                    a.phase = Phase::Waiting;
                    a.own_send_pending = false;
                    a.in_flight_since = None;
                    a.last_failure = now;
                }
            }
            Phase::Waiting => {}
            _ => return,
        }
        if a.phase != Phase::Waiting {
            return;
        }
        if now >= a.next_poll {
            self.out.push(map_request(a.grid));
            a.next_poll = now + POLL;
        }
        while a.attempts.front().is_some_and(|t| now.duration_since(*t) >= ATTEMPT_WINDOW) {
            a.attempts.pop_front();
        }
        let room = match (a.cap, a.count) {
            (Some(cap), Some((count, at))) => cap >= 1 && count < cap && at > a.last_failure,
            _ => false,
        };
        if room && a.attempts.len() < MAX_ATTEMPTS_PER_MINUTE {
            log::debug!(
                "teleport wait: {} shows {:?} of {:?}: teleporting (attempt {})",
                a.region,
                a.count.map(|c| c.0),
                a.cap,
                a.attempts.len() + 1
            );
            a.phase = Phase::Teleporting;
            a.attempts.push_back(now);
            a.own_send_pending = true;
            a.in_flight_since = Some(now);
            self.out.push(a.command.clone());
        }
    }

    pub fn status(&self, now: Instant) -> Option<Status> {
        self.active.as_ref().map(|a| Status {
            phase: a.phase,
            region: a.region.clone(),
            waited: a.started.map_or(Duration::ZERO, |s| now.duration_since(s)),
            count: a.count.map(|c| c.0),
            cap: a.cap,
        })
    }
}

impl World {
    /// The grid position of a teleport's destination, when the request
    /// names it (a location, or home from the login response).
    pub fn teleport_wait_grid(&self, command: &NetCommand) -> Option<(u16, u16)> {
        match command {
            NetCommand::TeleportTo { handle, .. } => Some(grid_of(*handle)),
            NetCommand::TeleportHome => {
                let (x, y, _) = self.map.home?;
                match self.map.sim_at_global(x, y) {
                    Some(((gx, gy), _)) => Some((gx as u16, gy as u16)),
                    None => Some(((x / 256.0) as u16, (y / 256.0) as u16)),
                }
            }
            _ => None,
        }
    }

    /// The name the card gives the region: the simulator's, else the map's.
    fn teleport_wait_region_name(&self, region: &str) -> String {
        if !region.is_empty() {
            return region.to_owned();
        }
        self.teleport_wait
            .watched()
            .and_then(|(x, y)| self.map.sims.at(x as u32, y as u32).map(|(_, s)| s.name.clone()))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| aurora_i18n::tr!("world-teleport-wait-the-region").into())
    }

    /// A TeleportFailed, before the usual notice: true when the wait takes
    /// it (its card instead of the notice).
    pub(super) fn teleport_wait_failed(&mut self, code: Option<&str>, reason: &str, region: &str) -> bool {
        let full = is_region_full(code, reason);
        let name = self.teleport_wait_region_name(region);
        match self.teleport_wait.failed(full, &name, Instant::now()) {
            Failed::NotOurs => false,
            Failed::Prompt => {
                log::info!("teleport: {name} is full, offering to wait");
                self.teleport_wait.notification = self.notifications.push(
                    notifications::Kind::Teleport,
                    aurora_i18n::tr!("world-teleport-wait-title"),
                    aurora_i18n::tr!("world-teleport-wait-full", region = name),
                    notifications::Data::TeleportWait { waiting: false },
                );
                true
            }
            Failed::StillFull => {
                self.teleport_wait_refresh(true);
                true
            }
            Failed::Ended => {
                self.teleport_wait_close();
                false
            }
        }
    }

    /// The card's answer: Wait, or anything else ends the wait.
    pub(super) fn answer_teleport_wait(&mut self, id: u64, wait: bool) {
        if wait && self.teleport_wait.phase() == Phase::Prompting {
            self.teleport_wait.accept(Instant::now());
            if let Some(n) = self.notifications.list.iter_mut().find(|n| n.id == id) {
                n.data = notifications::Data::TeleportWait { waiting: true };
            }
            self.teleport_wait_refresh(true);
            return;
        }
        self.notifications
            .respond(id, notifications::Response::Decline, |_| Uuid::nil(), Uuid::nil());
        self.teleport_wait.notification = 0;
        self.teleport_wait.stop(Stop::Cancelled);
    }

    /// Ends the wait for `why` and takes its card away.
    pub fn teleport_wait_stop(&mut self, why: Stop) {
        if self.teleport_wait.is_active() {
            self.teleport_wait.stop(why);
            self.teleport_wait_close();
        } else {
            self.teleport_wait.stop(why);
        }
    }

    fn teleport_wait_close(&mut self) {
        let id = std::mem::take(&mut self.teleport_wait.notification);
        if id != 0 {
            self.notifications.list.retain(|n| n.id != id);
        }
    }

    /// A teleport leaves (the app's send path, every request).
    pub fn teleport_wait_sent(&mut self, command: &NetCommand, actor: Uuid) {
        let was_active = self.teleport_wait.is_active();
        let grid = self.teleport_wait_grid(command);
        let ours = self.teleport_wait.sent(command, actor, grid, Instant::now());
        if was_active && !ours {
            self.teleport_wait_close();
        }
    }

    /// The frame's clock: the card's line, and what to send.
    pub fn teleport_wait_tick(&mut self) -> Vec<NetCommand> {
        if self.teleport_wait.is_active() {
            self.teleport_wait.tick(Instant::now());
            self.teleport_wait_refresh(false);
        }
        self.teleport_wait.take_commands()
    }

    /// The waiting card's text: "Waiting to teleport to", the time waited and
    /// the last count. Written again when a second passes, or now.
    fn teleport_wait_refresh(&mut self, force: bool) {
        let id = self.teleport_wait.notification;
        let Some(s) = self.teleport_wait.status(Instant::now()).filter(|s| s.phase != Phase::Prompting) else {
            return;
        };
        if id == 0 {
            return;
        }
        let shown = (s.waited.as_secs(), s.phase, s.count, s.cap);
        if !force && self.teleport_wait_shown == Some(shown) {
            return;
        }
        self.teleport_wait_shown = Some(shown);
        let count = match (s.count, s.cap, s.phase) {
            (_, _, Phase::Teleporting) => String::from(aurora_i18n::tr!("world-teleport-wait-teleporting")),
            (Some(count), Some(cap), _) => aurora_i18n::tr!("world-teleport-wait-count", count = count, cap = cap),
            _ => String::from(aurora_i18n::tr!("world-teleport-wait-checking")),
        };
        let body = format!(
            "{}\n{}\n{count}",
            aurora_i18n::tr!("world-teleport-wait-waiting", region = s.region),
            aurora_i18n::tr!("world-teleport-wait-waited", time = format_waited(s.waited)),
        );
        self.notifications.update_body(id, body);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    const GRID: (u16, u16) = (1000, 1001);

    fn to() -> NetCommand {
        NetCommand::TeleportTo {
            handle: ((1000u64 * 256) << 32) | (1001 * 256),
            position: Vec3::new(128.0, 64.0, 30.0),
            look_at: Vec3::X,
        }
    }

    /// A wait whose region was full at `cap` avatars, Wait pressed at `t0`.
    fn waiting(cap: u8, t0: Instant) -> TeleportWait {
        let mut w = TeleportWait::default();
        assert!(!w.sent(&to(), Uuid::nil(), Some(GRID), t0));
        w.map_count(GRID, cap, t0);
        assert_eq!(w.failed(true, "Busy", t0), Failed::Prompt);
        w.accept(t0);
        assert_eq!(w.phase(), Phase::Waiting);
        w
    }

    fn teleports(w: &mut TeleportWait) -> usize {
        w.take_commands()
            .iter()
            .filter(|c| matches!(c, NetCommand::TeleportTo { .. }))
            .count()
    }

    /// The teleport the wait hands out (a map request may leave with it).
    fn take_teleport(w: &mut TeleportWait) -> Option<NetCommand> {
        w.take_commands().into_iter().find(|c| matches!(c, NetCommand::TeleportTo { .. }))
    }

    fn sec(t: Instant, s: u64) -> Instant {
        t + Duration::from_secs(s)
    }

    #[test]
    fn the_full_codes_and_only_they_offer_to_wait() {
        assert!(is_region_full(Some("FullRegionTryAgain"), "anything"));
        assert!(is_region_full(Some("FullRegionCantEnter"), ""));
        // a structured code that is something else decides
        assert!(!is_region_full(Some("NoEnterRegionMaybeFull"), "region is full"));
        assert!(!is_region_full(Some("noaccess_tport"), "Sorry, you do not have access"));
        assert!(!is_region_full(Some("RegionEntryAccessBlocked"), ""));
        // without one, the reason's text
        let text = "Teleport can not be completed because the region is full.";
        assert!(is_region_full(Some(text), text));
        assert!(is_region_full(None, "The region is currently full"));
        for other in [
            "You have been banned from this region.",
            "blocked_tport",
            "timeout_tport",
            "The parcel is full.",
            "It may be full or restarting soon.",
            "",
        ] {
            assert!(!is_region_full(Some(other), other), "{other}");
        }
    }

    #[test]
    fn the_time_waited_reads_minutes_then_hours() {
        assert_eq!(format_waited(Duration::from_secs(1)), "00:01");
        assert_eq!(format_waited(Duration::from_secs(59 * 60 + 59)), "59:59");
        assert_eq!(format_waited(Duration::from_secs(3600)), "1:00:00");
        assert_eq!(format_waited(Duration::from_secs(3600 * 2 + 61)), "2:01:01");
    }

    #[test]
    fn the_cap_is_the_count_when_full_or_the_next_one() {
        let t0 = Instant::now();
        let w = waiting(40, t0);
        assert_eq!(w.status(t0).unwrap().cap, Some(40));

        // no count yet: one asked at once, and the answer is the cap
        let mut w = TeleportWait::default();
        w.sent(&to(), Uuid::nil(), Some(GRID), t0);
        assert_eq!(w.failed(true, "Busy", t0), Failed::Prompt);
        assert!(matches!(
            w.take_commands()[..],
            [NetCommand::MapBlockRequest {
                min_x: 1000,
                min_y: 1001,
                ..
            }]
        ));
        assert_eq!(w.status(t0).unwrap().cap, None);
        w.map_count(GRID, 38, sec(t0, 1));
        assert_eq!(w.status(t0).unwrap().cap, Some(38));
        // a stale count is asked again
        let mut w = TeleportWait::default();
        w.sent(&to(), Uuid::nil(), Some(GRID), t0);
        w.map_count(GRID, 40, t0);
        w.failed(true, "Busy", sec(t0, 60));
        assert_eq!(w.status(t0).unwrap().cap, None);
        // another region's count is not ours
        w.map_count((1, 1), 3, sec(t0, 61));
        assert_eq!(w.status(t0).unwrap().cap, None);
    }

    #[test]
    fn it_teleports_once_the_map_shows_room_below_the_cap() {
        let t0 = Instant::now();
        let mut w = waiting(40, t0);
        // a map request every 20 s, no teleport while full
        w.tick(sec(t0, 20));
        assert!(matches!(w.take_commands()[..], [NetCommand::MapBlockRequest { .. }]));
        w.map_count(GRID, 40, sec(t0, 21));
        w.tick(sec(t0, 22));
        assert_eq!(teleports(&mut w), 0);
        // cap - 1: one teleport, the same request
        w.map_count(GRID, 39, sec(t0, 41));
        w.tick(sec(t0, 41));
        let out = take_teleport(&mut w).expect("a teleport");
        assert!(matches!(out, NetCommand::TeleportTo { position, .. } if position.x == 128.0));
        assert_eq!(w.phase(), Phase::Teleporting);
        assert!(w.sent(&out, Uuid::nil(), Some(GRID), sec(t0, 41)));
        // one at a time
        w.map_count(GRID, 30, sec(t0, 45));
        w.tick(sec(t0, 45));
        assert_eq!(teleports(&mut w), 0);
        w.stop(Stop::Arrived);
        assert_eq!(w.phase(), Phase::Idle);
    }

    #[test]
    fn a_cap_of_zero_never_teleports() {
        // a map that leaves Agents empty
        let t0 = Instant::now();
        let mut w = waiting(0, t0);
        for s in (20..600).step_by(20) {
            w.map_count(GRID, 0, sec(t0, s));
            w.tick(sec(t0, s));
            assert_eq!(teleports(&mut w), 0);
        }
    }

    #[test]
    fn still_full_learns_again_and_keeps_the_clock() {
        let t0 = Instant::now();
        let mut w = waiting(40, t0);
        w.map_count(GRID, 39, sec(t0, 70));
        w.tick(sec(t0, 70));
        let out = take_teleport(&mut w).expect("a teleport");
        w.sent(&out, Uuid::nil(), Some(GRID), sec(t0, 70));
        assert_eq!(w.failed(true, "Busy", sec(t0, 75)), Failed::StillFull);
        // full at 39: the cap follows, and 39 is no room any more
        let s = w.status(sec(t0, 75)).unwrap();
        assert_eq!((s.phase, s.cap, s.waited), (Phase::Waiting, Some(39), Duration::from_secs(75)));
        w.map_count(GRID, 39, sec(t0, 90));
        w.tick(sec(t0, 90));
        assert_eq!(teleports(&mut w), 0);
        // the count that sent the teleport does not send another
        let mut w = waiting(40, t0);
        w.map_count(GRID, 30, sec(t0, 70));
        w.tick(sec(t0, 70));
        let out = take_teleport(&mut w).expect("a teleport");
        w.sent(&out, Uuid::nil(), Some(GRID), sec(t0, 70));
        w.failed(true, "Busy", sec(t0, 75));
        w.tick(sec(t0, 76));
        assert_eq!(teleports(&mut w), 0);
    }

    #[test]
    fn two_teleports_a_minute_at_most_the_refused_one_included() {
        let t0 = Instant::now();
        let mut w = waiting(40, t0);
        // the refused teleport left at t0
        let mut sent = vec![0u64];
        for s in 1..=300u64 {
            let now = sec(t0, s);
            // the map always shows room, fresh, under whatever cap it learned
            let cap = w.status(now).and_then(|st| st.cap).unwrap_or(40);
            w.map_count(GRID, cap.saturating_sub(1), now);
            w.tick(now);
            if let Some(c) = take_teleport(&mut w) {
                sent.push(s);
                assert!(w.sent(&c, Uuid::nil(), Some(GRID), now));
                // and the region refuses it at once
                assert_eq!(w.failed(true, "Busy", now), Failed::StillFull);
            }
        }
        for s in &sent {
            let in_minute = sent.iter().filter(|t| **t + 60 > *s && *t <= s).count();
            assert!(in_minute <= MAX_ATTEMPTS_PER_MINUTE, "at {s}s: {sent:?}");
        }
        // the limit, not the map, held them back: a pair a minute
        assert!(sent.len() >= 8, "{sent:?}");
    }

    #[test]
    fn cancel_disconnect_and_a_manual_teleport_end_it() {
        let t0 = Instant::now();
        let mut w = waiting(40, t0);
        w.stop(Stop::Cancelled);
        assert_eq!(w.phase(), Phase::Idle);
        w.tick(sec(t0, 60));
        assert!(w.take_commands().is_empty());

        let mut w = waiting(40, t0);
        w.stop(Stop::SessionLost);
        assert_eq!(w.phase(), Phase::Idle);

        // the prompt itself can be cancelled
        let mut w = TeleportWait::default();
        w.sent(&to(), Uuid::nil(), Some(GRID), t0);
        w.failed(true, "Busy", t0);
        w.stop(Stop::Cancelled);
        assert_eq!(w.phase(), Phase::Idle);

        // another teleport takes over, and becomes the one to remember
        let mut w = waiting(40, t0);
        let other = NetCommand::TeleportTo {
            handle: (256u64 << 32) | 256,
            position: Vec3::ZERO,
            look_at: Vec3::X,
        };
        assert!(!w.sent(&other, Uuid::nil(), Some((1, 1)), sec(t0, 5)));
        assert_eq!(w.phase(), Phase::Idle);
        assert_eq!(w.failed(true, "Other", sec(t0, 6)), Failed::Prompt);
        assert_eq!(w.watched(), Some((1, 1)));
    }

    #[test]
    fn a_failure_that_is_not_full_ends_it() {
        let t0 = Instant::now();
        let mut w = waiting(40, t0);
        w.map_count(GRID, 39, sec(t0, 70));
        w.tick(sec(t0, 70));
        let out = take_teleport(&mut w).expect("a teleport");
        w.sent(&out, Uuid::nil(), Some(GRID), sec(t0, 70));
        assert_eq!(w.failed(false, "Busy", sec(t0, 72)), Failed::Ended);
        assert_eq!(w.phase(), Phase::Idle);
        // and a failure while only watching is not ours
        let mut w = waiting(40, t0);
        assert_eq!(w.failed(true, "Busy", sec(t0, 5)), Failed::NotOurs);
        assert_eq!(w.phase(), Phase::Waiting);
    }

    #[test]
    fn only_the_residents_own_requests_can_wait() {
        let t0 = Instant::now();
        let lure = NetCommand::AcceptLure {
            lure_id: Uuid::nil(),
            godlike: false,
        };
        for (command, actor, grid) in [
            (lure, Uuid::nil(), Some(GRID)),
            (to(), Uuid::from_u128(7), Some(GRID)),
            (to(), Uuid::nil(), None),
        ] {
            let mut w = TeleportWait::default();
            w.sent(&command, actor, grid, t0);
            assert_eq!(w.failed(true, "Busy", t0), Failed::NotOurs);
        }
        // and a failure that is not full offers nothing
        let mut w = TeleportWait::default();
        w.sent(&to(), Uuid::nil(), Some(GRID), t0);
        assert_eq!(w.failed(false, "Banned", t0), Failed::NotOurs);
        assert_eq!(w.failed(true, "Busy", t0), Failed::NotOurs);
    }

    #[test]
    fn a_teleport_without_an_answer_gives_the_turn_back() {
        let t0 = Instant::now();
        let mut w = waiting(40, t0);
        w.map_count(GRID, 39, sec(t0, 70));
        w.tick(sec(t0, 70));
        w.take_commands();
        // RLVa refused it before it left: never sent, never answered
        w.tick(sec(t0, 70 + 89));
        assert_eq!(w.phase(), Phase::Teleporting);
        w.tick(sec(t0, 70 + 90));
        assert_eq!(w.phase(), Phase::Waiting);
        // and a later send is a takeover, not ours
        assert!(!w.sent(&to(), Uuid::nil(), Some(GRID), sec(t0, 200)));
    }

    /// The card through the world: offered instead of the failure notice,
    /// on screen until answered in both phases, gone when another teleport
    /// takes over.
    #[test]
    fn the_card_stays_out_while_it_asks_and_while_it_waits() {
        let mut w = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        w.teleport_wait_sent(&to(), Uuid::nil());
        w.apply(aurora_net::NetEvent::TeleportFailed {
            reason: "The region you are attempting to enter is currently full.".into(),
            code: Some(FULL_CODES[0].into()),
            region: "Busy".into(),
        });
        assert!(w.tp_failure.is_none(), "no failure popup");
        let card = |w: &World| {
            w.notifications
                .list
                .iter()
                .find(|n| matches!(n.data, notifications::Data::TeleportWait { .. }))
                .map(|n| (n.id, n.data.clone(), n.stays_until_answered(), n.body.clone()))
        };
        let (id, data, pinned, _) = card(&w).expect("the wait card");
        assert!(matches!(data, notifications::Data::TeleportWait { waiting: false }));
        assert!(pinned);
        w.respond_notification(id, notifications::Response::Accept);
        let (_, data, pinned, body) = card(&w).expect("the card stays");
        assert!(matches!(data, notifications::Data::TeleportWait { waiting: true }));
        assert!(pinned);
        assert!(body.contains("Busy"), "{body}");
        assert_eq!(w.teleport_wait.phase(), Phase::Waiting);
        // a teleport of the resident's own
        w.teleport_wait_sent(&NetCommand::TeleportHome, Uuid::nil());
        assert!(card(&w).is_none());
        assert_eq!(w.teleport_wait.phase(), Phase::Idle);
    }

    #[test]
    fn grid_of_reads_the_handle() {
        assert_eq!(grid_of(((1000u64 * 256) << 32) | (1001 * 256)), GRID);
    }
}
