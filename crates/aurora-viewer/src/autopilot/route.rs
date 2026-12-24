//! A ground walk along a planned way (src/pathing): waypoint after waypoint,
//! without slowing, and the usual arrival at the last one. An Aurora
//! addition; without a plan the walk is the autopilot's own.

use super::{AutoPilot, Finish, MAX_TIME_NO_PROGRESS, Step};
use crate::pathing::{self, Outcome, SAME_FLOOR};
use aurora_net::control;
use glam::Vec3;
use std::collections::VecDeque;
use std::time::Instant;

/// A waypoint is behind within this distance of it...
const RADIUS: f32 = 0.4;
/// ...and nearer where the way turns: a corner is not cut by more than this,
/// as the plan passes the walls at [`pathing::BODY_MARGIN`].
const MAX_CUT: f32 = 0.08;
const MIN_RADIUS: f32 = 0.12;
/// Turning along a way: faster than toward a target in the open, and walking
/// on through the corners. Walking on while the heading closes in, the body
/// drifts about speed x angle / TURN_RATE off the new leg: 0.08 m at a walk
/// after a 45° corner (0.2 m at the 12 of before, which brushed the posts of
/// AURORA_DEMO_PATHING=dense).
const TURN_RATE: f32 = 30.0;
const MAX_TURN: f32 = 20.0;
/// The cosine of the angle from which it walks: 45°, less at a run (below).
const AHEAD: f32 = 0.7;
/// The ground speeds, walking and running (the simulator's; a GUESS for
/// OpenSim, close to them).
const WALK_SPEED: f32 = 3.2;
const RUN_SPEED: f32 = 5.13;
/// How long the body's motion takes to follow a turn, as the viewer sees it:
/// its own-motion blend, a half-life of 0.06 s (OBJECT_DAMPING_TIME,
/// agent.rs), is a time constant of 0.087 s. Turned at the waypoint, the body
/// would swing wide of the new leg by speed x lag x the sine of the turn
/// (0.2 m at a walk round 45°, onto the posts of AURORA_DEMO_PATHING=dense).
/// A GUESS on the grid, where the simulator's answer adds to it: to
/// calibrate there.
const LAG: f32 = 0.087;
/// Turned speed x lag before the corner, the body comes onto the new leg,
/// cutting inside it by about this share of speed x lag x the sine of the
/// turn (0.37 for a first-order lag, with some room).
const SWING: f32 = 0.4;

/// Where a double-click walk stops when it walks round obstacles: as a
/// short walk does (the least of startAutoPilotGlobal's guess). Its guess,
/// the square root of the distance as the crow flies, would end a walk round
/// a wall metres short once the last leg comes in sight, and a long walk
/// 15 m short of the spot.
const ROUND_STOP: f32 = 0.5;

/// The waypoints left, at the height of the avatar's centre.
#[derive(Debug, Clone, Default)]
pub(super) struct Route {
    points: VecDeque<Vec3>,
    /// Where the leg under way began.
    from: Vec3,
    /// The stop distance is startAutoPilotGlobal's guess (a double-click
    /// walk), not one asked for.
    guessed_stop: bool,
    /// Where a route that reaches the goal ends: beside it when the goal
    /// itself has no room. The walk arrives there too.
    end: Option<Vec3>,
}

impl Route {
    /// A double-click walk's.
    pub(super) fn guessed() -> Route {
        Route {
            guessed_stop: true,
            ..Route::default()
        }
    }

    pub(super) fn shift(&mut self, delta: Vec3) {
        self.from += delta;
        if let Some(end) = &mut self.end {
            *end += delta;
        }
        for p in &mut self.points {
            *p += delta;
        }
    }
}

impl AutoPilot {
    /// Whether the walk follows a plan, or waits for one.
    pub(super) fn leads(&self) -> bool {
        self.nav.leads() && !self.flying
    }

    /// Whether the walk goes round obstacles, now that it may.
    pub fn plan_ways(&mut self, on: bool, position: Vec3) {
        if on && !self.nav.on {
            self.nav.start();
        } else if !on && self.nav.on {
            self.nav = Default::default();
            // (a double-click walk still stops at the spot if turned on again)
            self.route = Route {
                guessed_stop: self.route.guessed_stop,
                ..Route::default()
            };
            self.reset_progress(position);
        }
    }

