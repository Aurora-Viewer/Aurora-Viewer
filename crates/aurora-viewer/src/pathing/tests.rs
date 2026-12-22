//! The planner in small places made of boxes. What is asserted is measured
//! on the boxes themselves, never on the planner's own grid.

use super::nav::Navigator;
use super::trail::{Leader, Trail};
use super::*;
use std::time::{Duration, Instant};

pub(crate) const HEIGHT: f32 = 1.9;

/// A place: flat land at 20 m and boxes.
#[derive(Clone)]
pub(crate) struct Place {
    pub boxes: Vec<Block>,
    pub water: Option<f32>,
    pub refused: Option<Refused>,
    pub avatars: Vec<(Vec3, f32)>,
}

#[derive(Clone, Copy)]
pub(crate) struct Block {
    pub center: Vec3,
    pub size: Vec3,
    pub yaw: f32,
}

pub(crate) const LAND: f32 = 20.0;

impl Place {
    pub fn new() -> Self {
        Self {
            boxes: Vec::new(),
            water: None,
            refused: None,
            avatars: Vec::new(),
        }
    }

    /// A box from its lower corner to its upper one.
    pub fn with(mut self, from: [f32; 3], to: [f32; 3]) -> Self {
        let (a, b) = (Vec3::from(from), Vec3::from(to));
        self.boxes.push(Block {
            center: (a + b) * 0.5 + Vec3::Z * LAND,
            size: b - a,
            yaw: 0.0,
        });
        self
    }

    pub fn turned(mut self, yaw: f32) -> Self {
        if let Some(b) = self.boxes.last_mut() {
            b.yaw = yaw;
        }
        self
    }

    /// The highest floor under feet at `p`, a step above them at most.
    pub fn floor(&self, p: Vec3) -> f32 {
        self.boxes
            .iter()
            .filter(|b| b.apart(p.truncate()) <= 0.0 && b.top() <= p.z + STEP_UP)
            .map(|b| b.top())
            .fold(LAND, f32::max)
    }

    /// Where a body with its middle there really stands: still on the step
    /// it is half over, not on a point.
    fn rest(&self, p: Vec3) -> f32 {
        self.boxes
            .iter()
            .filter(|b| b.apart(p.truncate()) <= CELL * 0.75 && b.top() <= p.z + STEP_UP)
            .map(|b| b.top())
            .fold(p.z, f32::max)
    }

    /// How far a body at `feet` is from the nearest box in its way.
    pub fn clearance(&self, feet: Vec3) -> f32 {
        self.boxes
            .iter()
            .filter(|b| b.top() > feet.z + STEP_UP + 0.05 && b.center.z - b.size.z * 0.5 < feet.z + HEIGHT)
            .map(|b| b.apart(feet.truncate()))
            .fold(f32::MAX, f32::min)
    }

    pub fn snapshot(&self, request: Request) -> Snapshot {
        Snapshot {
            corner: window(request.start, request.goal, request.wide),
            pieces: self
                .boxes
                .iter()
                .map(|b| Piece {
                    shape: Arc::new(UnitBox),
                    model: Mat4::from_scale_rotation_translation(b.size, glam::Quat::from_rotation_z(b.yaw), b.center),
                })
                .collect(),
            lands: vec![Land {
                corner: Vec2::ZERO,
                size: Vec2::splat(256.0),
                x0: 0,
                y0: 0,
                width: 257,
                heights: vec![LAND; 257 * 257],
                water: self.water,
                refused: self.refused.clone(),
            }],
            avatars: self.avatars.clone(),
            request,
        }
    }

    pub fn ask(&self, start: [f32; 3], goal: [f32; 3]) -> Outcome {
        self.answer(request(start, goal))
    }

    pub fn answer(&self, r: Request) -> Outcome {
        plan(&self.snapshot(r), &AtomicBool::new(false))
    }

    /// The way found, checked against the boxes all along.
    pub fn way(&self, start: [f32; 3], goal: [f32; 3]) -> Vec<Vec3> {
        self.checked(request(start, goal))
    }

    pub fn checked(&self, r: Request) -> Vec<Vec3> {
        let start = r.start;
        let Outcome::Route { points, complete } = self.answer(r) else {
            panic!("no route");
        };
        assert!(complete);
        self.walk_through(start, &points);
        points
    }

