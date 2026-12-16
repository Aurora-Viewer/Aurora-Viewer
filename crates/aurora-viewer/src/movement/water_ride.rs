//! Local render-only ride of floating objects on the wind's sea: a heave
//! and a tilt (pitch and roll) per linkset root, eased like our avatar's
//! surface float (water_float.rs). The simulator's positions stay flat, as
//! its water is; only the drawing rides the waves, and the linkset and who
//! sits on it follow their root; an avatar standing on its deck is drawn
//! carried by it. A ride eases in and out (off the water, selected in
//! Edit) instead of snapping. Which objects float, and the sea under their
//! hull, are the scene's (scene/water_ride.rs).

use glam::{Quat, Vec3};
use std::collections::HashMap;
use uuid::Uuid;

/// The most a floating object is lifted or lowered (m), and tilted (rad).
const MAX_HEAVE: f32 = 6.0;
const MAX_TILT: f32 = 0.4;
/// How fast the drawing follows the sea (s): a hull damps the quickest
/// ripples, and a change of state (a wave appearing) never jumps.
const HEAVE_EASE: f32 = 0.18;
const TILT_EASE: f32 = 0.3;

#[derive(Debug, Clone, Copy)]
struct Ride {
    dz: f32,
    tilt: Quat,
    /// What it turns about: its hull's centre in the root's frame (the sea
    /// is read there; turned about the root, a hull whose root sits at the
    /// stern rose and fell a metre off the water in a swell).
    pivot: Vec3,
    seen: f32,
}

/// The rides of the floating objects, by full id.
#[derive(Debug, Default)]
pub struct Rides {
    rides: HashMap<Uuid, Ride>,
    /// The roots that may float (full ids: an object index found 0.5 s
    /// ago may hold another object since) with their hull (the linkset's
    /// box in the root's frame: centre and half size), and when they were
    /// last looked for.
    pub candidates: Vec<(Uuid, Vec3, Vec3)>,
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

/// A ride this close to flat has stopped (m, rad).
const SETTLED: f32 = 0.003;
/// How fast an avatar takes up the motion of a deck it steps on, or loses
/// it stepping off (s).
const STAND_EASE: f32 = 0.12;

impl Rides {
    /// Heave and tilt (world frame) to draw `id`'s root with, if it rides,
    /// and what it turns about (its hull's centre in the root's frame:
    /// `place`).
    pub fn pose(&self, id: &Uuid) -> Option<(f32, Quat, Vec3)> {
        self.rides.get(id).map(|r| (r.dz, r.tilt, r.pivot))
    }

