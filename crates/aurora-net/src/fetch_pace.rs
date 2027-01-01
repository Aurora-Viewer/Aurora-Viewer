// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llcorehttp/_httppolicy.cpp, newview/llappcorehttp.cpp,
//   newview/llappcorehttp.h
//     Copyright (C) 2012-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! How many asset requests the fetcher keeps under way at once
//! (`fetch.rs`): a limit that follows the link instead of a fixed number.
//!
//! The Legacy Viewer gives each kind of asset its own connections and keeps
//! up to 5 pipelined requests on each (`LLAppCoreHttp::init_data`,
//! `_httppolicy.cpp`), about 40 textures, 40 meshes and 60 other assets in
//! flight; Aurora's client does not pipeline (HTTP/1.1, one request per
//! connection) and had 24 for everything. In cold-cache arrivals at KB on
//! 2026-10-27, on a fast link, those 24 were the limit: about 450 requests
//! a second (24 over ~50 ms each) with up to 7,400 waiting while the link
//! was less than half used; 64 and 128 at once loaded the region in 50 and
//! 40 s instead of 80, with no refusal from the asset hosts. On a slow link
//! the opposite holds (2026-10-18, 75 Mb/s at night): more requests only
//! wait in the network, the first byte comes 3 to 4 times later. Hence a
//! limit that adapts, a deliberate difference from the Legacy Viewer's
//! fixed connections (only how many GETs are under way; the requests, their
//! order and their retries are unchanged):
//!
//! - it grows while requests wait for a slot (the limit was reached) and
//!   the asset hosts still answer about as fast as when idle;
//! - it shrinks when the time to the first byte doubles (requests waiting
//!   in the network, not at the host) and halves on a refusal (429, 503) or
//!   a transport error;
//! - never below the 24 of before, never above `MAX`.
//!
//! "As when idle" is measured, never guessed under load: it is the time to
//! the first byte of requests that left with few others under way (`FEW`).
//! Until 2027-01 it rose by 5 % a window whatever the load: on a link our
//! own downloads filled, the wait they caused became the normal one within
//! 20 s, the limit climbed again, up to `MAX`, and the simulator's packets
//! waited behind them (a ping of half a second and more while a region
//! loaded). Under load it now only goes down. When requests keep waiting and
//! the limit cannot grow for `MEASURE_EVERY`, the fetcher goes down to `FEW`
//! for the time of `IDLE_ANSWERS` answers and measures again: that tells a
//! path that became slower (a VPN turned on) from a link that is full. The
//! idea is the one of TCP BBR's ProbeRTT.
//!
//! The user's own number (`AssetConnections::Custom`) replaces it, and
//! `AURORA_FETCH_SLOTS=<n>` fixes it for a launch, to compare.

use std::time::{Duration, Instant};

/// The fixed number Aurora used before, and the floor of the limit.
pub const MIN: usize = 24;
/// The ceiling: past 128 at once the arrivals at KB gained little. It sits
/// near the Legacy Viewer's total (about 28 connections with pipelining,
/// some 140 requests in flight, `LLAppCoreHttp::init_data` in
/// llappcorehttp.cpp), a little above because Aurora's requests are not
/// pipelined. It is reached only while requests wait and the hosts still
/// answer as fast as when idle: a 429 or 503 halves the limit, a first
/// byte twice as slow takes a fifth off, and the "Limited" connections
/// (`LIMITED_FETCH_SLOTS`) stay at 24 without adapting.
pub const MAX: usize = 192;
/// A window ends after this many answers (at least) or this long.
const WINDOW_ANSWERS: usize = 16;
const WINDOW_TIME: Duration = Duration::from_secs(1);
/// Growth per window while saturated and fast: a quarter, 4 at least.
const GROW: f32 = 0.25;
/// Slow answers: the median time to the first byte past twice the
/// baseline, and past it by this much at least (a 20 ms baseline going to
/// 45 ms is still a fast host).
const SLOW_FACTOR: f32 = 2.0;
const SLOW_MARGIN_MS: f32 = 60.0;
const SHRINK_SLOW: f32 = 0.8;
const SHRINK_REFUSED: f32 = 0.5;
/// Growth only while the answers are within this of the baseline, or come
/// this much later at most: a baseline taken in a lucky moment must not stop
/// the growth on a fast link (in a simulation of 1 Gb/s with uneven answers,
/// 924 Mb/s used instead of 746; on a slower link it changes nothing).
const FAST_FACTOR: f32 = 1.5;
const FAST_MARGIN_MS: f32 = 30.0;
/// A request leaves a link that is not loaded when this many are under way
/// at most, itself included: the Second Life viewer's connections for
/// textures (`AP_TEXTURE`, 8).
const FEW: usize = 8;
/// Answers to such requests that make a baseline.
const IDLE_ANSWERS: usize = 16;
/// How long the limit is held back before the baseline is measured again,
/// the longest a measurement keeps the requests to `FEW`, and the longest it
/// waits before that for the downloads already under way to end: on a slow
/// link their bodies can take more than `MEASURE_MOST`, and nothing leaves
/// an idle link until they are down to `FEW`.
const MEASURE_EVERY: Duration = Duration::from_secs(10);
const MEASURE_MOST: Duration = Duration::from_secs(5);
const DRAIN_MOST: Duration = Duration::from_secs(10);