    /// A body put along a way, floor under floor: never through a box, and
    /// no higher step nor deeper drop than allowed.
    pub fn walk_through(&self, start: Vec3, points: &[Vec3]) {
        let mut feet = start;
        let mut fell: Option<Vec3> = None;
        for (i, to) in points.iter().enumerate() {
            let from = feet;
            let steps = (from.truncate().distance(to.truncate()) / 0.05).ceil().max(1.0) as usize;
            for k in 1..=steps {
                let at = from.truncate().lerp(to.truncate(), k as f32 / steps as f32);
                let next = at.extend(self.floor(at.extend(self.rest(feet))));
                assert!(next.z - feet.z >= -MAX_DROP - 0.01, "drop at {next}");
                if feet.z - next.z > STEP_UP {
                    fell = Some(next);
                }
                feet = next;
                let clear = self.clearance(feet.with_z(self.rest(feet)));
                // (on the way down it slides along the edge it leaves)
                let falling = fell.is_some_and(|f| f.distance(feet) < BODY_RADIUS + 0.1);
                assert!(
                    clear >= BODY_RADIUS - 0.02 || falling,
                    "{clear:.3} m from a box at {feet}, leg {i} of {points:?}"
                );
            }
            assert!((feet.z - to.z).abs() <= STEP_UP, "floor {} for {to}", feet.z);
        }
    }
}

impl Block {
    fn top(&self) -> f32 {
        self.center.z + self.size.z * 0.5
    }

    fn apart(&self, p: Vec2) -> f32 {
        let l = Vec2::from_angle(-self.yaw).rotate(p - self.center.truncate());
        (l.abs() - self.size.truncate() * 0.5).max(Vec2::ZERO).length()
    }
}

pub(crate) fn at(p: [f32; 3]) -> Vec3 {
    Vec3::from(p) + Vec3::Z * LAND
}

pub(crate) fn request(start: [f32; 3], goal: [f32; 3]) -> Request {
    Request {
        generation: 1,
        start: at(start),
        goal: at(goal),
        slack: 0.5,
        arrive: 0.5,
        height: HEIGHT,
        keep: Vec::new(),
        keep_partly: false,
        trail: Vec::new(),
        blocked: Vec::new(),
        been: Vec::new(),
        heading: None,
        wide: false,
    }
}

fn stop(p: [f32; 3]) -> Stop {
    Stop {
        at: at(p),
        across: Vec2::ZERO,
    }
}

/// A wall across the way, 8 m long.
pub(crate) fn wall() -> Place {
    Place::new().with([104.0, 96.0, -0.5], [104.2, 104.0, 3.0])
}

/// A wall with an opening `width` wide at y = `y`.
pub(crate) fn doorway(y: f32, width: f32) -> Place {
    Place::new()
        .with([104.0, 60.0, -0.5], [104.2, y - width * 0.5, 3.0])
        .with([104.0, y + width * 0.5, -0.5], [104.2, 140.0, 3.0])
        .with([104.0, y - width, 2.3], [104.2, y + width, 3.0])
}

/// A pocket open toward the start, around the goal's line.
pub(crate) fn dead_end() -> Place {
    Place::new()
        .with([106.0, 96.0, 0.0], [106.2, 104.0, 3.0])
        .with([100.0, 96.0, 0.0], [106.2, 96.2, 3.0])
        .with([100.0, 103.8, 0.0], [106.2, 104.0, 3.0])
}

/// A floor at 3 m, `[108..116] x [96..104]`, a rail around it, and stairs of
/// 0.2 m steps up to its west side.
pub(crate) fn upstairs() -> Place {
    let mut place = Place::new()
        .with([108.0, 96.0, 2.8], [116.0, 104.0, 3.0])
        .with([108.0, 96.0, 3.0], [108.1, 99.0, 4.1])
        .with([108.0, 101.0, 3.0], [108.1, 104.0, 4.1])
        .with([108.0, 96.0, 3.0], [116.0, 96.1, 4.1])
        .with([108.0, 103.9, 3.0], [116.0, 104.0, 4.1])
        .with([115.9, 96.0, 3.0], [116.0, 104.0, 4.1]);
    for i in 0..15 {
        let x = 103.5 + i as f32 * 0.3;
        let z = (i + 1) as f32 * 0.2;
        place = place.with([x, 99.0, z - 0.2], [x + 0.3, 101.0, z]);
    }
    place
}

/// A bridge along x, 3 m up, over a path along y, with ramps of steps at
/// both ends.
pub(crate) fn bridge() -> Place {
    let mut place = Place::new().with([104.0, 99.0, 2.8], [112.0, 101.0, 3.0]);
    for i in 0..15 {
        let z = (i + 1) as f32 * 0.2;
        let west = 104.0 - (15 - i) as f32 * 0.3;
        let east = 112.0 + (14 - i) as f32 * 0.3;
        place = place
            .with([west, 99.0, z - 0.2], [west + 0.3, 101.0, z])
            .with([east, 99.0, z - 0.2], [east + 0.3, 101.0, z]);
    }
    place
}