    /// The waypoints left, at the height of the avatar's centre.
    pub fn route(&self) -> impl ExactSizeIterator<Item = Vec3> + Clone + '_ {
        self.route.points.iter().copied()
    }

    /// What is left to walk along the route, if there is one.
    pub fn route_left(&self, position: Vec3) -> Option<f32> {
        let mut at = position;
        (!self.route.points.is_empty()).then(|| {
            self.route()
                .map(|p| {
                    let d = p.truncate().distance(at.truncate());
                    at = p;
                    d
                })
                .sum()
        })
    }

    /// The floor to plan for. `lift`: the height of our centre over our feet.
    pub fn floor_goal(&self, lift: f32) -> Vec3 {
        self.target.with_z(self.nav.level.unwrap_or(self.target.z) - lift)
    }

    /// How far from it a plan may end, for the walk to arrive.
    pub fn goal_slack(&self) -> f32 {
        (self.stop_distance - 0.2).clamp(0.3, 1.0)
    }

    /// Resting beside the leader.
    pub fn resting(&self) -> bool {
        self.waiting
    }

    /// The answer to the plan `generation`, asked for the origin of now.
    /// False when it is stale: nothing changes.
    pub fn planned(&mut self, generation: u64, outcome: Outcome, position: Vec3, lift: f32) -> bool {
        let led = self.leads();
        if !self.nav.answered(generation, &outcome, position - Vec3::Z * lift) || self.flying {
            return false;
        }
        match outcome {
            Outcome::Keep => {
                if let Some(end) = self.route.points.back() {
                    self.nav.kept(end.z - lift);
                }
                return true;
            }
            Outcome::Direct { .. } | Outcome::None => {
                self.route.points.clear();
                self.route.end = None;
            }
            Outcome::Route { points, complete } => {
                self.route.points = points.iter().map(|p| *p + Vec3::Z * lift).collect();
                self.route.end = self.route.points.back().copied().filter(|_| complete);
                self.route.from = position;
                self.skip_walked(position);
            }
        }
        if led && !self.leads() {
            // no way found: from here on, the straight walk of always
            self.reset_progress(position);
        }
        self.target_dist = (self.aim() - position).truncate().length();
        true
    }

    /// We walked on while the plan was made: drop the first legs already
    /// behind us.
    fn skip_walked(&mut self, position: Vec3) {
        let points = &self.route.points;
        let p = position.truncate();
        let best = (0..points.len().saturating_sub(1).min(4))
            .map(|i| {
                let (a, b) = (points[i].truncate(), points[i + 1].truncate());
                let along = (p - a).dot(b - a) / (b - a).length_squared().max(1e-6);
                (i, along, p.distance(a + (b - a) * along.clamp(0.0, 1.0)))
            })
            .filter(|(i, along, off)| *along > 0.0 && *off < MAX_CUT * 2.0 && (points[*i].z - position.z).abs() < SAME_FLOOR)
            .min_by(|a, b| a.2.total_cmp(&b.2));
        if let Some((i, ..)) = best {
            self.route.from = points[i];
            self.route.points.drain(..=i);
        }
    }

    /// The walk is stopped by something the plan did not know: close the
    /// spot and wait for another way. False when there is no more to try.
    pub fn reroute(&mut self, position: Vec3, lift: f32, now: Instant) -> bool {
        if !self.leads() {
            return false;
        }
        let ahead = self.aim() - position;
        if !self.nav.stalled(position - Vec3::Z * lift, ahead, self.leader.is_some(), now) {
            return false;
        }
        self.route.points.clear();
        self.reset_progress(position);
        true
    }

    /// Where to walk now.
    fn aim(&self) -> Vec3 {
        self.route.points.front().copied().unwrap_or(self.target)
    }

    /// Arrived on the last leg, and on the right floor.
    pub(super) fn route_reached(&self, position: Vec3) -> bool {
        !self.awaiting_flight(position)
            && self.route.points.len() <= 1
            && (self.route.points.is_empty() || !self.nav.partly())
            && [Some(self.target), self.route.end]
                .into_iter()
                .flatten()
                .any(|at| (at - position).truncate().length() <= self.arrival_distance())
            && self.on_its_floor(position)
    }

    /// How much the way turns at the waypoint under way, when another follows.
    fn corner(&self) -> Option<f32> {
        let (to, next) = (*self.route.points.front()?, *self.route.points.get(1)?);
        let turn = (to - self.route.from).truncate().angle_to((next - to).truncate()).abs();
        Some(if turn.is_finite() { turn } else { 0.0 })
    }

    /// The cosine of the angle from which a routed walk walks on: where the
    /// drift while it turns stays within [`MAX_CUT`].
    fn ahead(&self) -> f32 {
        let speed = if self.run { RUN_SPEED } else { WALK_SPEED };
        let sine = (MAX_CUT * TURN_RATE / speed).min(1.0);
        AHEAD.max((1.0 - sine * sine).sqrt())
    }

    /// How near the goal the walk ends.
    pub fn arrival_distance(&self) -> f32 {
        if self.route.guessed_stop && self.leader.is_none() {
            self.stop_distance.min(ROUND_STOP)
        } else {
            self.stop_distance
        }
    }

    fn on_its_floor(&self, position: Vec3) -> bool {
        (self.nav.arrival(self.target.z) - position.z).abs() <= SAME_FLOOR
    }

    /// Leave behind the waypoints reached.
    fn advance(&mut self, position: Vec3, speed: f32) {
        while let Some(&to) = self.route.points.front() {
            let off = (to - position).truncate();
            let far = off.length();
            let along = (to - self.route.from).truncate().normalize_or(off.normalize_or_zero());
            let radius = match self.corner() {
                // (turned speed x lag before it, the body comes onto the
                // next leg; a sharper corner is reached gliding, see brake)
                Some(turn) if turns_moving(turn, speed) && speed >= 0.1 => speed * LAG,
                // (from a stand, no lag: the corner is cut by MAX_CUT at most)
                Some(turn) if turns_moving(turn, speed) => MAX_CUT / turn.sin().max(1e-3),
                Some(_) => MIN_RADIUS,
                None => RADIUS,
            }
            .clamp(MIN_RADIUS, RADIUS);
            // (past it a little to the side, or held off it by a corner)
            let passed = off.dot(along) <= 0.0 && far < RADIUS * 2.0;
            let held = self.no_progress > 0.5 && far < RADIUS * 1.5;
            if (to.z - position.z).abs() >= SAME_FLOOR || !(far <= radius || passed || held) {
                return;
            }
            self.route.from = to;
            self.route.points.pop_front();
            self.target_dist = (self.aim() - position).truncate().length();
        }
    }

    /// One frame of the walk, like the autopilot's on the ground, with the
    /// progress measured to the waypoint under way.
    pub(super) fn step_route(&mut self, position: Vec3, velocity: Vec3, at: Vec3, dt: f32) -> Step {
        let stop = |finish| Step {
            yaw: 0.0,
            flags: control::STOP,
            finish,
        };
        let there = (self.target - position).truncate().length();
        if self.reached(position) {
            self.no_progress = 0.0;
            self.previous_position = position;
            self.route.points.clear();
            self.waiting = self.leader.is_some();
            return stop(self.leader.is_none().then_some(Finish::Arrived));
        }
        if self.waiting {
            self.previous_position = position;
            self.no_progress = 0.0;
            if there <= self.stop_distance + 1.0 && self.on_its_floor(position) {
                return stop(None);
            }
            self.reset_progress(position);
        }
        if self.nav.holds(dt) {
            self.previous_position = position;
            return stop(None);
        }
        self.nav.walked(position, self.leader.is_some());
        if !self.leads() {
            // (wandered too far: the straight walk from here)
            self.reset_progress(position);
            return self.step_moving(position, velocity, at.y.atan2(at.x), dt, super::FlightResponse::default());
        }
        let speed = velocity.truncate().length().min(RUN_SPEED);
        self.advance(position, speed);
        let routed = !self.route.points.is_empty();
        // (at the end of a route to the edge of its window, before the next:
        // straight on would be into what it went round)
        if !routed && self.nav.partly() {
            self.previous_position = position;
            self.no_progress = 0.0;
            return stop(None);
        }
        let delta = (self.aim() - position).with_z(0.0);
        let far = delta.length();
        // (a corner too sharp to take walking: let go before it, glide to it)
        let brake = self.corner().is_some_and(|turn| !turns_moving(turn, speed)) && far <= speed * LAG + MIN_RADIUS;
        let progress = if !routed && self.leader.is_some() {
            (position - self.previous_position).dot(delta.normalize_or_zero()) > 0.001
        } else {
            far < self.target_dist - 0.001
        };
        self.no_progress = if progress { 0.0 } else { self.no_progress + dt };
        self.previous_position = position;
        self.target_dist = far;
        if self.no_progress > MAX_TIME_NO_PROGRESS {
            return stop(Some(Finish::NoProgress));
        }
        // (under an avatar whose flying is not known yet: wait for it, as the
        // straight walk does, within the same deadline)
        if self.awaiting_flight(position) && (self.target - position).truncate().length() <= self.stop_distance {
            return stop(None);
        }
        let direction = delta.normalize_or_zero();
        if direction == Vec3::ZERO {
            return stop(None);
        }
        let angle = at.cross(direction).z.atan2(at.dot(direction));
        let turn = if routed {
            (angle * (TURN_RATE * dt).min(1.0)).clamp(-MAX_TURN * dt, MAX_TURN * dt)
        } else {
            angle * (4.0 * dt).min(1.0)
        };
        let mut flags = if angle > 0.001 {
            control::YAW_POS
        } else if angle < -0.001 {
            control::YAW_NEG
        } else {
            0
        };
        if !brake && at.dot(direction) > if routed { self.ahead() } else { 0.9 } {
            flags |= control::AT_POS;
            let left = self.route_left(position).unwrap_or(there);
            if left > (self.arrival_distance() + 2.0).max(3.0) {
                flags |= control::FAST_AT;
            }
        }
        Step {
            yaw: turn,
            flags,
            finish: None,
        }
    }
}