/// Whether a request that leaves with `others` under way tells how fast the
/// hosts answer when idle.
pub fn leaves_idle(others: usize) -> bool {
    others < FEW
}

/// A measurement of the baseline under way.
#[derive(Debug, Clone, Copy)]
struct Measuring {
    /// When it is given up.
    until: Instant,
    /// The downloads under way when it started are down to `FEW`.
    drained: bool,
}

/// What one answer tells the pace.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Answer {
    /// Headers came after this long; `idle`: the request left with few
    /// others under way ([`leaves_idle`]).
    Headers { after: Duration, idle: bool },
    /// Refused for load (429, 503) or no answer at all (transport error).
    Refused,
}

#[derive(Debug)]
pub struct Pace {
    limit: f32,
    min: f32,
    max: f32,
    /// Median time to the first byte when the hosts are not loaded, in ms.
    baseline: Option<f32>,
    /// The answers, in ms, that make the next baseline.
    idle: Vec<f32>,
    /// When the baseline was last measured, or a measurement given up.
    measured: Instant,
    measuring: Option<Measuring>,
    window: Vec<f32>,
    refused: bool,
    /// The limit was reached with requests waiting during the window.
    saturated: bool,
    started: Instant,
}

impl Pace {
    /// Adaptive, or fixed at `fixed`.
    pub fn new(fixed: Option<usize>, now: Instant) -> Pace {
        let (min, max) = match fixed {
            Some(n) => (n, n),
            None => (MIN, MAX),
        };
        Pace {
            limit: min as f32,
            min: min as f32,
            max: max as f32,
            baseline: None,
            idle: Vec::new(),
            measured: now,
            measuring: None,
            window: Vec::new(),
            refused: false,
            saturated: false,
            started: now,
        }
    }

    /// The limit, `FEW` while the baseline is measured.
    pub fn limit(&self) -> usize {
        if self.measuring.is_some() { FEW } else { self.limit as usize }
    }

    /// The limit at `now` with `under_way` requests, and when it is to be
    /// read again even if no answer comes: a measurement whose requests all
    /// stall is given up. Its time starts once its first request can leave.
    pub fn limit_at(&mut self, now: Instant, under_way: usize) -> (usize, Option<Instant>) {
        if let Some(m) = &mut self.measuring {
            if !m.drained && leaves_idle(under_way) {
                m.drained = true;
                m.until = now + MEASURE_MOST;
            } else if m.until <= now {
                self.end_measuring(now);
            }
        }
        (self.limit(), self.measuring.map(|m| m.until))
    }

    /// The fetcher had requests waiting and no room under the limit.
    pub fn note_saturated(&mut self) {
        self.saturated = true;
    }