#[test]
fn a_clear_line_is_walked_straight() {
    assert!(matches!(
        Place::new().ask([100.0, 100.0, 0.0], [112.0, 103.0, 0.0]),
        Outcome::Direct { .. }
    ));
    // beside the wall, not through it
    assert!(matches!(
        wall().ask([100.0, 106.0, 0.0], [112.0, 106.0, 0.0]),
        Outcome::Direct { .. }
    ));
    // a goal far out of the window, over clear land
    assert!(matches!(
        Place::new().ask([100.0, 100.0, 0.0], [220.0, 100.0, 0.0]),
        Outcome::Direct { .. }
    ));
    // a rug and a kerb are walked over
    let kerb = Place::new()
        .with([103.0, 90.0, 0.0], [104.0, 110.0, 0.05])
        .with([105.0, 90.0, 0.0], [109.0, 110.0, 0.3]);
    assert!(matches!(kerb.ask([100.0, 100.0, 0.0], [112.0, 100.0, 0.0]), Outcome::Direct { .. }));
}

#[test]
fn a_wall_is_walked_round_by_its_nearest_end() {
    let way = wall().way([100.0, 101.5, 0.0], [108.0, 101.5, 0.0]);
    assert!(way.iter().any(|p| p.y > 104.3), "{way:?}");
    assert!(length(at([100.0, 101.5, 0.0]), &way) < 11.0, "{way:?}");
    assert!(way.len() <= 5, "a taut way: {way:?}");
    for turn in [0.3, 0.8, 1.2, 2.0] {
        Place::new()
            .with([104.0, 97.0, 0.0], [104.2, 103.0, 3.0])
            .turned(turn)
            .way([100.0, 100.0, 0.0], [108.0, 100.0, 0.0]);
    }
}

#[test]
fn a_dead_end_is_left_backward() {
    let way = dead_end().way([104.0, 100.0, 0.0], [110.0, 100.0, 0.0]);
    assert!(way.iter().any(|p| p.x < 100.0), "{way:?}");
}

#[test]
fn a_doorway_is_taken_when_a_body_fits() {
    for y in [100.0, 100.06, 100.13, 100.19, 105.5] {
        let way = doorway(y, 1.0).way([100.0, 97.0, 0.0], [108.0, 97.0, 0.0]);
        assert!(length(at([100.0, 97.0, 0.0]), &way) < 20.0, "{way:?}");
    }
    // narrower than the body: not through it (the wall is longer than the
    // window: along it to the window's edge, at most)
    for y in [100.0, 100.06, 100.13] {
        let answer = doorway(y, 0.6).ask([100.0, 100.0, 0.0], [108.0, 100.0, 0.0]);
        assert!(
            matches!(answer, Outcome::None | Outcome::Route { complete: false, .. }),
            "{answer:?}"
        );
    }
}

#[test]
fn stairs_lead_to_the_floor_above_and_only_there() {
    let place = upstairs();
    let way = place.way([112.0, 92.0, 0.0], [112.0, 100.0, 3.0]);
    assert!(way.last().is_some_and(|p| (p.z - at([0.0, 0.0, 3.0]).z).abs() < 0.05), "{way:?}");
    assert!(way.iter().any(|p| p.x < 104.0), "by the foot of the stairs: {way:?}");
    // the floor under it is another place
    let below = place.ask([112.0, 92.0, 0.0], [112.0, 100.0, 0.0]);
    assert!(matches!(below, Outcome::Direct { .. }), "{below:?}");
    // and down again
    place.way([112.0, 100.0, 3.0], [112.0, 92.0, 0.0]);
}

#[test]
fn a_bridge_and_the_way_under_it_are_two_ways() {
    let place = bridge();
    let across = place.ask([98.0, 100.0, 0.0], [118.0, 100.0, 0.0]);
    assert!(matches!(across, Outcome::Direct { .. }), "over it: {across:?}");
    let under = place.ask([108.0, 94.0, 0.0], [108.0, 106.0, 0.0]);
    assert!(matches!(under, Outcome::Direct { .. }), "under it: {under:?}");
    // from under the bridge to its deck, right above
    let up = place.way([108.0, 97.0, 0.0], [108.0, 100.0, 3.0]);
    assert!(length(at([108.0, 97.0, 0.0]), &up) > 12.0, "{up:?}");
}

#[test]
fn a_low_ceiling_closes_the_way_and_a_high_one_does_not() {
    let tunnel = |head: f32| {
        Place::new()
            .with([102.0, 80.0, head], [106.0, 104.0, head + 0.2])
            .with([102.0, 60.0, 0.0], [106.0, 80.0, 3.0])
    };
    assert!(matches!(
        tunnel(2.1).ask([100.0, 100.0, 0.0], [108.0, 100.0, 0.0]),
        Outcome::Direct { .. }
    ));
    let round = tunnel(1.7).way([100.0, 100.0, 0.0], [108.0, 100.0, 0.0]);
    assert!(round.iter().any(|p| p.y > 104.3), "{round:?}");
}

