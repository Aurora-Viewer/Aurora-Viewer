// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llagent.cpp, newview/llagent.h, newview/llstartup.cpp,
//   newview/llstartup.h, newview/llviewerdisplay.cpp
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

//! Progressive draw distance: after the login and after a teleport to
//! another region, the draw distance starts at 32 m and doubles every few
//! seconds back up to the user's, so that the region sends the nearby
//! objects first (Preferences › Graphics).
//!
//! Port of the draw distance stepping of Firestorm, after Henri
//! Beauchamp's SpeedRez: LLAgent::teleportCore and LLStartUp (the start),
//! display() in llviewerdisplay.cpp (the steps), settings
//! FSRenderFarClipStepping (off) and FSRenderFarClipSteppingInterval (20 s,
//! 5 to 30), originally LGPL 2.1.
//!
//! As there, the stepped value is the draw distance itself, so everything
//! that reads it follows: what is drawn, picking, and the far distance sent
//! to the region in each AgentUpdate. A change of the draw distance by the
//! user during the steps ends them and keeps that value.
//!
//! Differences: the user's value is never lost. The settings file always
//! holds it (`Settings::to_saved`), where Firestorm writes the
//! stepped value to RenderFarClip and keeps the user's aside in
//! FSSavedRenderFarClip until the steps end. Turning the option off during
//! the steps gives the user's value back at once. The steps follow the
//! load, where Firestorm only uses its timer ([`tick`]): the
//! distance doubles every 2 s while the arrival is quiet and the frames are
//! fast, keeps Firestorm's pace (the interval) with one of the two busy, and
//! the floor pace ([`FLOOR_INTERVALS`]) with both busy, and a frame that
//! stays heavy steps it back one level. The point is to spare the GPU the
//! burst of a whole crowd arriving at once after a teleport (the shadow maps
//! of a busy region drawn in one frame). As in Firestorm, the steps
//! end once they reach the user's distance; they also end there when a
//! heavy run follows their third step back ([`STEP_BACKS_MAX`]): what
//! happens after the arrival is Autotune's, which the steps pause while
//! they last.

use crate::settings::Settings;
use std::time::{Duration, Instant};

/// RenderFarClip set at the start of the steps (gLastDrawDistanceStep).
pub const FIRST_STEP: f32 = 32.0;

/// Geometry and textures still arriving. Above this the arrival is busy.
pub const WAITING_LIMIT: u32 = 48;

/// A finished frame at or under this, in milliseconds, is fast.
pub const GPU_OK_MS: f32 = 33.0;

/// The shadow-depth pass at or under this, in milliseconds, is fast.
pub const SHADOW_OK_MS: f32 = 16.0;

/// A frame slower than this, in milliseconds, is heavy: no growth, and the
/// distance steps back if it lasts.
pub const GPU_HEAVY_MS: f32 = 80.0;

/// A shadow-depth pass slower than this, in milliseconds, is heavy.
pub const SHADOW_HEAVY_MS: f32 = 40.0;

/// How long a heavy frame must last before the distance steps back.
pub const HEAVY_HOLD: Duration = Duration::from_millis(500);

/// The shortest time between two changes: with the arrival quiet and the
/// frames fast, 32 m reach 256 m in about 6 s.
pub const MIN_GAP: Duration = Duration::from_secs(2);

/// The floor pace, in intervals: with the arrival and the frames both busy,
/// or a heavy frame at 32 m (where nothing steps back), the distance still
/// doubles every this many intervals, so that it always reaches the user's
/// unless a step back is pending. With the 20 s default: 40 s a step, 32 m
/// to 256 m in 2 minutes at worst, twice Firestorm's fixed 60 s;
/// one interval would be Firestorm's pace itself, leaving a busy arrival
/// nothing to spare.
pub const FLOOR_INTERVALS: u32 = 2;

/// After a step back, the distance that was too heavy is not tried again
/// for this long (no up and down every few seconds). Each new step back
/// from that same distance doubles it.
pub const CEILING_HOLD: Duration = Duration::from_secs(60);

/// The steps step back at most this many times in a stay; a heavy run
/// after that ends them at the user's distance, where Autotune, paused
/// while they climb, takes over (maintainer review of 2026-11-29). Three:
/// a burst of objects on arrival can be heavy once or twice on the way,
/// and three step backs from one distance already spend seven minutes on
/// it (60 + 120 + 240 s of [`CEILING_HOLD`] doubling) — a place still
/// heavy after that is heavy for good, which is Autotune's to tune, not
/// the climb's to wait out with Autotune paused.
pub const STEP_BACKS_MAX: u32 = 3;

/// What the last finished frame was doing. Absent GPU times count as fast:
/// the first frames and a device without timestamps follow the arrival queue
/// alone. The times of a frame with no new measure, or of a photo being
/// drawn, are the world's last ones ([`Readback`]): they still pace the
/// growth, but neither start nor end a heavy run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Load {
    /// Textures fetching, decoding or waiting to upload, plus geometry not
    /// built yet.
    pub waiting: u32,
    pub gpu_ms: Option<f32>,
    pub shadow_ms: Option<f32>,
    /// The times are a new measure of the current step, not the last ones
    /// again.
    pub fresh: bool,
    /// The card gives times, but none of this place yet (just arrived): not
    /// known to be fast, so the steps keep the interval's pace.
    pub unknown: bool,
    /// A new measure that does not follow the one before: a photo's frames,
    /// or a stretch without measures, came between. Two heavy ones apart are
    /// not a heavy run.
    pub apart: bool,
}

impl Load {
    fn slower_than(&self, gpu: f32, shadow: f32) -> bool {
        self.gpu_ms.is_some_and(|ms| ms > gpu) || self.shadow_ms.is_some_and(|ms| ms > shadow)
    }

    fn measured(&self) -> bool {
        self.fresh && (self.gpu_ms.is_some() || self.shadow_ms.is_some())
    }

    fn arrival_quiet(&self) -> bool {
        self.waiting <= WAITING_LIMIT
    }

    fn fast(&self) -> bool {
        !self.unknown && !self.slower_than(GPU_OK_MS, SHADOW_OK_MS)
    }

    fn heavy(&self) -> bool {
        self.slower_than(GPU_HEAVY_MS, SHADOW_HEAVY_MS)
    }
}

/// The renderer's last GPU measure (`aurora_render::RenderStats`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measure {
    /// Which measure it is (`gpu_read`; 0: none yet).
    pub read: u64,
    /// The timer that counted `read` (`gpu_timer`): a headset's eye and the
    /// window count apart.
    pub timer: u64,
    /// When this frame asks.
    pub at: Instant,
    /// The device has GPU timers (`gpu_timed`; false too in statistics left
    /// empty).
    pub timed: bool,
    pub gpu_ms: Option<f32>,
    pub shadow_ms: Option<f32>,
    /// A photo's or a capture's frame, not the view's.
    pub photo: bool,
    /// The last measure that was one (`gpu_photo_read`), read back together
    /// with this one and not told, perhaps.
    pub photo_read: u64,
}

/// The measures that may still come of frames sent before an arrival: three
/// waiting to be read back, one with the render thread, and one read but not
/// told yet.
const READS_IN_FLIGHT: u64 = 5;

