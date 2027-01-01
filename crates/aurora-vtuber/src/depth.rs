//! Depth from one webcam. The picture places each joint up, down and
//! sideways accurately; only how far it is from the camera is uncertain.
//! The model's own guess at that is poor, so the distance comes from what
//! is known instead:
//!
//! - **How far the body is**: a face's eyes are some 63 mm apart; how far
//!   apart they look gives the head's distance (the shoulders' width when no
//!   face is seen). The torso is taken at that distance.
//! - **How far a hand is**: the hand model gives the hand's real size; how
//!   large it looks gives its distance (each palm bone's length across the
//!   picture against its length on screen).
//! - **Where an elbow is**: an arm's bones keep their length. Seen
//!   shortened, a bone points toward or away from the camera, by as much as
//!   the shortening says (the joint on its ray at the bone's length from the
//!   one before). The two answers, toward or away, are told apart by what
//!   bodies do: in front rather than behind, near where it was a moment ago,
//!   and the model's guess when nothing else decides.
//! - **The lean**: the head's distance against its distance at Recenter.
//!
//! The lengths come from the model's metric skeleton (a running median), or
//! from a moment with the arms held out to the sides ("Measure my arms"),
//! where nothing points at the camera and the picture gives them exactly.

use crate::{
    body::{Body, point as bp},
    face::{Face, point as fp},
    hands::Hand,
};
use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// The eyes' distance, metres (an adult's average).
const EYES_APART: f32 = 0.063;
/// The webcam's horizontal field of view when none is given (a usual
/// webcam's, 70°).
pub const DEFAULT_FOV_DEGREES: f32 = 70.0;

/// The camera's pinhole: focal length and centre, pixels.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub focal: f32,
    pub center: Vec2,
}

impl Camera {
    pub fn new(width: f32, height: f32, fov_degrees: f32) -> Self {
        Self {
            focal: width * 0.5 / (fov_degrees.to_radians() * 0.5).tan(),
            center: Vec2::new(width, height) * 0.5,
        }
    }

    /// The ray through a picture point, scaled so its depth is 1.
    pub fn ray(&self, p: Vec2) -> Vec3 {
        ((p - self.center) / self.focal).extend(1.0)
    }

    /// The point on that ray at depth `z`, metres (x right, y down, z away).
    pub fn at(&self, p: Vec2, z: f32) -> Vec3 {
        self.ray(p) * z
    }
}

/// The depths along `ray` (depth-1 scaled) at which a point lies `length`
/// from `a`: none, one or two.
pub fn on_ray_at(a: Vec3, ray: Vec3, length: f32) -> Vec<f32> {
    // |ray t - a|² = length²
    let (qa, qb, qc) = (ray.length_squared(), -2.0 * ray.dot(a), a.length_squared() - length * length);
    let disc = qb * qb - 4.0 * qa * qc;
    if disc < 0.0 || qa <= 0.0 {
        return Vec::new();
    }
    let root = disc.sqrt();
    [(-qb - root) / (2.0 * qa), (-qb + root) / (2.0 * qa)]
        .into_iter()
        .filter(|t| *t > 0.05)
        .collect()
}

/// Each arm's bone lengths, metres: [left, right] × [upper arm, forearm].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArmLengths {
    pub upper: [f32; 2],
    pub fore: [f32; 2],
}

/// An arm's bones, unit directions in the camera's axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arm {
    pub upper: Vec3,
    pub fore: Vec3,
}

#[derive(Clone, Debug, Default)]
pub struct Solved {
    /// [left, right], the person's.
    pub arms: [Option<Arm>; 2],
    /// The head's distance, metres.
    pub distance: Option<f32>,
    /// How much nearer than at Recenter, metres (leaning in: positive).
    pub lean: Option<f32>,
}

/// A bone's length learnt as it moves: never seen longer than it is, so
/// the longest it has looked across the picture (a high percentile of the
/// recent ones, a stray reading aside), in the same measure as the depth.
#[derive(Clone, Debug, Default)]
struct Longest {
    seen: VecDeque<f32>,
}