    /// Move `id`'s ride toward the sea's `heave` (m) and `tilt` at `time`,
    /// turning about `pivot` (its hull's centre in the root's frame);
    /// returns whether it just started riding.
    pub fn follow(&mut self, id: Uuid, time: f32, heave: f32, tilt: Quat, pivot: Vec3) -> bool {
        let pivot = if pivot.is_finite() { pivot } else { Vec3::ZERO };
        let heave = if heave.is_finite() {
            heave.clamp(-MAX_HEAVE, MAX_HEAVE)
        } else {
            0.0
        };
        let tilt = clamp_tilt(if tilt.is_finite() { tilt } else { Quat::IDENTITY });
        match self.rides.get_mut(&id) {
            Some(r) => {
                let dt = (time - r.seen).clamp(0.0, 0.25);
                r.seen = time;
                r.dz += (heave - r.dz) * (1.0 - (-dt / HEAVE_EASE).exp());
                r.tilt = r.tilt.slerp(tilt, 1.0 - (-dt / TILT_EASE).exp()).normalize();
                r.pivot = pivot;
                false
            }
            None => {
                // it starts flat and eases into the sea
                self.rides.insert(
                    id,
                    Ride {
                        dz: 0.0,
                        tilt: Quat::IDENTITY,
                        pivot,
                        seen: time,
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
        let leaving: Vec<Uuid> = self.rides.keys().filter(|id| !keep.contains(id)).copied().collect();
        let mut gone = Vec::new();
        for id in leaving {
            let pivot = self.rides.get(&id).map_or(Vec3::ZERO, |r| r.pivot);
            self.follow(id, time, 0.0, Quat::IDENTITY, pivot);
            if let Some(r) = self.rides.get(&id)
                && r.dz.abs() < SETTLED
                && r.tilt.angle_between(Quat::IDENTITY) < SETTLED
            {
                self.rides.remove(&id);
                gone.push(id);
            }
        }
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
/// (its hull's centre, in the world) carries `feet` standing on it.
pub fn deck_shift(pivot: Vec3, heave: f32, tilt: Quat, feet: Vec3) -> Vec3 {
    pivot + Vec3::Z * heave + tilt * (feet - pivot) - feet
}

/// Where a riding root at `position`, turned `rotation`, is drawn: its
/// linkset lifted by `heave` and turned by `tilt` about its hull's centre
/// (`pivot`, in the root's frame), the place the sea was read.
pub fn place(position: Vec3, rotation: Quat, heave: f32, tilt: Quat, pivot: Vec3) -> (Vec3, Quat) {
    let centre = rotation * pivot;
    (position + centre + Vec3::Z * heave - tilt * centre, tilt * rotation)
}

/// The tilt of a hull whose bow (`forward`, horizontal unit, `length` m from
/// stern to bow) sits `pitch_rise` higher than its stern, and whose port
/// side (`side`, `beam` m across) sits `roll_rise` higher than starboard.
pub fn hull_tilt(forward: Vec3, side: Vec3, length: f32, beam: f32, pitch_rise: f32, roll_rise: f32) -> Quat {
    let pitch = pitch_rise.atan2(length.max(0.1));
    let roll = roll_rise.atan2(beam.max(0.1));
    // turning about the side axis by −pitch lifts the bow; about the
    // forward axis by +roll lifts the port side
    Quat::from_axis_angle(side, -pitch) * Quat::from_axis_angle(forward, roll)
}

fn clamp_tilt(q: Quat) -> Quat {
    // (the same turn with w positive: to_axis_angle gives 0 to 2π, and a
    // turn of -0.1 rad as 2π - 0.1 was clamped to +MAX_TILT, the wrong way)
    let q = if q.w < 0.0 { -q } else { q };
    let (axis, angle) = q.to_axis_angle();
    if angle.abs() <= MAX_TILT || !axis.is_finite() {
        return q;
    }
    Quat::from_axis_angle(axis, angle.signum() * MAX_TILT)
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// A linkset whose root sits at its stern turns about its hull's
    /// centre: that centre heaves by the sea's heave alone, wherever the
    /// root is, and the root swings about it.
    #[test]
    fn a_hull_turns_about_its_centre_not_its_root() {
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

    /// The same small turn written with w negative is clamped as itself.
    #[test]
    fn a_tilt_written_the_other_way_round_is_clamped_as_itself() {
        let small = Quat::from_rotation_x(-0.1);
        // (compared by what they do to a vector: angle_between takes the two
        // signs of a turn as one)
        assert!((clamp_tilt(-small) * Vec3::Y - small * Vec3::Y).length() < 1e-4);
        assert!((clamp_tilt(Quat::from_rotation_x(0.9)).to_axis_angle().1 - MAX_TILT).abs() < 1e-4);
    }

    #[test]
    fn a_bow_on_a_crest_points_up_and_a_port_side_rolls_up() {
        let tilt = hull_tilt(Vec3::X, Vec3::Y, 8.0, 3.0, 1.0, 0.0);
        assert!((tilt * Vec3::X).z > 0.1, "bow up: {:?}", tilt * Vec3::X);
        let tilt = hull_tilt(Vec3::X, Vec3::Y, 8.0, 3.0, 0.0, 0.5);
        assert!((tilt * Vec3::Y).z > 0.1, "port up: {:?}", tilt * Vec3::Y);
        // a boat heading north: its bow is +y
        let tilt = hull_tilt(Vec3::Y, -Vec3::X, 8.0, 3.0, 1.0, 0.0);
        assert!((tilt * Vec3::Y).z > 0.1, "north bow up: {:?}", tilt * Vec3::Y);
    }

    #[test]
    fn rides_start_flat_ease_in_and_stay_bounded() {
        let mut rides = Rides::default();
        let id = Uuid::from_u128(7);
        let pivot = Vec3::new(2.0, 0.0, -0.5);
        assert!(rides.follow(id, 0.0, 0.8, Quat::from_rotation_x(0.2), pivot));
        assert_eq!(rides.pose(&id), Some((0.0, Quat::IDENTITY, pivot)));
        for i in 1..120 {
            assert!(!rides.follow(id, i as f32 / 60.0, 0.8, Quat::from_rotation_x(0.2), pivot));
        }
        let (dz, tilt, _) = rides.pose(&id).expect("riding");
        assert!((dz - 0.8).abs() < 0.01, "{dz}");
        assert!((tilt.to_axis_angle().1 - 0.2).abs() < 0.01);
        rides.follow(id, 2.1, 9.0, Quat::from_rotation_x(1.5), pivot);
        for i in 0..240 {
            rides.follow(id, 2.1 + i as f32 / 60.0, 9.0, Quat::from_rotation_x(1.5), pivot);
        }
        let (dz, tilt, _) = rides.pose(&id).expect("riding");
        assert!(dz <= MAX_HEAVE + 1e-4 && tilt.to_axis_angle().1 <= MAX_TILT + 1e-3);
        // leaving the water: it eases back to flat, then stops
        let mut t = 2.1 + 240.0 / 60.0;
        assert!(rides.release(&[], t).is_empty(), "no snap");
        let (dz, _, still) = rides.pose(&id).expect("still easing");
        assert_eq!(still, pivot, "eased out about the same centre");
        assert!(dz > 1.0, "{dz}");
        let mut gone = Vec::new();
        for _ in 0..240 {
            t += 1.0 / 60.0;
            gone = rides.release(&[], t);
            if !gone.is_empty() {
                break;
            }
        }
        assert_eq!(gone, vec![id]);
        assert!(rides.pose(&id).is_none());
    }
}
