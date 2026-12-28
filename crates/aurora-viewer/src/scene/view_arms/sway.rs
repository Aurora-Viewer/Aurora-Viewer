//! The sway of the first-person arms (Aurora's own): they trail a little
//! behind a turn of the view, give against the avatar's movement and bob
//! with its steps. Small, bounded, and gone once all is still, so that the
//! weapon rests where the pose holds it.

use glam::{Quat, Vec3};

/// How long the arms take to make up half of a turn of the view (s).
const TURN_HALF_LIFE: f32 = 0.06;
/// How far behind the view they can be (rad): the sway of a fast turn. The
/// limit bends the lag at every frame, so more frames make it a little
/// smaller: 2.2 degrees at 60 a second, 1.9 at 144, for a turn of 1 rad/s.
const TURN_MOST: f32 = 0.06;
/// How long they take to go half of the way there, and back (s): a flick of
/// the view would otherwise throw them to the limit at once.
const TURN_EASE: f32 = 0.13;
/// The same for a change of the avatar's speed (s).
const MOVE_HALF_LIFE: f32 = 0.2;
/// How far they give against each m/s of movement (m), and at most.
const MOVE_GIVE: f32 = 0.003;
const MOVE_MOST: f32 = 0.015;
/// The bob of a walk, to each side and down (m), and the way walked in one
/// cycle of two steps (m).
const BOB: (f32, f32) = (0.005, 0.004);
const STRIDE: f32 = 1.9;
/// The speed of a walk (m/s), from which the bob is whole.
const WALK: f32 = 3.2;
/// A longer frame starts the sway again from rest (s): a hitch, a teleport.
const LONGEST_FRAME: f32 = 0.25;

/// The state of the sway, from one frame to the next.
#[derive(Default)]
pub(super) struct Sway {
    /// Where the arms are turned to, behind the view. None: at rest.
    turn: Option<Quat>,
    /// The turn the arms show, eased toward it: a rotation vector in the
    /// view's axes.
    shown: Vec3,
    /// The avatar's velocity as the arms feel it, in the view's axes.
    velocity: Vec3,
    /// How much of the bob shows, and where its cycle is (0 to 1).
    bob: f32,
    cycle: f32,
}

/// `value` as it is when small, never past `most`.
fn soft_limit(value: f32, most: f32) -> f32 {
    most * (value / most).tanh()
}

/// The share of the way covered in `dt`, whatever the frame rate.
fn share(dt: f32, half_life: f32) -> f32 {
    1.0 - 2f32.powf(-dt / half_life)
}

