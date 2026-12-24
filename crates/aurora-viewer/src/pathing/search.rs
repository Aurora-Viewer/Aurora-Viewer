//! The way through the grid: straight on when it is clear, the leader's own
//! steps when following, else A*.

use super::grid::{Grid, Node, Room};
use super::*;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};

/// Places looked at before a search gives up.
const MAX_VISITED: usize = 120_000;
/// How far a body pressed against something looks for a place it fits.
const WAY_OUT: f32 = 0.9;
/// A goal on something solid (the wall that was clicked) is seen up to it.
const GOAL_SPARE: f32 = 0.15;
/// What a metre next to a wall or an edge costs, and one through someone
/// adds.
const TIGHT_COST: f32 = 1.6;
const OCCUPIED_COST: f32 = 5.0;
/// A plan replaces the leader's own way only when it is this much shorter:
/// they did walk theirs.
const TRAIL_WORTH: f32 = 0.6;
/// The window ends this many cells before its edge.
const EDGE: usize = 3;
/// What makes an edge of the window that gets no nearer a goal beyond it, or
/// one near where the walk has been, a last resort: a wall longer than the
/// window is walked along, away from the goal for a while, without going
/// back and forth. (A goal in the window that cannot be reached has no way:
/// the straight walk.)
const LAST_RESORT: f32 = 10_000.0;
/// The places where the goal's side leaves the window are kept this far
/// apart.
const EXIT_SPACING: f32 = 2.0;
/// Such an edge costs this much more for each metre it is nearer than
/// [`BEEN_FAR`] to where the walk has been: it goes on, not back.
const BEEN_COST: f32 = 10.0;
const BEEN_FAR: f32 = 20.0;
/// An edge this near where the walk has been is a way back: a last resort
/// even when it is nearer the goal, else the walk would come back to the
/// spot of the wall nearest the goal again and again.
const BEEN_NEAR: f32 = 6.0;
/// The places of the last metres walked (one each 2 m: 10 m) are not where
/// it has been: an edge ahead along a wall is near them, and is the way on.
const BEEN_RECENT: usize = 5;
/// What an edge of the window costs, walking along something, for turning
/// from the way the walk goes: this much for a right angle, twice for back.
const HEADING_COST: f32 = 50.0;
/// Places a shortcut may miss before the smoothing stops looking further.
const MISSES: usize = 12;

pub fn answer(grid: &Grid, r: &Request) -> Outcome {
    if !r.start.is_finite() || !r.goal.is_finite() || !grid.contains(r.start) {
        return Outcome::None;
    }
    let goal = grid.ground_of(r.goal);
    // A route to the edge of its window is walked while it is clear: the
    // straight line, clear now up to the edge of this window, would turn back
    // toward what the route goes round, and the next plan round it again.
    let partly = r.keep_partly && r.keep.last().is_some_and(|end| short_of(r, *end, goal));
    // A route that reached the goal is not given up for a way back, until
    // something stops us on it: what the window holds changes with the
    // camera's detail and as the window moves (a ramp half climbed went back
    // down), and a wall that is really there stops us. Then the stop closes
    // it and the plans go on without it.
    let sticky = r.keep.last().is_some_and(|end| reaches(r, *end, goal)) && r.blocked.is_empty();
    // (a goal beyond the window: nothing in it is a better way on)
    if partly && !grid.contains(goal) && kept(grid, r, goal) {
        return Outcome::Keep;
    }
    if straight(grid, r, goal, partly) {
        return Outcome::Direct { floor: goal.z };
    }
    if !partly && kept(grid, r, goal) {
        return Outcome::Keep;
    }
    let trail = along_trail(grid, r);
    let ends = grid.around(goal, r.slack, GOAL_SPARE);
    let mut planned = search(grid, r, goal, ends.clone(), &[]);
    if matches!(planned, Found::Nothing(_)) && trail.is_none() {
        let foot = grid.at_foot_of(goal, r.slack);
        if !foot.is_empty() {
            planned = search(grid, r, goal, foot, &[]);
        }
    }
    // (a goal come into the window with no way to it yet: on round, rather
    // than to another edge)
    if partly && trail.is_none() && !matches!(planned, Found::Way(_)) && kept(grid, r, goal) {
        return Outcome::Keep;
    }
    // the goal in the window, the way to it out of it (a road winding up a
    // hill, a maze): when the goal's side runs to the window's edge, walk to
    // the edge, toward where it leaves, and plan again from there. A goal
    // shut in (a closed room, a ledge too high) has no way: the straight walk.
    // Not once something stopped us: what it closed may be all that is in
    // the way, and no edge would lead round it (a lap of the region did).
    if matches!(planned, Found::Nothing(_)) && trail.is_none() && grid.contains(goal) && r.blocked.is_empty() && !sticky {
        let exits = exits(grid, &ends);
        if !exits.is_empty() {
            planned = search(grid, r, goal, ends, &exits);
        }
    }
    let route = |points, complete| Outcome::Route { points, complete };
    let keep = || {
        if tracing() {
            log::info!("pathing: no other way to the goal seen, the route under way kept");
        }
        Outcome::Keep
    };
    match (trail, planned) {
        (Some(trail), Found::Way(points)) if length(r.start, &points) < length(r.start, &trail) * TRAIL_WORTH => route(points, true),
        (Some(points), _) | (None, Found::Way(points)) => route(points, true),
        (None, Found::Partly(_)) if sticky => keep(),
        (None, Found::Partly(points)) => route(points, false),
        (None, Found::Nothing(reached)) => match onto_trail(grid, r, &reached) {
            Some(points) => route(points, true),
            None if sticky => keep(),
            None => Outcome::None,
        },
    }
}

