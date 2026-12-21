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
/// Real progress: this far from where the first of them was.
const PROGRESS: f32 = 2.0;

/// How long the walk stands for a first plan, or for one after a stop:
/// better than setting off into the wall it goes round.
const HOLD: f32 = 0.5;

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
    stalled_at: Option<Vec3>,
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
        // (a place heavy to plan is looked at less often: a fifth of the
        // time at most)
        let recheck = since >= RECHECK.max(self.took * 5);
        self.urgent || since >= SOONEST && (moved || (!resting && (ending || recheck)))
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

    /// The walk gets no nearer: close the spot `ahead` for a while and plan
    /// again. False when it is time to stop, as without a route.
    pub fn stalled(&mut self, feet: Vec3, ahead: Vec3, now: Instant) -> bool {
        if self.stalled_at.is_none_or(|p| p.distance(feet) >= PROGRESS) {
            self.stalled_at = Some(feet);
            self.stalls = 0;
        }
        if self.lost || self.stalls >= MAX_STALLS {
            return false;
        }
        // (each stop about the same place closes twice as much of it: what
        // stops us may be a wall the viewer does not show)
        let across = f32::from(self.stalls) * PROGRESS * 0.5;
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
        if let Some(p) = &mut self.stalled_at {
            *p += delta;
        }
        if let Some(level) = &mut self.level {
            *level += delta.z;
        }
        if self.awaited.take().is_some() {
            self.urgent = true;
        }
    }
}