impl Longest {
    fn push(&mut self, v: f32) {
        if v.is_finite() && v > 0.05 && v < 1.0 {
            if self.seen.len() == 900 {
                self.seen.pop_front();
            }
            self.seen.push_back(v);
        }
    }
    fn get(&self) -> Option<f32> {
        if self.seen.len() < 30 {
            return None;
        }
        let mut s: Vec<f32> = self.seen.iter().copied().collect();
        s.sort_by(f32::total_cmp);
        Some(s[s.len() * 95 / 100])
    }
}

/// Between frames: the lengths, where each joint was, the neutral distance.
#[derive(Clone, Debug, Default)]
pub struct Solver {
    pub fov_degrees: Option<f32>,
    /// Measured with the arms out ("Measure my arms").
    pub measured: Option<ArmLengths>,
    auto: [[Longest; 2]; 2],
    /// The elbow's and the wrist's depth last frame, per side.
    previous: [[Option<f32>; 2]; 2],
    neutral: Option<f32>,
    recentering: bool,
    measuring: Option<[[Vec<f32>; 2]; 2]>,
}

/// Same joints, each side.
const ARMS: [[usize; 3]; 2] = [
    [bp::LEFT_SHOULDER, bp::LEFT_ELBOW, bp::LEFT_WRIST],
    [bp::RIGHT_SHOULDER, bp::RIGHT_ELBOW, bp::RIGHT_WRIST],
];

/// A joint clearly in the picture: out of it, the model still guesses.
pub fn inside(body: &Body, i: usize, width: f32, height: f32) -> bool {
    let p = &body.points[i];
    let margin = 0.03;
    p.visibility > 0.65
        && p.presence > 0.8
        && (width * margin..width * (1.0 - margin)).contains(&p.image.x)
        && (height * margin..height * (1.0 - margin)).contains(&p.image.y)
}

/// The head's distance from its eyes (the irises' centres), else from the
/// shoulders' width against the model's metric shoulders.
fn distance(camera: &Camera, body: &Body, face: Option<&Face>) -> Option<f32> {
    if let Some(face) = face {
        let (a, b) = (face.landmarks[fp::RIGHT_IRIS].truncate(), face.landmarks[fp::LEFT_IRIS].truncate());
        let apart = a.distance(b);
        if apart > 4.0 {
            return Some(camera.focal * EYES_APART / apart);
        }
    }
    let (l, r) = (&body.points[bp::LEFT_SHOULDER], &body.points[bp::RIGHT_SHOULDER]);
    let pixels = l.image.truncate().distance(r.image.truncate());
    let metres = (l.world - r.world).truncate().length();
    (pixels > 10.0 && metres > 0.1).then(|| camera.focal * metres / pixels)
}

/// A hand's distance from its size: each palm bone's metric length across
/// the picture against its length on screen (the median of them).
pub fn hand_distance(camera: &Camera, hand: &Hand) -> Option<f32> {
    let mut found: Vec<f32> = [(0, 5), (0, 17), (5, 17), (0, 9), (9, 13)]
        .into_iter()
        .filter_map(|(a, b)| {
            let across = (hand.world[b] - hand.world[a]).truncate().length();
            let pixels = hand.image[b].truncate().distance(hand.image[a].truncate());
            (pixels > 8.0 && across > 0.01).then(|| camera.focal * across / pixels)
        })
        .collect();
    if found.len() < 2 {
        return None;
    }
    found.sort_by(f32::total_cmp);
    Some(found[found.len() / 2])
}

