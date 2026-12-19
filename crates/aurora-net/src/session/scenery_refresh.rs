//! A single short request for the surroundings after a crowded arrival.
//! AgentUpdate already reports an idle camera once a second. Only try the
//! region's InterestList capability if the scene is dominated by outfits,
//! full updates keep coming, and actual insertions have stopped.
//! The network counters here are per circuit, independent of profiling.

use super::{AgentControls, InterestListMode, Session, interest_mode};
use glam::Vec3;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

pub(super) const LOG: &str = "aurora_net::scenery_refresh";
const WINDOW: Duration = Duration::from_secs(300);
const SETTLE: Duration = Duration::from_secs(20);
// A batch can be in flight between the circuit and the scene. The scene
// already checks 30 seconds of real insertions. Duplicate updates should
// only delay the decision briefly.
const IN_FLIGHT: Duration = Duration::from_secs(5);
const FRESH: Duration = Duration::from_secs(20);
const FULL_GAP: Duration = Duration::from_secs(4);
const PULSE: Duration = Duration::from_secs(5);

/// The region worker owns the hard deadline. Dropping the watch can
/// shorten it without waiting for another update from the viewer.
pub(super) struct Pulse {
    pub(super) until: Instant,
    pub(super) stop: oneshot::Receiver<()>,
}

#[derive(Clone, Copy)]
struct Camera {
    eye: Vec3,
    aim: Vec3,
    fov: f32,
}

pub(super) struct Watch {
    start: Instant,
    camera: Option<Camera>,
    still_since: Instant,
    last_reason: Option<(&'static str, Instant)>,
    sparse_at: Option<Instant>,
    compressed: usize,
    last_compressed: Option<Instant>,
    full: usize,
    live_since: Instant,
    last_full: Instant,
    unheld_since: Instant,
    stop: Option<oneshot::Sender<()>>,
}

#[derive(PartialEq, Debug)]
enum Action {
    Wait,
    Finish,
    Request,
}

impl Watch {
    pub(super) fn arrival() -> Option<Box<Self>> {
        (std::env::var("AURORA_SCENERY_REFRESH").as_deref() != Ok("0")).then(|| Box::new(Self::new(Instant::now())))
    }

    fn new(now: Instant) -> Self {
        Self {
            start: now,
            camera: None,
            still_since: now,
            last_reason: None,
            sparse_at: None,
            compressed: 0,
            last_compressed: None,
            full: 0,
            live_since: now,
            last_full: now,
            unheld_since: now,
            stop: None,
        }
    }

    pub(super) fn sparse(&mut self, sparse: bool, now: Instant) {
        self.sparse_at = sparse.then_some(now);
    }

    pub(super) fn full(&mut self, count: usize, now: Instant) {
        if count == 0 {
            return;
        }
        if self.full == 0 || now.saturating_duration_since(self.last_full) > FULL_GAP {
            self.live_since = now;
            self.full = 0;
        }
        self.full = self.full.saturating_add(count);
        self.last_full = now;
    }

    /// False retires the watch. Packet totals include repeated objects and
    /// updates to attachments, so never use them to infer completeness.
    pub(super) fn compressed(&mut self, count: usize, now: Instant) -> bool {
        if count == 0 {
            return true;
        }
        if self.stop.is_some() {
            log::info!(target: LOG, "scenery refresh: compressed updates resumed");
            return false;
        }
        self.compressed = self.compressed.saturating_add(count);
        self.last_compressed = Some(now);
        true
    }

    fn report(&mut self, reason: &'static str, now: Instant) {
        if let Some((previous, at)) = self.last_reason
            && (previous == reason || (now.saturating_duration_since(at) < IN_FLIGHT && !matches!(reason, "ready" | "expired" | "cached")))
        {
            return;
        }
        self.last_reason = Some((reason, now));
        log::info!(target: LOG, "scenery refresh: watch reason={reason} age_s={} full={} compressed={}",
            now.saturating_duration_since(self.start).as_secs(), self.full, self.compressed);
    }

    pub(super) fn cached(&mut self) {
        self.report("cached", Instant::now());
    }

