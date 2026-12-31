//! Differential movement of the abdomen and the two gluteal regions.
//! Read the existing drivers in skin-space metres. Each region stores two
//! translational delays per axis. There is no angular degree of freedom here.
use super::{AxisState, BELLY_SWAY_Y_MAX_M, BUTT_M_PER_WEIGHT, Behavior, MotionLag, soft_limit};
use glam::{Quat, Vec3};

pub(in crate::scene) const SLOT: usize = super::chest_motion::SLOT + 1;
const _: () = assert!(SLOT + 1 == super::super::anim::AVATAR_SOFT_MATRICES);

#[derive(Clone, Debug, Default)]
pub(super) struct LowerMotion {
    belly: [MotionLag; 2],
    cheeks: [[MotionLag; 2]; 2],
    // Belly, butt left/right, butt up/down. Preserve the two wearable axes.
    effects: [f32; 3],
}

fn travel(axis: AxisState, gain: f32) -> f32 {
    soft_limit(gain * axis.pos) - soft_limit(gain * axis.prev)
}

impl LowerMotion {
    pub(super) fn configure(&mut self, modes: &[Option<Behavior>; 6]) {
        self.effects = [5, 4, 3].map(|i| modes[i].map_or(0., |m| m.max_effect.max(0.)));
        // A wearable can change between fixed steps. Never play back a
        // disabled axis when the next wearable enables it again.
        if self.effects[0] == 0. {
            self.belly = Default::default();
        }
        for i in 0..2 {
            if self.effects[1 + i] == 0. {
                for cheek in &mut self.cheeks {
                    cheek[i] = MotionLag::default();
                }
            }
        }
    }

    pub(super) fn step(&mut self, axes: &[AxisState; 9], squish: &[AxisState; 5], cheeks: &[[AxisState; 2]; 2]) {
        let belly = self.effects[0];
        if belly > 0. {
            self.belly[0].step(BELLY_SWAY_Y_MAX_M * travel(squish[3], 1.));
            self.belly[1].step(0.050 * travel(axes[8], belly.max(1.)));
        }
        for (i, drive) in [axes[7], axes[6]].into_iter().enumerate() {
            let effect = self.effects[i + 1].min(3.);
            if effect == 0. {
                continue;
            }
            // The fitted BUTT bone compensates for tiny skin weights. Use
            // the physical displacement used by the contact geometry here.
            // Factor the common effect / 3 out until render interpolation.
            let shared = BUTT_M_PER_WEIGHT * 1.35 * travel(drive, 0.95 + 0.40 * effect);
            for (lag, local) in self.cheeks.iter_mut().zip(cheeks) {
                lag[i].step(shared + 2. * 0.016 * travel(local[i], 1.));
            }
        }
    }

    /// Torso up and active flag, both belly delays, then each delay for
    /// the left/right cheek pair. All offsets are in local (side, up) metres.
    pub(super) fn frame(&self, torso: Quat, alpha: f32, belly: f32, butt: f32) -> Option<[[f32; 4]; 4]> {
        let sample = |axes: &[MotionLag; 2], gains: [f32; 2], strength: f32, limit: f32| {
            let side = axes[0].sample(alpha) * gains[0];
            let up = axes[1].sample(alpha) * gains[1];
            // Limit each region separately so a hard landing on one foot
            // cannot suppress movement on the opposite side.
            let energy = side.length_squared() + up.length_squared();
            let gain = strength / (1. + energy / (2. * limit * limit)).sqrt();
            if energy * gain * gain <= 0.000_01_f32.powi(2) {
                return [0.; 4];
            }
            [gain * side.x, gain * up.x, gain * side.y, gain * up.y]
        };
        let abdomen = sample(&self.belly, [self.effects[0].min(1.); 2], belly, 0.006);
        let gains = [self.effects[1], self.effects[2]].map(|v| (v / 3.).min(1.));
        let [left, right] = self.cheeks.each_ref().map(|c| sample(c, gains, butt, 0.008));
        if [abdomen, left, right] == [[0.; 4]; 3] {
            return None;
        }
        let frame = [
            (torso * Vec3::Z).extend(1.).to_array(),
            abdomen,
            [left[0], left[1], right[0], right[1]],
            [left[2], left[3], right[2], right[3]],
        ];
        frame.iter().flatten().all(|v| v.is_finite()).then_some(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled() -> [Option<Behavior>; 6] {
        [Some(Behavior {
            max_effect: 1.5,
            ..Default::default()
        }); 6]
    }

    #[test]
    fn a_single_step_has_two_delays_without_cross_talk_or_a_held_offset() {
        let mut state = LowerMotion::default();
        state.configure(&enabled());
        let mut cheeks = [[AxisState::default(); 2]; 2];
        let step = |s: &mut LowerMotion, c: &_| s.step(&Default::default(), &Default::default(), c);
        cheeks[0][1].pos = 0.7;
        step(&mut state, &cheeks);
        let frame = |s: &LowerMotion, a, k| s.frame(Quat::IDENTITY, a, 1., k);
        assert!(frame(&state, 0., 1.).is_none());
        let start = frame(&state, 1., 1.).unwrap();
        assert!(start[2][1] < start[3][1] && start[3][1] < 0.);
        assert_eq!(start[1], [0.; 4]);
        for pair in &start[2..] {
            assert_eq!([pair[0], pair[2], pair[3]], [0.; 3]);
        }
        assert_eq!(frame(&state, 1., 0.5).unwrap()[2][1], start[2][1] * 0.5);
        assert!(frame(&state, 1., 0.).is_none());
        cheeks[0][1].prev = cheeks[0][1].pos;
        step(&mut state, &cheeks);
        assert_eq!(frame(&state, 0., 1.).unwrap(), start);
        let later = frame(&state, 1., 1.).unwrap();
        assert!(later[3][1] < start[3][1]);
        for _ in 0..120 {
            step(&mut state, &cheeks);
        }
        assert!(frame(&state, 1., 1.).is_none());
    }

    #[test]
    fn wearable_axes_and_viewer_strength_gate_separate_regions() {
        let mut state = LowerMotion::default();
        let mut modes = enabled();
        state.configure(&modes);
        let mut axes = [AxisState::default(); 9];
        axes[6].pos = 1.;
        axes[7].pos = -0.25;
        axes[8].pos = -1.;
        state.step(&axes, &Default::default(), &Default::default());
        let both = state.frame(Quat::IDENTITY, 1., 1., 1.).unwrap();
        assert!(both[1][1] > 0. && both[1][3] > 0.);
        assert!(both[2][0] > 0. && both[2][1] < 0.);
        for row in &both[2..] {
            assert_eq!(row[..2], row[2..]);
        }
        let belly = state.frame(Quat::IDENTITY, 1., 0.5, 0.).unwrap();
        assert_eq!(belly[1], both[1].map(|x| x * 0.5));
        assert_eq!(belly[2..], [[0.; 4]; 2]);
        assert!(state.frame(Quat::IDENTITY, 1., 0., 0.).is_none());
        modes[3] = None;
        modes[5] = None;
        state.configure(&modes);
        state.configure(&enabled());
        let side = state.frame(Quat::IDENTITY, 1., 1., 1.).unwrap();
        assert_eq!(side[1], [0.; 4]);
        assert!(side[2][0] > 0.);
        assert_eq!([side[2][1], side[3][1]], [0.; 2]);
        state.configure(&[None; 6]);
        assert!(state.frame(Quat::IDENTITY, 1., 1., 1.).is_none());
    }
}
