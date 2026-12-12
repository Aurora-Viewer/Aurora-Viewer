//! Small secondary motions for named, worn jewelry. Each active wearer
//! drives at most five sites from the final displayed skeleton. No collision
//! mesh, changes to the skeleton or per-vertex CPU work are needed.

use super::anim::{AVATAR_JEWELRY, Rig};
use super::animesh::JointBounds;
use crate::world::objects::JewelryKind;
use aurora_assets::SkinInfo;
use glam::{Mat4, Quat, Vec3};
use std::time::Instant;

type Matrix = [[f32; 4]; 4];

/// Upper bits of the accessory tag. A rigged object's attachment point
/// is arbitrary, so only trust joints that actually have vertex weights.
pub(super) fn draw_tag(kind: JewelryKind, point: u8, skin: Option<&SkinInfo>, bounds: &[JointBounds]) -> u32 {
    const LEFT: u32 = 16;
    const RIGHT: u32 = 32;
    let side = if kind != JewelryKind::Bracelet {
        0
    } else if let Some(skin) = skin {
        let mut sides = 0;
        for b in bounds {
            let Some(name) = skin.joint_names.get(b.joint as usize) else {
                continue;
            };
            sides |= match name.as_str() {
                "mWristLeft" | "mElbowLeft" | "L_HAND" | "L_LOWER_ARM" | "Left Hand" | "L Forearm" => LEFT,
                "mWristRight" | "mElbowRight" | "R_HAND" | "R_LOWER_ARM" | "Right Hand" | "R Forearm" => RIGHT,
                _ => 0,
            };
        }
        if sides == (LEFT | RIGHT) { 0 } else { sides }
    } else {
        match point {
            5 | 21 | 41 => LEFT,
            6 | 19 | 42 => RIGHT,
            _ => 0,
        }
    };
    kind as u32 | side
}

#[derive(Default)]
struct Spring {
    value: Vec3,
    velocity: Vec3,
}

impl Spring {
    /// Exact underdamped response for a constant target over this sample.
    /// omega is in rad/s. No substep count changes on a slow frame.
    fn step(&mut self, target: Vec3, omega: f32, damping: f32, dt: f32) -> Vec3 {
        let decay = omega * damping;
        let frequency = (omega * omega - decay * decay).sqrt();
        let (sin, cos) = (frequency * dt).sin_cos();
        let s = sin / frequency;
        let e = (-decay * dt).exp();
        let x = self.value - target;
        let v = self.velocity;
        self.value = target + (x * (cos + decay * s) + v * s) * e;
        self.velocity = (v * (cos - decay * s) - x * (omega * omega * s)) * e;
        self.value
    }
}

#[derive(Default)]
struct Site {
    driver: Option<Vec3>,
    velocity: Vec3,
    primary: Spring,
    secondary: Spring,
}

impl Site {
    /// Measure a point just off the pivot so turns also supply inertia.
    /// Filter velocity before differentiation. Never turn a teleport,
    /// a skipped pose or a newly attached item into an impact.
    fn acceleration(&mut self, driver: Vec3, dt: f32) -> Vec3 {
        if let Some(old) = self.driver
            && (0.0001..=0.18).contains(&dt)
            && driver.distance_squared(old) < 0.36
        {
            let v = (driver - old) / dt;
            let dv = (v - self.velocity) * (1.0 - (-dt * 23.0).exp());
            self.velocity += dv;
            self.driver = Some(driver);
            return (dv / dt).clamp_length_max(30.0);
        }
        *self = Self {
            driver: Some(driver),
            ..Self::default()
        };
        Vec3::ZERO
    }
}

fn vector(v: Vec3) -> [f32; 4] {
    v.extend(0.0).to_array()
}

fn rotation(axis_angle: Vec3) -> [f32; 4] {
    Quat::from_scaled_axis(axis_angle).to_array()
}

fn frame(pivot: Vec3, axis: Vec3, a: [f32; 4], b: [f32; 4]) -> Matrix {
    [pivot.extend(aurora_render::AVATAR_JEWELRY_MARK).to_array(), vector(axis), a, b]
}

fn earring(site: &mut Site, pivot: Vec3, down: Vec3, gain: f32, dt: f32) -> Matrix {
    let acc = site.acceleration(pivot + down * 0.065, dt);
    // The lever wants to align with apparent gravity. Two pendulum
    // lengths give the bottom a longer period without an artificial delay.
    let tilt = down.cross(-Vec3::Z - acc / 9.81).clamp_length_max(1.0);
    let short = site.primary.step(tilt * 0.36, 16.0, 0.40, dt);
    let long = site.secondary.step(tilt * 0.53, 10.6, 0.36, dt);
    frame(
        pivot,
        down,
        rotation(short.clamp_length_max(0.40) * gain),
        rotation(long.clamp_length_max(0.60) * gain),
    )
}