    fn check(&mut self, c: &AgentControls, fov: f32, available: bool, now: Instant) -> Action {
        let age = |then| now.saturating_duration_since(then);
        if age(self.start) >= WINDOW || !c.camera_center.is_finite() || !c.camera_at.is_finite() || !fov.is_finite() {
            self.report("expired", now);
            return Action::Finish;
        }
        // Compare against a fixed origin so a sequence of small movements
        // also resets the quiet time. An early camera correction should
        // not disarm the watch for the rest of the arrival.
        let current = Camera {
            eye: c.camera_center,
            aim: c.camera_at,
            fov,
        };
        let camera = self.camera.get_or_insert(current);
        if camera.eye.distance_squared(c.camera_center) > 0.1 * 0.1
            || camera.aim.distance_squared(c.camera_at) > 0.02 * 0.02
            || (camera.fov - fov).abs() > 0.005
        {
            self.camera = Some(current);
            self.still_since = now;
            self.report("camera", now);
            if self.stop.is_some() {
                return Action::Finish;
            }
        }
        // A holder or a camera correction just before settling ends still
        // needs a full quiet interval before an automatic request.
        if !available {
            self.unheld_since = now;
        }
        if age(self.start) < SETTLE {
            self.report("settling", now);
            return Action::Wait;
        }
        let sparse = self.sparse_at.is_some_and(|t| age(t) < FRESH);
        let live = age(self.last_full) <= FULL_GAP;
        if let Some(stop) = &self.stop {
            return if stop.is_closed() || !available || !sparse || !live {
                Action::Finish
            } else {
                Action::Wait
            };
        }
        let reason = if age(self.still_since) < SETTLE {
            "camera"
        } else if !available || age(self.unheld_since) < SETTLE {
            "busy"
        } else if !sparse {
            "scene"
        } else if !live || self.full < 1024 || age(self.live_since) < SETTLE || self.last_compressed.is_some_and(|t| age(t) < IN_FLIGHT) {
            "traffic"
        } else {
            self.report("ready", now);
            return Action::Request;
        };
        self.report(reason, now);
        Action::Wait
    }

    fn begin(&mut self, now: Instant) -> Pulse {
        let (tx, stop) = oneshot::channel();
        self.stop = Some(tx);
        log::info!(target: LOG, "scenery refresh: requested after {} s, full={} compressed={}",
            now.saturating_duration_since(self.start).as_secs(), self.full, self.compressed);
        Pulse { until: now + PULSE, stop }
    }
}

impl Session<'_> {
    pub(super) fn stop_scenery_watch(&mut self) {
        if let Some(sim) = self.main.and_then(|addr| self.sims.get_mut(&addr)) {
            sim.scenery = None;
        }
    }

