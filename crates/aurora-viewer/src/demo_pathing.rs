//! AURORA_DEMO_PATHING=wall|dead-end|doorway|stairs|bridge[,follow] or dense:
//! a walk round obstacles (src/pathing) on a bare deck in the sky, as a
//! double-click walk starts one, or following the demo's resident, who walks
//! round them first.
//!
//! No simulator stands behind the demo: its avatar goes through walls. So
//! the walk is judged here on the boxes as they were built, not on what the
//! planner made of them: how near to one the route passes, and how near the
//! avatar did.

use super::*;
use glam::Vec2;

/// The deck's south-west corner; the places below are from there.
const DECK: Vec3 = Vec3::new(110.0, 110.0, 60.0);
const SIZE: Vec2 = Vec2::new(36.0, 30.0);
const FIRST_ID: u32 = 6_300_000;
/// The frame the place is built, and the one the walk starts.
pub const BUILD_FRAME: u64 = 400;
pub const START_FRAME: u64 = 600;
/// The walk is judged at the latest this long after its start.
pub const LIMIT: f32 = 45.0;
/// The resident sets off this long after we follow them, and walks at:
const LEADER_SPEED: f32 = 3.0;

/// What a body needs: DEFAULT_AGENT_WIDTH over two, to 2 cm.
const CLEARANCE: f32 = 0.28;
/// Walked up without a jump, and down without a fall.
const STEP: f32 = 0.45;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Course {
    Wall,
    DeadEnd,
    Doorway,
    Stairs,
    Bridge,
    Dense,
}

/// The course and whether we follow someone through it.
pub fn mode() -> Option<(Course, bool)> {
    static MODE: std::sync::OnceLock<Option<(Course, bool)>> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| parse(&std::env::var("AURORA_DEMO_PATHING").ok()?))
}

fn parse(value: &str) -> Option<(Course, bool)> {
    let (course, how) = value.split_once(',').unwrap_or((value, ""));
    let course = match course.trim() {
        "wall" | "1" => Course::Wall,
        "dead-end" => Course::DeadEnd,
        "doorway" => Course::Doorway,
        "stairs" => Course::Stairs,
        "bridge" => Course::Bridge,
        // (no leader in it: their straight way would cross its posts)
        "dense" if how.trim() == "follow" => return None,
        "dense" => Course::Dense,
        _ => return None,
    };
    Some((course, how.trim() == "follow"))
}

/// A box, by its lower and upper corners from the deck's.
#[derive(Clone, Copy)]
struct Block {
    from: Vec3,
    to: Vec3,
}

fn block(from: [f32; 3], to: [f32; 3]) -> Block {
    Block {
        from: Vec3::from(from),
        to: Vec3::from(to),
    }
}

/// `count` steps of 20 cm from (x, y) along x, going up by `run`.
fn steps(x: f32, run: f32, y: (f32, f32), count: u32) -> impl Iterator<Item = Block> {
    (0..count).map(move |i| {
        let a = x + i as f32 * run;
        let top = (i + 1) as f32 * 0.2;
        block([a.min(a + run), y.0, top - 0.2], [a.max(a + run), y.1, top])
    })
}

