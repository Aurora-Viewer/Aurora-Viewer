//! Relative motion across a fitted breast. The original springs own the
//! trajectory, rest pose and limits. Track only how far two successive
//! layers trail that motion. They cannot drive the springs or drift at rest.
use super::{
    AxisState, BREAST_IO_M_PER_WEIGHT, BREAST_IO_MAX_WEIGHT, BREAST_LR_M_PER_WEIGHT, BREAST_LR_MAX_WEIGHT, BREAST_UD_M_PER_WEIGHT,
    BREAST_UD_MAX_WEIGHT, Behavior, MotionLag, STEP, soft_limit,
};
use glam::{Mat4, Quat, Vec2, Vec3};

/// Chest response follows the cheek frame in the soft field.
pub(in crate::scene) const SLOT: usize = 11;

#[derive(Clone, Debug, Default)]
pub(super) struct ChestMotion {
    // Two sides of each of the in/out, vertical and lateral modes.
    axes: [MotionLag; 6],
    effects: [f32; 3],
    // Left/right vertical travel of the slow layer relative to its settled pose.
    pitch_lag: MotionLag,
}

#[derive(Default)]
pub(super) struct ChestFrame {
    pub motion: [[f32; 4]; 4],
    /// Tangent of the half pitch angle on each side, positive upwards.
    pub pitch: [f32; 2],
}

impl ChestMotion {
    pub(super) fn configure(&mut self, modes: &[Option<Behavior>; 6], male: bool) {
        // A mode can disappear or be re-enabled between two fixed steps.
        for (i, effect) in self.effects.iter_mut().enumerate() {
            *effect = if male {
                0.0
            } else {
                modes[i].map_or(0.0, |b| b.max_effect.max(0.0))
            };
            if *effect == 0.0 {
                self.axes[2 * i..2 * i + 2].fill(MotionLag::default());
            }
        }
        if self.effects[1] == 0.0 {
            self.pitch_lag = MotionLag::default();
        }
    }

    pub(super) fn step(&mut self, motion: &[AxisState; 9]) {
        let mut advance = Vec2::ZERO;
        for (i, layer) in self.axes.iter_mut().enumerate() {
            let gain = self.effects[i / 2];
            if gain <= 0.0 {
                continue;
            }
            let q = gain.max(1.0);
            let travel = soft_limit(q * motion[i].pos) - soft_limit(q * motion[i].prev);
            let old = layer.current;
            layer.step(travel);
            if i == 2 || i == 3 {
                // The slow layer is driver + x + y. Use its actual travel so
                // even a hard reversal cannot kick the tip twice.
                advance[i - 2] = travel + (layer.current - old).element_sum();
            }
        }
        // Follow the slow layer about a moving rest position. This keeps
        // the end of the arc a little behind the bounce without storing a
        // tilt from a held lean, contact, slider edit or gravity load.
        const TURN_K: f32 = STEP / 0.125;
        let retain = (-TURN_K).exp();
        self.pitch_lag.previous = self.pitch_lag.current;
        self.pitch_lag.current = retain * self.pitch_lag.current + advance * ((1.0 - retain) / TURN_K);
    }