/// Whether a body walks straight from `a` to `b`, a tight start allowed: the
/// height it ends at, or how far it goes.
fn walks(grid: &Grid, a: Vec3, b: Vec3, spacious: bool) -> Result<f32, f32> {
    let Some(start) = grid.node_at(a, SAME_FLOOR) else {
        return Err(0.0);
    };
    if let Ok(z) = grid.line(a.with_z(grid.point(start).z), b.truncate(), spacious) {
        return Ok(z);
    }
    if grid.fits(start) {
        return grid.line(a.with_z(grid.point(start).z), b.truncate(), spacious);
    }
    // pressed against something: straight on only when that is away from it
    let far = (b - a).truncate().length();
    let away = a + (b - a) * (WAY_OUT * 0.6 / far.max(1e-3)).min(1.0);
    let Some(clear) = grid.node_at(away.with_z(a.z), SAME_FLOOR).filter(|n| grid.fits(*n)) else {
        return Err(0.0);
    };
    if !grid.sees(a, away.with_z(a.z), 0.0) || grid.crosses_blocked(a, away.with_z(a.z)) {
        return Err(0.0);
    }
    grid.line(away.with_z(grid.point(clear).z), b.truncate(), spacious)
        .map_err(|done| done + a.truncate().distance(away.truncate()))
}

/// Nothing in the way of a straight walk, up to the goal or to the edge of
/// the window.
fn straight(grid: &Grid, r: &Request, goal: Vec3, partly: bool) -> bool {
    let way = (goal - r.start).truncate();
    match walks(grid, r.start, goal, false) {
        Ok(z) => (z - goal.z).abs() <= SAME_FLOOR,
        Err(done) => {
            let on = way.normalize_or_zero();
            let after = r.start + (on * (done + CELL * 2.0)).extend(0.0);
            // (out of the window: the rest is looked at on the way; not
            // while going round something, see [`answer`])
            if !grid.contains(goal) && !grid.contains(after) {
                return !partly;
            }
            // (a goal against a wall is reached from beside it)
            let at = r.start.truncate() + on * (done - 0.1).max(0.0);
            done > 0.0
                && way.length() - done + 0.1 <= r.slack.min(r.arrive)
                && grid.node_at(at.extend(goal.z), SAME_FLOOR).is_some_and(|n| {
                    let at = at.extend(grid.point(n).z);
                    grid.sees(at, goal, GOAL_SPARE) && !grid.crosses_blocked(at, goal)
                })
        }
    }
}