impl Course {
    fn blocks(self) -> Vec<Block> {
        match self {
            Course::Wall => vec![block([14.0, 6.0, 0.0], [14.3, 18.0, 3.0])],
            Course::DeadEnd => vec![
                block([18.0, 6.0, 0.0], [18.3, 18.0, 3.0]),
                block([10.0, 6.0, 0.0], [18.3, 6.3, 3.0]),
                block([10.0, 17.7, 0.0], [18.3, 18.0, 3.0]),
            ],
            Course::Doorway => vec![
                block([15.0, 0.0, 0.0], [15.3, 19.4, 3.0]),
                block([15.0, 20.6, 0.0], [15.3, 30.0, 3.0]),
                block([15.0, 19.4, 2.3], [15.3, 20.6, 3.0]),
            ],
            Course::Stairs => {
                let mut all = vec![
                    block([18.0, 8.0, 2.8], [28.0, 18.0, 3.0]),
                    // rails, open at the head of the stairs
                    block([18.0, 8.0, 3.0], [18.1, 16.0, 4.0]),
                    block([18.0, 8.0, 3.0], [28.0, 8.1, 4.0]),
                    block([18.0, 17.9, 3.0], [28.0, 18.0, 4.0]),
                    block([27.9, 8.0, 3.0], [28.0, 18.0, 4.0]),
                ];
                all.extend(steps(13.5, 0.3, (16.0, 17.9), 15));
                all
            }
            Course::Bridge => {
                let mut all = vec![
                    block([14.0, 0.0, 0.0], [16.0, 30.0, 2.8]),
                    block([13.0, 20.0, 2.8], [17.0, 22.0, 3.0]),
                ];
                all.extend(steps(8.5, 0.3, (20.0, 22.0), 15));
                all.extend(steps(21.5, -0.3, (20.0, 22.0), 15));
                all
            }
            // what a furnished place weighs: 45 by 37 posts, some of them
            // tables one walks under or round
            Course::Dense => (0..1665)
                .filter_map(|i| {
                    let (x, y) = ((i % 45) as f32 * 0.8, (i / 45) as f32 * 0.8);
                    let lane = (i / 45 + i % 45 / 6) % 4 == 0 || i % 45 % 6 == 0;
                    let near =
                        Vec2::new(x, y).distance(Vec2::new(3.0, 12.0)) < 1.5 || Vec2::new(x, y).distance(Vec2::new(32.0, 14.0)) < 1.5;
                    let high = 0.5 + (i * 7 % 5) as f32 * 0.5;
                    (!lane && !near).then(|| block([x, y, 0.0], [x + 0.35, y + 0.35, high]))
                })
                .collect(),
        }
    }

    pub fn start(self) -> Vec3 {
        DECK + match self {
            Course::Wall => Vec3::new(6.0, 11.0, 0.0),
            Course::DeadEnd => Vec3::new(13.0, 12.0, 0.0),
            Course::Doorway => Vec3::new(6.0, 12.0, 0.0),
            Course::Stairs => Vec3::new(23.0, 4.0, 0.0),
            Course::Bridge => Vec3::new(5.0, 12.0, 0.0),
            Course::Dense => Vec3::new(3.0, 12.0, 0.0),
        }
    }

    pub fn goal(self) -> Vec3 {
        *self.leader_way().last().unwrap_or(&DECK)
    }

    /// Where the resident walks, up to the goal.
    fn leader_way(self) -> Vec<Vec3> {
        let way: &[[f32; 3]] = match self {
            Course::Wall => &[[9.0, 11.0, 0.0], [13.0, 19.5, 0.0], [15.5, 19.5, 0.0], [24.0, 11.0, 0.0]],
            Course::DeadEnd => &[
                [15.0, 12.0, 0.0],
                [8.5, 12.0, 0.0],
                [8.5, 19.5, 0.0],
                [19.5, 19.5, 0.0],
                [25.0, 12.0, 0.0],
            ],
            Course::Doorway => &[[8.0, 12.0, 0.0], [13.0, 20.0, 0.0], [17.0, 20.0, 0.0], [25.0, 12.0, 0.0]],
            Course::Stairs => &[
                [21.0, 5.0, 0.0],
                [12.0, 6.0, 0.0],
                [12.0, 17.0, 0.0],
                [19.0, 17.0, 3.0],
                [24.0, 12.0, 3.0],
            ],
            Course::Bridge => &[[7.0, 12.0, 0.0], [7.0, 21.0, 0.0], [23.0, 21.0, 0.0], [26.0, 12.0, 0.0]],
            Course::Dense => &[[4.0, 12.0, 0.0], [32.0, 14.0, 0.0]],
        };
        way.iter().map(|p| DECK + Vec3::from(*p)).collect()
    }