    /// An answer; true when the limit changed at the end of a window.
    pub fn answer(&mut self, a: Answer, now: Instant) -> bool {
        match a {
            Answer::Headers { after, idle } => {
                let ms = after.as_secs_f32() * 1000.0;
                self.window.push(ms);
                if idle {
                    self.idle.push(ms);
                }
            }
            Answer::Refused => {
                self.refused = true;
                if self.measuring.take().is_some() {
                    self.measured = now;
                }
            }
        }
        if self.idle.len() >= IDLE_ANSWERS {
            self.baseline = median(&mut self.idle);
            self.idle.clear();
            self.measured = now;
            if self.measuring.is_some() {
                self.end_measuring(now);
            }
        }
        if self.measuring.is_some() {
            return false;
        }
        let long = now.duration_since(self.started) >= WINDOW_TIME;
        let full = self.window.len() >= WINDOW_ANSWERS.max(self.limit() / 2);
        if (long && !self.window.is_empty()) || full || (self.refused && long) {
            return self.adjust(now);
        }
        false
    }

    fn adjust(&mut self, now: Instant) -> bool {
        let before = self.limit();
        // (a few answers can all be quick ones: they only start a baseline)
        let enough = self.baseline.is_none() || self.window.len() >= WINDOW_ANSWERS;
        let median = median(&mut self.window);
        if let Some(m) = median
            && enough
        {
            self.baseline = Some(self.baseline.map_or(m, |b| b.min(m)));
        }
        let baseline = self.baseline.unwrap_or(0.0);
        let fast = median.is_some_and(|m| m <= (baseline * FAST_FACTOR).max(baseline + FAST_MARGIN_MS));
        let held_back = self.saturated && !self.refused && median.is_some() && !fast;
        if self.refused {
            self.limit = (self.limit * SHRINK_REFUSED).max(self.min);
        } else if let Some(m) = median {
            if m > baseline * SLOW_FACTOR && m > baseline + SLOW_MARGIN_MS {
                self.limit = (self.limit * SHRINK_SLOW).max(self.min);
            } else if self.saturated && fast {
                self.limit = (self.limit + (self.limit * GROW).max(4.0)).min(self.max);
            }
        }
        let changed = self.limit() != before;
        // (not while it still goes down: the link empties by itself)
        if held_back && !changed && self.min < self.max && now.duration_since(self.measured) >= MEASURE_EVERY {
            self.measuring = Some(Measuring {
                until: now + DRAIN_MOST,
                drained: false,
            });
            self.idle.clear();
        }
        self.new_window(now);
        changed
    }

    fn end_measuring(&mut self, now: Instant) {
        self.measuring = None;
        self.measured = now;
        self.new_window(now);
    }

    fn new_window(&mut self, now: Instant) {
        self.window.clear();
        self.refused = false;
        self.saturated = false;
        self.started = now;
    }

    /// For the log: the baseline in ms.
    pub fn baseline_ms(&self) -> Option<f32> {
        self.baseline
    }
}

