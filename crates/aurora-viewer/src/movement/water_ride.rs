//! Local render-only ride of floating objects on the wind's sea: a heave
//! and a tilt (pitch and roll) per linkset root. Each hull answers the sea
//! as a weight on a spring does, with a natural period by its size: it
//! follows the waves longer than that period (a swell) and rocks less and
//! less on shorter ones (a storm's chop under a heavy boat). A dinghy bobs
//! in a second or two, a 10 m yacht rolls over four or five. (Following
//! every wave across its beam within 0.3 s, whatever its size, a boat in a
//! storm rolled from side to side far quicker than anything heavy does,
//! 2026-12-11.) It turns about its waterline, where a hull rolls
//! (`waterline_pivot`). The simulator's positions stay flat, as its water
//! is; only the drawing rides the waves, and the linkset and who sits on it
//! follow their root; an avatar standing on its deck is drawn carried by
//! it. A ride eases in and out (off the water, selected in Edit) instead of
//! snapping. Which objects float, and the sea under their hull, are the
//! scene's (scene/water_ride.rs).

use glam::{Quat, Vec2, Vec3};
use std::collections::HashMap;
use uuid::Uuid;

/// The most a floating object is lifted or lowered (m), and tilted (rad).
const MAX_HEAVE: f32 = 6.0;
const MAX_TILT: f32 = 0.4;
/// How much each motion is damped, as a share of its critical damping: a
/// hull's roll rocks on a little after a wave, its pitch and heave hardly.
/// Easing back to flat (off the water, selected in Edit), none rocks.
const ROLL_DAMPING: f32 = 0.35;
const PITCH_DAMPING: f32 = 0.6;
const HEAVE_DAMPING: f32 = 0.45;
const SETTLE_DAMPING: f32 = 1.0;
/// The longest step the springs take at once (s): well within their
/// stability at the shortest period.
const SUBSTEP: f32 = 1.0 / 120.0;

/// A floating hull's footprint on the water (m, `hull_box`, `footprint`):
/// its size along the way it heads (`length`, its root's first axis on the
/// water) and across it (`beam`). Most boats are built with their bow along
/// their root's x, not all (a vehicle can take another reference frame):
/// `motions` goes by which side is the longer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hull {
    pub length: f32,
    pub beam: f32,
}

impl Hull {
    /// Each motion's natural period (s) and damping: the heave, the turn
    /// about the side (across the way it heads) and the turn about the way
    /// it heads. The turn about the
    /// hull's long side is its roll, about 0.8 B / √GM (the usual rule for
    /// ships), a small craft's metacentric height some 12 % of its beam
    /// B: 2.3 √B, some 2.3 s for a 1 m dinghy, 4 s for a 3 m motorboat,
    /// 9 s for a ship 16 m wide. The turn about its short side is its
    /// pitch, quicker, about 0.8 √L of its length L: 2 s for a 6 m boat, 8 s
    /// for a 100 m ship; a float about as long as it is wide (a buoy) rolls
    /// alike both ways. Its heave is quicker still (0.5 √L), the sea under
    /// it already averaged over its hull: slower, it lagged a long swell
    /// enough to sink into the face of each crest. (By the root's axes
    /// alone, a boat whose root's x points across it took its roll by the
    /// pitch's rule, and flipped from side to side again.)
    pub fn motions(&self) -> [(f32, f32); 3] {
        let size = |v: f32| if v.is_finite() { v.max(0.1) } else { 1.0 };
        let (x, y) = (size(self.length), size(self.beam));
        let (long, short) = (x.max(y), x.min(y));
        let roll = |b: f32| (2.3 * b.sqrt()).clamp(1.0, 14.0);
        let pitch = (0.8 * long.sqrt()).clamp(0.8, 10.0);
        let heave = ((0.5 * long.sqrt()).clamp(0.5, 6.0), HEAVE_DAMPING);
        // (from as long as wide, rolling alike both ways, to a boat's
        // length, pitching about its short side)
        let t = smoothstep(1.2, 2.0, long / short);
        let about_long = (roll(short), ROLL_DAMPING);
        let about_short = (
            roll(long) + (pitch - roll(long)) * t,
            ROLL_DAMPING + (PITCH_DAMPING - ROLL_DAMPING) * t,
        );
        let (about_x, about_y) = if x >= y {
            (about_long, about_short)
        } else {
            (about_short, about_long)
        };
        [heave, about_y, about_x]
    }
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The sea under a hull (`fit_hull`): its mean height over the still water
/// (m), and the slopes of its plane along the hull and across it (rad: the
/// bow up, the port side up).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct HullSea {
    pub heave: f32,
    pub pitch: f32,
    pub roll: f32,
}

/// The most points `hull_points` gives.
pub const HULL_POINTS: usize = 15;

/// A hull's footprint on the water from its box's `half` size in its
/// root's frame, the root turned `turn`: which way its first horizontal
/// side heads (world, horizontal unit), and its half size along that side
/// and across it. The root's up is its axis nearest the world's (`hull_box`
/// picks the same); the other two lie on the water, x before y before z. (By
/// the root's x and y alone, a root built with its y up read its height as
/// its beam.)
pub fn footprint(turn: Quat, half: Vec3) -> (Vec2, Vec2) {
    let up = (0..3)
        .max_by(|&a, &b| (turn * Vec3::AXES[a]).z.abs().total_cmp(&(turn * Vec3::AXES[b]).z.abs()))
        .unwrap_or(2);
    let flat: Vec<usize> = (0..3).filter(|&k| k != up).collect();
    let (along, across) = (flat[0], flat[1]);
    let forward = (turn * Vec3::AXES[along]).truncate().normalize_or(Vec2::X);
    (forward, Vec2::new(half[along], half[across]))
}