    /// The resident's feet `seconds` after they set off, and their speed.
    pub fn leader_at(self, seconds: f32) -> (Vec3, Vec3) {
        let way = self.leader_way();
        let mut left = seconds.max(0.0) * LEADER_SPEED;
        let mut feet = way[0];
        for w in way.windows(2) {
            let leg = (w[1] - w[0]).truncate();
            let far = leg.length();
            let along = left.min(far);
            // (floor after floor, up the stairs)
            for i in 1..=(along / 0.2).ceil() as u32 {
                let d = (i as f32 * 0.2).min(along);
                let p = w[0].truncate() + leg / far * d;
                feet = p.extend(self.floor(p.extend(feet.z)));
            }
            left -= along;
            if left <= 0.0 {
                let moving = seconds > 0.0;
                return (
                    feet,
                    if moving {
                        (leg / far * LEADER_SPEED).extend(0.0)
                    } else {
                        Vec3::ZERO
                    },
                );
            }
        }
        (feet, Vec3::ZERO)
    }

    /// The floor under feet at `p`, one step above them at most: what the
    /// offline movement stands the avatar on.
    pub fn floor(self, p: Vec3) -> f32 {
        let l = p - DECK;
        self.blocks()
            .iter()
            .filter(|b| l.x >= b.from.x && l.x <= b.to.x && l.y >= b.from.y && l.y <= b.to.y && b.to.z <= l.z + STEP)
            .map(|b| b.to.z)
            .fold(0.0, f32::max)
            + DECK.z
    }

    /// Feet on that floor. The offline movement holds them a little under it
    /// (`Agent::simulate_locally` stands 0.84 m high, half our height is
    /// 0.95).
    pub fn on_floor(self, p: Vec3) -> Vec3 {
        p.with_z(self.floor(p + Vec3::Z * 0.12))
    }

    /// How far from a box in its way a body with its feet at `p` is. A body
    /// half over a step stands on it, not on the floor under its middle.
    pub fn clearance(self, p: Vec3, height: f32) -> f32 {
        const HALF_OVER: f32 = 0.19;
        let mut l = p - DECK;
        l.z = self
            .blocks()
            .iter()
            .filter(|b| b.to.z <= l.z + STEP && l.clamp(b.from, b.to).truncate().distance(l.truncate()) <= HALF_OVER)
            .map(|b| b.to.z)
            .fold(l.z, f32::max);
        self.blocks()
            .iter()
            .filter(|b| b.to.z > l.z + STEP && b.from.z < l.z + height)
            .map(|b| {
                let q = l.clamp(b.from, b.to);
                q.truncate().distance(l.truncate())
            })
            .fold(f32::MAX, f32::min)
    }

    /// The least clearance of a way through `points`, walked from `feet`.
    pub fn way_clearance(self, mut feet: Vec3, points: impl Iterator<Item = Vec3>, height: f32) -> f32 {
        let mut least = f32::MAX;
        for to in points {
            let from = feet;
            let count = (from.truncate().distance(to.truncate()) / 0.05).ceil().max(1.0) as u32;
            for i in 1..=count {
                let p = from.lerp(to, i as f32 / count as f32).with_z(feet.z);
                feet = p.with_z(self.floor(p));
                least = least.min(self.clearance(feet, height));
            }
        }
        least
    }

    pub fn events(self) -> NetEvent {
        let mut blocks = self.blocks();
        blocks.push(block([0.0, 0.0, -0.5], [SIZE.x, SIZE.y, 0.0]));
        let deck = blocks.len() - 1;
        let objects = blocks
            .iter()
            .enumerate()
            .map(|(i, b)| {
                // (dense: every third is a turned solid, as heavy as they come)
                let heavy = self == Course::Dense && i % 3 == 0 && i != deck;
                let volume = if heavy {
                    shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, 100, 0, 0)
                } else {
                    shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0)
                };
                let color = if i == deck {
                    [0.62, 0.64, 0.68, 1.0]
                } else if b.to.z - b.from.z < 0.25 {
                    [0.45, 0.62, 0.72, 1.0]
                } else {
                    [0.80, 0.50, 0.38, 1.0]
                };
                prim(
                    FIRST_ID + i as u32,
                    DECK + (b.from + b.to) * 0.5,
                    Quat::IDENTITY,
                    b.to - b.from,
                    volume,
                    te(color, 0, false, 0.0),
                    ExtraParams::default(),
                    "",
                )
            })
            .collect();
        NetEvent::ObjectUpdates { handle: HANDLE, objects }
    }

    pub fn view(self) -> (Vec3, Vec3) {
        let middle = DECK + Vec3::new(16.0, 13.0, 1.0);
        (middle + Vec3::new(-3.0, -15.0, 15.0), middle)
    }
}