const _: () = assert!(MAX_CUT <= 2.0 * pathing::BODY_MARGIN);

/// Whether a corner can be taken walking on at `speed`, cutting it by
/// [`MAX_CUT`] at most despite the body's lag.
fn turns_moving(turn: f32, speed: f32) -> bool {
    turn <= std::f32::consts::FRAC_PI_2 && SWING * speed * LAG * turn.sin() <= MAX_CUT
}

#[cfg(test)]
mod tests {
    use super::super::{AvatarTarget, FlightTarget, FollowSettings};
    use super::*;
    use crate::pathing::tests::{HEIGHT, LAND, Place, at, bridge, clutter, dead_end, doorway, request, upstairs, wall};
    use crate::pathing::{BODY_RADIUS, Request, trail::Leader};
    use std::time::Duration;

    const LIFT: f32 = HEIGHT * 0.5;

    /// What is left of the glue and the simulator: a body that walks where
    /// the flags say, stopped by the boxes of a place, and the plans of what
    /// the viewer sees of it.
    struct Walk {
        /// What stops the body, and what the planner is told.
        real: Place,
        seen: Place,
        pilot: AutoPilot,
        position: Vec3,
        /// The body's motion, which follows the flags with the viewer's lag.
        velocity: Vec3,
        yaw: f32,
        now: Instant,
        dt: f32,
        generation: u64,
        /// The answer under way and the frame it comes.
        coming: Option<(u64, u32, Outcome)>,
        frame: u32,
        least: f32,
        reroutes: u32,
        standing: u32,
        /// A route the planner answers, then keeps, instead of its own.
        fixed: Option<Vec<Vec3>>,
    }