#[test]
fn a_ledge_is_stepped_down_but_not_up_and_a_cliff_not_at_all() {
    let ledge = |z: f32| Place::new().with([95.0, 90.0, 0.0], [102.0, 110.0, z]);
    ledge(1.2).way([100.0, 100.0, 1.2], [108.0, 100.0, 0.0]);
    assert_eq!(ledge(1.2).ask([108.0, 100.0, 0.0], [100.0, 100.0, 1.2]), Outcome::None);
    assert_eq!(ledge(4.0).ask([100.0, 100.0, 4.0], [108.0, 100.0, 0.0]), Outcome::None);
}

#[test]
fn an_unreachable_goal_has_no_way() {
    let room = Place::new()
        .with([106.0, 98.0, 0.0], [110.0, 98.2, 3.0])
        .with([106.0, 101.8, 0.0], [110.0, 102.0, 3.0])
        .with([106.0, 98.0, 0.0], [106.2, 102.0, 3.0])
        .with([109.8, 98.0, 0.0], [110.0, 102.0, 3.0]);
    assert_eq!(room.ask([100.0, 100.0, 0.0], [108.0, 100.0, 0.0]), Outcome::None);
    let nowhere = Request {
        goal: Vec3::splat(f32::NAN),
        ..request([100.0, 100.0, 0.0], [0.0; 3])
    };
    assert_eq!(room.answer(nowhere), Outcome::None);
}

#[test]
fn a_goal_on_a_wall_is_reached_on_its_own_side() {
    // clicked at eye height on the far face of the wall
    let way = wall().way([100.0, 101.0, 0.0], [104.2, 101.0, 1.6]);
    let end = way[way.len() - 1];
    assert!(end.x > 104.2 && (end.z - LAND).abs() < 0.05, "{way:?}");
    // and on the near one
    assert!(matches!(
        wall().ask([100.0, 101.0, 0.0], [104.0, 101.0, 1.6]),
        Outcome::Direct { floor } if (floor - LAND).abs() < 0.05
    ));
}

#[test]
fn a_body_pressed_on_a_wall_still_leaves_it() {
    for y in [100.0, 101.0, 103.0] {
        wall().way([103.68, y, 0.0], [108.0, y, 0.0]);
    }
}

#[test]
fn a_far_goal_is_planned_to_the_edge_of_the_window() {
    let place = Place::new().with([110.0, 85.0, 0.0], [110.2, 105.0, 3.0]);
    let r = request([100.0, 100.0, 0.0], [170.0, 100.0, 0.0]);
    let start = r.start;
    let Outcome::Route { points, complete } = place.answer(r) else {
        panic!("no route");
    };
    assert!(!complete);
    place.walk_through(start, &points);
    let end = points[points.len() - 1];
    assert!(end.x > 125.0, "{points:?}");
}

#[test]
fn deep_water_and_refused_land_are_avoided_unless_already_there() {
    // a pool: the land is under water, a causeway leads round
    let mut pool = Place::new()
        .with([90.0, 104.0, 0.0], [115.0, 106.0, 2.1])
        .with([90.0, 90.0, 0.0], [101.0, 106.0, 2.1])
        .with([108.0, 90.0, 0.0], [115.0, 106.0, 2.1]);
    pool.water = Some(LAND + 2.0);
    let way = pool.way([100.0, 100.0, 2.1], [110.0, 100.0, 2.1]);
    assert!(way.iter().any(|p| p.y > 104.0), "{way:?}");
    let swim = pool.ask([104.0, 95.0, 0.0], [104.0, 100.0, 0.0]);
    assert!(matches!(swim, Outcome::Direct { .. }), "{swim:?}");

    // a parcel of 8 m at (104, 96) refuses us
    let mut bitmap = vec![0u8; 64 * 64 / 8];
    for (x, y) in [(26usize, 24usize), (27, 24), (26, 25), (27, 25)] {
        bitmap[(x + y * 64) / 8] |= 1 << ((x + y * 64) % 8);
    }
    let mut place = Place::new();
    place.refused = Some(Refused {
        bitmap,
        per_edge: 64,
        height: 50.0,
    });
    let way = place.way([100.0, 100.0, 0.0], [116.0, 100.0, 0.0]);
    assert!(
        way.iter().all(|p| !(104.0..112.0).contains(&p.x) || !(96.0..104.0).contains(&p.y)),
        "{way:?}"
    );
    let out = place.ask([108.0, 100.0, 0.0], [116.0, 100.0, 0.0]);
    assert!(matches!(out, Outcome::Direct { .. }), "{out:?}");
}

#[test]
fn someone_in_the_way_is_walked_round_but_never_closes_it() {
    let mut place = doorway(100.0, 3.0);
    place.avatars = vec![(at([104.1, 100.0, 0.0]), 1.9)];
    // (a second box off the line so that the straight walk is refused)
    let place = place.with([106.0, 99.0, 0.0], [106.4, 101.0, 2.0]);
    let way = place.way([100.0, 100.0, 0.0], [109.0, 100.0, 0.0]);
    let from = std::iter::once(at([100.0, 100.0, 0.0])).chain(way.iter().copied());
    for (a, b) in from.zip(way.iter().copied()) {
        for i in 0..=20 {
            let p = a.lerp(b, i as f32 / 20.0);
            assert!(p.distance(at([104.1, 100.0, 0.0])) > 0.55, "{way:?}");
        }
    }
    let mut narrow = doorway(103.0, 1.0);
    narrow.avatars = vec![(at([104.1, 103.0, 0.0]), 1.9)];
    narrow.way([100.0, 100.0, 0.0], [108.0, 100.0, 0.0]);
}