/// What the walk was, at its end.
#[derive(Clone, Copy, Debug)]
pub struct Judged {
    pub arrived: bool,
    pub routes: u32,
    /// The least clearance of the routes planned, and of the avatar's way.
    pub planned: f32,
    pub walked: f32,
}

impl Judged {
    pub fn passed(&self) -> bool {
        self.arrived && self.routes > 0 && self.planned >= CLEARANCE && self.walked >= CLEARANCE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Course; 6] = [
        Course::Wall,
        Course::DeadEnd,
        Course::Doorway,
        Course::Stairs,
        Course::Bridge,
        Course::Dense,
    ];

    /// The planner on the boxes of a course, without the viewer around it.
    #[test]
    fn a_way_is_planned_through_each_course() {
        use crate::pathing::{Land, Outcome, Piece, Request, Snapshot, UnitBox, plan, window};
        for course in ALL {
            let (start, goal) = (course.start(), course.goal());
            let deck = block([0.0, 0.0, -0.5], [SIZE.x, SIZE.y, 0.0]);
            let snapshot = Snapshot {
                corner: window(start, goal, false),
                pieces: course
                    .blocks()
                    .iter()
                    .chain([&deck])
                    .map(|b| Piece {
                        shape: Arc::new(UnitBox),
                        model: glam::Mat4::from_scale_rotation_translation(b.to - b.from, Quat::IDENTITY, DECK + (b.from + b.to) * 0.5),
                    })
                    .collect(),
                // (a region under it all, its ground far below the deck)
                lands: vec![Land {
                    corner: Vec2::ZERO,
                    size: Vec2::splat(256.0),
                    x0: 0,
                    y0: 0,
                    width: 256,
                    heights: vec![DECK.z - 30.0; 256 * 256],
                    water: None,
                    refused: None,
                }],
                avatars: Vec::new(),
                request: Request {
                    generation: 1,
                    start,
                    goal,
                    slack: 1.0,
                    arrive: 1.0,
                    height: 1.9,
                    keep: Vec::new(),
                    trail: Vec::new(),
                    blocked: Vec::new(),
                    been: Vec::new(),
                    heading: None,
                    wide: false,
                    keep_partly: false,
                },
            };
            let outcome = plan(&snapshot, &std::sync::atomic::AtomicBool::new(false));
            let Outcome::Route { points, complete } = outcome else {
                panic!("{course:?}: {outcome:?}");
            };
            let clear = course.way_clearance(start, points.iter().copied(), 1.9);
            assert!(complete && clear >= CLEARANCE, "{course:?}: {clear} m, {points:?}");
        }
    }

    #[test]
    fn the_modes_are_read() {
        assert_eq!(parse("1"), Some((Course::Wall, false)));
        assert_eq!(parse("stairs, follow"), Some((Course::Stairs, true)));
        assert_eq!(parse("nothing"), None);
        assert_eq!(parse("dense,follow"), None);
    }

    #[test]
    fn the_straight_walk_of_each_course_is_blocked_and_the_leaders_is_not() {
        for course in ALL {
            let start = course.start();
            assert!(course.clearance(start, 1.9) > 0.5, "{course:?} starts clear");
            let straight = course.way_clearance(start, std::iter::once(course.goal()), 1.9);
            let up = (course.floor(course.goal()) - DECK.z).abs() > 1.0;
            assert!(straight < CLEARANCE || up, "{course:?}: {straight}");
            if course != Course::Dense {
                let way = course.leader_way();
                let led = course.way_clearance(way[0], way.iter().copied(), 1.9);
                assert!(led >= CLEARANCE, "{course:?}: {led}");
                let end = course.leader_at(60.0).0;
                assert!(end.distance(course.goal()) < 0.1, "{course:?}: {end}");
            }
        }
    }
}