/// Where the sea is read under a hull `half` m long and wide, from its
/// centre (along it, toward its bow; across it, toward its port side): a
/// grid over its whole footprint, five along a hull longer than 3 m, three
/// across.
pub fn hull_points(half: Vec2) -> impl Iterator<Item = (f32, f32)> {
    // (5 x 3 at most: HULL_POINTS)
    let along = if half.x >= 1.5 { 5 } else { 3 };
    (0..along).flat_map(move |i| {
        (0..3).map(move |j| {
            let u = i as f32 / (along - 1) as f32 * 2.0 - 1.0;
            (u * half.x, (j as f32 - 1.0) * half.y)
        })
    })
}

/// The sea's plane under a hull, from its height over the still water at
/// points along and across it (m from its centre, `hull_points`): their
/// mean and their slopes, by least squares. Read over the whole hull, a
/// wave shorter than it lifts one part as it lowers another and tilts it
/// less, as it does a real hull. (Read at its ends and sides alone, every
/// crest of a storm's chop passing under a side rolled it.)
pub fn fit_hull(samples: &[(f32, f32, f32)]) -> HullSea {
    let finite = || samples.iter().filter(|s| s.0.is_finite() && s.1.is_finite() && s.2.is_finite());
    let n = finite().count() as f32;
    if n == 0.0 {
        return HullSea::default();
    }
    let (mx, my, mz) = finite().fold((0.0, 0.0, 0.0), |m, s| (m.0 + s.0 / n, m.1 + s.1 / n, m.2 + s.2 / n));
    let (mut xx, mut yy, mut xy, mut xz, mut yz) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for &(x, y, z) in finite() {
        let (x, y, z) = (x - mx, y - my, z - mz);
        xx += x * x;
        yy += y * y;
        xy += x * y;
        xz += x * z;
        yz += y * z;
    }
    let det = xx * yy - xy * xy;
    let (along, across) = if det > 1e-9 {
        ((xz * yy - yz * xy) / det, (yz * xx - xz * xy) / det)
    } else {
        // (a hull with no length or no beam: the one slope it has)
        (if xx > 1e-9 { xz / xx } else { 0.0 }, if yy > 1e-9 { yz / yy } else { 0.0 })
    };
    HullSea {
        heave: mz,
        pitch: along.atan(),
        roll: across.atan(),
    }
}

/// A floating linkset's boxes in its root's frame (`hull_box`): its hull's
/// centre and half size, and the whole linkset's (what stands on it rides
/// with it: a deck, a cabin's roof, a platform over the stern).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HullBox {
    pub centre: Vec3,
    pub half: Vec3,
    pub whole_centre: Vec3,
    pub whole_half: Vec3,
}

/// How far over the water a prim may start and still be part of the hull
/// (m): over the linkset's lowest point when the whole of it stands higher.
const HULL_REACH: f32 = 0.5;

/// How far a box of `half` size turned `rotation` reaches up and down from
/// its centre (m).
pub fn box_reach(rotation: Quat, half: Vec3) -> f32 {
    (0..3).map(|k| (rotation * Vec3::AXES[k]).z.abs() * half[k]).sum()
}

/// The corners of a box (`centre`, `rotation`, `half` size).
fn box_corners(centre: Vec3, rotation: Quat, half: Vec3) -> [Vec3; 8] {
    std::array::from_fn(|i| {
        let s = Vec3::new(
            if i & 1 == 0 { -1.0 } else { 1.0 },
            if i & 2 == 0 { -1.0 } else { 1.0 },
            if i & 4 == 0 { -1.0 } else { 1.0 },
        );
        centre + rotation * (s * half)
    })
}

/// A linkset's hull from its `prims` (each its centre, rotation and half
/// size in the root's frame), the root at height `root_z` turned `turn`,
/// over still water at `level`: the box round the prims that reach down to
/// the water (`HULL_REACH`), not the masts, booms, sails and bowsprit above
/// it. By its whole box a sailboat was as long as its bowsprit and boom and
/// as wide as its boom swung out: the sea was read over water it did not
/// cover, and it held itself up over a trough on crests beyond its sides,
/// its keel out of the water (2026-12-11). Heights go along the root's own
/// up (its axis nearest the world's), so a heel the simulator gives the
/// boat changes nothing: heeled to leeward, its boom came down to the water
/// and joined the hull, which jumped sideways at the next scan.
pub fn hull_box(prims: &[(Vec3, Quat, Vec3)], root_z: f32, turn: Quat, level: Option<f32>) -> Option<HullBox> {
    let boxes: Vec<[Vec3; 8]> = prims.iter().map(|&(c, r, h)| box_corners(c, r, h)).collect();
    let up = Vec3::AXES
        .into_iter()
        .map(|a| (a, (turn * a).z))
        .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        .map_or(Vec3::Z, |(a, z)| if z < 0.0 { -a } else { a });
    let height = |c: &Vec3| root_z + c.dot(up);
    let lowest = boxes.iter().flatten().map(height).fold(f32::INFINITY, f32::min);
    if !lowest.is_finite() {
        return None;
    }
    let reach = level.filter(|l| l.is_finite()).map_or(lowest, |l| l.max(lowest)) + HULL_REACH;
    let empty = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    let (mut hull, mut whole) = (empty, empty);
    for corners in &boxes {
        let in_hull = corners.iter().map(height).fold(f32::INFINITY, f32::min) <= reach;
        for c in corners {
            whole = (whole.0.min(*c), whole.1.max(*c));
            if in_hull {
                hull = (hull.0.min(*c), hull.1.max(*c));
            }
        }
    }
    let finite = |b: (Vec3, Vec3)| b.0.is_finite() && b.1.is_finite();
    (finite(hull) && finite(whole)).then(|| HullBox {
        centre: (hull.0 + hull.1) * 0.5,
        half: (hull.1 - hull.0) * 0.5,
        whole_centre: (whole.0 + whole.1) * 0.5,
        whole_half: (whole.1 - whole.0) * 0.5,
    })
}

