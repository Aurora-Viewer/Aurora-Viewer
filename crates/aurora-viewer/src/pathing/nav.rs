//! When a walk plans, and when it stops trying: what it remembers between
//! two plans. It lives in the autopilot, so that it ends and moves with the
//! walk.

use super::trail::Trail;
use super::*;
use std::time::{Duration, Instant};

/// Never more often than this, but after a stop.
const SOONEST: Duration = Duration::from_millis(500);
/// The way ahead is looked at again this often: a door closes, an object
/// arrives, the window moves on.
const RECHECK: Duration = Duration::from_millis(1000);
/// The goal has moved this far: another plan.
const GOAL_MOVED: f32 = 2.0;
/// What is left of a route to the edge of its window when the next is asked.
pub const PARTLY_LEFT: f32 = 8.0;
/// How long a spot that stopped us stays closed.
const BLOCKED_FOR: Duration = Duration::from_secs(30);
/// Stops without real progress before today's behaviour is back.
const MAX_STALLS: u8 = 3;
/// Real progress: this much nearer the goal than at the first of them.
/// (Following, thirty seconds without a stop are too: the walk has no end,
/// and a door that stops us now and then must not add up.)
const PROGRESS: f32 = 2.0;
/// The most a plan waits for the next because it took long.
const LONGEST_PAUSE: Duration = Duration::from_secs(3);

/// Where the walk has been: a place every this many metres, so many at most.
const BEEN_EVERY: f32 = 2.0;
const BEEN_KEPT: usize = 200;
/// Walked this far without getting [`PROGRESS`] nearer the goal, the walk
/// goes straight as it always did: round a goal it cannot reach, it would
/// wander on. (A guess: a walk round a long building fits in it.)
const DETOUR: f32 = 300.0;

/// How long the walk stands for a first plan, or for one after a stop:
/// better than setting off into the wall it goes round.
const HOLD: f32 = 1.0;
/// A route to the edge of its window that brings the goal nearer by less
/// than this share of its length goes round something the window does not
/// see the end of: the walk looks in the wide window from then on. (A
/// guess: a box on the way costs a tenth, a wall across it more than half.)
const GOES_ROUND: f32 = 0.5;
/// Routes shorter than this tell nothing of the way.
const GOES_ROUND_FROM: f32 = 4.0;

#[derive(Clone, Debug, Default)]
pub struct Navigator {
    /// The walk goes round obstacles (the setting).
    pub on: bool,
    pub trail: Trail,
    /// The height our centre has on the goal's floor, when it is not the
    /// target's own.
    pub level: Option<f32>,
    /// From that height to the floor found under the goal.
    drop: f32,
    /// Seconds left to stand still for a plan.
    hold: f32,
    blocked: Vec<(Stop, Instant)>,
    /// The goal of the last plan asked, and when.
    asked: Option<(Vec3, Instant)>,
    /// The plan awaited: another one's answer is stale.
    awaited: Option<u64>,
    /// Ask at once.
    urgent: bool,
    /// The route under way ends at the edge of its window.
    partly: bool,
    stalls: u8,
    /// How far the goal was at the first of those stops, and when the last
    /// one was.
    first_left: f32,
    last_stall: Option<Instant>,
    /// The last plan found no way.
    lost: bool,
    /// Where the walk has been, the latest place last.
    been: Vec<Vec3>,
    /// The nearest the goal has been, and the metres walked since.
    detour: Option<(f32, f32)>,
    /// It went [`DETOUR`] without getting nearer.
    wandered: bool,
    /// The walk plans in the wide window: the first saw no way.
    wide: bool,
    /// The next plan starts afresh, without the route under way: the wide
    /// window's first, which must not keep the narrow one's way round.
    afresh: bool,
    /// How long the last plan took.
    pub took: Duration,
}