    /// Side axis and inverse radius, fitted midpoint and rounded half
    /// spacing, then two sets of (left YZ, right YZ) in metres. A zero
    /// inverse radius marks an idle frame.
    pub(super) fn frame(&self, rotation: Quat, radii: [f32; 4], pecs: [Mat4; 2], alpha: f32, strength: f32) -> Option<ChestFrame> {
        if strength <= 1e-3 {
            return None;
        }
        let lag = |i: usize| self.axes[i].sample(alpha) * self.effects[i / 2].min(1.0);
        // Take depth and spacing from the posed fitted volumes. The
        // collision probes use a fixed depth bias which can put their
        // centres outside shallow shapes, especially during a reversal.
        let side = rotation * Vec3::Y;
        let radius = (0.5 * (radii[0] + radii[1])).clamp(0.060, 0.095);
        let [left, right] = pecs.map(|m| m.w_axis.truncate());
        let depth = (0.5 * (pecs[0].x_axis.truncate().length() + pecs[1].x_axis.truncate().length())).min(0.10);
        let center = (left + right) * 0.5 + (rotation * Vec3::X) * (0.56 * depth);
        let spacing = 0.5 * (left - right).dot(side) / radius;
        let limit = radius * (0.055 + 0.060 * super::smoothstep(0.012, 0.060, depth));
        let mut frame = [[0.0; 4]; 4];
        frame[0] = side.extend(radius.recip()).to_array();
        frame[1] = center.extend((spacing * spacing + 0.09).sqrt()).to_array();
        // Increase the dynamic arc by 10% in angle space, before packing
        // its half-angle tangent. The fitted rest angle is unchanged.
        let travel_m = self.pitch_lag.sample(alpha) * (-BREAST_UD_M_PER_WEIGHT * BREAST_UD_MAX_WEIGHT);
        // Shallow fits can compress the inner curve to very thin triangles.
        // At 17 mm, keep even opposing rotations under three degrees.
        let reach = 0.24 + 0.76 * super::smoothstep(0.013, 0.057, depth);
        let pitch = travel_m.to_array().map(|travel| {
            let quiet = super::smoothstep(0.00012, 0.00040, travel.abs());
            let base = strength * self.effects[1].min(1.0) * reach * quiet * 0.090 * (3.6 * travel / radius).tanh();
            (1.10 * base.atan()).tan()
        });
        let mut moving = pitch.iter().any(|p| 2.0 * radius * p.abs() > 0.000_01);
        for (i, sign) in [-1.0, 1.0].into_iter().enumerate() {
            let sideways = lag(i) * (sign * BREAST_IO_M_PER_WEIGHT * BREAST_IO_MAX_WEIGHT)
                + lag(i + 4) * (BREAST_LR_M_PER_WEIGHT * BREAST_LR_MAX_WEIGHT);
            let vertical = lag(i + 2) * (-BREAST_UD_M_PER_WEIGHT * BREAST_UD_MAX_WEIGHT);
            // Limit both responses together to keep their relative phase
            // through a hard reversal. Apply the user strength last.
            let energy = sideways.length_squared() + vertical.length_squared();
            let gain = strength / (1.0 + energy / (2.0 * limit * limit)).sqrt();
            moving |= energy * gain * gain > 0.000_01_f32.powi(2);
            for j in 0..2 {
                frame[2 + j][2 * i] = gain * sideways[j];
                frame[2 + j][2 * i + 1] = gain * vertical[j];
            }
        }
        (moving && frame.iter().flatten().chain(&pitch).all(|v| v.is_finite())).then_some(ChestFrame { motion: frame, pitch })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pitch_follows_vertical_travel_on_each_side_and_resets_without_an_impulse() {
        let mut state = ChestMotion::default();
        let mut modes = [None; 6];
        modes[1] = Some(Behavior {
            max_effect: 1.,
            ..Default::default()
        });
        state.configure(&modes, false);
        let mut axes = [AxisState::default(); 9];
        let pitch = |s: &ChestMotion, alpha, gain| {
            s.frame(Quat::IDENTITY, [0.07; 4], [Mat4::IDENTITY; 2], alpha, gain)
                .map_or([0.; 2], |f| f.pitch)
        };
        // A single strong downward step on the left.
        axes[2].pos = 0.85;
        state.step(&axes);
        assert_eq!(pitch(&state, 0., 1.), [0.; 2]);
        let onset = pitch(&state, 1., 1.);
        axes[2].prev = axes[2].pos;
        for _ in 0..11 {
            let previous = pitch(&state, 1., 1.);
            state.step(&axes);
            assert_eq!(pitch(&state, 0., 1.), previous);
        }
        let full = pitch(&state, 1., 1.);
        assert!(full[0] < -0.04 && full[0] >= -0.100 && full[0] < onset[0]);
        assert_eq!(full[1], 0.);
        let travel = state.pitch_lag.current.x * (-BREAST_UD_M_PER_WEIGHT * BREAST_UD_MAX_WEIGHT);
        let base = 0.090 * (3.6 * travel / 0.07).tanh();
        for gain in [0.25, 0.5, 1.] {
            let angle = pitch(&state, 1., gain)[0].atan();
            assert!((angle - 1.10 * (base * gain).atan()).abs() < 1e-6);
        }
        assert_eq!(pitch(&state, 1., 0.), [0.; 2]);
        axes[3].pos = -0.85;
        for _ in 0..10 {
            state.step(&axes);
            axes[3].prev = axes[3].pos;
        }
        let [left, right] = pitch(&state, 1., 1.);
        assert!(left < 0. && right > 0.);
        state.configure(&modes, true);
        state.configure(&modes, false);
        state.step(&axes);
        assert_eq!(pitch(&state, 1., 1.), [0.; 2]);
    }

    #[test]
    fn opposing_pitch_is_limited_by_fitted_depth() {
        let state = ChestMotion {
            effects: [0., 1., 0.],
            pitch_lag: MotionLag {
                current: Vec2::new(2., -2.),
                ..Default::default()
            },
            ..Default::default()
        };
        let angle = |depth| {
            let fitted = Mat4::from_scale(Vec3::new(depth, 0.06, 0.06));
            let [left, right] = state.frame(Quat::IDENTITY, [0.07; 4], [fitted; 2], 1., 1.).unwrap().pitch;
            assert!(left < 0. && right == -left);
            (2. * right.atan()).to_degrees()
        };
        let shallow = angle(0.017);
        let deep = angle(0.060);
        assert!((1.0..3.0).contains(&shallow));
        assert!((11.0..11.4).contains(&deep));
        assert!((shallow..deep).contains(&angle(0.035)));
    }

    #[test]
    fn residuals_are_independent_and_clear_when_disabled_or_released() {
        let mut state = ChestMotion::default();
        let mut axes = [AxisState::default(); 9];
        let mut modes = [None; 6];
        modes[1] = Some(Behavior {
            max_effect: 1.0,
            ..Default::default()
        });
        state.configure(&modes, false);
        let sample = |s: &ChestMotion, gain| s.frame(Quat::IDENTITY, [0.07; 4], [Mat4::IDENTITY; 2], 1.0, gain);
        // Left moves down. The residual goes up and stays local to that side.
        axes[2].pos = 0.2;
        state.step(&axes);
        let full = sample(&state, 1.0).unwrap();
        let half = sample(&state, 0.5).unwrap();
        for i in 2..4 {
            assert!(full.motion[i][1] > 0.0);
            assert_eq!(full.motion[i], [0.0, 2.0 * half.motion[i][1], 0.0, 0.0]);
        }
        assert!(sample(&state, 0.0).is_none());
        // Holding the same non-zero position must recover the fitted shape.
        axes[2].prev = axes[2].pos;
        for _ in 0..72 {
            state.step(&axes);
        }
        assert!(sample(&state, 1.0).is_none());
        axes[3].pos = -0.3;
        state.step(&axes);
        assert!(sample(&state, 1.0).unwrap().motion[2][3] < 0.0);
        for (input, male) in [([None; 6], false), ([Some(Behavior::default()); 6], false), (modes, true)] {
            state.configure(&input, male);
            state.configure(&modes, false);
            assert!(sample(&state, 1.0).is_none());
            state.step(&axes);
        }
    }
}