/// More frames than this without a new measure, and longer than a slow GPU
/// takes: the measures stopped for a while.
const UNHEARD_FRAMES: u32 = 10;

/// The renderer's measures, as the steps follow them. The renderer gives its
/// last one again each frame until a new one comes back from the GPU: a
/// heavy frame seen again is not a heavy run. Its number tells a new one,
/// which may take exactly as long as the last.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Readback {
    last: u64,
    /// The measures up to this one are of the place left.
    left: u64,
    /// The arrival came with a frame that told no measure (the GPU still
    /// busy): the next one told is of the place left, and gives `left`.
    adrift: bool,
    /// The measures up to this one are of the distance before the last step
    /// ([`Readback::stepped`]).
    before_step: u64,
    /// The last measure of the world's own frames.
    world: (Option<f32>, Option<f32>),
    /// Waiting for the first measure of the place arrived at.
    waiting: bool,
    /// The device has GPU timers. Without them there is no measure to wait
    /// for: the arrival queue alone paces the steps.
    timed: bool,
    /// The timer `last`, `left` and `before_step` count on (0: not known).
    timer: u64,
    /// When the last fresh measure came, and the frames without one since.
    heard: Option<Instant>,
    unheard: u32,
    /// The next fresh measure does not follow the last one.
    apart: bool,
}

impl Readback {
    /// An arrival: the times of the place left say nothing of this one, nor
    /// do those of its frames that are still to come back. `read` is the
    /// renderer's last measure (0: none known), counted by `timer`: the login
    /// screen's frames count too, and the steps have not followed those.
    pub fn arrived(&mut self, read: u64, timer: u64) {
        if read != 0 {
            if timer != self.timer {
                // (it counted another timer's measures)
                self.before_step = 0;
            }
            (self.last, self.timer) = (read, timer);
        }
        self.adrift = read == 0;
        self.left = self.last + READS_IN_FLIGHT;
        self.world = (None, None);
        self.waiting = true;
    }

    /// A new renderer (after a lost card, or a VR runtime that closed): it
    /// counts its measures from 1, each of them of this place. `timed`: its
    /// card has timers, known before its first frame, so that the steps wait
    /// for its first measure, or do not.
    pub fn renderer_replaced(&mut self, timed: bool) {
        *self = Readback {
            waiting: true,
            timed,
            ..Readback::default()
        };
    }

    /// The draw distance took another step: the measures still to come back
    /// of frames drawn at the last one pace the growth, but say nothing of a
    /// heavy run at this one.
    pub fn stepped(&mut self) {
        self.before_step = self.last + READS_IN_FLIGHT;
    }

    /// The [`Load`] of this frame. Its GPU times are not `fresh` when they
    /// are the last ones again, or a photo's (its frames, drawn larger and
    /// at the photo's quality, are not the world's load): the
    /// world's last times then stand, so that a slow scene is not taken for
    /// a fast one between two measures.
    pub fn load(&mut self, waiting: u32, m: Measure) -> Load {
        self.timed |= m.timed;
        if self.adrift && m.read != 0 {
            self.adrift = false;
            self.last = m.read;
            self.left = m.read + READS_IN_FLIGHT;
        }
        // another timer's measure (the headset's, put on or skipping a frame,
        // or the window's), whatever its number: its next ones may be of
        // frames from before, as after an arrival, and the times of the other
        // say nothing of it
        if m.read != 0 && m.timer != self.timer {
            if self.timer != 0 {
                self.last = m.read;
                self.left = m.read + READS_IN_FLIGHT;
                self.before_step = 0;
                self.world = (None, None);
                self.waiting = true;
                self.apart = true;
            }
            self.timer = m.timer;
        }
        // (0: nothing measured yet, or statistics left empty while the
        // renderer catches up, which say nothing)
        let new = m.read != 0 && m.read != self.last;
        self.apart |= new && (m.photo || m.photo_read > self.last);
        if new {
            self.last = m.read;
        }
        let new = new && m.read > self.left;
        let fresh = new && !m.photo && (m.gpu_ms.is_some() || m.shadow_ms.is_some());
        if fresh {
            // a frame's measure follows the last within the frames in flight,
            // and a slow GPU takes a few of its frames for that
            let slow = m.gpu_ms.unwrap_or(0.0).max(self.world.0.unwrap_or(0.0)).clamp(0.0, 10_000.0);
            let quick = HEAVY_HOLD + Duration::from_secs_f32(slow * 4.0 / 1000.0);
            let late = |heard: Instant| m.at.saturating_duration_since(heard) > quick;
            self.apart |= self.unheard > UNHEARD_FRAMES && self.heard.is_some_and(late);
            (self.heard, self.unheard) = (Some(m.at), 0);
            self.world = (m.gpu_ms, m.shadow_ms);
            self.waiting = false;
        } else {
            self.unheard = self.unheard.saturating_add(1);
        }
        Load {
            apart: fresh && std::mem::take(&mut self.apart),
            waiting,
            gpu_ms: self.world.0,
            shadow_ms: self.world.1,
            fresh: fresh && m.read > self.before_step,
            unknown: self.waiting && self.timed,
        }
    }
}

/// A distance found too heavy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ceiling {
    /// The draw distance the step back left.
    pub level: f32,
    /// Not tried again before this.
    pub until: Instant,
    /// How long it waited this time; doubled by the next step back from
    /// the same level.
    pub hold: Duration,
}

/// The steps under way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stepping {
    /// The user's draw distance, given back at the end (it plays
    /// FSSavedRenderFarClip's role).
    pub user: f32,
    /// The draw distance of the current step.
    pub step: f32,
    /// The last change of the draw distance, or the arrival
    /// (gTeleportArrivalTimer).
    pub changed: Instant,
    /// When the current heavy run began. Cleared by a measured frame that
    /// is not heavy, or after the floor pace with no second heavy measure.
    pub heavy_since: Option<Instant>,
    /// Since when the heavy measures only come apart (`Load::apart`), no two
    /// of them in a row and none that is not heavy between.
    pub apart_since: Option<Instant>,
    /// The distances found too heavy, each with its own wait: a step back
    /// from another one does not shorten it. One place per step back.
    pub ceilings: [Option<Ceiling>; STEP_BACKS_MAX as usize],
    /// The step backs so far ([`STEP_BACKS_MAX`]).
    pub step_backs: u32,
}

impl Stepping {
    /// A new renderer (`Readback::renderer_replaced`): the frames it draws
    /// make a heavy run of their own, or none. The distances found too heavy
    /// stay: the place is the same.
    pub fn renderer_replaced(&mut self) {
        self.heavy_since = None;
        self.apart_since = None;
    }

    /// An arrival, a border crossed on the way included: the gaps count from
    /// it (gTeleportArrivalTimer.reset in process_agent_movement_complete),
    /// and what the place left made heavy says nothing of this one.
    pub fn arrived(&mut self, now: Instant) {
        self.changed = now;
        self.heavy_since = None;
        self.apart_since = None;
        self.ceilings = Default::default();
        self.step_backs = 0;
    }

    /// The wait of a distance found too heavy.
    pub fn ceiling(&self, level: f32) -> Option<Ceiling> {
        self.ceilings.iter().flatten().find(|c| c.level == level).copied()
    }