impl Navigator {
    /// Whether to plan now for `goal`. `left`: what is left of the route;
    /// `resting`: arrived beside the leader, who stands still.
    pub fn due(&self, goal: Vec3, left: Option<f32>, resting: bool, now: Instant) -> bool {
        let Some((asked_for, at)) = self.asked else {
            return true;
        };
        if self.awaited.is_some() {
            return false;
        }
        if self.wandered {
            return false;
        }
        let since = now.saturating_duration_since(at);
        let moved = asked_for.distance(goal) >= GOAL_MOVED;
        let ending = self.partly && left.is_none_or(|l| l < PARTLY_LEFT);
        // (a place heavy to plan is looked at less often; not the end of a
        // route to the edge of its window, which the walk would run out of)
        let pause = (self.took * 5).min(LONGEST_PAUSE);
        self.urgent || (ending && !resting && since >= SOONEST) || since >= SOONEST.max(pause) && (moved || (!resting && since >= RECHECK))
    }

    /// Whether the next plan is to start without the route under way.
    pub fn afresh(&self) -> bool {
        self.afresh
    }

    /// The walk went [`DETOUR`] without getting nearer: no more plans.
    pub fn gave_up(&self) -> bool {
        self.wandered
    }

    pub fn ask(&mut self, generation: u64, goal: Vec3, now: Instant) {
        self.asked = Some((goal, now));
        self.awaited = Some(generation);
        self.urgent = false;
        self.afresh = false;
        self.blocked.retain(|(_, at)| now.saturating_duration_since(*at) < BLOCKED_FOR);
    }

    /// Whether the answer `generation` is the one awaited.
    pub fn awaits(&self, generation: u64) -> bool {
        self.awaited == Some(generation)
    }

    /// An answer came, asked with our feet at `feet`. False when it is
    /// stale: to throw away.
    pub fn answered(&mut self, generation: u64, outcome: &Outcome, feet: Vec3) -> bool {
        if !self.awaits(generation) {
            return false;
        }
        self.awaited = None;
        self.hold = 0.0;
        let goal = self.asked.map_or(feet, |(goal, _)| goal);
        match outcome {
            Outcome::Keep => {}
            Outcome::Direct { floor } => {
                self.partly = false;
                self.lost = false;
                self.drop = floor - goal.z;
            }
            Outcome::Route { points, complete } => {
                self.partly = !complete;
                self.lost = false;
                self.drop = points.last().filter(|_| *complete).map_or(0.0, |p| p.z - goal.z);
                if !complete && !self.wide && goes_round(feet, goal, points) {
                    log::info!("autopilot: the 40 m window's way goes round, planning in the 80 m one");
                    self.widen(false);
                }
            }
            // (no way in the window: once more in the wide one, standing,
            // before the straight walk)
            Outcome::None if !self.wide && self.on => {
                self.partly = false;
                log::info!("autopilot: the 40 m window shows no way, planning in the 80 m one");
                self.widen(true);
            }
            Outcome::None => {
                self.partly = false;
                self.lost = true;
            }
        }
        true
    }

    /// Plan in the wide window from now on, at once.
    fn widen(&mut self, stand: bool) {
        self.wide = true;
        self.urgent = true;
        self.afresh = true;
        // (until its plan comes: the wide window's first takes longer)
        if stand {
            self.hold = LONGEST_PAUSE.as_secs_f32();
        }
    }

    /// Whether the walk plans in the wide window.
    pub fn wide(&self) -> bool {
        self.wide
    }

    /// The plan awaited will not come (no thread to make it): the straight
    /// walk, until the next one asked.
    pub fn failed(&mut self) {
        self.awaited = None;
        self.partly = false;
        self.lost = true;
        self.hold = 0.0;
    }

    /// The route under way still ends at `floor`, for the goal asked last.
    pub fn kept(&mut self, floor: f32) {
        if !self.partly
            && let Some((goal, _)) = self.asked
        {
            self.drop = floor - goal.z;
        }
    }

