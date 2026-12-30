//! The bokeh lights (`Kind::Bokeh`): a studio light that is a cloud of small
//! glowing points behind the subject, which the photo's lens turns into discs
//! (aurora-render bokeh.rs). It lights nothing: the points are only seen
//! (`scene::bokeh_lights`).
//!
//! Aurora's own: neither the Second Life viewer, Firestorm nor Alchemy has one.
//! A photographer hangs a string of lamps behind the subject.

use super::{PlacedLight, Space, tint_linear};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

/// How many points.
pub const COUNT: RangeInclusive<u16> = 5..=150;
/// The cloud from side to side (m).
pub const SPREAD: RangeInclusive<f32> = 1.0..=30.0;
/// A point from edge to edge (m).
pub const POINT: RangeInclusive<f32> = 0.01..=0.2;
/// How far the points' colours go to either side of the light's own: 0, they are
/// all of it, 1, of every colour.
pub const MIX: RangeInclusive<f32> = 0.0..=1.0;
/// From the subject to a cloud that is put behind it (m): far enough for its
/// points to be well out of focus.
pub(super) const BEHIND: f32 = 6.0;
/// The cloud's height and its depth, for its width of 1: wide as a photo, and
/// deep enough for its discs not to be all of one size.
const SHAPE: Vec3 = Vec3::new(1.0, 0.45, 0.6);
/// The dimmest point, for the brightest of 1: lamps of a street are not alike.
const DIMMEST: f32 = 0.45;
/// How bright a point of a light of brightness 1 is, white being 1. A new light,
/// of half of it, is a little over white: its disc has its colour, which a much
/// brighter one loses, as a lamp does in a photo.
const GLOW: f32 = 2.4;
/// How vivid the colours of a full mix are.
const VIVID: f32 = 0.92;

/// What a cloud is like, beside the brightness and the colour of its light.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cloud {
    pub count: u16,
    pub spread: f32,
    pub point: f32,
    pub mix: f32,
}

impl Default for Cloud {
    fn default() -> Self {
        Self {
            count: 50,
            spread: 10.0,
            point: 0.05,
            mix: 0.3,
        }
    }
}

impl Cloud {
    /// Values read from a file, in their ranges.
    pub(super) fn mend(&mut self) {
        let fresh = Self::default();
        let within = |v: f32, range: RangeInclusive<f32>, or: f32| {
            if v.is_finite() { v.clamp(*range.start(), *range.end()) } else { or }
        };
        self.count = self.count.clamp(*COUNT.start(), *COUNT.end());
        self.spread = within(self.spread, SPREAD, fresh.spread);
        self.point = within(self.point, POINT, fresh.point);
        self.mix = within(self.mix, MIX, fresh.mix);
    }
}

/// A point of the frame, in render space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glow {
    /// Which one it is: its light, and its number in the cloud.
    pub which: (u64, u32),
    pub at: Vec3,
    pub radius: f32,
    /// Linear light; over 1, brighter than white.
    pub color: Vec3,
}