fn necklace(site: &mut Site, pivot: Vec3, down: Vec3, forward: Vec3, gain: f32, dt: f32) -> Matrix {
    let acc = site.acceleration(pivot + down * 0.13 + forward * 0.09, dt);
    let side = forward.cross(down).normalize_or_zero();
    // Stay tangent to the chest. The only normal component is a tiny
    // outward lift, so inertia cannot drive a fitted chain into the body.
    let target = Vec3::new(-acc.dot(side), -acc.dot(down), -acc.dot(forward)) * 0.0010;
    let lag = site.primary.step(target.clamp_length_max(0.010), 16.5, 0.58, dt);
    let slide = side * lag.x.clamp(-0.008, 0.008) + down * lag.y.clamp(-0.003, 0.003) + forward * (lag.z.max(0.0) * 0.3).min(0.0025);
    frame(pivot, down, vector(slide * gain), [0.0; 4])
}

fn bracelet(site: &mut Site, pivot: Vec3, axis: Vec3, radial: Vec3, gain: f32, dt: f32) -> Matrix {
    let acc = site.acceleration(pivot + radial * 0.034, dt);
    let along = -acc.dot(axis) * 0.00055 - axis.z * 0.0016;
    let twist = -acc.dot(axis.cross(radial)) * 0.006;
    let lag = site
        .primary
        .step(Vec3::new(along.clamp(-0.006, 0.006), twist.clamp(-0.10, 0.10), 0.0), 33.0, 0.43, dt);
    let slide = axis * (lag.x.clamp(-0.007, 0.007) * gain);
    let spin = axis * (lag.y.clamp(-0.12, 0.12) * gain);
    frame(pivot, axis, vector(slide), rotation(spin))
}

#[derive(Default)]
pub(super) struct Motion {
    at: Option<Instant>,
    sites: [Site; 5],
}

pub(super) fn clear(palette: &mut [Matrix]) {
    for m in &mut palette[AVATAR_JEWELRY..] {
        m[0][3] = 0.0;
    }
}