/// Whether the route under way is still clear, up to where it goes. What is
/// out of the window was checked before, or the leader walked it.
fn kept(grid: &Grid, r: &Request, goal: Vec3) -> bool {
    let mut from = r.start;
    let there = r.keep.last().is_some_and(|end| {
        reaches(r, *end, goal)
            // (one to the edge of its window, or round the goal's side, with
            // some of it left)
            || (r.keep_partly && short_of(r, *end, goal) && length(r.start, &r.keep) >= nav::PARTLY_LEFT)
    });
    there
        && r.keep.iter().enumerate().all(|(i, &to)| {
            let ok = !grid.contains(from) || !grid.contains(to) || leg(grid, from, to, i == 0);
            if !ok && tracing() {
                log::info!("pathing: the route under way is not clear from {from:.1} to {to:.1}");
            }
            from = to;
            ok
        })
}

/// Whether a route that ends at `end` reaches the goal.
fn reaches(r: &Request, end: Vec3, goal: Vec3) -> bool {
    !short_of(r, end, goal) && (-SAME_FLOOR..=TABLE).contains(&(goal.z - end.z))
}

/// Whether a route that ends at `end` ends away from the goal: at the edge of
/// its window, or on the way round to the goal's side.
fn short_of(r: &Request, end: Vec3, goal: Vec3) -> bool {
    end.truncate().distance(goal.truncate()) > r.slack + CELL * 2.0
}

/// A leg of a route: a line, or the step from a place to the next, a drop
/// included.
fn leg(grid: &Grid, a: Vec3, b: Vec3, first: bool) -> bool {
    if walks(grid, a, b, false).is_ok_and(|z| (z - b.z).abs() <= STEP_UP) {
        return true;
    }
    let Some(to) = grid.node_at(b, STEP_UP).filter(|n| grid.fits(*n)) else {
        return false;
    };
    if grid.crosses_blocked(a, b) {
        return false;
    }
    if first && (b - a).truncate().length() <= CELL * 4.5 {
        return grid.sees(a, b, 0.0);
    }
    let mut joined = false;
    if let Some(from) = grid.node_at(a, STEP_UP) {
        grid.next(from, &mut |n, _| joined |= n == to);
    }
    joined
}

const NOWHERE: Node = Node::MAX;

/// What a search knows of each place: how far it is, and from where.
struct Reached {
    from: Vec<Node>,
    cost: Vec<f32>,
}

impl Reached {
    /// The places from the start to `node`.
    fn way(&self, grid: &Grid, node: Node) -> Vec<Vec3> {
        let mut way = Vec::new();
        let mut at = node;
        while at != NOWHERE && way.len() < self.from.len() {
            way.push(grid.point(at));
            at = self.from[at as usize];
        }
        way.reverse();
        way
    }
}

enum Found {
    Way(Vec<Vec3>),
    /// To the edge of the window.
    Partly(Vec<Vec3>),
    /// All that can be reached.
    Nothing(Reached),
}

/// A place to look at, the cheapest first.
struct Open {
    total: f32,
    node: Node,
    /// The way in is over: `node` is the end.
    arrived: bool,
}

impl PartialEq for Open {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Open {}

impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Open {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.total
            .total_cmp(&other.total)
            .then_with(|| self.node.cmp(&other.node))
            .then_with(|| self.arrived.cmp(&other.arrived))
    }
}

/// Where the places that lead to `ends` reach the edge of the window, a few
/// metres apart: what comes to them from the edge, so following the moves
/// backwards (a drop leads down, not up).
fn exits(grid: &Grid, ends: &[Node]) -> Vec<Vec2> {
    let mut seen = vec![false; grid.len()];
    let mut todo = Vec::new();
    for &n in ends {
        if !std::mem::replace(&mut seen[n as usize], true) {
            todo.push(n);
        }
    }
    let (mut exits, mut spots) = (Vec::new(), HashSet::new());
    let mut near = Vec::new();
    while let Some(at) = todo.pop() {
        if grid.edge_distance(at) < EDGE {
            let p = grid.point(at).truncate();
            if spots.insert((p / EXIT_SPACING).floor().as_ivec2()) {
                exits.push(p);
            }
            continue;
        }
        near.clear();
        grid.next(at, &mut |n, _| near.push(n));
        for &n in &near {
            if seen[n as usize] {
                continue;
            }
            let mut back = false;
            grid.next(n, &mut |m, _| back |= m == at);
            if back {
                seen[n as usize] = true;
                todo.push(n);
            }
        }
    }
    exits
}