    /// Makes the current step wait, twice as long as the last time.
    fn hold_step(&mut self, now: Instant) {
        let level = self.step;
        let hold = self.ceiling(level).map_or(CEILING_HOLD, |c| c.hold * 2);
        let place = self.ceilings.iter_mut().find(|c| c.is_none_or(|c| c.level == level));
        // (never full: no more levels than step backs)
        if let Some(place) = place {
            *place = Some(Ceiling {
                level,
                until: now + hold,
                hold,
            });
        }
    }
}

/// Starts the steps (or starts them over, keeping the user's value of steps
/// under way): the draw distance becomes 32 m, or stays lower. A draw
/// distance that is not the current step was just set by the user (the
/// slider in the frame of a teleport): it is theirs.
pub fn start(current: Option<Stepping>, draw_distance: f32, now: Instant) -> (Stepping, f32) {
    let user = match current {
        Some(s) if draw_distance == s.step => s.user,
        _ => draw_distance,
    };
    let step = FIRST_STEP.min(user);
    (
        Stepping {
            user,
            step,
            changed: now,
            heavy_since: None,
            apart_since: None,
            ceilings: Default::default(),
            step_backs: 0,
        },
        step,
    )
}

/// The login's first arrival, or a teleport to another region finished:
/// starts the steps in `s` when the option is on. Not under the photo
/// quality, which holds the draw distance itself: a step written under it
/// would become the user's value when the photo ends.
/// Nor when the photo ends: the region has been sending all that the photo's
/// distance reaches since the arrival, and steps from 32 m would only hide a
/// place already there.
pub fn begin(s: &mut Settings, now: Instant) -> Option<Stepping> {
    if !s.draw_distance_stepping || s.photo_held.is_some() {
        return None;
    }
    let (steps, value) = start(s.draw_stepping, s.draw_distance, now);
    s.draw_stepping = Some(steps);
    s.draw_distance = value;
    Some(steps)
}

/// What a frame of the steps does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tick {
    /// Nothing changes.
    Wait,
    /// The watch changed; the draw distance did not.
    Hold(Stepping),
    /// The draw distance takes this value; the steps go on.
    Step(Stepping, f32),
    /// The steps end; the draw distance takes this value (the user's, or
    /// the one the user just set).
    End(f32),
}

