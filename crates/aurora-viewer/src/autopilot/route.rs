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
/// on through the corners.
const TURN_RATE: f32 = 12.0;
const MAX_TURN: f32 = 10.0;
/// The cosine of the angle from which it walks: 45°.
const AHEAD: f32 = 0.7;

/// Where a double-click walk that went round something stops: as a short
/// walk does (the least of startAutoPilotGlobal's guess). Its guess, the
/// square root of the distance as the crow flies, would end it metres short
/// once the last leg comes in sight.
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
    /// The walk went round something.
    went_round: bool,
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
            self.route = Route::default();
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
        if !self.nav.answered(generation, &outcome) || self.flying {
            return false;
        }
        match outcome {
            Outcome::Keep => {
                if let Some(end) = self.route.points.back() {
                    self.nav.kept(end.z - lift);
                }
                return true;
            }
            Outcome::Direct { .. } | Outcome::None => self.route.points.clear(),
            Outcome::Route { points, .. } => {
                self.route.went_round |= !points.is_empty();
                self.route.points = points.iter().map(|p| *p + Vec3::Z * lift).collect();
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
        self.route.points.len() <= 1
            && (self.route.points.is_empty() || !self.nav.partly())
            && (self.target - position).truncate().length() <= self.arrival_distance()
            && self.on_its_floor(position)
    }

    /// How near the goal the walk ends.
    fn arrival_distance(&self) -> f32 {
        if self.route.guessed_stop && self.route.went_round && self.leader.is_none() {
            self.stop_distance.min(ROUND_STOP)
        } else {
            self.stop_distance
        }
    }

    fn on_its_floor(&self, position: Vec3) -> bool {
        (self.nav.arrival(self.target.z) - position.z).abs() <= SAME_FLOOR
    }

    /// Leave behind the waypoints reached.
    fn advance(&mut self, position: Vec3) {
        while let Some(&to) = self.route.points.front() {
            let off = (to - position).truncate();
            let far = off.length();
            let along = (to - self.route.from).truncate().normalize_or(off.normalize_or_zero());
            let radius = match self.route.points.get(1) {
                Some(next) => {
                    let turn = along.angle_to((*next - to).truncate()).abs();
                    let turn = if turn.is_finite() { turn } else { 0.0 };
                    let sharp = turn.min(std::f32::consts::FRAC_PI_2).sin();
                    (MAX_CUT / sharp.max(1e-3)).clamp(MIN_RADIUS, RADIUS)
                }
                None => RADIUS,
            };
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
    pub(super) fn step_route(&mut self, position: Vec3, at: Vec3, dt: f32) -> Step {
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
        self.advance(position);
        let routed = !self.route.points.is_empty();
        let delta = (self.aim() - position).with_z(0.0);
        let far = delta.length();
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
        if at.dot(direction) > if routed { AHEAD } else { 0.9 } {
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

#[cfg(test)]
mod tests {
    use super::super::{AvatarTarget, FlightTarget, FollowSettings};
    use super::*;
    use crate::pathing::tests::{HEIGHT, Place, at, bridge, clutter, dead_end, doorway, request, upstairs, wall};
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
                yaw: 0.0,
                now: Instant::now(),
                dt: 1.0 / 60.0,
                generation: 0,
                coming: None,
                frame: 0,
                least: f32::MAX,
                reroutes: 0,
                standing: 0,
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
                let outcome = self.seen.answer(Request {
                    generation: self.generation,
                    start: self.feet(),
                    goal,
                    slack: self.pilot.goal_slack(),
                    height: HEIGHT,
                    keep: self.pilot.route().map(feet).collect(),
                    trail: self.pilot.nav.trail.places().collect(),
                    blocked: self.pilot.nav.blocked(),
                });
                // (a tenth of a second for the snapshot and the worker)
                self.coming = Some((self.generation, self.frame + (0.1 / self.dt) as u32, outcome));
            }
            let step = self.pilot.step(self.position, self.yaw, self.dt);
            self.yaw += step.yaw;
            if step.finish == Some(Finish::NoProgress) && self.pilot.reroute(self.position, LIFT, self.now) {
                self.reroutes += 1;
                return None;
            }
            if step.flags & control::AT_POS != 0 {
                let speed = if self.pilot.run { 5.13 } else { 3.2 };
                let way = Vec3::new(self.yaw.cos(), self.yaw.sin(), 0.0) * speed * self.dt;
                let next = self.feet() + way;
                let next = next.with_z(self.real.floor(next));
                if self.real.clearance(next) >= BODY_RADIUS - 0.02 {
                    self.position = next + Vec3::Z * LIFT;
                }
            } else {
                self.standing += 1;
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
        lost.nav.ask(1, to, Instant::now());
        assert!(lost.planned(1, Outcome::None, from, LIFT));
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
        let closed = Place::new().with([104.0, 60.0, 0.0], [104.2, 140.0, 3.0]);
        let mut walk = Walk::to(closed, [100.0, 100.0, 0.0], [110.0, 100.0, 0.0]);
        assert_eq!(walk.run(20.0), Some(Finish::NoProgress));
        assert!(walk.feet().x > 103.0, "it did try");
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
