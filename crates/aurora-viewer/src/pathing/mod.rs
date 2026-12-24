// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] llcommon/indra_constants.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Walking around obstacles: a route for the autopilot (src/autopilot.rs)
//! through the solid objects and the land around our avatar.
//!
//! An Aurora addition. The reference viewers' autopilot walks straight at
//! its target; the simulator's own navmesh (llGetStaticPath) is Havok's,
//! asks a script and does not exist everywhere, OpenSim included. This one
//! uses only what the viewer already holds, sends nothing, and decides
//! nothing: the simulator still moves the avatar and stops it.
//!
//! The main thread takes a [`Snapshot`] (scene/path_snapshot.rs): shared
//! handles on the geometry, copied placements and heights. Everything else
//! runs on a worker, from [`plan`]:
//!
//! - [`grid`]: 0.25 m cells with every floor of their column, and what
//!   stands in the way of a body at each of them;
//! - [`search`]: the straight line first, then A*, then a smoothing that
//!   checks every shortcut again;
//! - [`trail`]: where the resident we follow has walked;
//! - [`nav`]: when to plan, the spots that stopped us, when to give up.
//!
//! No renderer here, so that all of it is tested on its own. Heights are
//! those of the feet, in the render space of the main region.

pub mod grid;
pub mod nav;
pub mod search;
#[cfg(test)]
pub(crate) mod tests;
pub mod trail;

use glam::{Mat4, Vec2, Vec3};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Side of a cell of the grid.
pub const CELL: f32 = 0.25;
/// Cells on a side of the window planned at once: 40 m.
pub const WINDOW_CELLS: usize = 160;
/// The wide window, 80 m, for a walk whose first window saw no way to its
/// goal (a ramp that starts on the far side of a building, a long wall).
/// Four times the cells, and several times the plan's time: only the walks
/// that need it pay for it.
pub const WIDE_CELLS: usize = 320;

/// Cells on a side of the window.
pub fn cells(wide: bool) -> usize {
    if wide { WIDE_CELLS } else { WINDOW_CELLS }
}

/// Half the side of the window.
pub fn half(wide: bool) -> f32 {
    cells(wide) as f32 * CELL * 0.5
}
/// How far above and below the walk the window reaches: two or three
/// storeys, not the skyboxes over them.
pub const WINDOW_REACH_Z: f32 = 12.0;

/// Half the width of an avatar. Evidence: DEFAULT_AGENT_WIDTH, 0.60 m
/// (indra/llcommon/indra_constants.h), the width every viewer reports to
/// the simulator; OpenSim's BulletSim takes the same capsule (0.60 x 0.45 m,
/// AvatarCapsuleWidth and AvatarCapsuleDepth, BSParam.cs).
pub const BODY_RADIUS: f32 = 0.30;
/// Kept free around the body. A GUESS, for the difference between the
/// geometry shown and the physics shape: to calibrate on the grid.
pub const BODY_MARGIN: f32 = 0.05;
/// Kept free above the head. A GUESS, to calibrate on the grid.
pub const HEAD_MARGIN: f32 = 0.05;
/// The highest step walked up without a jump. A GUESS, to calibrate on the
/// grid: Linden Lab documents no figure. OpenSim allows more (BulletSim's
/// AvatarStepHeight is 0.999 m; ubODE takes what is under 0.6 m of the body
/// as the feet), so the lower figure holds on both.
pub const STEP_UP: f32 = 0.40;
/// The deepest drop taken on purpose. A GUESS: a fall this short does not
/// hurt nor knock over; to calibrate on the grid.
pub const MAX_DROP: f32 = 2.0;
/// The steepest floor, as the height of its unit normal: 0.64 is 50°. A
/// GUESS on the careful side, to calibrate on the grid: ubODE still counts a
/// contact of 0.35 (70°) as ground, and Aurora takes 0.7 as a support
/// (`Scene::movement_support`).
pub const MIN_FLOOR_NORMAL: f32 = 0.64;
/// Water over the floor from which a walk goes round, unless it starts in
/// it: about the chest. A choice, not a limit of the simulator, whose
/// avatars walk on the sea floor.
pub const DEEP_WATER: f32 = 1.2;
/// Two heights of the feet closer than this are on the same floor: more
/// than a chair, less than a storey.
pub const SAME_FLOOR: f32 = 1.0;
/// Around a spot that stopped the walk, what is closed for a while.
pub const BLOCKED_RADIUS: f32 = 0.45;

/// Something stopped us there: `across` it, both ways, from its middle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    pub at: Vec3,
    pub across: Vec2,
}