/// A* to one of the places `ends`, beside `goal`; or, given `exits`, to the
/// edge of the window nearest them.
fn search(grid: &Grid, r: &Request, goal: Vec3, ends: Vec<Node>, exits: &[Vec2]) -> Found {
    let mut reached = Reached {
        from: vec![NOWHERE; grid.len()],
        cost: vec![f32::INFINITY; grid.len()],
    };
    let mut open = BinaryHeap::new();
    let toward = |p: Vec2| {
        if exits.is_empty() {
            p.distance(goal.truncate())
        } else {
            exits.iter().map(|e| e.distance(p)).fold(f32::MAX, f32::min)
        }
    };
    let to_goal = |n: Node| toward(grid.point(n).truncate());
    let push = |reached: &mut Reached, open: &mut BinaryHeap<Reverse<Open>>, node: Node, from: Node, cost: f32| {
        if cost < reached.cost[node as usize] {
            reached.cost[node as usize] = cost;
            reached.from[node as usize] = from;
            open.push(Reverse(Open {
                total: cost + to_goal(node),
                node,
                arrived: false,
            }));
        }
    };
    match grid.node_at(r.start, SAME_FLOOR).filter(|n| grid.fits(*n)) {
        Some(n) => push(&mut reached, &mut open, n, NOWHERE, 0.0),
        // pressed against something: the places around that nothing
        // separates from us
        None => {
            for n in grid.around(r.start, WAY_OUT, 0.0) {
                let far = grid.point(n).distance(r.start);
                push(&mut reached, &mut open, n, NOWHERE, far * 2.0);
            }
        }
    }
    let ends: HashSet<Node> = ends.into_iter().collect();
    let inside = grid.contains(goal) && exits.is_empty();
    let far = toward(r.start.truncate());
    let mut visited = 0;
    while let Some(Reverse(at)) = open.pop() {
        if at.arrived {
            let way = smooth(grid, r.start, &reached.way(grid, at.node));
            return if ends.contains(&at.node) {
                Found::Way(way)
            } else {
                Found::Partly(way)
            };
        }
        let cost = reached.cost[at.node as usize];
        if at.total > cost + to_goal(at.node) + 1e-3 {
            continue; // (reached cheaper since)
        }
        visited += 1;
        if visited > MAX_VISITED * if r.wide { 4 } else { 1 } {
            if tracing() {
                log::info!("pathing: the search gave up after {visited} places");
            }
            break;
        }
        let end = ends.contains(&at.node);
        if end || (!inside && grid.edge_distance(at.node) < EDGE) {
            // (an end nearer the goal is worth a longer way)
            let worth = if end { 4.0 } else { 1.0 };
            let last_resort = if end {
                0.0
            } else {
                let p = grid.point(at.node).truncate();
                let old = &r.been[..r.been.len().saturating_sub(BEEN_RECENT)];
                let been = old.iter().map(|b| b.truncate().distance(p)).fold(BEEN_FAR, f32::min);
                let back = (BEEN_FAR - been) * BEEN_COST + if been < BEEN_NEAR { LAST_RESORT } else { 0.0 };
                match r.heading {
                    Some(on) => back + (1.0 - (p - r.start.truncate()).normalize_or_zero().dot(on)) * HEADING_COST,
                    None if to_goal(at.node) >= far => LAST_RESORT + back,
                    None if been < BEEN_NEAR => back,
                    None => 0.0,
                }
            };
            open.push(Reverse(Open {
                total: cost + to_goal(at.node) * worth + last_resort,
                node: at.node,
                arrived: true,
            }));
        }
        grid.next(at.node, &mut |n, way| {
            let mut each = way;
            if grid.room(n) == Room::Tight {
                each *= TIGHT_COST;
            }
            if grid.occupied(grid.point(n)) {
                each += way * OCCUPIED_COST;
            }
            push(&mut reached, &mut open, n, at.node, cost + each);
        });
    }
    Found::Nothing(reached)
}