#[test]
fn a_spot_that_stopped_us_is_avoided() {
    let r = Request {
        blocked: vec![stop([104.0, 100.0, 0.0])],
        ..request([100.0, 100.0, 0.0], [108.0, 100.0, 0.0])
    };
    let Outcome::Route { points, .. } = Place::new().answer(r) else {
        panic!("no route");
    };
    assert!(points.iter().any(|p| (p.y - at([0.0, 100.0, 0.0]).y).abs() >= 0.4), "{points:?}");
}

#[test]
fn the_route_under_way_is_kept_until_something_closes_it() {
    let mut place = doorway(103.0, 1.0);
    let way = place.way([100.0, 100.0, 0.0], [108.0, 100.0, 0.0]);
    let again = Request {
        keep: way,
        ..request([100.3, 100.2, 0.0], [108.0, 100.0, 0.0])
    };
    assert_eq!(place.answer(again.clone()), Outcome::Keep);
    // the door closes: walked on to it, since no other way leads there (the
    // closed door may be only what the window shows)
    place = place.with([104.0, 102.0, 0.0], [104.2, 104.0, 2.3]);
    assert_eq!(place.answer(again.clone()), Outcome::Keep);
    // it stops us there: not through it any more
    let stopped = Request {
        blocked: vec![stop([103.7, 103.0, 0.0])],
        ..again
    };
    let answer = place.answer(stopped);
    assert!(
        matches!(answer, Outcome::None | Outcome::Route { complete: false, .. }),
        "{answer:?}"
    );
}

#[test]
fn the_leaders_steps_lead_through_what_the_plan_cannot_see() {
    // a door that is open on the grid and closed in the viewer: only the
    // leader's steps say so
    let place = doorway(103.0, 0.5);
    let trail: Vec<Vec3> = (0..=16)
        .map(|i| {
            let x = 100.0 + i as f32 * 0.5;
            at([x, if (103.0..105.5).contains(&x) { 103.0 } else { 101.5 }, 0.0])
        })
        .collect();
    let r = Request {
        trail: trail.clone(),
        ..request([98.0, 100.0, 0.0], [108.0, 101.5, 0.0])
    };
    let Outcome::Route { points, complete } = place.answer(r.clone()) else {
        panic!("no route");
    };
    assert!(complete);
    assert!(
        points.iter().any(|p| (p.y - 103.0).abs() < 0.01 && (p.x - 104.0).abs() <= 0.5),
        "{points:?}"
    );
    assert!(points.len() < trail.len(), "it skips ahead: {points:?}");
    // stopped there: not that way any more
    let stopped = Request {
        blocked: vec![stop([104.0, 103.0, 0.0])],
        ..r
    };
    let answer = place.answer(stopped);
    assert!(
        matches!(answer, Outcome::None | Outcome::Route { complete: false, .. }),
        "{answer:?}"
    );
}

#[test]
fn the_trail_keeps_steps_apart_and_forgets_on_flight_and_jumps() {
    let mut trail = Trail::default();
    for i in 0..100 {
        trail.observe(Leader::Grounded(Vec3::new(i as f32 * 0.1, 0.0, 20.0)));
    }
    assert_eq!(trail.places().len(), 20);
    trail.observe(Leader::Airborne);
    assert_eq!(trail.places().len(), 20, "a hop keeps it");
    trail.shift(Vec3::new(256.0, 0.0, 0.0));
    assert_eq!(trail.places().next(), Some(Vec3::new(256.0, 0.0, 20.0)));
    trail.observe(Leader::Grounded(Vec3::new(280.0, 0.0, 20.0)));
    assert_eq!(trail.places().len(), 1, "a teleport starts another");
    trail.observe(Leader::Away);
    assert_eq!(trail.places().len(), 0);
    for i in 0..2000 {
        trail.observe(Leader::Grounded(Vec3::new(i as f32, 0.0, 20.0)));
    }
    assert_eq!(trail.places().len(), 200, "bounded");
}