impl Motion {
    pub(super) fn write(&mut self, rig: &Rig, model: Mat4, palette: &mut [Matrix], gain: [f32; 3], now: Instant) {
        let dt = self
            .at
            .replace(now)
            .map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f32());
        let (bones, output) = palette.split_at_mut(AVATAR_JEWELRY);
        let joint = |name: &str| {
            let m = model * Mat4::from_cols_array_2d(bones.get(*rig.names.get(name)?)?);
            m.is_finite().then_some(m)
        };
        for (i, (site, out)) in self.sites.iter_mut().zip(output).enumerate() {
            let motion = (|| {
                if i < 2 && gain[0] > 0.0 {
                    let head = joint("mHead")?;
                    let down = -head.z_axis.truncate().try_normalize()?;
                    // Standard Left Ear / Right Ear attachment positions from
                    // avatar_lad.xml, transformed with the animated head.
                    let ear = if i == 0 { "Left Ear" } else { "Right Ear" };
                    let y = if i == 0 { 0.080 } else { -0.080 };
                    let pivot = joint(ear).map_or_else(|| head.transform_point3(Vec3::new(0.015, y, 0.017)), |m| m.w_axis.truncate());
                    return Some(earring(site, pivot, down, gain[0], dt));
                }
                if i == 2 && gain[1] > 0.0 {
                    let chest = joint("mChest")?;
                    let down = -chest.z_axis.truncate().try_normalize()?;
                    let forward = chest.x_axis.truncate().try_normalize()?;
                    return Some(necklace(site, joint("mNeck")?.w_axis.truncate(), down, forward, gain[1], dt));
                }
                if i > 2 && gain[2] > 0.0 {
                    let wrist = joint(if i == 3 { "mWristLeft" } else { "mWristRight" })?;
                    let elbow = joint(if i == 3 { "mElbowLeft" } else { "mElbowRight" })?;
                    let pivot = wrist.w_axis.truncate();
                    let axis = (pivot - elbow.w_axis.truncate()).try_normalize()?;
                    let radial = wrist.x_axis.truncate().try_normalize()?;
                    return Some(bracelet(site, pivot, axis, radial, gain[2], dt));
                }
                None
            })();
            if let Some(matrix) = motion {
                *out = matrix;
            } else {
                out[0][3] = 0.0;
                *site = Site::default();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::objects::JewelryKind::*;

    #[test]
    fn jewelry_names_are_specific_and_case_insensitive() {
        for (name, kind) in [
            ("(Maker) Ivy EarRings - rigged", Earrings),
            ("Pearl_Ear-ring.L", Earrings),
            ("NECKLACE / petite", Necklace),
            ("Silver Pendant", Necklace),
            ("Bangles [Left]", Bracelet),
            ("Bracelet(s) v2.1", Bracelet),
            ("Wrist Cuff", Bracelet),
            ("earring HUD", None),
            ("earringstand", None),
            ("ears - animated", None),
            ("face piercing", None),
            ("arm cuffs", None),
            ("necklace + earrings", None),
            ("mesh hair", None),
        ] {
            assert_eq!(JewelryKind::from_name(name), kind, "{name}");
        }
    }

    #[test]
    fn bracelet_tags_follow_weighted_joints_or_the_unrigged_wrist() {
        let skin = SkinInfo {
            joint_names: vec!["mWristRight".into(), "mElbowLeft".into()],
            ..Default::default()
        };
        let bounds = [0, 1].map(|joint| JointBounds {
            joint,
            min: Vec3::ZERO,
            max: Vec3::ONE,
        });
        let tag = |point, skin: Option<&SkinInfo>, b: &[JointBounds]| draw_tag(Bracelet, point, skin, b);
        assert_eq!(tag(5, Option::None, &[]), 4 | 16);
        assert_eq!(tag(21, Option::None, &[]), 4 | 16);
        assert_eq!(tag(19, Option::None, &[]), 4 | 32);
        assert_eq!(tag(5, Some(&skin), &bounds[..1]), 4 | 32);
        assert_eq!(tag(6, Some(&skin), &bounds[1..]), 4 | 16);
        assert_eq!(tag(5, Some(&skin), &bounds), 4);
        assert_eq!(draw_tag(None, 5, Some(&skin), &bounds), 0);
    }

    #[test]
    fn earrings_respond_to_tilt_with_two_periods_and_settle_at_any_frame_rate() {
        let at = |hz: u32, frames: u32| {
            let mut site = Site::default();
            let down = Vec3::new(0.6, 0.0, -0.8);
            let dt = 1.0 / hz as f32;
            let mut m = [[0.0; 4]; 4];
            for _ in 0..frames {
                m = earring(&mut site, Vec3::ZERO, down, 1.0, dt);
            }
            (m[2][1], m[3][1])
        };
        let (short, long) = at(30, 2);
        assert!(short > long && long > 0.0);
        let fast = at(120, 8);
        assert!((short - fast.0).abs() < 1e-5 && (long - fast.1).abs() < 1e-5);
        let (short, long) = at(60, 240);
        assert!(long > short && long < 0.30);
    }

    #[test]
    fn jewelry_impulses_are_bounded_and_decay_without_teleport_kicks() {
        let (mut ear, mut neck, mut ring) = (Site::default(), Site::default(), Site::default());
        let mut peak = [0.0f32; 3];
        let dt = 1.0 / 60.0;
        for i in 0..240 {
            let p = if i < 4 { Vec3::ZERO } else { Vec3::new(0.015, 0.025, 0.01) };
            let e = earring(&mut ear, p, -Vec3::Z, 1.0, dt);
            let n = necklace(&mut neck, p, -Vec3::Z, Vec3::X, 1.0, dt);
            let b = bracelet(&mut ring, p, Vec3::Y, Vec3::X, 1.0, dt);
            let lengths = [e[3], n[2], b[2]].map(|v| Vec3::new(v[0], v[1], v[2]).length());
            assert!(lengths[0] <= 0.30 && lengths[1] < 0.009 && lengths[2] < 0.0071);
            assert!(n[2][0] >= 0.0 && b[2][0] == 0.0 && b[2][2] == 0.0);
            for j in 0..3 {
                peak[j] = peak[j].max(lengths[j]);
                if i == 239 {
                    assert!(lengths[j] < 1e-5);
                }
            }
        }
        assert!(peak[0] > 0.02 && peak[1] > 0.001 && peak[2] > 0.001, "{peak:?}");
        let reset = earring(&mut ear, Vec3::splat(200.0), -Vec3::Z, 1.0, dt);
        assert_eq!(reset[3], Quat::IDENTITY.to_array());
    }
}