impl Sway {
    /// Step by `dt` with the view turned to `turn` (X forward, Z up) and the
    /// avatar moving at `velocity`, on the ground or not. Returns what to add
    /// to the arms in the view's axes: their turn about the eyes, their shift.
    pub fn step(&mut self, turn: Quat, velocity: Vec3, grounded: bool, dt: f32) -> (Quat, Vec3) {
        if !(turn.is_finite() && velocity.is_finite() && (0.0..=LONGEST_FRAME).contains(&dt)) {
            *self = Self::default();
            return (Quat::IDENTITY, Vec3::ZERO);
        }
        // the view's turn, less what the arms made up of it
        let behind = turn.inverse() * self.turn.unwrap_or(turn);
        let behind = if behind.w < 0.0 { -behind } else { behind };
        let (axis, angle) = behind.to_axis_angle();
        let left = Quat::from_axis_angle(axis, soft_limit(angle * (1.0 - share(dt, TURN_HALF_LIFE)), TURN_MOST)).normalize();
        self.turn = Some((turn * left).normalize());
        self.shown += (left.to_scaled_axis() - self.shown) * share(dt, TURN_EASE);

        self.velocity += (turn.inverse() * velocity - self.velocity) * share(dt, MOVE_HALF_LIFE);
        let speed = self.velocity.length();
        let give = -self.velocity.normalize_or_zero() * soft_limit(speed * MOVE_GIVE, MOVE_MOST);

        let walked = velocity.truncate().length();
        let wanted = if grounded { (walked / WALK).min(1.0) } else { 0.0 };
        self.bob += (wanted - self.bob) * share(dt, MOVE_HALF_LIFE);
        self.cycle = (self.cycle + walked * dt / STRIDE).fract();
        let phase = self.cycle * std::f32::consts::TAU;
        // each step dips once, to its own side
        let bob = Vec3::new(0.0, BOB.0 * phase.sin(), BOB.1 * ((2.0 * phase).cos() - 1.0) * 0.5) * self.bob;
        (Quat::from_scaled_axis(self.shown), give + bob)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    #[test]
    fn a_still_avatar_has_no_sway() {
        let mut sway = Sway::default();
        let turn = Quat::from_rotation_z(1.0) * Quat::from_rotation_y(-0.4);
        for _ in 0..10 {
            let (behind, shift) = sway.step(turn, Vec3::ZERO, true, DT);
            assert!(behind.angle_between(Quat::IDENTITY) < 1e-3 && shift.length() < 1e-6);
        }
    }

    #[test]
    fn the_arms_trail_a_turn_a_little_and_come_back() {
        let mut sway = Sway::default();
        let mut turn = Quat::IDENTITY;
        let mut behind = Quat::IDENTITY;
        for _ in 0..60 {
            // a fast turn to the left, 360 degrees a second
            turn = (Quat::from_rotation_z(0.105) * turn).normalize();
            behind = sway.step(turn, Vec3::ZERO, true, DT).0;
            assert!(behind.angle_between(Quat::IDENTITY) <= TURN_MOST + 1e-3);
        }
        assert!((behind * Vec3::X).y < -0.03, "still to the right of a turn to the left");
        for _ in 0..60 {
            behind = sway.step(turn, Vec3::ZERO, true, DT).0;
        }
        assert!(behind.angle_between(Quat::IDENTITY) < 1e-3, "back to rest");
    }

    /// The limit is reached by a turn that lasts, not by its first frames.
    #[test]
    fn a_flick_does_not_throw_the_arms_to_their_limit() {
        let mut sway = Sway::default();
        let mut turn = Quat::IDENTITY;
        let mut after = |frames: usize| {
            let mut behind = Quat::IDENTITY;
            for _ in 0..frames {
                turn = (Quat::from_rotation_z(0.2) * turn).normalize();
                behind = sway.step(turn, Vec3::ZERO, true, DT).0;
            }
            behind.to_scaled_axis().length()
        };
        assert!(after(4) < 0.4 * TURN_MOST, "67 ms into a turn");
        assert!(after(56) > 0.9 * TURN_MOST, "a second into it");
    }

    #[test]
    fn a_walk_bobs_and_a_flight_does_not() {
        let range = |grounded: bool| {
            let mut sway = Sway::default();
            let (mut low, mut high) = (f32::MAX, f32::MIN);
            for frame in 0..240 {
                let (_, shift) = sway.step(Quat::IDENTITY, Vec3::X * WALK, grounded, DT);
                assert!(shift.length() < MOVE_MOST + BOB.0 + BOB.1);
                if frame > 60 {
                    assert!(shift.x < 0.0, "it gives against the movement");
                    low = low.min(shift.z);
                    high = high.max(shift.z);
                }
            }
            high - low
        };
        assert!(range(true) > 0.9 * BOB.1);
        assert!(range(false) < 1e-6);
    }

    #[test]
    fn the_sway_of_a_slow_turn_is_the_same_at_any_frame_rate() {
        let after = |fps: f32| {
            let mut sway = Sway::default();
            let mut angle = Quat::IDENTITY;
            for frame in 0..fps as usize {
                let turn = Quat::from_rotation_z(0.3 * frame as f32 / fps);
                angle = sway.step(turn, Vec3::ZERO, true, 1.0 / fps).0;
            }
            angle.angle_between(Quat::IDENTITY)
        };
        assert!((after(60.0) - after(240.0)).abs() < 0.004, "{} {}", after(60.0), after(240.0));
    }

    #[test]
    fn a_hitch_starts_it_again() {
        let mut sway = Sway::default();
        sway.step(Quat::IDENTITY, Vec3::ZERO, true, DT);
        let (behind, shift) = sway.step(Quat::from_rotation_z(2.0), Vec3::X * 50.0, true, 1.0);
        assert_eq!((behind, shift), (Quat::IDENTITY, Vec3::ZERO));
    }
}