/// What a hull turns about, in its root's frame: the middle of its box
/// (`centre` and `half`, in the frame of the root at `root` turned
/// `rotation`) across the water, at the still water's `level` (world, m)
/// up and down, within the box. A hull rolls and pitches about a point near
/// its waterline; turned about the middle of its box, a sailboat whose
/// mast set that middle metres up swung its hull sideways under it like a
/// pendulum (2026-12-11).
pub fn waterline_pivot(root: Vec3, rotation: Quat, centre: Vec3, half: Vec3, level: f32) -> Vec3 {
    let middle = root + rotation * centre;
    let reach = box_reach(rotation, half);
    let z = if level.is_finite() {
        level.clamp(middle.z - reach, middle.z + reach)
    } else {
        middle.z
    };
    rotation.inverse() * (middle.with_z(z) - root)
}

/// The tilt of a hull heading `forward` (horizontal unit) with its port
/// side `side`, its bow `pitch` rad up and its port side `roll` rad up.
pub fn hull_tilt(forward: Vec3, side: Vec3, pitch: f32, roll: f32) -> Quat {
    // turning about the side axis by −pitch lifts the bow; about the
    // forward axis by +roll lifts the port side
    Quat::from_axis_angle(side, -pitch) * Quat::from_axis_angle(forward, roll)
}

/// One motion of a hull (its heave, its pitch or its roll) and how fast it
/// goes.
#[derive(Debug, Clone, Copy, Default)]
struct Spring {
    at: f32,
    rate: f32,
}

impl Spring {
    /// Toward `aim` over `dt` s, as a weight on a spring of natural
    /// `period` (s) damped `damping` (a share of critical).
    fn step(&mut self, aim: f32, dt: f32, period: f32, damping: f32) {
        let w = std::f32::consts::TAU / period.max(0.1);
        let steps = (dt / SUBSTEP).ceil().max(1.0);
        let h = dt / steps;
        for _ in 0..steps as usize {
            self.rate += (w * w * (aim - self.at) - 2.0 * damping * w * self.rate) * h;
            self.at += self.rate * h;
        }
    }

    fn settled(&self) -> bool {
        self.at.abs() < SETTLED && self.rate.abs() < SETTLED
    }
}

#[derive(Debug, Clone, Copy)]
struct Ride {
    heave: Spring,
    pitch: Spring,
    roll: Spring,
    /// The way its hull heads (world, horizontal unit) and its port side:
    /// what its pitch and roll turn about (they turn with it as it steers).
    forward: Vec3,
    side: Vec3,
    /// What it turns about: its waterline under its hull's middle, in the
    /// root's frame (`waterline_pivot`).
    pivot: Vec3,
    hull: Hull,
    seen: f32,
    /// how high the curling wave holds it (m, `Rides::lift`): it passes
    /// faster than a hull's own heave answers, which left the hull in it
    lift: f32,
    /// How much of that it has taken up (0 to 1): eased as it begins to ride
    /// and as it stops, or it jumped up or dropped.
    held: f32,
}

impl Ride {
    /// Toward the sea `aim` (heave, pitch, roll) over `dt` s; `settle`:
    /// back to flat without rocking.
    fn step(&mut self, aim: [f32; 3], dt: f32, settle: bool) {
        let [heave, pitch, roll] = self.hull.motions();
        let damped = |d: f32| if settle { SETTLE_DAMPING } else { d };
        self.heave.step(aim[0], dt, heave.0, damped(heave.1));
        self.pitch.step(aim[1], dt, pitch.0, damped(pitch.1));
        self.roll.step(aim[2], dt, roll.0, damped(roll.1));
        if self.heave.at.abs() > MAX_HEAVE {
            self.heave = Spring {
                at: self.heave.at.clamp(-MAX_HEAVE, MAX_HEAVE),
                rate: 0.0,
            };
        }
        let held = if settle { 0.0 } else { 1.0 };
        self.held += (held - self.held) * (1.0 - (-dt / HELD_EASE).exp());
        let tilt = self.pitch.at.hypot(self.roll.at);
        if tilt > MAX_TILT {
            let k = MAX_TILT / tilt;
            for s in [&mut self.pitch, &mut self.roll] {
                s.at *= k;
                s.rate *= k;
            }
        }
    }

    fn tilt(&self) -> Quat {
        hull_tilt(self.forward, self.side, self.pitch.at, self.roll.at)
    }
}