    pub(super) fn check_scenery(&mut self, controls: &AgentControls, now: Instant) {
        let Some(addr) = self.main else { return };
        let Some(sim) = self.sims.get_mut(&addr) else { return };
        let Some(watch) = &mut sim.scenery else { return };
        let available = self.logout_started.is_none()
            && self.agent_moved
            && sim.caps.contains_key("InterestList")
            && interest_mode(self.interest_list, &self.interest_regions, sim.handle) == InterestListMode::Default;
        match watch.check(controls, self.fov, available, now) {
            Action::Wait => {}
            Action::Finish => sim.scenery = None,
            Action::Request => {
                let pulse = watch.begin(now);
                self.queue_interest_list(addr, Some(pulse));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stalled(now: Instant) -> Watch {
        let mut watch = Watch::new(now);
        assert!(watch.compressed(486, now + Duration::from_secs(30)));
        for sec in 31..=80 {
            let at = now + Duration::from_secs(sec);
            watch.full(50, at);
            assert_eq!(watch.check(&AgentControls::default(), 1.0, true, at), Action::Wait);
        }
        watch
    }

    #[test]
    fn one_refresh_needs_the_scene_hint_and_ends_on_resumed_objects() {
        let start = Instant::now();
        let mut watch = stalled(start);
        let now = start + Duration::from_secs(80);
        let controls = AgentControls::default();
        watch.sparse(true, now);
        assert_eq!(watch.check(&controls, 1.0, true, now), Action::Request);
        let pulse = watch.begin(now);
        assert_eq!(pulse.until, now + Duration::from_secs(5));
        assert_eq!(watch.check(&controls, 1.0, true, now), Action::Wait);
        assert!(watch.compressed(0, now));
        assert!(!watch.compressed(3, now));
        drop(pulse);
        assert_eq!(watch.check(&controls, 1.0, true, now), Action::Finish);
    }

    #[test]
    fn movement_or_a_holder_during_settling_restarts_the_quiet_interval() {
        let start = Instant::now();
        for moved in [true, false] {
            let mut watch = Watch::new(start);
            let c = AgentControls::default();
            for sec in 0..=39 {
                let now = start + Duration::from_secs(sec);
                watch.full(80, now);
                watch.sparse(sec >= 30, now);
                let fov = if moved && sec >= 19 { 1.1 } else { 1.0 };
                let available = moved || sec != 19;
                let expected = if sec == 39 { Action::Request } else { Action::Wait };
                assert_eq!(watch.check(&c, fov, available, now), expected);
            }
        }
    }

    #[test]
    fn movement_delays_the_request_and_stops_an_active_pulse() {
        let start = Instant::now();
        let mut watch = stalled(start);
        let now = start + Duration::from_secs(80);
        let mut controls = AgentControls::default();
        watch.sparse(true, now);
        assert_eq!(watch.check(&controls, 1.1, true, now), Action::Wait);
        controls.camera_center.x += 0.2;
        assert_eq!(watch.check(&controls, 1.0, true, now), Action::Wait);
        for sec in 1..20 {
            let at = now + Duration::from_secs(sec);
            watch.full(80, at);
            watch.sparse(true, at);
            assert_eq!(watch.check(&controls, 1.0, true, at), Action::Wait);
        }
        let at = now + SETTLE;
        assert_eq!(watch.check(&controls, 1.0, true, at), Action::Request);
        let _pulse = watch.begin(at);
        controls.camera_at = Vec3::Y;
        assert_eq!(watch.check(&controls, 1.0, true, at), Action::Finish);
        assert_eq!(
            stalled(start).check(&AgentControls::default(), 1.0, true, start + WINDOW),
            Action::Finish
        );
    }

    #[test]
    fn large_initial_delivery_and_a_few_repeated_updates_do_not_disarm_the_watch() {
        let start = Instant::now();
        let mut watch = Watch::new(start);
        let c = AgentControls::default();
        // A busy arrival with two outfit requests. The second request would
        // hold the interest list again at 85 s. The sync queue clears at 78 s.
        for sec in 1..=78 {
            let now = start + Duration::from_secs(sec);
            watch.full(80, now);
            let compressed = match sec {
                9 => 1187,
                19 => 475,
                70 => 7,
                _ => 0,
            };
            assert!(watch.compressed(compressed, now));
            watch.sparse(sec == 78, now);
            let available = !(12..=43).contains(&sec);
            let expected = if sec == 78 { Action::Request } else { Action::Wait };
            assert_eq!(watch.check(&c, 1.0, available, now), expected);
        }
        let at = start + Duration::from_secs(78);
        let _pulse = watch.begin(at);
        watch.sparse(false, at);
        assert_eq!(watch.check(&c, 1.0, true, at), Action::Finish);
    }

    #[test]
    fn no_refresh_for_a_silent_region_a_burst_or_a_stale_hint() {
        let start = Instant::now();
        let now = start + Duration::from_secs(80);
        let mut watch = stalled(start);
        let c = AgentControls::default();
        watch.sparse(true, now - FRESH);
        assert_eq!(watch.check(&c, 1.0, true, now), Action::Wait);
        watch.sparse(true, now);
        assert_eq!(watch.check(&c, 1.0, false, now), Action::Wait);
        assert_eq!(watch.check(&c, 1.0, true, now), Action::Wait);
        let resume = now + Duration::from_secs(30);
        watch.sparse(true, resume);
        assert_eq!(watch.check(&c, 1.0, true, resume), Action::Wait);
        watch.full(5000, resume);
        assert_eq!(watch.check(&c, 1.0, true, resume), Action::Wait);

        let mut normal = stalled(start);
        normal.sparse(true, now);
        assert!(normal.compressed(1, now));
        assert_eq!(normal.check(&c, 1.0, true, now), Action::Wait);
        assert!(normal.compressed(500, now));
        normal.full(100, now + Duration::from_secs(3));
        assert_eq!(normal.check(&c, 1.0, true, now + Duration::from_secs(4)), Action::Wait);
        assert_eq!(normal.check(&c, 1.0, true, now + IN_FLIGHT), Action::Request);
        let mut held = stalled(start);
        held.sparse(true, now);
        assert_eq!(held.check(&c, 1.0, false, now), Action::Wait);
        assert_eq!(held.check(&c, 1.0, true, now + Duration::from_secs(2)), Action::Wait);
    }
}