#[test]
fn a_wall_longer_than_the_window_is_walked_along_not_back() {
    let place = Place::new().with([120.0, 60.0, 0.0], [120.5, 200.0, 4.0]);
    // against it, come along it from the first window's edge
    let came = (0..30)
        .map(|i| at([60.0 + i as f32 * 2.0, 128.0, 0.0]))
        .chain((0..10).map(|i| at([119.3, 128.0 + i as f32 * 2.0, 0.0])))
        .collect();
    let r = Request {
        been: came,
        ..request([119.3, 147.4, 0.0], [246.0, 128.0, 0.0])
    };
    let Outcome::Route { points, complete: false } = place.answer(r) else {
        panic!("a way along the wall");
    };
    let end = points[points.len() - 1];
    assert!(end.y > 152.0 && end.x < 120.0, "on past the wall's side, not back: {end}");
    // before: no edge nearer the goal, no way at all
    let plain = request([119.3, 147.4, 0.0], [246.0, 128.0, 0.0]);
    assert!(matches!(place.answer(plain), Outcome::Route { complete: false, .. }));
}

#[test]
fn a_goal_behind_a_wall_longer_than_the_window_is_gone_round() {
    // the goal 8 m away, the way round the end of a wall 70 m off
    let place = Place::new().with([120.0, 60.0, 0.0], [120.5, 200.0, 4.0]);
    let Outcome::Route { points, complete: false } = place.answer(request([116.0, 130.0, 0.0], [124.0, 130.0, 0.0])) else {
        panic!("a way to the edge of the window");
    };
    let end = points[points.len() - 1];
    assert!(end.x < 120.0 && (end.y - 130.0).abs() > 15.0, "along the wall, to the edge: {end}");
    // in the wide window, the ends of a wall 60 m long
    let shorter = Place::new().with([120.0, 100.0, 0.0], [120.5, 160.0, 4.0]);
    let wide = Request {
        wide: true,
        ..request([116.0, 130.0, 0.0], [124.0, 130.0, 0.0])
    };
    assert!(matches!(shorter.answer(wide), Outcome::Route { complete: true, .. }));
    // shut in, still no way
    assert_eq!(shut_in().answer(request([146.0, 130.0, 0.0], [154.0, 130.0, 0.0])), Outcome::None);
    // stopped on the way: no lap of the window's edges either
    let stopped = Request {
        blocked: vec![stop([119.0, 130.0, 0.0])],
        ..request([116.0, 130.0, 0.0], [124.0, 130.0, 0.0])
    };
    assert_eq!(place.answer(stopped), Outcome::None);
}

/// A yard with no way in, round (154, 130), well inside a window.
pub fn shut_in() -> Place {
    Place::new()
        .with([150.0, 125.0, 0.0], [150.5, 135.0, 4.0])
        .with([158.0, 125.0, 0.0], [158.5, 135.0, 4.0])
        .with([150.0, 125.0, 0.0], [158.5, 125.5, 4.0])
        .with([150.0, 135.0, 0.0], [158.5, 135.5, 4.0])
}

#[test]
fn a_stale_answer_is_thrown_away() {
    let now = Instant::now();
    let mut nav = Navigator::default();
    nav.start();
    let goal = Vec3::new(10.0, 0.0, 20.0);
    assert!(nav.due(goal, None, false, now));
    nav.ask(1, goal, now);
    assert!(!nav.due(goal, None, false, now + Duration::from_secs(5)), "one at a time");
    nav.shift(Vec3::X * 256.0);
    assert!(!nav.answered(1, &Outcome::None, Vec3::ZERO), "asked before the origin moved");
    assert!(nav.leads());
    assert!(nav.due(goal, None, false, now), "asked again at once");
    nav.ask(2, goal, now);
    assert!(nav.stalled(Vec3::ZERO, Vec3::X, false, now));
    assert!(
        !nav.answered(2, &Outcome::Direct { floor: 20.0 }, Vec3::ZERO),
        "asked before the stop"
    );
}

#[test]
fn a_route_to_the_edge_gives_way_to_a_goal_come_in_sight() {
    let open = Place::new();
    // round something to the edge, the goal beyond the window: kept
    let far = Request {
        keep: vec![at([100.0, 118.0, 0.0])],
        keep_partly: true,
        ..request([100.0, 100.0, 0.0], [160.0, 100.0, 0.0])
    };
    assert_eq!(open.answer(far), Outcome::Keep);
    // the goal in the window and the straight line clear: straight to it
    let near = Request {
        keep: vec![at([100.0, 118.0, 0.0])],
        keep_partly: true,
        ..request([100.0, 100.0, 0.0], [110.0, 100.0, 0.0])
    };
    assert!(matches!(open.answer(near), Outcome::Direct { .. }));
    // a route to a leader who walked on out of the window: not kept, it
    // leads to where they were
    let moved = Request {
        keep: vec![at([110.0, 100.0, 0.0])],
        ..request([100.0, 100.0, 0.0], [160.0, 100.0, 0.0])
    };
    assert_ne!(open.answer(moved), Outcome::Keep);
}