/// The rides of the floating objects, by full id.
#[derive(Debug, Default)]
pub struct Rides {
    rides: HashMap<Uuid, Ride>,
    /// The roots that may float (full ids: an object index found 0.5 s
    /// ago may hold another object since) with their hull (`hull_box`),
    /// and when they were last looked for.
    pub candidates: Vec<(Uuid, HullBox)>,
    pub scan_at: f32,
    /// Avatars standing on a riding deck, by full id.
    standing: HashMap<Uuid, Standing>,
}

/// An avatar standing on a riding deck: how far the deck carries its feet
/// (m), and how much of it the avatar has taken up (0..1, eased as it steps
/// on and off; aboard it goes with the deck at once: following it late, the
/// feet slid to and fro as the boat rocked, the human, 2026-12-03).
#[derive(Debug, Clone, Copy)]
struct Standing {
    shift: Vec3,
    share: f32,
    seen: f32,
}

/// A ride this close to flat and still has stopped (m, rad, and per s).
const SETTLED: f32 = 0.003;
/// How fast a ride takes up the curling wave under it, or leaves it (s).
const HELD_EASE: f32 = 0.35;
/// How fast an avatar takes up the motion of a deck it steps on, or loses
/// it stepping off (s).
const STAND_EASE: f32 = 0.12;

impl Rides {
    /// Heave and tilt (world frame) to draw `id`'s root with, if it rides,
    /// and what it turns about (its waterline under its hull's middle, in
    /// the root's frame: `place`).
    pub fn pose(&self, id: &Uuid) -> Option<(f32, Quat, Vec3)> {
        self.rides.get(id).map(|r| (r.heave.at + r.lift * r.held, r.tilt(), r.pivot))
    }

    /// Hold `id`'s ride `lift` m up the curling wave
    /// (aurora_render::water_barrel).
    pub fn lift(&mut self, id: &Uuid, lift: f32) {
        if let Some(r) = self.rides.get_mut(id) {
            r.lift = if lift.is_finite() { lift.clamp(-MAX_HEAVE, MAX_HEAVE) } else { 0.0 };
        }
    }

    /// Move `id`'s ride toward the `sea` under it at `time`, its hull
    /// (`hull` long and wide) heading `forward` and turning about `pivot`
    /// (`waterline_pivot`); returns whether it just started riding.
    pub fn follow(&mut self, id: Uuid, time: f32, sea: HullSea, forward: Vec3, pivot: Vec3, hull: Hull) -> bool {
        let pivot = if pivot.is_finite() { pivot } else { Vec3::ZERO };
        let forward = forward.with_z(0.0).try_normalize().unwrap_or(Vec3::X);
        let side = Vec3::Z.cross(forward);
        let finite = |v: f32, max: f32| if v.is_finite() { v.clamp(-max, max) } else { 0.0 };
        let aim = [
            finite(sea.heave, MAX_HEAVE),
            finite(sea.pitch, MAX_TILT),
            finite(sea.roll, MAX_TILT),
        ];
        match self.rides.get_mut(&id) {
            Some(r) => {
                let dt = (time - r.seen).clamp(0.0, 0.25);
                r.seen = time;
                (r.forward, r.side, r.pivot, r.hull) = (forward, side, pivot, hull);
                r.step(aim, dt, false);
                false
            }
            None => {
                // it starts flat and eases into the sea
                self.rides.insert(
                    id,
                    Ride {
                        heave: Spring::default(),
                        pitch: Spring::default(),
                        roll: Spring::default(),
                        forward,
                        side,
                        pivot,
                        hull,
                        seen: time,
                        lift: 0.0,
                        held: 0.0,
                    },
                );
                true
            }
        }
    }

    /// Ease the rides not in `keep` back to flat at `time` (an object out
    /// of the water, sunk, or selected in Edit); returns the ids that have
    /// settled and stopped riding.
    pub fn release(&mut self, keep: &[Uuid], time: f32) -> Vec<Uuid> {
        let mut gone = Vec::new();
        self.rides.retain(|id, r| {
            if keep.contains(id) {
                return true;
            }
            let dt = (time - r.seen).clamp(0.0, 0.25);
            r.seen = time;
            r.step([0.0; 3], dt, true);
            let settled = r.heave.settled() && r.pitch.settled() && r.roll.settled() && (r.lift * r.held).abs() < SETTLED;
            if settled {
                gone.push(*id);
            }
            !settled
        });
        gone
    }

    /// Stop every ride at once (the waves turned off, the world left).
    pub fn clear(&mut self) -> Vec<Uuid> {
        self.candidates.clear();
        self.standing.clear();
        self.rides.drain().map(|(id, _)| id).collect()
    }

    /// How far the deck an avatar stands on carries it now (zero: none): up
    /// and down with the waves, and sideways as the deck tilts under it.
    pub fn standing(&self, id: &Uuid) -> Vec3 {
        self.standing.get(id).map_or(Vec3::ZERO, |s| s.shift * s.share)
    }