/// A number of 0 to 1 of its own for each `n` of a `seed` (SplitMix64).
fn chance(seed: u64, n: u32) -> f32 {
    let mut z = seed.wrapping_add(u64::from(n).wrapping_add(1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
}

/// Where the point `i` of a cloud is in it: across, away from the subject and
/// up, from -1 to 1. Always the same one, however many there are: a point added
/// moves no other. They spread evenly (Roberts's sequence in three dimensions, of
/// the plastic number's kind), each a little off its place: left to chance
/// alone they come in heaps with holes between, and on their places in rows.
fn place(seed: u64, i: u32) -> Vec3 {
    const STEPS: [f64; 3] = [0.819_172_513_396_164_4, 0.671_043_606_703_789_2, 0.549_700_477_901_960_5];
    const OFF: f32 = 0.12;
    let [turn, out, deep] = std::array::from_fn(|axis| {
        let axis_u = axis as u32;
        let even = (f64::from(chance(seed, axis_u)) + f64::from(i + 1) * STEPS[axis]).fract() as f32;
        (even + OFF * (chance(seed, 8 * i + 8 + axis_u) - 0.5)).rem_euclid(1.0)
    });
    let (sin, cos) = (turn * std::f32::consts::TAU).sin_cos();
    let out = out.sqrt();
    Vec3::new(out * cos, 2.0 * deep - 1.0, out * sin)
}

/// The colour of a point of a light of `color` (linear): with `mix`, one beside it
/// on the wheel of colours, as far as that goes and as vivid. Not on the way
/// straight to another colour, which passes by white: a warm light's points are
/// from red to gold before they are blue.
fn tinted(color: Vec3, seed: u64, i: u32, mix: f32) -> Vec3 {
    let most = color.max_element();
    if mix <= 0.0 || most <= 0.0 {
        return color;
    }
    // (by the eye, not by the light: a gamma both ways, the same at no mix)
    let seen = (color / most).powf(1.0 / 2.2);
    let least = seen.min_element();
    let hue = if least >= 1.0 {
        0.0
    } else {
        let [r, g, b] = ((seen - least) / (1.0 - least)).to_array();
        if r >= 1.0 {
            g - b
        } else if g >= 1.0 {
            2.0 + b - r
        } else {
            4.0 + r - g
        }
    };
    // (the golden ratio: few points have colours far apart too)
    let aside = (f64::from(chance(seed, 3)) + f64::from(i) * 0.618_033_988_749_894_9).fract() as f32;
    let hue = hue + (aside - 0.5) * 6.0 * mix;
    let own = 1.0 - least;
    let vivid = own + (VIVID - own).max(0.0) * mix;
    let pure = Vec3::new(0.0, 4.0, 2.0).map(|shift| ((hue + shift).rem_euclid(6.0) - 3.0).abs() - 1.0);
    let seen = Vec3::ONE - (Vec3::ONE - pure.clamp(Vec3::ZERO, Vec3::ONE)) * vivid;
    seen.powf(2.2) * most
}

impl PlacedLight {
    /// Put a cloud behind its subject, seen from the camera (`eye`), `distance`
    /// metres from it. Not under it when the camera looks down: it would be in
    /// the ground.
    pub fn move_behind(&mut self, eye: [f64; 3], distance: f32) {
        let mut way = glam::DVec3::from(self.target) - glam::DVec3::from(eye);
        way.z = way.z.max(0.0);
        self.place(way, f64::from(distance));
    }

    /// Bring a cloud behind `subject`, as far from it as it is from its own.
    pub fn bring_behind(&mut self, subject: [f64; 3], eye: [f64; 3]) {
        let distance = self.orbit(eye).distance;
        self.aim_at(subject);
        self.move_behind(eye, distance);
    }

    /// The points of the frame of a cloud that shines, its places in `space`.
    /// Its width is across the way to its subject, and it stands upright.
    pub(super) fn glows(&self, space: &Space, out: &mut Vec<Glow>) {
        if self.kind != super::Kind::Bokeh || !self.shines() {
            return;
        }
        let (at, subject) = (space.render(self.position), space.render(self.target));
        let away = (at - subject).with_z(0.0).try_normalize().unwrap_or(Vec3::X);
        let turn = Quat::from_rotation_z(away.y.atan2(away.x) - std::f32::consts::FRAC_PI_2);
        let half = SHAPE * self.cloud.spread * 0.5;
        let color = tint_linear(self.tint);
        let seed = self.id.as_u64_pair().0 ^ self.id.as_u64_pair().1;
        out.extend((0..u32::from(self.cloud.count)).map(|i| {
            let bright = DIMMEST + (1.0 - DIMMEST) * chance(seed, 8 * i + 12);
            Glow {
                which: (seed, i),
                at: at + turn * (place(seed, i) * half),
                radius: self.cloud.point * 0.5,
                color: tinted(color, seed, i, self.cloud.mix) * (self.strength() * GLOW * bright),
            }
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::placed_lights::{Kind, MAX, Orbit, PlacedLights, Stage, Stays, Tint};
    use uuid::Uuid;

    const SUBJECT: [f64; 3] = [256_128.0, 256_128.0, 25.0];
    /// 4 m west of the subject.
    const EYE: [f64; 3] = [256_124.0, 256_128.0, 25.0];
    const STAGE: Stage = Stage {
        origin: (256_000, 256_000),
        avatar: (Vec3::new(128.0, 128.0, 24.0), Quat::IDENTITY),
        podium: None,
        near: Vec3::new(124.0, 128.0, 25.0),
        range: 128.0,
    };

    /// A cloud 6 m behind the subject, seen from the camera.
    fn cloud() -> PlacedLight {
        let mut light = PlacedLight {
            id: Uuid::from_u128(0xB0_4E11),
            position: EYE,
            target: SUBJECT,
            ..Default::default()
        };
        light.become_kind(Kind::Bokeh, EYE);
        light
    }

    fn glows(light: PlacedLight) -> Vec<Glow> {
        let lights = PlacedLights {
            lights: vec![light],
            ..Default::default()
        };
        lights.glows(&STAGE, false)
    }

    fn with(cloud_like: Cloud) -> PlacedLight {
        PlacedLight {
            cloud: cloud_like,
            ..cloud()
        }
    }

    /// The light one has at hand becomes a cloud where a cloud belongs, and
    /// comparing the types loses neither place.
    #[test]
    fn a_light_goes_behind_the_subject_as_it_becomes_a_cloud_and_back() {
        let near = |a: [f64; 3], b: [f64; 3]| glam::DVec3::from(a).distance(b.into()) < 1e-3;
        let mut light = cloud();
        assert!(near(light.position, [256_134.0, 256_128.0, 25.0]), "{:?}", light.position);
        light.move_to([256_133.0, 256_130.0, 27.0]);
        let moved = light.position;
        light.become_kind(Kind::Spot, EYE);
        assert!(near(light.position, EYE), "{:?}", light.position);
        light.become_kind(Kind::Softbox, EYE);
        assert!(near(light.position, EYE), "between two that light the subject nothing moves");
        light.become_kind(Kind::Bokeh, EYE);
        assert!(near(light.position, moved), "{:?}", light.position);
        light.become_kind(Kind::Bokeh, EYE);
        assert!(near(light.position, moved));
        // kept as a cloud and read again, it has no other place: the camera's
        light.other_place = None;
        light.become_kind(Kind::Bulb, EYE);
        assert!(near(light.position, [256_124.4, 256_128.0, 25.0]), "{:?}", light.position);
    }

    /// Never in the ground when the camera looks down, higher when it looks up.
    #[test]
    fn behind_the_subject_is_never_under_it() {
        for (height, up) in [(4.0, false), (30.0, false), (-1.5, true)] {
            let eye = [EYE[0], EYE[1], EYE[2] + height];
            let mut light = cloud();
            light.move_behind(eye, 6.0);
            let above = light.position[2] - SUBJECT[2];
            assert!(if up { above > 1.0 } else { above.abs() < 1e-6 }, "{height}: {above}");
            assert!(light.position[0] > SUBJECT[0] + 5.0);
        }
        // straight above it: any side, as far
        let mut light = cloud();
        light.move_behind([SUBJECT[0], SUBJECT[1], 45.0], 6.0);
        assert!((light.orbit(EYE).distance - 6.0).abs() < 1e-3);
        // brought back from the side, it keeps the distance chosen, behind
        // another subject too
        for distance in [11.0, 0.5] {
            light.set_orbit(
                Orbit {
                    around: 70.0,
                    height: 10.0,
                    distance,
                },
                EYE,
            );
            for subject in [SUBJECT, [SUBJECT[0] + 9.0, SUBJECT[1] - 4.0, SUBJECT[2]]] {
                light.bring_behind(subject, EYE);
                let o = light.orbit(EYE);
                assert!(light.target == subject && (o.around.abs() - 180.0).abs() < 0.1, "{o:?}");
                assert!((o.distance - distance).abs() < 1e-3, "{o:?}");
            }
            light.aim_at(SUBJECT);
        }
    }

    /// The slider of their number adds points and takes them away; it does not
    /// deal them again.
    #[test]
    fn a_point_added_moves_no_other() {
        let some = |count| glows(with(Cloud { count, ..Cloud::default() }));
        let (few, many) = (some(12), some(90));
        assert_eq!((few.len(), many.len()), (12, 90));
        assert_eq!(few, many[..12]);
        // another light has them elsewhere
        let other = PlacedLight {
            id: Uuid::from_u128(5),
            ..cloud()
        };
        assert_ne!(glows(other)[0], few[0]);
    }

    /// As wide as asked across the view, less deep and less high; with neither
    /// heaps nor holes in it.
    #[test]
    fn the_points_fill_a_slab_that_faces_the_subject() {
        for id in 0..20 {
            for around in [180.0, 60.0] {
                let mut light = with(Cloud {
                    count: 60,
                    spread: 10.0,
                    ..Cloud::default()
                });
                light.id = Uuid::from_u128(id);
                let orbit = Orbit {
                    around,
                    height: 0.0,
                    distance: 8.0,
                };
                light.set_orbit(orbit, EYE);
                let space = STAGE.space(Stays::Place).unwrap();
                let (middle, subject) = (space.render(light.position), space.render(light.target));
                let away = (middle - subject).normalize();
                let across = away.cross(Vec3::Z);
                let points: Vec<Vec3> = glows(light)
                    .iter()
                    .map(|g| g.at - middle)
                    .map(|v| Vec3::new(v.dot(across), v.dot(away), v.z))
                    .collect();
                let most = points.iter().fold(Vec3::ZERO, |most, v| most.max(v.abs()));
                assert!(most.x <= 5.0 && most.y <= 5.0 * SHAPE.y && most.z <= 5.0 * SHAPE.z, "{most}");
                assert!(most.x > 4.2 && most.y > 1.8 && most.z > 2.4, "{most}");
                // each quarter of the picture has its share of the sixty
                for (x, z) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
                    let there = points.iter().filter(|v| v.x * x > 0.0 && v.z * z > 0.0).count();
                    assert!((9..=22).contains(&there), "{id}: {there}");
                }
            }
        }
    }

    /// One colour, or each point its own, around the light's: never brighter
    /// than its own, and black stays black.
    #[test]
    fn the_mix_goes_from_one_colour_to_all_of_them() {
        let warm = PlacedLight {
            tint: Tint::Kelvin(3000.0),
            brightness: 1.0,
            ..cloud()
        };
        let own = tint_linear(warm.tint);
        let hues = |mix: f32| -> Vec<Vec3> {
            let light = PlacedLight {
                cloud: Cloud { mix, ..Cloud::default() },
                ..warm
            };
            glows(light).iter().map(|g| g.color / g.color.max_element()).collect()
        };
        assert!(hues(0.0).iter().all(|c| c.distance(own) < 1e-4));
        // a little of it stays about the colour: no blue in a warm light
        let some = hues(0.3);
        assert!(some.iter().all(|c| c.x > 0.5 && c.z < 0.4), "{some:?}");
        assert!(some.iter().any(|c| c.y < 0.25) && some.iter().any(|c| c.y > 0.8), "{some:?}");
        // and goes there from the colour itself
        let hair = hues(1e-4);
        assert!(hair.iter().all(|c| c.distance(own) < 2e-3), "{hair:?}");
        let lit = hues(1.0);
        for channel in 0..3 {
            assert!(lit.iter().any(|c| c[channel] > 0.99) && lit.iter().any(|c| c[channel] < 0.05));
        }
        let black = PlacedLight {
            tint: Tint::Rgb([0, 0, 0]),
            ..warm
        };
        assert!(glows(black).is_empty());
        let brightest = |light| glows(light).iter().map(|g| g.color.max_element()).fold(0.0, f32::max);
        let bright = brightest(warm);
        assert!(bright > 0.9 * GLOW && bright <= GLOW, "{bright}");
        let twice = PlacedLight { brightness: 2.0, ..warm };
        assert!((brightest(twice) / bright - 2.0).abs() < 1e-3);
        for out in [PlacedLight { on: false, ..warm }, PlacedLight { brightness: 0.0, ..warm }] {
            assert!(glows(out).is_empty());
        }
    }

    /// It lights nothing, and it is one of the eight that shine like another.
    #[test]
    fn a_cloud_lights_nothing_and_is_one_of_the_eight() {
        let at = |i: usize, kind: Kind| PlacedLight {
            slot: i as u8,
            kind,
            keep: i == 0,
            id: Uuid::from_u128(i as u128 + 1),
            position: [EYE[0] + i as f64, EYE[1], EYE[2]],
            target: SUBJECT,
            ..Default::default()
        };
        assert!(at(0, Kind::Bokeh).shines() && !at(0, Kind::Bokeh).gives_light() && at(0, Kind::Spot).gives_light());
        let shown = |clouds: &[usize]| {
            let kind = |i| if clouds.contains(&i) { Kind::Bokeh } else { Kind::Spot };
            let lights = PlacedLights {
                lights: (0..MAX + 1).map(|i| at(i, kind(i))).collect(),
                ..Default::default()
            };
            let points = lights.glows(&STAGE, false).len() / usize::from(Cloud::default().count);
            (points, lights.frame_lights(&STAGE, 0, false, &|_| None).len())
        };
        assert_eq!(shown(&[]), (0, MAX));
        assert_eq!(shown(&[0, 3]), (2, MAX - 2));
        assert_eq!(shown(&[0, MAX]), (1, MAX - 1), "the farthest of nine is out, a cloud or not");
        // out of the photo mode, those kept on alone
        let lights = PlacedLights {
            lights: vec![at(0, Kind::Bokeh), at(1, Kind::Bokeh)],
            ..Default::default()
        };
        assert_eq!(lights.glows(&STAGE, true).len(), usize::from(Cloud::default().count));
    }

    #[test]
    fn a_cloud_goes_with_the_avatar() {
        let mut lights = PlacedLights {
            lights: vec![cloud()],
            ..Default::default()
        };
        let before = lights.glows(&STAGE, false);
        lights.stay(&STAGE, 0, Stays::Avatar);
        let same = lights.glows(&STAGE, false);
        assert!(before.iter().zip(&same).all(|(a, b)| a.at.distance(b.at) < 1e-3));
        let gone = Vec3::new(3.0, -2.0, 1.0);
        let moved = Stage {
            avatar: (STAGE.avatar.0 + gone, STAGE.avatar.1),
            ..STAGE
        };
        let after = lights.glows(&moved, false);
        assert!(before.iter().zip(&after).all(|(a, b)| (a.at + gone).distance(b.at) < 1e-3));
    }

    /// A light of an older file, a damaged one, and what a file is written with.
    #[test]
    fn a_cloud_is_read_back_within_its_ranges() {
        let light = with(Cloud {
            count: 77,
            spread: 12.5,
            point: 0.08,
            mix: 1.0,
        });
        let text = serde_json::to_string(&light).unwrap();
        assert!(!text.contains("other_place"), "{text}");
        let read = serde_json::from_str::<PlacedLight>(&text).unwrap();
        assert_eq!(
            read,
            PlacedLight {
                other_place: None,
                ..light
            }
        );
        let old = serde_json::from_str::<PlacedLight>(r#"{"kind":"Bulb","brightness":2.0}"#).unwrap();
        assert_eq!(old.cloud, Cloud::default());
        let mut damaged = Cloud {
            count: 60_000,
            spread: f32::NAN,
            point: -4.0,
            mix: 9.0,
        };
        damaged.mend();
        let expected = Cloud {
            count: *COUNT.end(),
            spread: Cloud::default().spread,
            point: *POINT.start(),
            mix: 1.0,
        };
        assert_eq!(damaged, expected);
    }
}