    impl Walk {
        fn new(place: Place, start: [f32; 3], pilot: impl FnOnce(Vec3) -> AutoPilot) -> Walk {
            let position = at(start) + Vec3::Z * LIFT;
            let mut pilot = pilot(position);
            pilot.plan_ways(true, position);
            Walk {
                seen: place.clone(),
                real: place,
                pilot,
                position,
                velocity: Vec3::ZERO,
                yaw: 0.0,
                now: Instant::now(),
                dt: 1.0 / 60.0,
                generation: 0,
                coming: None,
                frame: 0,
                least: f32::MAX,
                reroutes: 0,
                standing: 0,
                fixed: None,
            }
        }

        fn to(place: Place, start: [f32; 3], goal: [f32; 3]) -> Walk {
            Walk::new(place, start, |from| {
                AutoPilot::start(from, at(goal) + Vec3::Z * LIFT, false, Instant::now())
            })
        }

        fn feet(&self) -> Vec3 {
            self.position - Vec3::Z * LIFT
        }

        fn frame(&mut self) -> Option<Finish> {
            self.frame += 1;
            self.now += Duration::from_secs_f32(self.dt);
            if let Some((generation, _, outcome)) = self.coming.take_if(|(_, frame, _)| *frame <= self.frame) {
                self.pilot.planned(generation, outcome, self.position, LIFT);
            }
            let goal = self.pilot.floor_goal(LIFT);
            let left = self.pilot.route_left(self.position);
            if self.pilot.nav.due(goal, left, self.pilot.resting(), self.now) {
                self.generation += 1;
                self.pilot.nav.ask(self.generation, goal, self.now);
                let feet = |p: Vec3| p - Vec3::Z * LIFT;
                let outcome = match &self.fixed {
                    Some(points) if self.generation == 1 => Outcome::Route {
                        points: points.clone(),
                        complete: true,
                    },
                    Some(_) => Outcome::Keep,
                    None => self.seen.answer(Request {
                        generation: self.generation,
                        start: self.feet(),
                        goal,
                        slack: self.pilot.goal_slack(),
                        arrive: self.pilot.arrival_distance(),
                        height: HEIGHT,
                        keep: if self.pilot.nav.afresh() {
                            Vec::new()
                        } else {
                            self.pilot.route().map(feet).collect()
                        },
                        keep_partly: self.pilot.nav.partly(),
                        trail: self.pilot.nav.trail.places().collect(),
                        blocked: self.pilot.nav.blocked(),
                        been: self.pilot.nav.been().to_vec(),
                        heading: self.pilot.nav.heading(),
                        wide: self.pilot.nav.wide(),
                    }),
                };
                // (a tenth of a second for the snapshot and the worker)
                self.coming = Some((self.generation, self.frame + (0.1 / self.dt) as u32, outcome));
            }
            let step = self.pilot.step_moving(
                self.position,
                self.velocity,
                self.yaw,
                self.dt,
                super::super::FlightResponse::default(),
            );
            self.yaw += step.yaw;
            if step.finish == Some(Finish::NoProgress) && self.pilot.reroute(self.position, LIFT, self.now) {
                self.reroutes += 1;
                return None;
            }
            let wanted = if step.flags & control::AT_POS != 0 {
                let speed = if self.pilot.run { RUN_SPEED } else { WALK_SPEED };
                Vec3::new(self.yaw.cos(), self.yaw.sin(), 0.0) * speed
            } else {
                self.standing += 1;
                Vec3::ZERO
            };
            // (the viewer's own-motion blend: a half-life of 0.06 s)
            self.velocity = self.velocity.lerp(wanted, 1.0 - 0.5_f32.powf(self.dt / 0.06));
            let next = self.feet() + self.velocity * self.dt;
            let next = next.with_z(self.real.floor(next));
            if self.real.clearance(next) >= BODY_RADIUS - 0.02 {
                self.position = next + Vec3::Z * LIFT;
            } else {
                self.velocity = Vec3::ZERO;
            }
            // (a drop slides along its edge)
            self.least = self.least.min(self.real.clearance(self.feet()));
            step.finish
        }