    /// The walk gets no nearer: close the spot `ahead` for a while and plan
    /// again. False when it is time to stop, as without a route. `following`:
    /// the goal walks too.
    pub fn stalled(&mut self, feet: Vec3, ahead: Vec3, following: bool, now: Instant) -> bool {
        let left = self.asked.map_or(0.0, |(goal, _)| goal.distance(feet));
        let quiet = self.last_stall.is_none_or(|at| now.saturating_duration_since(at) >= BLOCKED_FOR);
        if self.last_stall.is_none() || left <= self.first_left - PROGRESS || (following && quiet) {
            self.first_left = left;
            self.stalls = 0;
        }
        self.last_stall = Some(now);
        if self.lost || self.stalls >= MAX_STALLS {
            return false;
        }
        // (each stop closes 2 m more to both sides: what stops us may be a
        // wall the viewer does not show, and there are three tries)
        let across = f32::from(self.stalls) * PROGRESS;
        self.stalls += 1;
        let ahead = ahead.with_z(0.0).normalize_or_zero();
        let stop = Stop {
            at: feet + ahead * (BODY_RADIUS + BLOCKED_RADIUS * 0.6),
            across: ahead.truncate().perp() * across,
        };
        self.blocked.push((stop, now));
        // (a plan asked before the stop does not know of it)
        self.awaited = None;
        self.urgent = true;
        self.hold = HOLD;
        true
    }

    /// The walk plans from now on.
    pub fn start(&mut self) {
        self.on = true;
        self.hold = HOLD;
    }

    /// Whether the walk plans: else it goes as it always did, also once no
    /// way was found.
    pub fn leads(&self) -> bool {
        self.on && !self.lost && !self.wandered
    }

    /// The walk is at `feet`. `following`: the goal walks too, and getting
    /// no nearer is no detour.
    pub fn walked(&mut self, feet: Vec3, following: bool) {
        let Some(&last) = self.been.last() else {
            self.been.push(feet);
            return;
        };
        let step = last.truncate().distance(feet.truncate());
        if step < BEEN_EVERY {
            return;
        }
        if self.been.len() >= BEEN_KEPT {
            self.been.remove(0);
        }
        self.been.push(feet);
        let Some((goal, _)) = self.asked.filter(|_| !following) else {
            return;
        };
        let left = goal.truncate().distance(feet.truncate());
        match &mut self.detour {
            Some((nearest, since)) if left > *nearest - PROGRESS => {
                *since += step;
                if *since > DETOUR && !self.wandered {
                    log::info!("autopilot: {DETOUR} m without getting nearer, the straight walk as without a route");
                    self.wandered = true;
                }
            }
            detour => *detour = Some((left, 0.0)),
        }
    }

    /// Where the walk has been, the latest place last.
    pub fn been(&self) -> &[Vec3] {
        &self.been
    }

    /// The way the walk goes, its last 8 m, while its route ends at the edge
    /// of the window: the next window carries on along a wall, rather than
    /// turn to the edge that looks nearest the goal and back again.
    pub fn heading(&self) -> Option<Vec2> {
        if !self.partly {
            return None;
        }
        let from = self.been.get(self.been.len().checked_sub(5)?)?;
        (*self.been.last()? - *from).truncate().try_normalize()
    }

    pub fn partly(&self) -> bool {
        self.partly
    }

    /// Whether to stand still this frame, for a plan to come.
    pub fn holds(&mut self, dt: f32) -> bool {
        self.hold = (self.hold - dt).max(0.0);
        self.hold > 0.0
    }

    /// The height to arrive at: the goal's `level`, down to its floor.
    pub fn arrival(&self, target: f32) -> f32 {
        self.level.unwrap_or(target) + self.drop
    }

    pub fn blocked(&self) -> Vec<Stop> {
        self.blocked.iter().map(|(stop, _)| *stop).collect()
    }

    /// The origin of the positions moved: so does all that is kept, and an
    /// answer still to come is about the old one.
    pub fn shift(&mut self, delta: Vec3) {
        self.trail.shift(delta);
        for p in &mut self.been {
            *p += delta;
        }
        for (stop, _) in &mut self.blocked {
            stop.at += delta;
        }
        if let Some((goal, _)) = &mut self.asked {
            *goal += delta;
        }

        if let Some(level) = &mut self.level {
            *level += delta.z;
        }
        if self.awaited.take().is_some() {
            self.urgent = true;
        }
    }
}

/// Whether a route to the edge of its window goes round more than it goes
/// on ([`GOES_ROUND`]).
fn goes_round(feet: Vec3, goal: Vec3, points: &[Vec3]) -> bool {
    let Some(end) = points.last() else {
        return false;
    };
    let walked = length(feet, points);
    let nearer = feet.truncate().distance(goal.truncate()) - end.truncate().distance(goal.truncate());
    walked >= GOES_ROUND_FROM && nearer < walked * GOES_ROUND
}