impl Stop {
    /// How near the way from `a` to `b` comes, None on another floor.
    fn apart(&self, a: Vec3, b: Vec3) -> Option<f32> {
        let (p, q) = (self.at.truncate() - self.across, self.at.truncate() + self.across);
        let (a2, b2) = (a.truncate(), b.truncate());
        let to = |p: Vec2, a: Vec2, b: Vec2| {
            let ab = b - a;
            let t = ((p - a).dot(ab) / ab.length_squared().max(1e-9)).clamp(0.0, 1.0);
            (p.distance(a + ab * t), t)
        };
        let side = |p: Vec2, a: Vec2, b: Vec2| (b - a).perp_dot(p - a);
        let crossed = side(p, a2, b2) * side(q, a2, b2) < 0.0 && side(a2, p, q) * side(b2, p, q) < 0.0;
        let (_, along) = to(self.at.truncate(), a2, b2);
        let z = a.z + (b.z - a.z) * along;
        ((z - self.at.z).abs() < SAME_FLOOR).then(|| {
            if crossed {
                return 0.0;
            }
            [to(p, a2, b2).0, to(q, a2, b2).0, to(a2, p, q).0, to(b2, p, q).0]
                .into_iter()
                .fold(f32::MAX, f32::min)
        })
    }
}
/// A goal on top of something no higher than this (a crate, a counter), out
/// of reach there, is walked to at its foot. Under the height of a storey.
pub const TABLE: f32 = 1.6;

/// Triangles taken at most, by all the threads. Past them the snapshot is
/// too heavy for a useful answer and the farthest objects are left out.
pub const MAX_TRIANGLES: usize = 8_000_000;

/// The surface of a solid object, in its own space. Every face, those that
/// are not drawn too: an invisible prim that is not phantom is a wall.
pub trait Shape: Send + Sync {
    fn triangles(&self, each: &mut dyn FnMut([Vec3; 3]));
}

/// A cube of one metre: stands in for a small object whose geometry is
/// still loading.
pub struct UnitBox;

impl Shape for UnitBox {
    fn triangles(&self, each: &mut dyn FnMut([Vec3; 3])) {
        for axis in 0..3 {
            for side in [-0.5, 0.5] {
                let corner = |u: f32, v: f32| {
                    let mut p = Vec3::ZERO;
                    p[axis] = side;
                    p[(axis + 1) % 3] = u;
                    p[(axis + 2) % 3] = v;
                    p
                };
                let (a, b, c, d) = (corner(-0.5, -0.5), corner(0.5, -0.5), corner(0.5, 0.5), corner(-0.5, 0.5));
                each([a, b, c]);
                each([a, c, d]);
            }
        }
    }
}

/// A solid object: its shape and where it stands.
#[derive(Clone)]
pub struct Piece {
    pub shape: Arc<dyn Shape>,
    pub model: Mat4,
}

/// The parcel of a region known to refuse us (the ban lines): one bit for
/// each cell of 4 m, `per_edge` on a side.
#[derive(Clone, Debug)]
pub struct Refused {
    pub bitmap: Vec<u8>,
    pub per_edge: u32,
    /// How high above the ground it refuses us.
    pub height: f32,
}

/// The land of one region under the window: the heights at whole metres,
/// `x0`..`x0 + width` and the same along y, in the region.
#[derive(Clone, Debug)]
pub struct Land {
    /// The region's south-west corner.
    pub corner: Vec2,
    /// The region's size, 256 m or more on OpenSim.
    pub size: Vec2,
    pub x0: usize,
    pub y0: usize,
    pub width: usize,
    pub heights: Vec<f32>,
    pub water: Option<f32>,
    pub refused: Option<Refused>,
}

impl Land {
    fn contains(&self, p: Vec2) -> bool {
        let l = p - self.corner;
        l.x >= 0.0 && l.y >= 0.0 && l.x < self.size.x && l.y < self.size.y
    }

    /// The height and its slope along x and y, between the four samples
    /// around `p` (`Heightmap::sample`).
    fn sample(&self, p: Vec2) -> Option<(f32, Vec2)> {
        if !self.contains(p) || self.width == 0 {
            return None;
        }
        let rows = self.heights.len() / self.width;
        let l = p - self.corner - Vec2::new(self.x0 as f32, self.y0 as f32);
        // (the last metre of a region keeps its edge's height)
        let axis = |v: f32, n: usize| -> Option<(usize, usize, f32)> {
            let i = v.floor();
            if i < 0.0 || i as usize >= n {
                return None;
            }
            let i = i as usize;
            Some((i, (i + 1).min(n - 1), v - i as f32))
        };
        let (x, x1, fx) = axis(l.x, self.width)?;
        let (y, y1, fy) = axis(l.y, rows)?;
        let at = |x: usize, y: usize| self.heights.get(y * self.width + x).copied();
        let (a, b, c, d) = (at(x, y)?, at(x1, y)?, at(x, y1)?, at(x1, y1)?);
        let (south, north) = (a + (b - a) * fx, c + (d - c) * fx);
        let height = south + (north - south) * fy;
        let slope = Vec2::new((b - a) * (1.0 - fy) + (d - c) * fy, north - south);
        height.is_finite().then_some((height, slope))
    }