fn median(v: &mut [f32]) -> Option<f32> {
    if v.is_empty() {
        return None;
    }
    let mid = v.len() / 2;
    let (_, m, _) = v.select_nth_unstable_by(mid, f32::total_cmp);
    Some(*m)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Answer {
        Answer::Headers {
            after: Duration::from_millis(n),
            idle: false,
        }
    }

    /// One full window of answers of `t` ms, saturated or not.
    fn window(p: &mut Pace, now: &mut Instant, t: u64, saturated: bool) {
        if saturated {
            p.note_saturated();
        }
        for _ in 0..WINDOW_ANSWERS.max(p.limit() / 2) {
            *now += Duration::from_millis(1);
            p.answer(ms(t), *now);
        }
    }

    #[test]
    fn grows_while_saturated_and_fast_up_to_the_ceiling() {
        let mut now = Instant::now();
        let mut p = Pace::new(None, now);
        assert_eq!(p.limit(), MIN);
        window(&mut p, &mut now, 50, true);
        assert_eq!(p.limit(), 30);
        for _ in 0..40 {
            window(&mut p, &mut now, 55, true);
        }
        assert_eq!(p.limit(), MAX);
    }

    #[test]
    fn holds_when_nothing_waits() {
        let mut now = Instant::now();
        let mut p = Pace::new(None, now);
        for _ in 0..10 {
            window(&mut p, &mut now, 50, false);
        }
        assert_eq!(p.limit(), MIN);
    }

    #[test]
    fn shrinks_when_answers_slow_down_and_halves_on_a_refusal() {
        let mut now = Instant::now();
        let mut p = Pace::new(None, now);
        for _ in 0..10 {
            window(&mut p, &mut now, 50, true);
        }
        let grown = p.limit();
        assert!(grown > 80, "{grown}");
        // requests waiting in the network: 50 ms became 300 ms
        window(&mut p, &mut now, 300, true);
        assert_eq!(p.limit(), (grown as f32 * SHRINK_SLOW) as usize);
        let slowed = p.limit();
        // a 503
        p.answer(Answer::Refused, now);
        now += WINDOW_TIME;
        assert!(p.answer(ms(50), now));
        assert_eq!(p.limit(), ((slowed as f32 * SHRINK_REFUSED) as usize).max(MIN));
        // never below the floor
        for _ in 0..10 {
            p.answer(Answer::Refused, now);
            now += WINDOW_TIME;
            p.answer(ms(50), now);
        }
        assert_eq!(p.limit(), MIN);
    }

    #[test]
    fn a_fast_host_getting_a_little_slower_is_not_slow() {
        let mut now = Instant::now();
        let mut p = Pace::new(None, now);
        window(&mut p, &mut now, 20, true);
        let l = p.limit();
        // 20 → 45 ms: more than twice, but within the margin
        window(&mut p, &mut now, 45, true);
        assert!(p.limit() >= l);
    }

    #[test]
    fn fixed_never_moves() {
        let mut now = Instant::now();
        let mut p = Pace::new(Some(64), now);
        for _ in 0..10 {
            window(&mut p, &mut now, 50, true);
        }
        window(&mut p, &mut now, 900, true);
        assert_eq!(p.limit(), 64);
    }

    /// A connection with requests always waiting: the first byte comes after
    /// `idle` ms, and `each` ms more for every download under way.
    struct Link {
        idle: f32,
        each: f32,
        under_way: usize,
    }

    impl Link {
        fn new(idle: f32, each: f32) -> Link {
            Link {
                idle,
                each,
                under_way: MIN,
            }
        }
    }

    /// `secs` of downloads over `link`: the most under way at once.
    fn load(p: &mut Pace, now: &mut Instant, link: &mut Link, secs: u64) -> usize {
        let end = *now + Duration::from_secs(secs);
        let mut most = 0;
        while *now < end {
            let ms = link.idle + link.each * link.under_way as f32;
            *now += Duration::from_secs_f32(ms / 1000.0 / link.under_way as f32);
            p.note_saturated();
            p.answer(headers(ms, link.under_way), *now);
            // one ended; as many start as the limit has room for
            link.under_way = p.limit().max(link.under_way - 1);
            most = most.max(link.under_way);
        }
        most
    }

    fn headers(ms: f32, under_way: usize) -> Answer {
        Answer::Headers {
            after: Duration::from_secs_f32(ms / 1000.0),
            idle: leaves_idle(under_way - 1),
        }
    }

    #[test]
    fn a_connection_our_downloads_fill_stays_held_back() {
        let mut now = Instant::now();
        let mut p = Pace::new(None, now);
        let most = load(&mut p, &mut now, &mut Link::new(50.0, 2.0), 120);
        assert!(most <= 64, "{most} downloads at once on a full connection");
    }

    #[test]
    fn a_path_that_became_slower_is_learnt_under_load() {
        let mut now = Instant::now();
        let mut p = Pace::new(None, now);
        let mut link = Link::new(50.0, 0.05);
        load(&mut p, &mut now, &mut link, 20);
        assert_eq!(p.limit(), MAX);
        // a VPN turned on: farther, with as much room
        link.idle = 250.0;
        load(&mut p, &mut now, &mut link, 60);
        assert_eq!(p.limit(), MAX);
    }

    #[test]
    fn a_lucky_window_does_not_stop_the_growth() {
        let mut now = Instant::now();
        let mut p = Pace::new(None, now);
        window(&mut p, &mut now, 35, true);
        for _ in 0..40 {
            window(&mut p, &mut now, 62, true);
        }
        assert_eq!(p.limit(), MAX);
    }

    /// Answers that came late until the baseline is measured again.
    fn measuring(now: &mut Instant) -> Pace {
        let mut p = Pace::new(None, *now);
        window(&mut p, now, 50, true);
        *now += MEASURE_EVERY;
        for _ in 0..4 {
            window(&mut p, now, 300, true);
            if p.limit() == FEW {
                return p;
            }
        }
        panic!("no measurement");
    }

    #[test]
    fn a_measurement_ends_with_enough_idle_answers() {
        let mut now = Instant::now();
        let mut p = measuring(&mut now);
        // those that left before it tell nothing
        window(&mut p, &mut now, 900, true);
        assert_eq!(p.limit(), FEW);
        for _ in 0..IDLE_ANSWERS {
            assert_eq!(p.limit(), FEW);
            p.answer(headers(280.0, FEW), now);
        }
        assert_eq!(p.limit(), MIN);
        assert_eq!(p.baseline_ms(), Some(280.0));
    }

    #[test]
    fn a_measurement_is_given_up_when_nothing_answers_or_on_a_refusal() {
        let mut now = Instant::now();
        let mut p = measuring(&mut now);
        let (limit, until) = p.limit_at(now, FEW - 1);
        assert_eq!(limit, FEW);
        let until = until.expect("read again later");
        assert!(until <= now + MEASURE_MOST);
        assert_eq!(p.limit_at(until, FEW), (MIN, None));
        assert_eq!(p.baseline_ms(), Some(50.0));

        let mut p = measuring(&mut now);
        p.answer(Answer::Refused, now);
        assert_eq!(p.limit_at(now, FEW), (MIN, None));
    }

    /// On a slow link the downloads under way when it starts take longer to
    /// end than a measurement may last: none of its requests has left yet.
    #[test]
    fn a_measurement_waits_for_the_downloads_under_way() {
        let mut now = Instant::now();
        let mut p = measuring(&mut now);
        assert_eq!(p.limit_at(now, MIN).0, FEW);
        now += MEASURE_MOST + Duration::from_secs(1);
        assert_eq!(p.limit_at(now, FEW).0, FEW);
        // the first of its requests can leave: its time starts
        assert_eq!(p.limit_at(now, FEW - 1), (FEW, Some(now + MEASURE_MOST)));
        now += MEASURE_MOST / 2;
        assert_eq!(p.limit_at(now, FEW).0, FEW);
        for _ in 0..IDLE_ANSWERS {
            p.answer(headers(280.0, FEW), now);
        }
        assert_eq!(p.baseline_ms(), Some(280.0));
    }

    #[test]
    fn downloads_that_do_not_end_give_the_measurement_up() {
        let mut now = Instant::now();
        let mut p = measuring(&mut now);
        let (_, until) = p.limit_at(now, MIN);
        let until = until.expect("read again later");
        assert!(until <= now + DRAIN_MOST);
        now = until;
        assert_eq!(p.limit_at(now, MIN), (MIN, None));
        // the next one only after as long as after any other
        for _ in 0..4 {
            window(&mut p, &mut now, 300, true);
        }
        assert_eq!(p.limit_at(now, MIN), (MIN, None));
    }

    #[test]
    fn a_few_answers_do_not_lower_the_baseline() {
        let mut now = Instant::now();
        let mut p = Pace::new(None, now);
        window(&mut p, &mut now, 50, true);
        now += WINDOW_TIME;
        p.answer(headers(5.0, MIN), now);
        assert_eq!(p.baseline_ms(), Some(50.0));
    }

    #[test]
    fn the_users_own_number_is_never_measured() {
        let mut now = Instant::now();
        let mut p = Pace::new(Some(64), now);
        let mut link = Link::new(50.0, 2.0);
        link.under_way = 64;
        window(&mut p, &mut now, 50, true);
        load(&mut p, &mut now, &mut link, 60);
        assert_eq!(p.limit_at(now, 64), (64, None));
    }
}