#[test]
fn the_wide_window_starts_afresh_and_a_walk_that_gave_up_plans_no_more() {
    let now = Instant::now();
    let goal = Vec3::new(30.0, 0.0, 0.0);
    let mut nav = Navigator::default();
    nav.start();
    nav.ask(1, goal, now);
    let round = Outcome::Route {
        points: vec![Vec3::new(2.0, 18.0, 0.0)],
        complete: false,
    };
    assert!(nav.answered(1, &round, Vec3::ZERO));
    assert!(nav.wide() && nav.afresh(), "the narrow way round is not kept");
    assert!(nav.due(goal, Some(15.0), false, now));
    nav.ask(2, goal, now);
    assert!(!nav.afresh());
    // a heavy plan does not delay the next at the end of a route to the edge
    nav.took = Duration::from_millis(500);
    assert!(nav.answered(2, &round, Vec3::ZERO));
    assert!(!nav.due(goal, Some(15.0), false, now + Duration::from_millis(600)));
    assert!(nav.due(goal, Some(5.0), false, now + Duration::from_millis(600)));
    assert!(nav.due(goal, None, false, now + Duration::from_millis(600)), "run out of it");
    // 300 m round and round: no more plans
    for i in 0..200 {
        let a = i as f32 * 0.1;
        nav.walked(Vec3::new(a.cos(), a.sin(), 0.0) * 5.0 * (1.0 + (i % 2) as f32), false);
    }
    assert!(nav.gave_up());
    assert!(!nav.due(goal, None, false, now + Duration::from_secs(60)));
}

#[test]
fn a_route_that_goes_round_more_than_on_widens_the_window() {
    let now = Instant::now();
    let goal = Vec3::new(30.0, 0.0, 0.0);
    let answer = |points: Vec<Vec3>| {
        let mut nav = Navigator::default();
        nav.start();
        nav.ask(1, goal, now);
        assert!(nav.answered(1, &Outcome::Route { points, complete: false }, Vec3::ZERO));
        nav.wide()
    };
    // round a box on the way: on
    assert!(!answer(vec![Vec3::new(10.0, 3.0, 0.0), Vec3::new(20.0, 0.0, 0.0)]));
    // along a wall across it: round
    assert!(answer(vec![Vec3::new(2.0, 18.0, 0.0)]));
    // a step aside tells nothing
    assert!(!answer(vec![Vec3::new(0.0, 2.0, 0.0)]));
}

#[test]
fn plans_are_spaced_and_follow_the_goal() {
    let now = Instant::now();
    let mut nav = Navigator::default();
    nav.start();
    let goal = Vec3::new(10.0, 0.0, 20.0);
    nav.ask(1, goal, now);
    assert!(nav.answered(1, &Outcome::Direct { floor: 20.0 }, Vec3::ZERO));
    let moved = goal + Vec3::X * 2.5;
    assert!(!nav.due(moved, None, true, now + Duration::from_millis(300)));
    assert!(nav.due(moved, None, true, now + Duration::from_millis(600)));
    assert!(!nav.due(goal, None, true, now + Duration::from_secs(60)), "at rest, nothing");
    assert!(
        nav.due(goal, None, false, now + Duration::from_millis(1100)),
        "walking, the way is checked"
    );
}

#[test]
fn three_stops_without_progress_end_it() {
    let now = Instant::now();
    let mut nav = Navigator::default();
    nav.start();
    let goal = Vec3::X * 20.0;
    nav.ask(1, goal, now);
    for i in 0..3 {
        // (metres along the wall are no progress)
        assert!(nav.stalled(Vec3::Y * i as f32 * 5.0, Vec3::X, false, now));
    }
    assert!(!nav.stalled(Vec3::Y * 15.0, Vec3::X, false, now));
    assert_eq!(nav.blocked().len(), 3);
    let later = now + Duration::from_secs(40);
    assert!(!nav.clone().stalled(Vec3::ZERO, Vec3::X, false, later), "nor is time");
    assert!(nav.clone().stalled(Vec3::ZERO, Vec3::X, true, later), "but when following");
    assert!(nav.stalled(Vec3::X * 5.0, Vec3::X, false, now), "nearer the goal: three more");
    nav.ask(1, goal, later);
    assert!(nav.blocked().is_empty(), "the spots open again");
    assert!(nav.answered(1, &Outcome::None, Vec3::ZERO));
    assert!(nav.leads() && nav.wide() && nav.holds(0.01), "no way: the wide window, standing");
    assert!(nav.due(goal, None, false, later), "at once");
    nav.ask(2, goal, later);
    assert!(nav.answered(2, &Outcome::None, Vec3::ZERO));
    assert!(!nav.leads());
    assert!(!nav.stalled(Vec3::X * 15.0, Vec3::X, false, now), "no way: as without a route");
}

#[test]
fn a_plan_that_cannot_come_leaves_the_straight_walk_and_is_asked_again() {
    let now = Instant::now();
    let mut nav = Navigator::default();
    nav.start();
    let goal = Vec3::X * 20.0;
    nav.ask(1, goal, now);
    nav.failed();
    assert!(!nav.leads() && !nav.holds(0.01));
    assert!(nav.due(goal, None, false, now + Duration::from_secs(2)));
}