/// One frame of the steps, driven by the load rather than by a timer:
/// - the user changed the draw distance (`draw_distance` is not the step):
///   the steps end and keep it; the option turned off: the user's value;
/// - the step is the user's distance (a draw distance of 32 m or less at
///   the start): the steps end, as display() does once RenderFarClip
///   reaches gSavedDrawDistance;
/// - nothing while teleporting (`TELEPORT_NONE` in Firestorm);
/// - a frame heavy for [`HEAVY_HOLD`] halves the distance (not under 32 m),
///   and that distance waits [`CEILING_HOLD`] before it is tried again,
///   twice as long after each new step back from it; once the steps have
///   stepped back [`STEP_BACKS_MAX`] times, a heavy run ends them at the
///   user's distance instead, for Autotune;
/// - the distance doubles, up to the user's, at most every [`MIN_GAP`] while
///   the arrival is quiet and the frames are fast; with one of the two busy
///   (objects still arriving, or a slow but not heavy frame), at most every
///   `interval` (FSRenderFarClipSteppingInterval, Firestorm's fixed
///   pace); with both busy, or a heavy frame at 32 m, at the floor pace
///   ([`FLOOR_INTERVALS`]); not at all while a heavy run may step back,
///   which it no longer does once the floor pace has gone by with no new
///   measure to tell (the steps must end, Autotune waits for them);
///   the step that reaches the user's distance ends the steps.
pub fn tick(mut s: Stepping, draw_distance: f32, enabled: bool, teleporting: bool, load: Load, interval: Duration, now: Instant) -> Tick {
    if draw_distance != s.step {
        return Tick::End(draw_distance);
    }
    if !enabled || s.step >= s.user {
        return Tick::End(s.user);
    }
    if teleporting {
        return Tick::Wait;
    }
    let heavy = load.heavy();
    if heavy && load.fresh && s.step > FIRST_STEP {
        // two heavy moments apart are not one that lasts: each starts the run
        // again. Measures that never come but apart must not hold the steps
        // for ever: heavy all through the floor pace, they count as a run.
        let (since, apart_since) = if load.apart {
            (now, s.apart_since.or(s.heavy_since).or(Some(now)))
        } else {
            (s.heavy_since.unwrap_or(now), None)
        };
        let floor = interval.max(MIN_GAP) * FLOOR_INTERVALS;
        let lasted = |from: Instant, time: Duration| now.saturating_duration_since(from) >= time;
        if lasted(since, HEAVY_HOLD) || apart_since.is_some_and(|from| lasted(from, floor)) {
            if s.step_backs >= STEP_BACKS_MAX {
                return Tick::End(s.user);
            }
            let value = (s.step * 0.5).max(FIRST_STEP);
            s.hold_step(now);
            return Tick::Step(
                Stepping {
                    step: value,
                    changed: now,
                    heavy_since: None,
                    apart_since: None,
                    step_backs: s.step_backs + 1,
                    ..s
                },
                value,
            );
        }
        if (s.heavy_since, s.apart_since) != (Some(since), apart_since) {
            return Tick::Hold(Stepping {
                heavy_since: Some(since),
                apart_since,
                ..s
            });
        }
        return Tick::Wait;
    }
    let paced = interval.max(MIN_GAP);
    let floor = paced * FLOOR_INTERVALS;
    let mut unchanged = Tick::Wait;
    if let Some(since) = s.heavy_since {
        // a measured frame that is not heavy ends the run; a frame with no
        // new measure leaves it pending, and nothing grows meanwhile, but
        // not for ever
        let told = load.measured() && !heavy;
        if !told && now.saturating_duration_since(since) < floor {
            return Tick::Wait;
        }
        s.heavy_since = None;
        s.apart_since = None;
        unchanged = Tick::Hold(s);
    }
    let value = (s.step * 2.0).min(s.user);
    if s.ceilings.iter().flatten().any(|c| value >= c.level && now < c.until) {
        return unchanged;
    }
    let gap = if heavy {
        floor
    } else {
        match (load.arrival_quiet(), load.fast()) {
            (true, true) => MIN_GAP,
            (false, false) => floor,
            _ => paced,
        }
    };
    if now.saturating_duration_since(s.changed) < gap {
        return unchanged;
    }
    if value >= s.user {
        return Tick::End(s.user);
    }
    Tick::Step(
        Stepping {
            step: value,
            changed: now,
            heavy_since: None,
            ..s
        },
        value,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const INTERVAL: Duration = Duration::from_secs(20);
    const FRAME: Duration = Duration::from_millis(100);

    fn quiet() -> Load {
        Load {
            waiting: 0,
            gpu_ms: None,
            shadow_ms: None,
            fresh: false,
            unknown: false,
            apart: false,
        }
    }

    fn at(s: Stepping, dd: f32, enabled: bool, teleporting: bool, load: Load, now: Instant) -> Tick {
        tick(s, dd, enabled, teleporting, load, INTERVAL, now)
    }

    fn load(waiting: u32, gpu: f32, shadow: f32) -> Load {
        Load {
            waiting,
            gpu_ms: Some(gpu),
            shadow_ms: Some(shadow),
            fresh: true,
            unknown: false,
            apart: false,
        }
    }

    /// Runs the steps frame by frame (every 100 ms) under `load` and returns
    /// the steps and the distance at `until`, or at their end (the steps
    /// then sit at the user's distance and are not run further).
    fn run(mut s: Stepping, mut dd: f32, load: impl Fn(Duration) -> Load, t0: Instant, until: Duration) -> (Stepping, f32) {
        let mut t = Duration::ZERO;
        while t <= until {
            match at(s, dd, true, false, load(t), t0 + t) {
                Tick::Wait => {}
                Tick::Hold(next) => s = next,
                Tick::Step(next, value) => (s, dd) = (next, value),
                Tick::End(value) => {
                    assert_eq!(value, s.user, "only the user ends the steps elsewhere");
                    return (Stepping { step: value, ..s }, value);
                }
            }
            t += FRAME;
        }
        (s, dd)
    }

    #[test]
    fn a_quiet_arrival_and_fast_frames_double_every_two_seconds() {
        let t0 = Instant::now();
        let (s, dd) = start(None, 256.0, t0);
        assert_eq!(dd, 32.0);
        // nothing before the gap
        assert_eq!(at(s, dd, true, false, quiet(), t0 + MIN_GAP / 2), Tick::Wait);
        let fast = |_| load(0, 8.0, 2.0);
        assert_eq!(run(s, dd, fast, t0, MIN_GAP).1, 64.0);
        let (s, dd) = run(s, dd, fast, t0, MIN_GAP * 2);
        assert_eq!(dd, 128.0);
        // the step to the user's distance, in about 6 s, not 60, ends them
        assert_eq!(at(s, dd, true, false, load(0, 8.0, 2.0), t0 + MIN_GAP * 3), Tick::End(256.0));
    }

    #[test]
    fn the_last_step_stops_at_the_users_value() {
        let t0 = Instant::now();
        let (s, dd) = start(None, 96.0, t0);
        let (s, dd) = run(s, dd, |_| quiet(), t0, MIN_GAP);
        assert_eq!(dd, 64.0);
        let (_, dd) = run(s, dd, |_| quiet(), t0 + MIN_GAP, MIN_GAP * 3);
        assert_eq!(dd, 96.0);
    }

    #[test]
    fn one_busy_reason_keeps_the_legacy_pace_and_two_the_floor_pace() {
        let t0 = Instant::now();
        let (s, dd) = start(None, 256.0, t0);
        // objects still arriving, frames fast: one step per interval
        let arriving = |_| load(WAITING_LIMIT + 1, 8.0, 2.0);
        assert_eq!(run(s, dd, arriving, t0, INTERVAL - Duration::from_millis(200)).1, 32.0);
        assert_eq!(run(s, dd, arriving, t0, INTERVAL).1, 64.0);
        // a slow but not heavy frame, arrival quiet: the same pace
        let slow = |_| load(0, 50.0, 4.0);
        assert_eq!(run(s, dd, slow, t0, INTERVAL).1, 64.0);
        // both busy: the floor pace (no burst on top of a burst), and still
        // the user's distance in bounded time
        let both = |_| load(WAITING_LIMIT + 1, 50.0, 20.0);
        let floor = INTERVAL * FLOOR_INTERVALS;
        assert_eq!(run(s, dd, both, t0, floor - Duration::from_millis(200)).1, 32.0);
        assert_eq!(run(s, dd, both, t0, floor).1, 64.0);
        assert_eq!(run(s, dd, both, t0, floor * 3).1, 256.0, "32 to 256 m in 3 floor steps");
    }

    #[test]
    fn a_heavy_frame_at_32_still_grows_at_the_floor_pace() {
        let t0 = Instant::now();
        let (s, dd) = start(None, 256.0, t0);
        // heavy at 32 m: nothing lower, and no step back pending
        let heavy = |_| load(0, 200.0, 100.0);
        assert_eq!(run(s, dd, heavy, t0, INTERVAL).1, 32.0);
        let (s, dd) = run(s, dd, heavy, t0, INTERVAL * FLOOR_INTERVALS);
        assert_eq!(dd, 64.0);
        // heavy at 64 m: back to 32 after HEAVY_HOLD
        let (_, dd) = run(s, dd, heavy, t0 + INTERVAL * FLOOR_INTERVALS, HEAVY_HOLD + FRAME);
        assert_eq!(dd, 32.0);
    }

    #[test]
    fn a_pending_heavy_run_holds_the_growth() {
        let t0 = Instant::now();
        let (s, dd) = start(None, 256.0, t0);
        let (s, dd) = run(s, dd, |_| quiet(), t0, MIN_GAP * 2);
        assert_eq!(dd, 128.0);
        // one heavy frame, then no new measure: the run stays pending,
        // nothing grows, nothing steps back
        let t1 = t0 + MIN_GAP * 2;
        let Tick::Hold(s) = at(s, dd, true, false, load(0, 120.0, 4.0), t1) else {
            panic!("a heavy run starts");
        };
        let floor = INTERVAL * FLOOR_INTERVALS;
        let (held, dd) = run(s, dd, |_| quiet(), t1, floor - FRAME);
        assert_eq!((dd, held.heavy_since.is_some()), (128.0, true));
        // the measures never come back: the steps still reach their end
        assert_eq!(run(held, dd, |_| quiet(), t1 + floor, FRAME).1, 256.0);
        // a measured frame that is not heavy ends it at once, and grows in
        // that same frame when the pace allows
        let Tick::Hold(ended) = at(s, dd, true, false, load(0, 8.0, 2.0), t1 + FRAME) else {
            panic!("the run ends");
        };
        assert_eq!(ended.heavy_since, None);
        assert_eq!(at(s, dd, true, false, load(0, 8.0, 2.0), t1 + MIN_GAP), Tick::End(256.0));
    }

    /// A frame time around the limit, heavy one measure out of two, does not
    /// stop the steps.
    #[test]
    fn heavy_and_light_measures_in_turn_still_grow() {
        let t0 = Instant::now();
        let (s, dd) = start(None, 512.0, t0);
        let (s, dd) = run(s, dd, |_| quiet(), t0, MIN_GAP);
        assert_eq!(dd, 64.0);
        let in_turn = |t: Duration| {
            let heavy = (t.as_millis() / FRAME.as_millis()).is_multiple_of(2);
            load(0, if heavy { 81.0 } else { 20.0 }, 4.0)
        };
        assert_eq!(run(s, dd, in_turn, t0 + MIN_GAP, MIN_GAP + FRAME).1, 128.0);
    }

    /// Two step backs from 256 m, then one from 128 m, whose own wait is
    /// shorter: 256 m still waits for all of its own.
    #[test]
    fn a_step_back_from_a_lower_distance_keeps_the_higher_one_s_wait() {
        let t0 = Instant::now();
        let (mut s, _) = start(None, 512.0, t0);
        let heavy = load(0, 120.0, 60.0);
        for (step, at_s) in [(256.0, 0), (256.0, 70), (128.0, 80)] {
            let now = t0 + Duration::from_secs(at_s);
            (s.step, s.heavy_since) = (step, Some(now - HEAVY_HOLD));
            let Tick::Step(next, value) = at(s, step, true, false, heavy, now) else {
                panic!("steps back from {step}");
            };
            assert_eq!(value, step * 0.5);
            s = next;
        }
        assert_eq!(s.ceiling(256.0).map(|c| c.hold), Some(CEILING_HOLD * 2));
        assert_eq!(s.ceiling(128.0).map(|c| c.hold), Some(CEILING_HOLD));
        // 128 m again after its own minute; 256 m not before 70 + 120 s
        let fast = |_| load(0, 8.0, 2.0);
        let t1 = t0 + Duration::from_secs(80);
        let (s, dd) = run(s, 64.0, fast, t1, Duration::from_secs(109));
        assert_eq!(dd, 128.0);
        assert_eq!(run(s, dd, fast, t0 + Duration::from_secs(190), FRAME).1, 256.0);
    }

    #[test]
    fn a_heavy_frame_steps_back_and_that_distance_waits() {
        let t0 = Instant::now();
        let (s, dd) = start(None, 256.0, t0);
        let (s, dd) = run(s, dd, |_| quiet(), t0, MIN_GAP * 2);
        assert_eq!(dd, 128.0);
        let t1 = t0 + MIN_GAP * 2;
        // a heavy shadow pass: halved after HEAVY_HOLD, not before
        let heavy = |_| load(0, 30.0, 120.0);
        assert_eq!(run(s, dd, heavy, t1, HEAVY_HOLD - Duration::from_millis(200)).1, 128.0);
        let (s, dd) = run(s, dd, heavy, t1, HEAVY_HOLD);
        assert_eq!(dd, 64.0);
        assert_eq!(s.ceiling(128.0).map(|c| c.hold), Some(CEILING_HOLD));
        // fast again: 128 m is not tried before CEILING_HOLD
        let t2 = t1 + HEAVY_HOLD;
        assert_eq!(run(s, dd, |_| quiet(), t2, CEILING_HOLD - Duration::from_secs(1)).1, 64.0);
        assert_eq!(run(s, dd, |_| quiet(), t2, CEILING_HOLD + Duration::from_millis(500)).1, 128.0);
        // a short heavy run is forgotten
        let (fresh, dd) = start(None, 256.0, t0);
        let blip = |t: Duration| {
            if t < Duration::from_millis(300) {
                load(0, 120.0, 4.0)
            } else {
                quiet()
            }
        };
        assert_eq!(run(fresh, dd, blip, t0, Duration::from_millis(900)).1, 32.0);
    }

    #[test]
    fn a_distance_heavy_on_the_way_waits_longer_each_time_then_the_steps_end() {
        let t0 = Instant::now();
        let (s, dd) = start(None, 256.0, t0);
        // heavy from 128 m, fast under it: under the user's 256 m for good
        let scene = |dd: f32| if dd >= 128.0 { load(0, 120.0, 60.0) } else { load(0, 8.0, 2.0) };
        let (mut s, mut dd) = (s, dd);
        let mut holds = Vec::new();
        let mut t = Duration::ZERO;
        let end = loop {
            assert!(t <= Duration::from_secs(3600), "the steps end");
            match at(s, dd, true, false, scene(dd), t0 + t) {
                Tick::Wait => {}
                Tick::Hold(next) => s = next,
                Tick::Step(next, value) => {
                    if value < s.step {
                        holds.push(next.ceiling(s.step).expect("a ceiling").hold);
                        assert_eq!(next.step_backs, s.step_backs + 1);
                    }
                    (s, dd) = (next, value);
                }
                Tick::End(value) => break (value, t),
            }
            t += FRAME;
        };
        // each step back from 128 m doubles the wait; after the third, the
        // next heavy run ends the steps and gives the user's distance back,
        // for Autotune, instead of a fourth wait with Autotune paused
        let min = Duration::from_secs(60);
        assert_eq!(holds, [min, min * 2, min * 4]);
        assert_eq!(holds.len() as u32, STEP_BACKS_MAX);
        assert_eq!(end.0, 256.0);
        assert!(end.1 < Duration::from_secs(10 * 60), "about 7 minutes: {:?}", end.1);
    }

    #[test]
    fn the_steps_end_at_the_users_distance_even_where_it_is_heavy() {
        let t0 = Instant::now();
        let (s, dd) = start(None, 256.0, t0);
        // heavy at 256 m only: the steps reach it and end there, as
        // Firestorm's do; what comes after the arrival is Autotune's
        let scene = |dd: f32| if dd >= 256.0 { load(0, 120.0, 60.0) } else { load(0, 8.0, 2.0) };
        let (mut s, mut dd) = (s, dd);
        let mut t = Duration::ZERO;
        let end = loop {
            assert!(t <= Duration::from_secs(10), "the steps end in about 6 s");
            match at(s, dd, true, false, scene(dd), t0 + t) {
                Tick::Wait => {}
                Tick::Hold(next) => s = next,
                Tick::Step(next, value) => (s, dd) = (next, value),
                Tick::End(value) => break value,
            }
            t += FRAME;
        };
        assert_eq!(end, 256.0);
    }

    #[test]
    fn a_change_by_the_user_ends_the_steps_and_keeps_it() {
        let t0 = Instant::now();
        let (s, _) = start(None, 256.0, t0);
        assert_eq!(at(s, 100.0, true, false, quiet(), t0), Tick::End(100.0));
    }

    #[test]
    fn turning_it_off_gives_the_users_value_back_at_once() {
        let t0 = Instant::now();
        let (s, dd) = start(None, 256.0, t0);
        assert_eq!(at(s, dd, false, false, quiet(), t0), Tick::End(256.0));
    }

    #[test]
    fn no_step_while_teleporting_and_a_new_start_keeps_the_users_value() {
        let t0 = Instant::now();
        let (s, dd) = start(None, 256.0, t0);
        assert_eq!(at(s, dd, true, true, quiet(), t0 + INTERVAL * 3), Tick::Wait);
        // a teleport during the steps: back to 32, the user's 256 kept
        let (again, dd) = start(Some(s), dd, t0 + INTERVAL);
        assert_eq!((again.user, dd), (256.0, 32.0));
    }

    #[test]
    fn a_slider_change_in_the_frame_of_a_teleport_is_the_users() {
        let t0 = Instant::now();
        let (s, dd) = start(None, 256.0, t0);
        let (s, dd) = run(s, dd, |_| quiet(), t0, MIN_GAP);
        assert_eq!(dd, 64.0);
        // the user sets 200 m, and the teleport finishes before the next tick
        let (again, dd) = start(Some(s), 200.0, t0 + MIN_GAP);
        assert_eq!((again.user, dd), (200.0, 32.0));
        // lower than the steps' user value too
        let (again, _) = start(Some(s), 48.0, t0 + MIN_GAP);
        assert_eq!(again.user, 48.0);
    }

    #[test]
    fn a_draw_distance_already_at_32_ends_at_once() {
        let t0 = Instant::now();
        let (s, dd) = start(None, 32.0, t0);
        assert_eq!(dd, 32.0);
        assert_eq!(at(s, dd, true, false, quiet(), t0), Tick::End(32.0));
        let (s, dd) = start(None, 20.0, t0);
        assert_eq!((s.step, dd), (20.0, 20.0));
        assert_eq!(at(s, dd, true, false, quiet(), t0), Tick::End(20.0));
    }

    #[test]
    fn reaching_the_users_distance_lets_go_of_the_draw_distance() {
        let t0 = Instant::now();
        let mut settings = Settings {
            draw_distance: 256.0,
            draw_distance_stepping: true,
            ..Settings::default()
        };
        begin(&mut settings, t0).expect("on");
        let mut t = Duration::ZERO;
        while let Some(steps) = settings.draw_stepping {
            assert!(t <= Duration::from_secs(10), "the steps end in about 6 s");
            match at(steps, settings.draw_distance, true, false, quiet(), t0 + t) {
                Tick::Wait => {}
                Tick::Hold(next) => settings.draw_stepping = Some(next),
                Tick::Step(next, value) => {
                    settings.draw_stepping = Some(next);
                    settings.draw_distance = value;
                }
                Tick::End(value) => {
                    settings.draw_stepping = None;
                    settings.draw_distance = value;
                }
            }
            t += FRAME;
        }
        // nothing holds it any more (Autotune pauses on `draw_stepping`)
        assert_eq!(settings.draw_distance, 256.0);
        assert_eq!(settings.to_saved().draw_distance, 256.0);
    }

    fn world(read: u64, gpu: f32, shadow: f32) -> Measure {
        Measure {
            read,
            timed: true,
            gpu_ms: Some(gpu),
            shadow_ms: Some(shadow),
            photo: false,
            photo_read: 0,
            timer: 1,
            at: Instant::now(),
        }
    }

    fn stale(gpu: f32, shadow: f32) -> Load {
        Load {
            fresh: false,
            ..load(0, gpu, shadow)
        }
    }

    #[test]
    fn a_stale_or_photo_readback_does_not_count() {
        let mut r = Readback::default();
        assert_eq!(r.load(0, world(1, 120.0, 4.0)), load(0, 120.0, 4.0));
        // the same measure given again: no new frame measured
        assert_eq!(r.load(0, world(1, 120.0, 4.0)), stale(120.0, 4.0));
        // another frame that took exactly as long
        assert_eq!(r.load(0, world(2, 120.0, 4.0)), load(0, 120.0, 4.0));
        // a photo's frames are not the world's load
        let photo = Measure {
            photo: true,
            ..world(3, 300.0, 90.0)
        };
        assert_eq!(r.load(0, photo), stale(120.0, 4.0));
        assert_eq!(r.load(0, photo), stale(120.0, 4.0));
        // the world's frame a photo's job waits through is the world's
        let after = Load {
            apart: true,
            ..load(0, 130.0, 4.0)
        };
        assert_eq!(r.load(0, world(4, 130.0, 4.0)), after);
        assert_eq!(r.load(0, world(5, 130.0, 4.0)), load(0, 130.0, 4.0));
        // a device without timestamps
        let none = Measure {
            read: 0,
            timed: false,
            gpu_ms: None,
            shadow_ms: None,
            photo: false,
            photo_read: 0,
            timer: 1,
            at: Instant::now(),
        };
        assert_eq!(Readback::default().load(0, none), quiet());
        // a heavy readback seen again and again never steps back
        let t0 = Instant::now();
        let (s, dd) = start(None, 256.0, t0);
        let (s, dd) = run(s, dd, |_| quiet(), t0, MIN_GAP * 2);
        assert_eq!(dd, 128.0);
        let mut r = Readback::default();
        let (mut s, mut dd) = (s, dd);
        let t1 = t0 + MIN_GAP * 2;
        let mut t = Duration::ZERO;
        while t <= Duration::from_secs(5) {
            let load = r.load(0, world(1, 120.0, 60.0));
            match at(s, dd, true, false, load, t1 + t) {
                Tick::Hold(next) => s = next,
                Tick::Step(next, value) => (s, dd) = (next, value),
                _ => {}
            }
            t += FRAME;
        }
        assert_eq!(dd, 128.0, "one heavy frame, seen 50 times");
    }

    #[test]
    fn an_arrival_forgets_the_times_of_the_place_left() {
        let mut r = Readback::default();
        r.load(0, world(7, 120.0, 60.0));
        r.arrived(7, 1);
        let quiet = || Load { unknown: true, ..quiet() };
        assert_eq!(r.load(0, world(7, 120.0, 60.0)), quiet());
        // its frames still in flight
        for read in 8..=7 + READS_IN_FLIGHT {
            assert_eq!(r.load(0, world(read, 120.0, 60.0)), quiet());
        }
        let first = 8 + READS_IN_FLIGHT;
        assert_eq!(r.load(0, world(first, 90.0, 4.0)), load(0, 90.0, 4.0));
        // a frame with empty statistics is not one: the measure told again
        // after it is still the old one, and the arrival still stands
        let none = Measure {
            read: 0,
            timed: false,
            gpu_ms: None,
            shadow_ms: None,
            photo: false,
            photo_read: 0,
            timer: 1,
            at: Instant::now(),
        };
        assert_eq!(r.load(0, none), stale(90.0, 4.0));
        assert_eq!(r.load(0, world(first, 90.0, 4.0)), stale(90.0, 4.0));
        r.arrived(0, 1);
        r.load(0, none);
        assert_eq!(r.load(0, world(first + 1, 120.0, 60.0)), quiet());
        // a renderer made again after a lost card counts from 1, and draws
        // the place the avatar is at
        r.arrived(first + 1, 1);
        r.renderer_replaced(true);
        assert!(r.load(0, none).unknown, "its timers are known, and have told nothing yet");
        assert_eq!(r.load(0, world(1, 50.0, 4.0)), load(0, 50.0, 4.0));
        assert_eq!(r.load(0, world(2, 51.0, 4.0)), load(0, 51.0, 4.0));
    }

    #[test]
    fn a_heavy_run_does_not_outlive_its_renderer() {
        let t0 = Instant::now();
        let (s, _) = start(None, 256.0, t0);
        let hold = Ceiling {
            level: 128.0,
            until: t0 + CEILING_HOLD * 4,
            hold: CEILING_HOLD,
        };
        let mut s = Stepping {
            step: 64.0,
            heavy_since: Some(t0),
            ceilings: [Some(hold), None, None],
            ..s
        };
        let mut r = Readback::default();
        r.load(0, world(40, 120.0, 60.0));
        let mut untimed = r;
        untimed.renderer_replaced(false);
        r.renderer_replaced(true);
        s.renderer_replaced();
        // the new renderer's first frame, heavy too, long after the old run
        // began
        let now = t0 + Duration::from_secs(30);
        let mut timed = r;
        let first = timed.load(0, world(1, 120.0, 60.0));
        assert_eq!(first, load(0, 120.0, 60.0));
        let Tick::Hold(next) = at(s, 64.0, true, false, first, now) else {
            panic!("a run of its own starts");
        };
        assert_eq!((next.step, next.heavy_since), (64.0, Some(now)));
        assert_eq!(next.ceilings, s.ceilings, "the place is as heavy as before");
        // a card without timers: none of the old one's times, nothing to
        // wait for
        let none = Measure {
            read: 0,
            timed: false,
            gpu_ms: None,
            shadow_ms: None,
            photo: false,
            photo_read: 0,
            timer: 1,
            at: Instant::now(),
        };
        assert_eq!(untimed.load(0, none), quiet());
        // a card with timers is waited for from before its first frame: the
        // pace is the interval's, not a fast place's
        let first = r.load(0, none);
        assert!(first.unknown && !first.fast());
        let quick = Stepping {
            heavy_since: None,
            apart_since: None,
            ceilings: Default::default(),
            changed: t0,
            ..s
        };
        assert_eq!(at(quick, 64.0, true, false, first, t0 + MIN_GAP * 2), Tick::Wait);
        assert!(matches!(at(quick, 64.0, true, false, quiet(), t0 + MIN_GAP * 2), Tick::Step(..)));
    }

    /// The headset counts its measures apart from the window's: put on during
    /// the climb, its heavy frames count too, whatever the numbers were.
    #[test]
    fn another_counter_is_followed_from_where_it_is() {
        let eye = |read| Measure {
            timer: 2,
            ..world(read, 120.0, 60.0)
        };
        for first in [3, 9000] {
            let mut r = Readback::default();
            r.arrived(4000, 1);
            assert!(r.load(0, world(4001 + READS_IN_FLIGHT, 20.0, 5.0)).fresh);
            r.stepped();
            // the window's times say nothing of the headset's
            assert_eq!(r.load(0, eye(first)), Load { unknown: true, ..quiet() });
            assert!(!r.load(0, eye(first + READS_IN_FLIGHT)).fresh);
            let load = r.load(0, eye(first + 1 + READS_IN_FLIGHT));
            assert!(load.fresh && load.apart);
            assert!(!r.load(0, eye(first + 2 + READS_IN_FLIGHT)).apart);
        }
    }

    /// Two heavy frames with a photo, or a stretch without measures, between
    /// them are not a heavy run; a slow GPU's, a frame each, are.
    #[test]
    fn heavy_frames_apart_are_no_heavy_run() {
        let t0 = Instant::now();
        let (s, _) = start(None, 256.0, t0);
        let s = Stepping { step: 128.0, ..s };
        let at_ms = |ms: u64| t0 + Duration::from_millis(ms);
        let heavy = |read, gpu, ms| Measure {
            at: at_ms(ms),
            ..world(read, gpu, 60.0)
        };
        let then = |frames: u32, photo: bool, gpu: f32, ms: u64| {
            let mut r = Readback::default();
            let Tick::Hold(s) = at(s, 128.0, true, false, r.load(0, heavy(1, gpu, 0)), t0) else {
                panic!("a run starts");
            };
            for _ in 0..frames {
                r.load(0, heavy(1, gpu, ms / 2));
            }
            if photo {
                let m = heavy(2, gpu, ms / 2);
                r.load(0, Measure { photo, ..m });
            }
            at(s, 128.0, true, false, r.load(0, heavy(3, gpu, ms)), at_ms(ms))
        };
        let restarted = |tick, ms| matches!(tick, Tick::Hold(s) if s.heavy_since == Some(at_ms(ms)) && s.step == 128.0);
        assert!(restarted(then(100, false, 120.0, 3000), 3000), "no measure for 3 s");
        assert!(restarted(then(0, true, 120.0, 600), 600), "a photo between");
        // the photo's measure read back at once with the next world frame's
        let mut r = Readback::default();
        assert!(!r.load(0, heavy(1, 120.0, 0)).apart);
        let both = Measure {
            photo_read: 2,
            ..heavy(3, 120.0, 600)
        };
        let told = r.load(0, both);
        assert!(told.fresh && told.apart, "the world's frame counts, apart");
        let next = Measure {
            photo_read: 2,
            ..heavy(4, 120.0, 700)
        };
        assert!(!r.load(0, next).apart, "told once");
        // one long run: slow frames, whichever of the two is slow
        assert!(matches!(then(100, false, 1000.0, 3000), Tick::Step(_, 64.0)));
        assert!(matches!(then(2, false, 120.0, 3000), Tick::Step(_, 64.0)));
        // the same, long after the last change of the distance
        let load = Load {
            fresh: true,
            ..load(0, 120.0, 60.0)
        };
        let apart = Load { apart: true, ..load };
        let settled = Stepping {
            changed: t0 - INTERVAL * 10,
            ..s
        };
        let Tick::Hold(first) = at(settled, 128.0, true, false, load, t0) else {
            panic!("a run starts");
        };
        assert!(restarted(at(first, 128.0, true, false, apart, at_ms(600)), 600), "a photo between");
        // measures that always come apart do not hold the steps for ever
        let mut s = first;
        let floor = u64::try_from((INTERVAL * FLOOR_INTERVALS).as_millis()).unwrap();
        for ms in (3000..).step_by(3000) {
            match at(s, 128.0, true, false, apart, at_ms(ms)) {
                Tick::Hold(next) if ms < floor => s = next,
                tick => {
                    assert!(ms >= floor && matches!(tick, Tick::Step(_, 64.0)), "{ms}: {tick:?}");
                    break;
                }
            }
        }
    }

    /// The GPU gives a frame's times a few frames late: those of frames
    /// drawn at the distance before the step are no heavy run at this one.
    #[test]
    fn a_late_measure_of_the_last_distance_starts_no_heavy_run() {
        let mut r = Readback::default();
        assert!(r.load(0, world(40, 20.0, 5.0)).fresh);
        r.stepped();
        for read in 41..=40 + READS_IN_FLIGHT {
            let late = r.load(0, world(read, 120.0, 60.0));
            assert!(!late.fresh, "measure {read} is of the last distance");
            assert_eq!(late.gpu_ms, Some(120.0), "it still paces the growth");
        }
        assert!(r.load(0, world(41 + READS_IN_FLIGHT, 120.0, 60.0)).fresh);
    }

    #[test]
    fn the_first_arrival_waits_for_a_measure_only_where_the_card_gives_them() {
        let none = |timed| Measure {
            read: 0,
            timed,
            gpu_ms: None,
            shadow_ms: None,
            photo: false,
            photo_read: 0,
            timer: 1,
            at: Instant::now(),
        };
        // no timers: nothing to wait for
        let mut r = Readback::default();
        r.arrived(0, 1);
        assert_eq!(r.load(0, none(false)), quiet());
        // timers, and nothing back from them yet
        let mut r = Readback::default();
        r.arrived(0, 1);
        assert!(r.load(0, none(true)).unknown);
        // statistics left empty do not take the timers away
        assert!(r.load(0, none(false)).unknown);
        assert!(r.load(0, world(1, 2.0, 0.5)).unknown, "maybe still the place left");
        assert_eq!(r.load(0, world(2 + READS_IN_FLIGHT, 90.0, 4.0)), load(0, 90.0, 4.0));
        // the login screen's frames, measured before any step, are not the
        // place's
        let mut r = Readback::default();
        r.arrived(300, 1);
        for read in 300..=300 + READS_IN_FLIGHT {
            assert_eq!(r.load(0, world(read, 2.0, 0.5)), Load { unknown: true, ..quiet() });
        }
        assert_eq!(r.load(0, world(301 + READS_IN_FLIGHT, 90.0, 4.0)), load(0, 90.0, 4.0));
        // nor when the arrival comes with a frame that tells no measure, the
        // GPU still busy
        let mut r = Readback::default();
        r.arrived(0, 1);
        assert!(r.load(0, none(true)).unknown);
        for read in 300..=300 + READS_IN_FLIGHT {
            assert_eq!(r.load(0, world(read, 2.0, 0.5)), Load { unknown: true, ..quiet() });
        }
        assert_eq!(r.load(0, world(301 + READS_IN_FLIGHT, 90.0, 4.0)), load(0, 90.0, 4.0));
    }

    #[test]
    fn until_its_first_measure_a_new_place_is_not_taken_for_a_fast_one() {
        let t0 = Instant::now();
        let (s, dd) = start(None, 256.0, t0);
        let unknown = |waiting| {
            move |_| Load {
                waiting,
                unknown: true,
                ..quiet()
            }
        };
        // the interval's pace, and the floor's with objects still arriving
        for (waiting, pace) in [(0, INTERVAL), (WAITING_LIMIT + 1, INTERVAL * FLOOR_INTERVALS)] {
            assert_eq!(run(s, dd, unknown(waiting), t0, pace - Duration::from_millis(200)).1, 32.0);
            assert_eq!(run(s, dd, unknown(waiting), t0, pace).1, 64.0);
        }
    }

    #[test]
    fn a_border_crossed_leaves_the_last_regions_load_behind() {
        let t0 = Instant::now();
        let (s, _) = start(None, 256.0, t0);
        let hold = |level| Ceiling {
            level,
            until: t0 + CEILING_HOLD,
            hold: CEILING_HOLD,
        };
        let mut s = Stepping {
            step: 64.0,
            heavy_since: Some(t0),
            ceilings: [Some(hold(128.0)), Some(hold(64.0)), None],
            step_backs: STEP_BACKS_MAX,
            ..s
        };
        let now = t0 + Duration::from_secs(1);
        s.arrived(now);
        assert_eq!((s.user, s.step, s.changed), (256.0, 64.0, now), "the climb goes on from its step");
        // one heavy frame here is not yet a run
        assert!(matches!(at(s, 64.0, true, false, load(0, 120.0, 60.0), now), Tick::Hold(_)));
        // and a quiet region climbs at once, past the distance too heavy there
        assert_eq!(run(s, 64.0, |_| quiet(), now, MIN_GAP).1, 128.0);
    }

    /// Between two measures a slow scene keeps its pace: the frames without
    /// a new one are not fast ones.
    #[test]
    fn a_slow_scene_keeps_its_pace_between_two_measures() {
        let t0 = Instant::now();
        let (s, dd) = start(None, 256.0, t0);
        let stale = |gpu: f32| {
            move |t: Duration| Load {
                fresh: t.is_zero(),
                ..load(0, gpu, 4.0)
            }
        };
        // slow: one step per interval; heavy at 32 m: the floor pace
        for (gpu, pace) in [(50.0, INTERVAL), (200.0, INTERVAL * FLOOR_INTERVALS)] {
            assert_eq!(run(s, dd, stale(gpu), t0, pace - Duration::from_millis(200)).1, 32.0);
            assert_eq!(run(s, dd, stale(gpu), t0, pace).1, 64.0);
        }
    }

    /// A distance set just before the photo is the user's, not the steps'.
    #[test]
    fn a_photo_keeps_a_distance_set_since_the_last_step() {
        let mut s = Settings {
            draw_distance: 256.0,
            draw_distance_stepping: true,
            ..Settings::default()
        };
        begin(&mut s, Instant::now()).expect("on");
        s.draw_distance = 100.0;
        let held = crate::snapshot::quality::boost(&mut s);
        assert_eq!((held.user().draw_distance, s.draw_stepping), (100.0, None));
    }

    #[test]
    fn no_step_under_32() {
        let t0 = Instant::now();
        let (s, dd) = start(None, 256.0, t0);
        assert_eq!(run(s, dd, |_| load(0, 200.0, 100.0), t0, Duration::from_secs(3)).1, 32.0);
    }

    /// The saved draw distance: the user's while a step holds it, but one
    /// the user set since the last step (a graphics level, the slider) is
    /// theirs and saved as it is, though the steps only end at the next
    /// tick.
    #[test]
    fn a_distance_set_since_the_last_step_is_the_one_saved() {
        let t0 = Instant::now();
        let stepping = |step: f32| Stepping {
            user: 256.0,
            step,
            changed: t0,
            heavy_since: None,
            apart_since: None,
            ceilings: Default::default(),
            step_backs: 0,
        };
        let stepped = Settings {
            draw_distance: 64.0,
            draw_stepping: Some(stepping(64.0)),
            ..Settings::default()
        };
        assert_eq!(stepped.to_saved().draw_distance, 256.0);
        let set_since = Settings {
            draw_distance: 128.0,
            draw_stepping: Some(stepping(64.0)),
            ..Settings::default()
        };
        assert_eq!(set_since.to_saved().draw_distance, 128.0);
    }

    #[test]
    fn no_start_under_the_photo_quality() {
        let mut s = Settings {
            draw_distance: 256.0,
            draw_distance_stepping: true,
            ..Settings::default()
        };
        s.photo_held = Some(crate::snapshot::quality::boost(&mut s));
        let boosted = s.draw_distance;
        assert_eq!(begin(&mut s, Instant::now()), None);
        assert_eq!((s.draw_stepping, s.draw_distance), (None, boosted));
        // off: no steps either
        let mut off = Settings::default();
        assert_eq!(begin(&mut off, Instant::now()), None);
    }

    #[test]
    fn a_photo_after_a_step_back_keeps_the_users_distance() {
        let t0 = Instant::now();
        let mut s = Settings {
            draw_distance: 256.0,
            draw_distance_stepping: true,
            ..Settings::default()
        };
        let steps = begin(&mut s, t0).expect("on");
        let (steps, dd) = run(steps, s.draw_distance, |_| quiet(), t0, MIN_GAP * 2);
        assert_eq!(dd, 128.0);
        let (steps, dd) = run(steps, dd, |_| load(0, 120.0, 4.0), t0 + MIN_GAP * 2, HEAVY_HOLD + FRAME);
        assert_eq!((dd, steps.user), (64.0, 256.0));
        s.draw_stepping = Some(steps);
        s.draw_distance = dd;
        // the photo quality: its user value is 256 m, not the step's 64
        let held = crate::snapshot::quality::boost(&mut s);
        assert_eq!(held.user().draw_distance, 256.0);
        assert_eq!(s.draw_stepping, None, "the photo ends the steps");
        s.photo_held = Some(held);
        assert_eq!(s.to_saved().draw_distance, 256.0, "saved during the photo");
        let held = s.photo_held.take().expect("held");
        held.restore(&mut s);
        assert_eq!(s.draw_distance, 256.0, "and after it");
        assert_eq!(s.to_saved().draw_distance, 256.0);
    }

    #[test]
    fn the_saved_file_keeps_the_users_draw_distance() {
        let mut settings = crate::settings::Settings {
            draw_distance: 256.0,
            ..crate::settings::Settings::default()
        };
        let (steps, value) = start(None, settings.draw_distance, Instant::now());
        settings.draw_stepping = Some(steps);
        settings.draw_distance = value;
        assert_eq!(settings.to_saved().draw_distance, 256.0);
        assert_eq!(settings.draw_distance, 32.0);
    }
}