/// The bodily limits (camera axes: x right, y down, z away): an upper arm
/// reaches behind the body only a little, an elbow folds no further than
/// some 155°.
fn limit(mut arm: Arm) -> Arm {
    // behind the shoulder: away from the camera
    if arm.upper.z > 0.45 {
        // kept at the limit, turned the way it pointed across the picture
        // (down when it pointed straight back)
        let across = Vec2::new(arm.upper.x, arm.upper.y).try_normalize().unwrap_or(Vec2::Y);
        let r = (1.0f32 - 0.45 * 0.45).sqrt();
        arm.upper = Vec3::new(across.x * r, across.y * r, 0.45);
    }
    let fold = arm.upper.dot(arm.fore);
    if fold < -0.9 {
        // turned back to the fold's limit, toward where it leant (any way
        // across the arm when it lay right back along it)
        let across = (arm.fore - arm.upper * fold)
            .try_normalize()
            .unwrap_or_else(|| arm.upper.any_orthonormal_vector());
        arm.fore = arm.upper * -0.9 + across * (1.0f32 - 0.81).sqrt();
    }
    arm
}

impl Solver {
    /// The next distance becomes the neutral one (Recenter).
    pub fn recenter(&mut self) {
        self.recentering = true;
    }

    /// "Measure my arms": the arms held straight out to the sides.
    pub fn start_measuring(&mut self) {
        self.measuring = Some(Default::default());
    }

    pub fn measuring(&self) -> bool {
        self.measuring.is_some()
    }

    /// The measurement's end: the lengths, if enough was seen.
    pub fn finish_measuring(&mut self) -> Option<ArmLengths> {
        let m = self.measuring.take()?;
        let median = |v: &Vec<f32>| -> Option<f32> {
            if v.len() < 15 {
                return None;
            }
            let mut s = v.clone();
            s.sort_by(f32::total_cmp);
            Some(s[s.len() / 2])
        };
        let lengths = ArmLengths {
            upper: [median(&m[0][0])?, median(&m[1][0])?],
            fore: [median(&m[0][1])?, median(&m[1][1])?],
        };
        self.measured = Some(lengths);
        Some(lengths)
    }

    fn length(&self, side: usize, bone: usize) -> Option<f32> {
        match self.measured {
            Some(m) => Some(if bone == 0 { m.upper[side] } else { m.fore[side] }),
            None => self.auto[side][bone].get(),
        }
    }