    /// The avatars standing on a riding deck at `time` with how far it
    /// carries their feet; the others step off it eased.
    pub fn stand(&mut self, on: &[(Uuid, Vec3)], time: f32) {
        let toward = |s: &mut Standing, share: f32| {
            let dt = (time - s.seen).clamp(0.0, 0.25);
            s.share += (share - s.share) * (1.0 - (-dt / STAND_EASE).exp());
            s.seen = time;
        };
        for &(id, shift) in on {
            let s = self.standing.entry(id).or_insert(Standing {
                shift: Vec3::ZERO,
                share: 0.0,
                seen: time,
            });
            s.shift = if shift.is_finite() {
                shift.clamp_length_max(MAX_HEAVE * 2.0)
            } else {
                Vec3::ZERO
            };
            toward(s, 1.0);
        }
        self.standing.retain(|id, s| {
            if on.iter().any(|(o, _)| o == id) {
                return true;
            }
            toward(s, 0.0);
            s.share * s.shift.length() >= SETTLED
        });
    }
}

/// How far a deck lifted by `heave` and turned by `tilt` about `pivot`
/// (its waterline under its hull's middle, in the world) carries `feet`
/// standing on it.
pub fn deck_shift(pivot: Vec3, heave: f32, tilt: Quat, feet: Vec3) -> Vec3 {
    pivot + Vec3::Z * heave + tilt * (feet - pivot) - feet
}