/// The corners of a way: each place joined to the farthest one a straight
/// line reaches. A stretch away from the walls stays away from them, one
/// round someone stays round them, and a drop or a passage too narrow for a
/// line at an angle keeps its places.
fn smooth(grid: &Grid, start: Vec3, raw: &[Vec3]) -> Vec<Vec3> {
    let kind: Vec<(bool, bool)> = raw
        .iter()
        .map(|p| {
            let free = grid.node_at(*p, 0.05).is_some_and(|n| grid.room(n) == Room::Free);
            (free, grid.occupied(*p))
        })
        .collect();
    let mut out = Vec::new();
    let (mut from, mut next) = (start, 0);
    while next < raw.len() {
        let (mut best, mut missed) = (next, 0);
        let (mut spacious, mut crowded) = (true, false);
        for (j, (to, (free, occupied))) in raw.iter().zip(&kind).enumerate().skip(next) {
            spacious &= free;
            crowded |= occupied;
            if j == next {
                continue;
            }
            let clear = walks(grid, from, *to, spacious).is_ok_and(|z| (z - to.z).abs() <= STEP_UP)
                && (crowded || !through_someone(grid, from, *to));
            if clear {
                (best, missed) = (j, 0);
            } else {
                missed += 1;
                if missed > MISSES {
                    break;
                }
            }
        }
        from = raw[best];
        out.push(from);
        next = best + 1;
    }
    out
}

fn through_someone(grid: &Grid, a: Vec3, b: Vec3) -> bool {
    let steps = (a.distance(b) / CELL).ceil().max(1.0) as usize;
    (0..=steps).any(|i| grid.occupied(a.lerp(b, i as f32 / steps as f32)))
}

/// The leader's own way, from the latest place of it we walk straight to.
/// They walked it: only a spot that stopped us refuses it.
fn along_trail(grid: &Grid, r: &Request) -> Option<Vec<Vec3>> {
    let joined = (0..r.trail.len()).rev().find(|&i| {
        let p = r.trail[i];
        grid.contains(p) && walks(grid, r.start, p, false).is_ok_and(|z| (z - p.z).abs() <= STEP_UP)
    })?;
    rest_of_trail(grid, r, joined, Vec::new())
}

/// `way`, then the trail from its place `from`, skipping ahead wherever a
/// later place is in a straight line.
fn rest_of_trail(grid: &Grid, r: &Request, from: usize, mut way: Vec<Vec3>) -> Option<Vec<Vec3>> {
    let rest = &r.trail[from..];
    // (nor after someone who jumped down where we would not)
    if rest
        .windows(2)
        .any(|w| w[0].z - w[1].z > MAX_DROP || grid.crosses_blocked(w[0], w[1]))
    {
        return None;
    }
    let mut i = 0;
    while i < rest.len() {
        way.push(rest[i]);
        let ahead = (i + 2..rest.len().min(i + 64)).rev().find(|&j| {
            grid.contains(rest[i])
                && grid.contains(rest[j])
                && walks(grid, rest[i], rest[j], true).is_ok_and(|z| (z - rest[j].z).abs() <= STEP_UP)
        });
        i = ahead.unwrap_or(i + 1);
    }
    Some(way)
}

/// No way to the goal: one to the latest place of the trail that can be
/// reached, then the trail.
fn onto_trail(grid: &Grid, r: &Request, reached: &Reached) -> Option<Vec<Vec3>> {
    let (i, node) = (0..r.trail.len()).rev().find_map(|i| {
        let n = grid.node_at(r.trail[i], STEP_UP)?;
        reached.cost[n as usize].is_finite().then_some((i, n))
    })?;
    let way = smooth(grid, r.start, &reached.way(grid, node));
    rest_of_trail(grid, r, i, way)
}