        /// Walk until it ends, `seconds` at most.
        fn run(&mut self, seconds: f32) -> Option<Finish> {
            (0..(seconds / self.dt) as u32).find_map(|_| self.frame())
        }

        fn arrives(&mut self, seconds: f32) {
            assert_eq!(self.run(seconds), Some(Finish::Arrived), "at {}", self.feet());
            assert!(self.least >= BODY_RADIUS - 0.02);
            assert_eq!(self.reroutes, 0, "never stopped on its way");
        }
    }

    #[test]
    fn a_planned_walk_goes_round_without_touching_anything() {
        for dt in [1.0 / 144.0, 1.0 / 60.0, 1.0 / 20.0] {
            for run in [false, true] {
                for (place, start, goal) in [
                    (wall(), [100.0, 101.0, 0.0], [110.0, 101.0, 0.0]),
                    (dead_end(), [104.0, 100.0, 0.0], [110.0, 100.0, 0.0]),
                    (doorway(103.0, 1.2), [100.0, 97.0, 0.0], [110.0, 97.0, 0.0]),
                    (upstairs(), [112.0, 92.0, 0.0], [112.0, 100.0, 3.0]),
                    (bridge(), [108.0, 97.0, 0.0], [108.0, 100.0, 3.0]),
                ] {
                    let mut walk = Walk::to(place, start, goal);
                    walk.dt = dt;
                    walk.pilot.run = run;
                    walk.arrives(20.0);
                    let end = walk.feet();
                    assert!((end.z - at(goal).z).abs() < 0.5, "{end} for {goal:?}: the wrong floor");
                    // not metres short once the goal comes in sight
                    let short = end.truncate().distance(at(goal).truncate());
                    assert!(short <= ROUND_STOP + 0.1, "stopped {short} m short of {goal:?}");
                    // it turns in the corners, it does not stop there
                    let stood = walk.standing as f32 * dt;
                    assert!(stood < 1.2, "stood {stood} s, dt {dt}, run {run}, to {goal:?}");
                }
            }
        }
    }

    /// The body slides along nothing here: a corner cut too short would stop
    /// it, and count as a stop. (Of 200 places, two do stop it once, where
    /// the way climbs by the very corner of a step: it plans again and
    /// arrives.)
    #[test]
    fn the_walk_through_random_clutter_never_stops_on_a_corner() {
        for seed in 0..25 {
            let place = clutter(seed, 45);
            if matches!(place.answer(request([99.0, 100.0, 0.0], [121.0, 100.0, 0.0])), Outcome::None) {
                continue;
            }
            let mut walk = Walk::to(place, [99.0, 100.0, 0.0], [121.0, 100.0, 0.0]);
            walk.pilot.run = seed % 2 == 0;
            assert_eq!(walk.run(40.0), Some(Finish::Arrived), "seed {seed}, at {}", walk.feet());
            assert_eq!(walk.reroutes, 0, "seed {seed}");
        }
    }

    #[test]
    fn a_routed_walk_has_not_arrived_under_its_goal() {
        let mut walk = Walk::to(upstairs(), [112.0, 92.0, 0.0], [112.0, 100.0, 3.0]);
        walk.position = at([112.0, 100.0, 0.0]) + Vec3::Z * LIFT;
        assert!(!walk.pilot.reached(walk.position), "one floor down");
        walk.position.z += 3.0;
        assert!(walk.pilot.reached(walk.position));
        // as it always was without a plan
        walk.pilot.plan_ways(false, walk.position);
        walk.position.z -= 3.0;
        assert!(walk.pilot.reached(walk.position));
    }

    #[test]
    fn without_a_plan_the_walk_is_the_one_it_was() {
        let (from, to) = (Vec3::new(0.0, 0.0, 21.0), Vec3::new(9.0, 7.0, 24.0));
        let mut plain = AutoPilot::start(from, to, false, Instant::now());
        let mut off = plain.clone();
        off.plan_ways(true, from);
        off.plan_ways(false, from);
        // and once a plan found no way
        let mut lost = plain.clone();
        lost.plan_ways(true, from);
        // (no way in the window, nor in the wide one)
        lost.nav.ask(1, to, Instant::now());
        assert!(lost.planned(1, Outcome::None, from, LIFT));
        lost.nav.ask(2, to, Instant::now());
        assert!(lost.planned(2, Outcome::None, from, LIFT));
        let (mut position, mut yaw) = (from, 1.0f32);
        for _ in 0..400 {
            let step = plain.step(position, yaw, 1.0 / 60.0);
            assert_eq!(off.step(position, yaw, 1.0 / 60.0), step);
            assert_eq!(lost.step(position, yaw, 1.0 / 60.0), step);
            yaw += step.yaw;
            if step.flags & control::AT_POS != 0 {
                position += Vec3::new(yaw.cos(), yaw.sin(), 0.0) * 0.05;
            }
        }
        assert!(plain.reached(position));
    }