/// Where a riding root at `position`, turned `rotation`, is drawn: its
/// linkset lifted by `heave` and turned by `tilt` about `pivot` (in the
/// root's frame: `waterline_pivot`).
pub fn place(position: Vec3, rotation: Quat, heave: f32, tilt: Quat, pivot: Vec3) -> (Vec3, Quat) {
    let centre = rotation * pivot;
    (position + centre + Vec3::Z * heave - tilt * centre, tilt * rotation)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A boat up on a curling wave takes it up and lets go of it smoothly:
    /// it neither jumps up as it begins to ride nor hangs there and drops.
    #[test]
    fn a_curling_wave_takes_a_boat_up_and_lets_it_down() {
        let (mut rides, id) = (Rides::default(), Uuid::from_u128(7));
        let hull = Hull { length: 6.0, beam: 2.0 };
        let flat = HullSea {
            heave: 0.0,
            pitch: 0.0,
            roll: 0.0,
        };
        let height = |rides: &Rides| rides.pose(&id).map_or(0.0, |p| p.0);
        let mut last = 0.0;
        let mut top: f32 = 0.0;
        for i in 0..600 {
            let time = 5.0 + i as f32 / 60.0;
            if i < 240 {
                rides.follow(id, time, flat, Vec3::X, Vec3::ZERO, hull);
                rides.lift(&id, 3.0);
            } else {
                rides.release(&[], time);
            }
            let now = height(&rides);
            assert!((now - last).abs() < 0.2, "{last} to {now} m in a frame, at {i}");
            top = top.max(now);
            last = now;
        }
        assert!(top > 2.95, "{top}");
        assert!(rides.pose(&id).is_none(), "it stopped riding");
    }

    #[test]
    fn avatars_step_on_and_off_a_deck_eased_and_go_with_it_aboard() {
        let mut rides = Rides::default();
        let id = Uuid::from_u128(9);
        let shift = Vec3::new(0.3, -0.2, 0.7);
        rides.stand(&[(id, shift)], 0.0);
        assert!(rides.standing(&id).length() < 0.01, "no snap onto the deck");
        for i in 1..60 {
            rides.stand(&[(id, shift)], i as f32 / 60.0);
        }
        assert!(rides.standing(&id).distance(shift) < 0.01);
        // aboard, the deck rocks the other way: the feet go with it
        let rocked = Vec3::new(-0.3, 0.2, 0.5);
        rides.stand(&[(id, rocked)], 1.0);
        assert!(rides.standing(&id).distance(rocked) < 0.01, "{:?}", rides.standing(&id));
        rides.stand(&[], 1.0 + 1.0 / 60.0);
        assert!(rides.standing(&id).length() > 0.4, "no snap off the deck");
        for i in 2..120 {
            rides.stand(&[], 1.0 + i as f32 / 60.0);
        }
        assert_eq!(rides.standing(&id), Vec3::ZERO);
        rides.stand(&[(id, Vec3::NAN)], 9.0);
        assert_eq!(rides.standing(&id), Vec3::ZERO);
    }

    /// Feet 3 m up a deck that rolls 0.2 rad: carried 0.6 m sideways.
    #[test]
    fn a_rolling_deck_carries_the_feet_on_it_sideways() {
        let root = Vec3::new(10.0, 20.0, 21.0);
        let feet = root + Vec3::new(1.0, 0.0, 3.0);
        let shift = deck_shift(root, 0.4, Quat::from_rotation_x(0.2), feet);
        assert!((shift.y + 3.0 * 0.2f32.sin()).abs() < 1e-5 && shift.x.abs() < 1e-5, "{shift:?}");
        assert!((shift.z - (0.4 + 3.0 * (0.2f32.cos() - 1.0))).abs() < 1e-5, "{shift:?}");
        assert_eq!(deck_shift(root, 0.0, Quat::IDENTITY, feet), Vec3::ZERO);
    }

    /// A linkset whose root sits at its stern turns about its pivot (its
    /// waterline under its hull's middle): that point heaves by the sea's
    /// heave alone, wherever the root is, and the root swings about it.
    #[test]
    fn a_hull_turns_about_its_pivot_not_its_root() {
        let (position, rotation) = (Vec3::new(50.0, 60.0, 20.0), Quat::from_rotation_z(0.7));
        let pivot = Vec3::new(5.0, 0.0, 0.0);
        let tilt = Quat::from_rotation_y(-0.2);
        let (p, r) = place(position, rotation, 0.6, tilt, pivot);
        let centre = position + rotation * pivot;
        let drawn = p + r * pivot;
        assert!((drawn - (centre + Vec3::Z * 0.6)).length() < 1e-4, "{drawn:?} vs {centre:?}");
        assert!((r * Quat::from_rotation_z(-0.7) * Vec3::X).z.abs() > 0.1, "tilted");
        // flat and still: drawn where it is
        let (p, r) = place(position, rotation, 0.0, Quat::IDENTITY, pivot);
        assert!((p - position).length() < 1e-5 && r.angle_between(rotation) < 1e-5);
    }

    /// A sailboat whose mast sets the middle of its box 6 m up turns about
    /// its waterline: rolled 0.25 rad, its hull at the water moves a few
    /// centimetres, where about the middle of its box it swung 1.5 m
    /// sideways.
    #[test]
    fn a_tall_boat_rolls_about_its_waterline_not_the_middle_of_its_box() {
        let (root, rotation) = (Vec3::new(40.0, 50.0, 20.1), Quat::from_rotation_z(0.6));
        // its box: a hull 10 m long and 3 m wide from 0.5 m under the root,
        // a mast to 12.5 m over it
        let (centre, half) = (Vec3::new(0.0, 0.0, 6.0), Vec3::new(5.0, 1.5, 6.5));
        let pivot = waterline_pivot(root, rotation, centre, half, 20.0);
        let at = root + rotation * pivot;
        assert!(
            (at.z - 20.0).abs() < 1e-4 && (at.truncate() - root.truncate()).length() < 1e-4,
            "{at:?}"
        );
        let forward = rotation * Vec3::X;
        let tilt = hull_tilt(forward, Vec3::Z.cross(forward), 0.0, 0.25);
        let (p, r) = place(root, rotation, 0.0, tilt, pivot);
        let keel = root + rotation * Vec3::new(0.0, 0.0, -0.1);
        let drawn = p + r * Vec3::new(0.0, 0.0, -0.1);
        assert!((drawn - keel).truncate().length() < 0.05, "{:?}", drawn - keel);
        // (about the middle of its box, as before)
        let (p, r) = place(root, rotation, 0.0, tilt, centre);
        let swung = p + r * Vec3::new(0.0, 0.0, -0.1);
        assert!((swung - keel).truncate().length() > 1.4, "{:?}", swung - keel);
        // a box all above the water (a hull riding high): its bottom
        let pivot = waterline_pivot(root, Quat::IDENTITY, Vec3::new(0.0, 0.0, 2.0), Vec3::new(3.0, 1.0, 1.0), 20.0);
        assert!((pivot.z - 1.0).abs() < 1e-4, "{pivot:?}");
    }

    /// A sailboat's hull is its hull: not its mast, its boom swung out over
    /// the water, nor its bowsprit, which all stand over it, however the
    /// simulator heels it. A linkset riding high over the water takes its
    /// lowest prims; the whole linkset's box is kept for who stands aboard.
    #[test]
    fn a_sailboat_is_sized_by_its_hull_not_its_rig() {
        let prims = [
            // the hull, 10 m by 3 m, its bottom 1 m under the root
            (Vec3::new(0.0, 0.0, 0.0), Quat::IDENTITY, Vec3::new(5.0, 1.5, 1.0)),
            // a mast 12 m tall, stepped on the deck
            (Vec3::new(1.0, 0.0, 7.0), Quat::IDENTITY, Vec3::new(0.1, 0.1, 6.0)),
            // the boom swung out 4 m over the water to port, 1.5 m over the deck
            (Vec3::new(-1.0, 3.0, 2.5), Quat::from_rotation_z(1.2), Vec3::new(2.5, 0.08, 0.08)),
            // a bowsprit 2 m past the bow
            (Vec3::new(6.0, 0.0, 0.8), Quat::IDENTITY, Vec3::new(1.0, 0.05, 0.05)),
        ];
        let hull = hull_box(&prims, 20.2, Quat::IDENTITY, Some(20.0)).expect("a hull");
        assert!(
            (hull.half - Vec3::new(5.0, 1.5, 1.0)).length() < 1e-4 && hull.centre.length() < 1e-4,
            "{hull:?}"
        );
        // the whole linkset, for who stands aboard: to the mast's top, over
        // the bowsprit and the boom
        assert!((hull.whole_centre.z + hull.whole_half.z - 13.0).abs() < 1e-4, "{hull:?}");
        assert!(
            hull.whole_centre.x + hull.whole_half.x > 6.9 && hull.whole_centre.y + hull.whole_half.y > 4.0,
            "{hull:?}"
        );
        // heeled by the simulator either way, to leeward too (the boom's
        // side down to the water): still its hull, the same at every scan
        for heel in [0.3, -0.3, -0.45] {
            let heeled = hull_box(&prims, 20.2, Quat::from_rotation_x(heel), Some(20.0)).expect("a hull");
            assert_eq!((heeled.centre, heeled.half), (hull.centre, hull.half), "heeled {heel}");
        }
        // riding 3 m over the water: its lowest prim, the hull, still
        let high = hull_box(&prims, 24.0, Quat::IDENTITY, Some(20.0)).expect("a hull");
        assert!((high.half - Vec3::new(5.0, 1.5, 1.0)).length() < 1e-4, "{high:?}");
        assert!(hull_box(&[], 20.0, Quat::IDENTITY, Some(20.0)).is_none());
        assert!(hull_box(&prims[..1], 20.0, Quat::IDENTITY, Some(f32::NAN)).is_some());
    }

    /// A hull's footprint lies on the water whichever of its root's axes is
    /// up: a root built with its y up has its z across the water.
    #[test]
    fn a_hull_s_footprint_is_on_the_water_whatever_its_root_s_up() {
        let half = Vec3::new(5.0, 1.0, 1.5);
        let (forward, flat) = footprint(Quat::from_rotation_z(0.4), half);
        assert!(
            (forward - Vec2::from_angle(0.4)).length() < 1e-5 && flat == Vec2::new(5.0, 1.0),
            "{forward:?} {flat:?}"
        );
        // y up (turned a quarter about x): x along, z across
        let (forward, flat) = footprint(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2), half);
        assert!(
            (forward - Vec2::X).length() < 1e-5 && flat == Vec2::new(5.0, 1.5),
            "{forward:?} {flat:?}"
        );
        // x up: y along, z across
        let (forward, flat) = footprint(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2), half);
        assert!(
            (forward - Vec2::Y).length() < 1e-5 && flat == Vec2::new(1.0, 1.5),
            "{forward:?} {flat:?}"
        );
        assert_eq!(hull_points(Vec2::new(5.0, 1.0)).count(), HULL_POINTS);
    }

    /// A plane under the hull gives its slopes; a wave a little shorter than
    /// the hull (8 m under 10 m) tilts it a third as much as its bow and
    /// stern alone did.
    #[test]
    fn a_hull_reads_the_slope_of_the_sea_under_its_whole_length() {
        let half = Vec2::new(5.0, 1.5);
        let read = |z: &dyn Fn(f32, f32) -> f32| {
            let samples: Vec<_> = hull_points(half).map(|(x, y)| (x, y, z(x, y))).collect();
            fit_hull(&samples)
        };
        let plane = read(&|x, y| 0.3 + 0.1 * x - 0.2 * y);
        assert!((plane.heave - 0.3).abs() < 1e-5, "{plane:?}");
        assert!(
            (plane.pitch - 0.1f32.atan()).abs() < 1e-5 && (plane.roll + 0.2f32.atan()).abs() < 1e-5,
            "{plane:?}"
        );
        let short = |x: f32, _: f32| 0.8 * (std::f32::consts::TAU * (x + 0.3) / 8.0).sin();
        let ends = (short(5.0, 0.0) - short(-5.0, 0.0)).atan2(10.0);
        let whole = read(&short);
        assert!(
            whole.pitch.abs() < 0.5 * ends.abs() && whole.pitch.abs() < 0.05,
            "{} vs {ends}",
            whole.pitch
        );
        assert_eq!(fit_hull(&[]), HullSea::default());
        assert_eq!(fit_hull(&[(f32::NAN, 0.0, 1.0)]), HullSea::default());
        // a buoy: three along it, three across
        assert_eq!(hull_points(Vec2::new(0.35, 0.35)).count(), 9);
        assert_eq!(hull_points(half).count(), 15);
    }

    /// The largest roll of a hull `beam` m wide rocked by waves whose slope
    /// swings ±0.2 rad every `period` s.
    fn roll_in(beam: f32, period: f32) -> f32 {
        let mut rides = Rides::default();
        let id = Uuid::from_u128(5);
        let hull = Hull { length: 3.0 * beam, beam };
        let mut largest = 0.0f32;
        for i in 0..60 * 60 {
            let t = i as f32 / 60.0;
            let roll = 0.2 * (std::f32::consts::TAU * t / period).sin();
            let sea = HullSea {
                heave: 0.0,
                pitch: 0.0,
                roll,
            };
            rides.follow(id, t, sea, Vec3::X, Vec3::ZERO, hull);
            if t > 30.0 {
                let (_, tilt, _) = rides.pose(&id).expect("riding");
                largest = largest.max((tilt * Vec3::Y).z.asin().abs());
            }
        }
        largest
    }

    /// A storm's chop (waves every 2 s) rocks a heavy boat far less than a
    /// dinghy, and less than it tilts the sea; a long swell (every 14 s)
    /// takes both as it is.
    #[test]
    fn short_waves_rock_a_heavy_hull_less_than_a_light_one_and_a_swell_takes_both() {
        let (dinghy, yacht) = (roll_in(1.0, 2.0), roll_in(4.0, 2.0));
        assert!(yacht < 0.5 * dinghy && yacht < 0.1, "dinghy {dinghy}, yacht {yacht}");
        for beam in [1.0, 4.0] {
            let swell = roll_in(beam, 14.0);
            assert!((swell - 0.2).abs() < 0.06, "beam {beam}: {swell}");
        }
        let periods = |hull: Hull| hull.motions().map(|(p, _)| (p * 10.0).round());
        assert_eq!(periods(Hull { length: 6.0, beam: 2.0 }), [12.0, 20.0, 33.0]);
        // a boat whose root's x points across it: its roll (about its y,
        // now its long side) is still a roll, slow and lightly damped
        let across = Hull { length: 2.0, beam: 6.0 }.motions();
        assert_eq!(across.map(|(p, _)| (p * 10.0).round()), [12.0, 33.0, 20.0]);
        assert!(across[1].1 < across[2].1, "{across:?}");
        // a square float rolls alike both ways
        let buoy = Hull { length: 0.7, beam: 0.7 }.motions();
        assert_eq!(buoy[1], buoy[2], "{buoy:?}");
    }

    /// A 6 m boat on a swell 2 m high every 8 s keeps to it: it never sinks
    /// into a crest's face nor floats over a trough by more than 30 cm.
    #[test]
    fn a_boat_heaves_with_a_long_swell() {
        let mut rides = Rides::default();
        let id = Uuid::from_u128(3);
        let hull = Hull { length: 6.0, beam: 2.2 };
        let mut worst = 0.0f32;
        for i in 0..60 * 40 {
            let t = i as f32 / 60.0;
            let heave = 2.0 * (std::f32::consts::TAU * t / 8.0).sin();
            let sea = HullSea {
                heave,
                pitch: 0.0,
                roll: 0.0,
            };
            rides.follow(id, t, sea, Vec3::X, Vec3::ZERO, hull);
            if t > 20.0 {
                worst = worst.max((rides.pose(&id).expect("riding").0 - heave).abs());
            }
        }
        assert!(worst < 0.3, "{worst}");
    }

    #[test]
    fn a_bow_on_a_crest_points_up_and_a_port_side_rolls_up() {
        let tilt = hull_tilt(Vec3::X, Vec3::Y, 0.2, 0.0);
        assert!((tilt * Vec3::X).z > 0.1, "bow up: {:?}", tilt * Vec3::X);
        let tilt = hull_tilt(Vec3::X, Vec3::Y, 0.0, 0.2);
        assert!((tilt * Vec3::Y).z > 0.1, "port up: {:?}", tilt * Vec3::Y);
        // a boat heading north: its bow is +y
        let tilt = hull_tilt(Vec3::Y, -Vec3::X, 0.2, 0.0);
        assert!((tilt * Vec3::Y).z > 0.1, "north bow up: {:?}", tilt * Vec3::Y);
    }

    #[test]
    fn rides_start_flat_ease_in_and_stay_bounded() {
        let mut rides = Rides::default();
        let id = Uuid::from_u128(7);
        let pivot = Vec3::new(2.0, 0.0, -0.5);
        let hull = Hull { length: 6.0, beam: 2.2 };
        let sea = HullSea {
            heave: 0.8,
            pitch: 0.0,
            roll: 0.2,
        };
        assert!(rides.follow(id, 0.0, sea, Vec3::X, pivot, hull));
        assert_eq!(rides.pose(&id), Some((0.0, Quat::IDENTITY, pivot)));
        rides.follow(id, 1.0 / 60.0, sea, Vec3::X, pivot, hull);
        let (dz, _, _) = rides.pose(&id).expect("riding");
        assert!(dz > 0.0 && dz < 0.05, "no snap: {dz}");
        for i in 2..1200 {
            assert!(!rides.follow(id, i as f32 / 60.0, sea, Vec3::X, pivot, hull));
        }
        let (dz, tilt, _) = rides.pose(&id).expect("riding");
        assert!((dz - 0.8).abs() < 0.01, "{dz}");
        assert!(((tilt * Vec3::Y).z.asin() - 0.2).abs() < 0.01, "{tilt:?}");
        // steering: the roll turns with the hull
        rides.follow(id, 20.0, sea, Vec3::Y, pivot, hull);
        let (_, tilt, _) = rides.pose(&id).expect("riding");
        assert!((tilt * Vec3::NEG_X).z > 0.15, "its port side, now west, up: {tilt:?}");
        let wild = HullSea {
            heave: 9.0,
            pitch: 1.5,
            roll: -1.5,
        };
        for i in 0..240 {
            rides.follow(id, 20.0 + i as f32 / 60.0, wild, Vec3::Y, pivot, hull);
            let (dz, tilt, _) = rides.pose(&id).expect("riding");
            assert!(dz <= MAX_HEAVE + 1e-4 && tilt.angle_between(Quat::IDENTITY) <= MAX_TILT + 1e-3);
        }
        let nan = HullSea {
            heave: f32::NAN,
            pitch: f32::NAN,
            roll: f32::INFINITY,
        };
        rides.follow(id, 24.1, nan, Vec3::NAN, Vec3::NAN, hull);
        let (dz, tilt, at) = rides.pose(&id).expect("riding");
        assert!(dz.is_finite() && tilt.is_finite() && at == Vec3::ZERO);
        // leaving the water: it eases back to flat without rocking, then stops
        rides.follow(id, 24.2, sea, Vec3::Y, pivot, hull);
        let mut t = 24.2;
        assert!(rides.release(&[], t).is_empty(), "no snap");
        let (_, _, still) = rides.pose(&id).expect("still easing");
        assert_eq!(still, pivot, "eased out about the same waterline");
        let mut gone = Vec::new();
        let mut lowest = f32::INFINITY;
        for _ in 0..60 * 20 {
            t += 1.0 / 60.0;
            gone = rides.release(&[], t);
            if !gone.is_empty() {
                break;
            }
            lowest = lowest.min(rides.pose(&id).expect("easing").0);
        }
        assert_eq!(gone, vec![id]);
        assert!(lowest > -0.05, "settled without bobbing under: {lowest}");
        assert!(rides.pose(&id).is_none());
    }
}
