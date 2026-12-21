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

/// How long the walk stands for a first plan, or for one after a stop:
/// better than setting off into the wall it goes round.
const HOLD: f32 = 1.0;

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
        let since = now.saturating_duration_since(at);
        let moved = asked_for.distance(goal) >= GOAL_MOVED;
        let ending = self.partly && left.is_some_and(|l| l < PARTLY_LEFT);
        // (a place heavy to plan is looked at less often)
        let pause = (self.took * 5).min(LONGEST_PAUSE);
        self.urgent || since >= SOONEST.max(pause) && (moved || (!resting && (ending || since >= RECHECK)))
    }

    pub fn ask(&mut self, generation: u64, goal: Vec3, now: Instant) {
        self.asked = Some((goal, now));
        self.awaited = Some(generation);
        self.urgent = false;
        self.blocked.retain(|(_, at)| now.saturating_duration_since(*at) < BLOCKED_FOR);
    }

    /// Whether the answer `generation` is the one awaited.
    pub fn awaits(&self, generation: u64) -> bool {
        self.awaited == Some(generation)
    }

    /// An answer came. False when it is stale: to throw away.
    pub fn answered(&mut self, generation: u64, outcome: &Outcome) -> bool {
        if !self.awaits(generation) {
            return false;
        }
        self.awaited = None;
        self.hold = 0.0;
        let goal = self.asked.map_or(0.0, |(goal, _)| goal.z);
        match outcome {
            Outcome::Keep => {}
            Outcome::Direct { floor } => {
                self.partly = false;
                self.lost = false;
                self.drop = floor - goal;
            }
            Outcome::Route { points, complete } => {
                self.partly = !complete;
                self.lost = false;
                self.drop = points.last().filter(|_| *complete).map_or(0.0, |p| p.z - goal);
            }
            Outcome::None => {
                self.partly = false;
                self.lost = true;
            }
        }
        true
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
        self.on && !self.lost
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