    #[test]
    fn a_region_crossing_moves_the_route_the_trail_and_the_blocked_spots() {
        let mut walk = Walk::to(wall(), [100.0, 101.0, 0.0], [110.0, 101.0, 0.0]);
        for _ in 0..40 {
            walk.frame();
        }
        let before: Vec<Vec3> = walk.pilot.route().collect();
        assert!(before.len() > 1);
        walk.pilot.nav.trail.observe(Leader::Grounded(at([99.0, 100.0, 0.0])));
        assert!(walk.pilot.nav.stalled(walk.feet(), Vec3::X, false, walk.now));
        let (target, spot) = (walk.pilot.target, walk.pilot.nav.blocked()[0]);
        let delta = Vec3::new(-256.0, 256.0, 0.0);
        walk.pilot.shift(delta);
        assert_eq!(walk.pilot.target, target + delta);
        assert_eq!(walk.pilot.nav.blocked()[0].at, spot.at + delta);
        assert_eq!(walk.pilot.nav.trail.places().next(), Some(at([99.0, 100.0, 0.0]) + delta));
        assert!(walk.pilot.route().zip(before).all(|(a, b)| a.distance(b + delta) < 1e-3));
    }

    /// Houses and walls over a whole region.
    fn town(seed: u32, houses: u32) -> Place {
        let mut state = seed.wrapping_mul(2_654_435_761).wrapping_add(7);
        let mut random = |from: f32, to: f32| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            from + (to - from) * (state >> 8) as f32 / (1 << 24) as f32
        };
        (0..houses).fold(Place::new(), |place, _| {
            let (x, y) = (random(20.0, 236.0), random(20.0, 236.0));
            let (w, d) = (random(2.0, 16.0), random(0.3, 12.0));
            place.with([x - w * 0.5, y - d * 0.5, 0.0], [x + w * 0.5, y + d * 0.5, random(2.0, 8.0)])
        })
    }

    #[test]
    fn a_way_is_walked_within_the_cut_of_its_corners() {
        // a zig-zag of 45° and 90° turns, as the planner gives in a
        // furnished place, walked by a body that follows its heading late
        let way: Vec<Vec3> = [
            [103.0, 100.0],
            [104.0, 99.0],
            [107.0, 99.0],
            [107.0, 102.0],
            [108.0, 103.0],
            [112.0, 103.0],
        ]
        .iter()
        .map(|p| at([p[0], p[1], 0.0]))
        .collect();
        for run in [false, true] {
            let mut walk = Walk::new(Place::new(), [100.0, 100.0, 0.0], |from| {
                AutoPilot::start(from, way[way.len() - 1] + Vec3::Z * LIFT, run, Instant::now())
            });
            walk.fixed = Some(way.clone());
            let mut legs = vec![at([100.0, 100.0, 0.0])];
            legs.extend(way.iter().copied());
            let mut off = 0.0_f32;
            let mut end = None;
            for _ in 0..(20.0 / walk.dt) as u32 {
                end = walk.frame();
                let feet = walk.feet().truncate();
                let near = legs
                    .windows(2)
                    .map(|l| {
                        let (a, b) = (l[0].truncate(), l[1].truncate());
                        let t = ((feet - a).dot(b - a) / (b - a).length_squared()).clamp(0.0, 1.0);
                        feet.distance(a + (b - a) * t)
                    })
                    .fold(f32::MAX, f32::min);
                off = off.max(near);
                if end.is_some() {
                    break;
                }
            }
            assert_eq!(end, Some(Finish::Arrived), "run {run}: at {}", walk.feet());
            assert!(off <= MAX_CUT + 0.02, "run {run}: {off} m off the way");
        }
    }

    #[test]
    fn a_walk_through_rows_of_posts_keeps_clear_of_them() {
        // the demo's furnished place: lanes that shift a row every six posts
        let o = Vec3::new(110.0, 110.0, 0.0);
        let place = (0..1665).fold(Place::new(), |place, i| {
            let (x, y) = ((i % 45) as f32 * 0.8, (i / 45) as f32 * 0.8);
            let lane = (i / 45 + i % 45 / 6) % 4 == 0 || i % 45 % 6 == 0;
            let near = glam::Vec2::new(x, y).distance(glam::Vec2::new(3.0, 12.0)) < 1.5
                || glam::Vec2::new(x, y).distance(glam::Vec2::new(32.0, 14.0)) < 1.5;
            let high = 0.5 + (i * 7 % 5) as f32 * 0.5;
            if lane || near {
                return place;
            }
            place.with((o + Vec3::new(x, y, 0.0)).into(), (o + Vec3::new(x + 0.35, y + 0.35, high)).into())
        });
        let (start, goal) = (o + Vec3::new(3.0, 12.0, 0.0), o + Vec3::new(32.0, 14.0, 0.0));
        let mut walk = Walk::to(place, start.into(), goal.into());
        walk.dt = 1.0 / 60.0;
        walk.arrives(30.0);
        eprintln!("least {} reroutes {}", walk.least, walk.reroutes);
        assert!(
            walk.least >= BODY_RADIUS + pathing::BODY_MARGIN - MAX_CUT,
            "{} m from a post",
            walk.least
        );
    }

    #[test]
    fn a_goal_behind_a_wall_longer_than_the_window_is_reached() {
        let long_wall = Place::new().with([120.0, 60.0, 0.0], [120.5, 200.0, 4.0]);
        let mut walk = Walk::to(long_wall, [116.0, 130.0, 0.0], [124.0, 130.0, 0.0]);
        assert_eq!(walk.run(150.0), Some(Finish::Arrived), "at {}", walk.feet());
    }

    #[test]
    fn a_wall_the_window_does_not_see_the_end_of_is_gone_round_in_the_wide_one() {
        // its ends 30 m off: out of the first window, in the wide one
        let wall = Place::new().with([120.0, 100.0, 0.0], [120.5, 160.0, 4.0]);
        let mut walk = Walk::to(wall, [116.0, 130.0, 0.0], [124.0, 130.0, 0.0]);
        let mut walked = 0.0;
        let finish = (0..(90.0 / walk.dt) as u32).find_map(|_| {
            let from = walk.feet();
            let finish = walk.frame();
            walked += from.truncate().distance(walk.feet().truncate());
            finish
        });
        assert_eq!(finish, Some(Finish::Arrived), "at {}", walk.feet());
        assert!(walk.pilot.nav.wide());
        assert_eq!(walk.reroutes, 0);
        // round one end and back, not to and fro (the shortest is 61 m)
        assert!(walked < 80.0, "{walked} m walked");
    }

    #[test]
    fn a_walk_across_a_region_ends_on_the_spot() {
        let long_wall = Place::new().with([120.0, 60.0, 0.0], [120.5, 200.0, 4.0]);
        let places = std::iter::once(long_wall).chain((0..6).map(|seed| town(seed, 120)));
        for (i, place) in places.enumerate() {
            for (start, goal) in [([10.0, 128.0, 0.0], [246.0, 128.0, 0.0]), ([12.0, 12.0, 0.0], [244.0, 240.0, 0.0])] {
                if place.floor(at(start)) > LAND + 0.1 || place.floor(at(goal)) > LAND + 0.1 {
                    continue;
                }
                let mut walk = Walk::to(place.clone(), start, goal);
                walk.dt = 1.0 / 30.0;
                walk.arrives(240.0);
                let short = walk.feet().truncate().distance(at(goal).truncate());
                assert!(short <= ROUND_STOP + 0.1, "place {i}: {short} m short of {goal:?}");
            }
        }
    }

    #[test]
    fn a_goal_with_no_room_is_reached_beside_it_without_touching() {
        // a spot clicked on the foot of a thick wall
        let block = Place::new().with([109.0, 95.0, 0.0], [111.0, 105.0, 3.0]);
        let mut walk = Walk::to(block, [100.0, 100.0, 0.0], [109.3, 100.0, 0.0]);
        walk.arrives(20.0);
        assert!(walk.feet().x < 109.0 - BODY_RADIUS + 0.05, "at {}", walk.feet());
        assert_eq!(walk.reroutes, 0, "it stopped against the wall");
    }

    #[test]
    fn a_goal_it_cannot_reach_is_not_circled_for_ever() {
        // a closed yard, larger than the window
        let yard = Place::new()
            .with([150.0, 80.0, 0.0], [150.5, 180.0, 4.0])
            .with([210.0, 80.0, 0.0], [210.5, 180.0, 4.0])
            .with([150.0, 80.0, 0.0], [210.5, 80.5, 4.0])
            .with([150.0, 180.0, 0.0], [210.5, 180.5, 4.0]);
        let mut walk = Walk::to(yard, [100.0, 130.0, 0.0], [180.0, 130.0, 0.0]);
        walk.dt = 1.0 / 30.0;
        assert_eq!(walk.run(300.0), Some(Finish::NoProgress), "at {}", walk.feet());
        assert!(!walk.pilot.leads());
    }

    #[test]
    fn a_stop_is_walked_round_and_the_third_gives_up() {
        // a wall the viewer does not know of
        let mut walk = Walk::to(wall(), [100.0, 102.5, 0.0], [110.0, 102.5, 0.0]);
        walk.seen = Place::new();
        assert_eq!(walk.run(40.0), Some(Finish::Arrived), "at {}", walk.feet());
        assert!(walk.reroutes > 0);
        // a longer one: three tries, then the end of always
        let long = Place::new().with([104.0, 80.0, 0.0], [104.2, 120.0, 3.0]);
        let mut walk = Walk::to(long, [100.0, 100.0, 0.0], [110.0, 100.0, 0.0]);
        walk.seen = Place::new();
        assert_eq!(walk.run(60.0), Some(Finish::NoProgress));
        assert_eq!(walk.reroutes, 3);
    }

    #[test]
    fn no_way_at_all_is_the_straight_walk_and_its_end() {
        let mut walk = Walk::to(crate::pathing::tests::shut_in(), [146.0, 130.0, 0.0], [154.0, 130.0, 0.0]);
        assert_eq!(walk.run(20.0), Some(Finish::NoProgress));
        assert!(walk.feet().x > 149.0, "it did try");
        assert_eq!(walk.reroutes, 0);
    }

    #[test]
    fn following_retraces_the_leaders_steps_through_a_doorway() {
        let id = uuid::Uuid::from_u128(3);
        // the leader walks round by the door, out of the straight line
        let way = [
            at([102.0, 97.0, 0.0]),
            at([102.5, 103.0, 0.0]),
            at([106.0, 103.0, 0.0]),
            at([110.0, 96.0, 0.0]),
        ];
        // (the viewer shows the door closed: only their steps lead through)
        for seen in [doorway(103.0, 1.2), doorway(103.0, 0.5)] {
            let mut walk = Walk::new(doorway(103.0, 1.2), [100.0, 97.0, 0.0], |from| {
                let mut pilot = AutoPilot::avatar(from, way[0] + Vec3::Z * LIFT, Some(id), false, Instant::now());
                pilot.set_follow_distance(FollowSettings::default().distance, from);
                pilot
            });
            walk.seen = seen;
            let mut done = 0.0;
            for _ in 0..(20 * 60) {
                done += 3.0 * walk.dt;
                let mut left = done;
                let feet = way
                    .windows(2)
                    .find_map(|w| {
                        let far = w[0].distance(w[1]);
                        let at = (left < far).then(|| w[0].lerp(w[1], left / far));
                        left -= far;
                        at
                    })
                    .unwrap_or(way[3]);
                walk.pilot.nav.trail.observe(Leader::Grounded(feet));
                walk.pilot.nav.level = Some(feet.z + LIFT);
                walk.pilot.observe_avatar(
                    AvatarTarget {
                        position: feet + Vec3::Z * LIFT,
                        flight: FlightTarget {
                            flying: Some(false),
                            landing_height: feet.z + LIFT,
                        },
                        velocity: Vec3::ZERO,
                        running: false,
                    },
                    walk.position,
                );
                assert_eq!(walk.frame(), None);
            }
            assert!(walk.feet().distance(way[3]) <= 2.1, "at {}", walk.feet());
            assert!(walk.pilot.resting());
            assert!(walk.least >= BODY_RADIUS - 0.02);
            assert_eq!(walk.reroutes, 0);
        }
    }

    #[test]
    fn following_goes_on_to_a_leader_gone_out_of_the_window() {
        let id = uuid::Uuid::from_u128(4);
        // behind the wall of the door, then 50 m farther, where they stand
        let (near, far) = (at([110.0, 97.0, 0.0]), at([160.0, 97.0, 0.0]));
        // (at any moment of the walk there: what is left of the route when
        // the next plan comes decides whether it could be kept to its end)
        for left_at in (30..330).step_by(15) {
            let mut walk = Walk::new(doorway(103.0, 1.2), [92.0, 97.0, 0.0], |from| {
                let mut pilot = AutoPilot::avatar(from, near + Vec3::Z * LIFT, Some(id), false, Instant::now());
                pilot.set_follow_distance(FollowSettings::default().distance, from);
                // (a place heavy to plan: seconds between two plans)
                pilot.nav.took = Duration::from_millis(500);
                pilot
            });
            for frame in 0..(30 * 60) {
                let feet = if frame < left_at { near } else { far };
                walk.pilot.nav.trail.observe(Leader::Grounded(feet));
                walk.pilot.nav.level = Some(feet.z + LIFT);
                walk.pilot.observe_avatar(
                    AvatarTarget {
                        position: feet + Vec3::Z * LIFT,
                        flight: FlightTarget {
                            flying: Some(false),
                            landing_height: feet.z + LIFT,
                        },
                        velocity: Vec3::ZERO,
                        running: true,
                    },
                    walk.position,
                );
                assert_eq!(walk.frame(), None);
            }
            assert!(walk.feet().distance(far) <= 2.1, "left at {left_at}: at {}", walk.feet());
            assert!(walk.pilot.resting());
            assert_eq!(walk.reroutes, 0);
        }
    }

    #[test]
    fn a_takeoff_drops_the_route() {
        let mut walk = Walk::to(wall(), [100.0, 101.0, 0.0], [110.0, 101.0, 0.0]);
        for _ in 0..40 {
            walk.frame();
        }
        assert!(walk.pilot.route().len() > 0);
        walk.pilot.set_flying(true, walk.position);
        assert_eq!(walk.pilot.route().len(), 0);
        assert!(!walk.pilot.leads());
    }
}