    /// One frame: the arms with their depth, the distance, the lean.
    pub fn solve(&mut self, body: &Body, width: f32, height: f32, face: Option<&Face>, hands: [Option<&Hand>; 2]) -> Solved {
        let camera = Camera::new(width, height, self.fov_degrees.unwrap_or(DEFAULT_FOV_DEGREES));
        let mut out = Solved::default();
        let Some(torso) = distance(&camera, body, face) else { return out };
        out.distance = Some(torso);
        if std::mem::take(&mut self.recentering) || self.neutral.is_none() {
            self.neutral = Some(torso);
        }
        out.lean = self.neutral.map(|n| n - torso);
        for (side, [s, e, h]) in ARMS.into_iter().enumerate() {
            let (pi, w) = (|i: usize| body.points[i].image.truncate(), |i: usize| body.points[i].world);
            let shoulder = camera.at(pi(s), torso);
            let in_view = body.seen(s) && inside(body, e, width, height) && inside(body, h, width, height);
            if !in_view {
                self.previous[side] = [None, None];
                continue;
            }
            // each bone as long as it looks across the picture, at the
            // torso's depth: its length when it lies across, shorter when it
            // points at or away from the camera
            let (elbow_flat, wrist_flat) = (camera.at(pi(e), torso), camera.at(pi(h), torso));
            let (upper_seen, fore_seen) = (elbow_flat.distance(shoulder), wrist_flat.distance(elbow_flat));
            self.auto[side][0].push(upper_seen);
            self.auto[side][1].push(fore_seen);
            if let Some(m) = &mut self.measuring {
                // arms out to the sides: every bone across the picture
                m[side][0].push(upper_seen);
                m[side][1].push(fore_seen);
            }
            let (Some(upper), Some(fore)) = (self.length(side, 0), self.length(side, 1)) else {
                continue;
            };
            // the model's guess, as a depth relative to the shoulder
            let guess = |i: usize| torso + (w(i).z - w(s).z);
            let choose = |roots: Vec<f32>, guessed: f32, before: Option<f32>, behind_limit: f32| -> Option<f32> {
                roots.into_iter().min_by(|a, b| {
                    let cost = |t: f32| {
                        // the model's guess counts for half: it is the very
                        // thing that throws arms at the camera; nearer the
                        // body's plane is likelier, as arms mostly move up,
                        // down and sideways
                        let mut c = 0.5 * (t - guessed).abs() + 0.8 * (t - torso).abs();
                        if let Some(p) = before {
                            c += 1.5 * (t - p).abs();
                        }
                        // behind the body costs dearly
                        if t - torso > behind_limit {
                            c += 0.5;
                        }
                        c
                    };
                    cost(*a).total_cmp(&cost(*b))
                })
            };
            let elbow_ray = camera.ray(pi(e));
            let elbow_t = choose(on_ray_at(shoulder, elbow_ray, upper), guess(e), self.previous[side][0], 0.15)
                // seen longer than it is: the bone lies across the picture
                .unwrap_or_else(|| (elbow_ray.dot(shoulder) / elbow_ray.length_squared()).max(0.05));
            let elbow = elbow_ray * elbow_t;
            let wrist_ray = camera.ray(pi(h));
            // the hand's own distance when its hand is tracked, the bone's
            // length from the elbow otherwise (or to settle between both)
            let from_hand = hands[side].and_then(|hand| hand_distance(&camera, hand));
            let roots = on_ray_at(elbow, wrist_ray, fore);
            let wrist_t = match from_hand {
                Some(z) => choose(roots, z, None, 0.25).map_or(z, |t| 0.5 * (t + z)),
                None => choose(roots, guess(h), self.previous[side][1], 0.25)
                    .unwrap_or_else(|| (wrist_ray.dot(elbow) / wrist_ray.length_squared()).max(0.05)),
            };
            let wrist = wrist_ray * wrist_t;
            self.previous[side] = [Some(elbow_t), Some(wrist_t)];
            let (Some(u), Some(f)) = ((elbow - shoulder).try_normalize(), (wrist - elbow).try_normalize()) else {
                continue;
            };
            out.arms[side] = Some(limit(Arm { upper: u, fore: f }));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ray_meets_the_sphere_at_the_bone_s_length() {
        // shoulder 1 m away on the axis; elbow seen 0.2 m to its right at
        // that depth would be 0.2 m from it: with a 0.3 m bone it lies
        // nearer or farther by sqrt(0.3² - 0.2²) ≈ 0.224 (near enough, the
        // ray tilts a little)
        let cam = Camera::new(1000.0, 1000.0, 90.0);
        let shoulder = cam.at(Vec2::new(500.0, 500.0), 1.0);
        let ray = cam.ray(Vec2::new(600.0, 500.0));
        let roots = on_ray_at(shoulder, ray, 0.3);
        assert_eq!(roots.len(), 2);
        for t in roots {
            assert!(((ray * t).distance(shoulder) - 0.3).abs() < 1e-4);
        }
        // seen longer than the bone: no depth explains it
        assert!(on_ray_at(shoulder, cam.ray(Vec2::new(900.0, 500.0)), 0.3).is_empty());
    }

    #[test]
    fn the_camera_projects_back_where_it_looked() {
        let cam = Camera::new(1280.0, 720.0, 70.0);
        let p = cam.at(Vec2::new(900.0, 200.0), 0.8);
        let back = Vec2::new(p.x / p.z, p.y / p.z) * cam.focal + cam.center;
        assert!((back - Vec2::new(900.0, 200.0)).length() < 1e-3);
    }

    #[test]
    fn an_elbow_folds_no_further_than_a_body_can() {
        let a = limit(Arm {
            upper: Vec3::X,
            fore: -Vec3::X,
        });
        assert!(a.upper.dot(a.fore) >= -0.91);
        let b = limit(Arm {
            upper: Vec3::Z,
            fore: Vec3::Y,
        });
        assert!(b.upper.z <= 0.46);
    }
}