#[test]
fn a_heavy_place_is_planned_less_often_even_after_a_runner() {
    let now = Instant::now();
    let mut nav = Navigator::default();
    nav.start();
    nav.ask(1, Vec3::ZERO, now);
    assert!(nav.answered(1, &Outcome::Direct { floor: 0.0 }, Vec3::ZERO));
    nav.took = Duration::from_millis(400);
    let moved = Vec3::X * 5.0;
    assert!(!nav.due(moved, None, false, now + Duration::from_millis(1500)));
    assert!(nav.due(moved, None, false, now + Duration::from_millis(2100)));
}

#[test]
fn a_goal_on_a_crate_is_walked_to_at_its_foot() {
    // a wall, and beyond it a crate too high to step on
    let place = wall().with([109.6, 99.6, 0.0], [110.4, 100.4, 1.3]);
    let r = Request {
        slack: 0.9,
        ..request([100.0, 101.0, 0.0], [110.0, 100.0, 1.3])
    };
    let way = place.checked(r);
    let end = way[way.len() - 1];
    assert!((end.z - LAND).abs() < 0.1 && end.truncate().distance(Vec2::new(110.0, 100.0)) <= 0.9);
    // not to the room under the floor of the goal
    let r = request([112.0, 92.0, 0.0], [112.0, 100.0, 3.0]);
    let closed = upstairs().with([100.0, 80.0, 0.0], [101.0, 81.0, 0.1]);
    let end = closed.checked(r).pop().expect("a way");
    assert!(end.z > LAND + 2.5);
}

#[test]
fn what_stands_over_a_goal_high_up_is_in_the_window() {
    let (lo, hi) = window_heights(Vec3::new(0.0, 0.0, 22.0), Vec3::new(0.0, 0.0, 46.1));
    assert!(lo <= 10.0 && hi >= 46.1 + 4.0, "{lo}..{hi}");
    // a goal in the sky stretches it no further
    let (_, sky) = window_heights(Vec3::new(0.0, 0.0, 22.0), Vec3::new(0.0, 0.0, 3000.0));
    assert!(sky <= 22.0 + 36.0);
}

#[test]
fn a_goal_under_a_slope_is_the_ground_there() {
    let place = wall();
    let way = place.way([100.0, 101.0, 0.0], [110.0, 101.0, -3.0]);
    assert!((way[way.len() - 1].z - LAND).abs() < 0.1);
}

#[test]
fn a_route_under_a_leader_gone_upstairs_is_not_kept() {
    let place = upstairs();
    let below = Request {
        keep: vec![at([112.0, 100.0, 0.0])],
        ..request([112.0, 92.0, 0.0], [112.0, 100.0, 3.0])
    };
    assert!(matches!(place.answer(below), Outcome::Route { .. }));
}

#[test]
fn a_cancelled_plan_stops() {
    let snapshot = wall().snapshot(request([100.0, 100.0, 0.0], [108.0, 100.0, 0.0]));
    assert_eq!(plan(&snapshot, &AtomicBool::new(true)), Outcome::None);
}

/// Boxes at random, turned at random, on the ground or hanging.
pub(crate) fn clutter(seed: u32, count: u32) -> Place {
    let mut state = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
    let mut random = |from: f32, to: f32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        from + (to - from) * (state >> 8) as f32 / (1 << 24) as f32
    };
    (0..count).fold(Place::new(), |place, _| {
        let (x, y) = (random(101.0, 119.0), random(88.0, 112.0));
        let (w, d) = (random(0.1, 4.0), random(0.1, 1.5));
        let low = if random(0.0, 1.0) < 0.2 { random(0.5, 2.5) } else { 0.0 };
        let high = low + random(0.05, 3.0);
        place
            .with([x - w * 0.5, y - d * 0.5, low], [x + w * 0.5, y + d * 0.5, high])
            .turned(random(0.0, 3.2))
    })
}

#[test]
fn every_way_through_random_clutter_keeps_clear() {
    let mut routes = 0;
    for seed in 0..60 {
        let place = clutter(seed, 45);
        let (start, goal) = (at([99.0, 100.0, 0.0]), at([121.0, 100.0, 0.0]));
        if place.clearance(start) < BODY_RADIUS + CELL {
            continue; // (a start against a wall has its own test)
        }
        match place.answer(request([99.0, 100.0, 0.0], [121.0, 100.0, 0.0])) {
            Outcome::Route { points, complete } => {
                assert!(complete, "seed {seed}");
                routes += 1;
                place.walk_through(start, &points);
            }
            Outcome::Direct { .. } => place.walk_through(start, &[goal]),
            other => assert!(matches!(other, Outcome::None), "seed {seed}: {other:?}"),
        }
    }
    assert!(routes > 35, "{routes}");
}