    fn refuses(&self, p: Vec2, above_ground: f32) -> bool {
        self.refused.as_ref().is_some_and(|r| {
            let l = (p - self.corner) / 4.0;
            if l.x < 0.0 || l.y < 0.0 || l.x >= r.per_edge as f32 || above_ground > r.height {
                return false;
            }
            let i = l.x as usize + l.y as usize * r.per_edge as usize;
            r.bitmap.get(i / 8).is_some_and(|b| b & (1 << (i % 8)) != 0)
        })
    }
}

/// What the walk asks for.
#[derive(Clone, Debug)]
pub struct Request {
    pub generation: u64,
    /// The feet of our avatar.
    pub start: Vec3,
    /// The floor to reach.
    pub goal: Vec3,
    /// How close to it is close enough: where a plan may end.
    pub slack: f32,
    /// How close to it the walk ends: the straight line is the way only when
    /// it comes that close.
    pub arrive: f32,
    /// The height of our body.
    pub height: f32,
    /// What is left of the route under way, kept as long as it is clear.
    pub keep: Vec<Vec3>,
    /// That route ends at the edge of its window, or on its way round to the
    /// goal's side: else it was planned to the goal, and a goal that has
    /// moved since (a leader walking on) is not where it leads.
    pub keep_partly: bool,
    /// Where the resident we follow has walked, the latest place last.
    pub trail: Vec<Vec3>,
    /// Spots that stopped us.
    pub blocked: Vec<Stop>,
    /// Where this walk has been: the edge of a window near it is a way back.
    pub been: Vec<Vec3>,
    /// The way it goes, while its routes end at the edge of their window.
    pub heading: Option<Vec2>,
    /// In the wide window ([`WIDE_CELLS`]).
    pub wide: bool,
}

/// The south-west corner of the window for a walk from `start` to `goal`:
/// it holds the start and as much as it can of the way. On the cells'
/// lattice, so that two snapshots cut the world into the same cells.
pub fn window(start: Vec3, goal: Vec3, wide: bool) -> Vec2 {
    let half = half(wide);
    let way = (goal - start).truncate();
    let ahead = way.clamp_length_max((half - 8.0) * 2.0) * 0.5;
    let middle = start.truncate() + ahead;
    ((middle - Vec2::splat(half)) / CELL).round() * CELL
}

/// The heights the window covers: what lies above or below is another place.
/// A goal up to two reaches above or below is in it with a reach to spare,
/// so that what stands over its floor is seen from the bottom of the ramp
/// as from halfway up.
pub fn window_heights(start: Vec3, goal: Vec3) -> (f32, f32) {
    // (a goal in the sky does not stretch it further: no stairs lead there
    // from here)
    let goal = goal.z.clamp(start.z - WINDOW_REACH_Z * 2.0, start.z + WINDOW_REACH_Z * 2.0);
    (start.z.min(goal) - WINDOW_REACH_Z, start.z.max(goal) + WINDOW_REACH_Z)
}

/// AURORA_PATHING_TRACE: why a plan answered what it did, in the log.
pub static TRACE: AtomicBool = AtomicBool::new(false);

fn tracing() -> bool {
    TRACE.load(Ordering::Relaxed)
}

/// All a plan needs, shared or copied.
#[derive(Clone)]
pub struct Snapshot {
    pub request: Request,
    /// The window's south-west corner ([`window`]).
    pub corner: Vec2,
    pub pieces: Vec<Piece>,
    pub lands: Vec<Land>,
    /// The feet of the other avatars, and their height.
    pub avatars: Vec<(Vec3, f32)>,
}

/// What a plan answers.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// Nothing stands in the way: walk straight, to a floor at this height.
    Direct { floor: f32 },
    /// The route under way is still clear.
    Keep,
    /// The floors to walk through, in order. `complete`: up to the goal,
    /// else to the edge of what was planned.
    Route { points: Vec<Vec3>, complete: bool },
    /// No way found.
    None,
}

/// The answer to a snapshot. `cancel` stops it early, with no way found.
pub fn plan(snapshot: &Snapshot, cancel: &AtomicBool) -> Outcome {
    let Some(grid) = grid::Grid::build(snapshot, cancel) else {
        return Outcome::None;
    };
    if cancel.load(Ordering::Relaxed) {
        return Outcome::None;
    }
    search::answer(&grid, &snapshot.request)
}

/// The length of a way through `points`, from `from`, along the ground.
pub fn length(from: Vec3, points: &[Vec3]) -> f32 {
    let mut at = from;
    points
        .iter()
        .map(|p| {
            let d = p.distance(at);
            at = *p;
            d
        })
        .sum()
}
