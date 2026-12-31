//! From the webcam's tracked points to our avatar's joints: an Aurora
//! addition. Everything here is drawn on our screen only,
//! nothing is sent, other residents see the avatar as before. In Avatar
//! Studio it is a whole pose, a poser layer (`apply`); in the world the
//! tracked joints are laid over what the avatar is doing (`Layer`): it sits,
//! walks or dances on, and what the webcam does not see keeps its animation.
//!
//! The person faces the camera, so the picture's axes (x right, y down, z
//! away) are the avatar's (x forward, y left, z up) as `avatar` turns them.
//! A limb is aimed bone by bone down the skeleton (shortest turn from where
//! its parent left it), a hand and the head take a whole orientation, the
//! face's Bento bones follow MediaPipe's 52 expressions.

use super::Calibration;
use crate::{ik_edit::poser::SubjectPose, scene::anim::Rig};
use aurora_vtuber::{Tracked, blendshape, body::point as bp, face::point as fp};
use glam::{Mat3, Quat, Vec3};
use std::sync::Arc;

/// The picture's axes to the avatar's, for a person facing the camera.
pub fn avatar(v: Vec3) -> Vec3 {
    Vec3::new(-v.z, v.x, -v.y)
}

/// An orientation from a main axis and a second one: the first is the
/// frame's x, the second (made square to it) its y.
fn basis(main: Vec3, second: Vec3) -> Option<Quat> {
    let x = main.try_normalize()?;
    let z = x.cross(second).try_normalize()?;
    let y = z.cross(x);
    Some(Quat::from_mat3(&Mat3::from_cols(x, y, z)).normalize())
}

const SIDES: [usize; 2] = [0, 1];

/// The fingers' points: thumb, index, middle, ring, little finger, each
/// from its base to its tip (MediaPipe's hand model).
const FINGER_POINTS: [[usize; 4]; 5] = [[1, 2, 3, 4], [5, 6, 7, 8], [9, 10, 11, 12], [13, 14, 15, 16], [17, 18, 19, 20]];
const FINGER_JOINTS: [&str; 5] = ["Thumb", "Index", "Middle", "Ring", "Pinky"];

/// What the trackers saw in their newest pictures, in the avatar's axes.
#[derive(Clone, Debug, Default)]
pub struct Targets {
    /// The head's orientation as seen, before the neutral is taken off.
    pub head: Option<Quat>,
    /// The shoulders' line, left minus right.
    pub shoulders: Option<Vec3>,
    /// [left, right]: upper arm and forearm directions.
    pub arms: [Option<[Vec3; 2]>; 2],
    /// [left, right]: the hand's orientation (x along the middle finger, y
    /// from the little finger to the index) and each finger's three bones.
    pub hands: [Option<(Quat, [[Vec3; 3]; 5])>; 2],
    pub shapes: Option<[f32; 52]>,
    /// Whole joints turned from their rest, in the avatar's axes, by name
    /// (a VMC app's bones): they take over from the rest.
    pub turns: Vec<(&'static str, Quat)>,
    /// Leaning toward the camera (radians forward), from the head's distance.
    pub lean: Option<f32>,
    /// The expressions are the voice's alone: the eyes and brows are not
    /// tracked.
    pub mouth_only: bool,
}

impl Targets {
    /// `depth`: the arms' depth from bone lengths, hand size and the body's
    /// limits (`aurora_vtuber::depth`); `arm_depth`: how much of it is kept
    /// (0: the arms move only up, down and sideways).
    pub fn read(tracked: &Tracked, depth: &mut aurora_vtuber::depth::Solver, arm_depth: f32) -> Self {
        let mut t = Self::default();
        if let Some(face) = &tracked.face {
            let l = &face.value.landmarks;
            let left = avatar(l[fp::LEFT_CHEEK] - l[fp::RIGHT_CHEEK]);
            let up = avatar(l[fp::FOREHEAD] - l[fp::CHIN]);
            // forward from left and up, then the frame (x forward, y left)
            t.head = basis(left.cross(up), left);
            t.shapes = Some(face.value.blendshapes);
        }
        if let Some(body) = &tracked.body {
            let b = &body.value;
            let w = |i: usize| avatar(b.points[i].world);
            if b.seen(bp::LEFT_SHOULDER) && b.seen(bp::RIGHT_SHOULDER) {
                t.shoulders = Some(w(bp::LEFT_SHOULDER) - w(bp::RIGHT_SHOULDER));
            }
            // the arms from what is known of them (`aurora_vtuber::depth`):
            // their joints in the picture, their bones' lengths, the hands'
            // size, the body's limits; only joints clearly in the picture
            let hands = tracked
                .hands
                .as_ref()
                .map(|h| [h.value[0].as_ref(), h.value[1].as_ref()])
                .unwrap_or([None, None]);
            let face = tracked.face.as_ref().map(|f| &f.value);
            let solved = depth.solve(b, body.width as f32, body.height as f32, face, hands);
            // how much of the toward-and-away is kept: up to all of it
            let keep = |v: Vec3| Vec3::new(v.x, v.y, v.z * arm_depth.clamp(0.0, 1.0)).try_normalize();
            for side in SIDES {
                if let Some(arm) = solved.arms[side]
                    && let (Some(upper), Some(fore)) = (keep(arm.upper), keep(arm.fore))
                {
                    t.arms[side] = Some([avatar(upper), avatar(fore)]);
                }
            }
            // leaning in: nearer than at Recenter, a few centimetres of
            // sitting's own sway left out
            t.lean = solved.lean.map(|m| {
                let m = if m.abs() < 0.03 { 0.0 } else { m - 0.03 * m.signum() };
                (m / 0.45).atan().clamp(-0.35, 0.35)
            });
        }
        if let Some(hands) = &tracked.hands {
            for side in SIDES {
                let Some(hand) = &hands.value[side] else { continue };
                let p = |i: usize| avatar(hand.world[i]);
                let Some(frame) = basis(p(9) - p(0), p(5) - p(17)) else { continue };
                let mut fingers = [[Vec3::X; 3]; 5];
                for (f, points) in FINGER_POINTS.iter().enumerate() {
                    for k in 0..3 {
                        fingers[f][k] = (p(points[k + 1]) - p(points[k])).try_normalize().unwrap_or(Vec3::X);
                    }
                }
                t.hands[side] = Some((frame, fingers));
            }
        }
        t
    }
}

/// The arms when they are not seen: hanging, a little away from the body.
fn relaxed_arm(side: usize) -> [Vec3; 2] {
    let y = if side == 0 { 1.0 } else { -1.0 };
    [
        Vec3::new(0.05, 0.22 * y, -1.0).normalize(),
        Vec3::new(0.3, 0.08 * y, -1.0).normalize(),
    ]
}

/// What is drawn: eased toward the targets every frame, so a tracker at
/// twenty pictures a second still moves the avatar smoothly, and a part
/// that is lost glides back to rest.
#[derive(Clone, Debug)]
pub struct Shown {
    head: Quat,
    chest: Quat,
    lean: f32,
    arms: [[Vec3; 2]; 2],
    hands: [Quat; 2],
    fingers: [[[Vec3; 3]; 5]; 2],
    hand_weight: [f32; 2],
    /// How far the head and the arms are tracked now: in the world, what is
    /// left goes to the avatar's animation.
    head_weight: f32,
    arm_weight: [f32; 2],
    shapes: [f32; 52],
    face_weight: f32,
    /// The same for the eyes, brows and cheeks, which the voice leaves alone.
    upper_face_weight: f32,
    /// A VMC app's joints, each with its weight (gliding back when lost).
    turns: std::collections::HashMap<&'static str, (Quat, f32)>,
}

impl Default for Shown {
    fn default() -> Self {
        Self {
            head: Quat::IDENTITY,
            chest: Quat::IDENTITY,
            lean: 0.0,
            arms: [relaxed_arm(0), relaxed_arm(1)],
            hands: [Quat::IDENTITY; 2],
            fingers: [[[Vec3::X; 3]; 5]; 2],
            hand_weight: [0.0; 2],
            head_weight: 0.0,
            arm_weight: [0.0; 2],
            shapes: [0.0; 52],
            face_weight: 0.0,
            upper_face_weight: 0.0,
            turns: Default::default(),
        }
    }
}

fn ease_vec(from: Vec3, to: Vec3, k: f32) -> Vec3 {
    from.lerp(to, k).try_normalize().unwrap_or(to)
}

impl Shown {
    /// One frame of `dt` seconds toward `t`, already smoothed by the One
    /// Euro filter (`sources::Smoother`): this only bridges the trackers'
    /// readings (some thirty a second) to the screen's frames.
    pub fn ease(&mut self, t: &Targets, calibration: &Calibration, dt: f32) {
        let k = 1.0 - (-dt.max(0.0) / 0.035).exp();
        let slow = 1.0 - (-dt.max(0.0) / 0.35).exp();
        let head = t.head.map_or(Quat::IDENTITY, |h| (h * calibration.head.inverse()).normalize());
        self.head = self.head.slerp(head, if t.head.is_some() { k } else { slow });
        let weigh = |weight: &mut f32, seen: bool| {
            if seen {
                *weight += (1.0 - *weight) * k;
            } else {
                *weight -= *weight * slow;
            }
        };
        weigh(&mut self.head_weight, t.head.is_some());
        weigh(&mut self.upper_face_weight, t.shapes.is_some() && !t.mouth_only);
        let chest = t
            .shoulders
            .and_then(Vec3::try_normalize)
            .map_or(Quat::IDENTITY, |s| Quat::from_rotation_arc(Vec3::Y, s));
        // the chest leans and turns no further than a person sitting does
        let chest = Quat::IDENTITY.slerp(chest, 0.8);
        self.chest = self.chest.slerp(chest, if t.shoulders.is_some() { k } else { slow });
        self.lean += (t.lean.unwrap_or(0.0) - self.lean) * if t.lean.is_some() { k } else { slow };
        for side in SIDES {
            weigh(&mut self.arm_weight[side], t.arms[side].is_some());
            let (target, rate) = t.arms[side].map_or((relaxed_arm(side), slow), |a| (a, k));
            for bone in 0..2 {
                self.arms[side][bone] = ease_vec(self.arms[side][bone], target[bone], rate);
            }
            match &t.hands[side] {
                Some((frame, fingers)) => {
                    if self.hand_weight[side] < 0.01 {
                        // a hand that comes back starts where it is seen
                        self.hands[side] = *frame;
                        self.fingers[side] = *fingers;
                    }
                    self.hands[side] = self.hands[side].slerp(*frame, k);
                    for (f, bones) in fingers.iter().enumerate() {
                        for (b, dir) in bones.iter().enumerate() {
                            self.fingers[side][f][b] = ease_vec(self.fingers[side][f][b], *dir, k);
                        }
                    }
                    self.hand_weight[side] += (1.0 - self.hand_weight[side]) * k;
                }
                None => self.hand_weight[side] -= self.hand_weight[side] * slow,
            }
        }
        match &t.shapes {
            Some(shapes) => {
                for (i, s) in shapes.iter().enumerate() {
                    let neutral = calibration.shapes[i].min(0.9);
                    let value = ((s - neutral) / (1.0 - neutral)).clamp(0.0, 1.0);
                    self.shapes[i] += (value - self.shapes[i]) * k;
                }
                self.face_weight += (1.0 - self.face_weight) * k;
            }
            None => self.face_weight -= self.face_weight * slow,
        }
        for (joint, turn) in &t.turns {
            let entry = self.turns.entry(joint).or_insert((*turn, 0.0));
            entry.0 = entry.0.slerp(*turn, k);
            entry.1 += (1.0 - entry.1) * k;
        }
        for (joint, entry) in &mut self.turns {
            if !t.turns.iter().any(|(j, _)| j == joint) {
                entry.1 -= entry.1 * slow;
            }
        }
        self.turns.retain(|_, (_, w)| *w > 0.001);
    }

    fn shape(&self, name: &str) -> f32 {
        blendshape(name).map_or(0.0, |i| self.shapes[i] * self.face_weight)
    }
}

/// The joints this drives, found by name once per skeleton.
pub struct Joints {
    torso: Option<usize>,
    chest: Option<usize>,
    neck: Option<usize>,
    head: Option<usize>,
    /// [left, right]: shoulder (upper arm), elbow (forearm), wrist.
    arm: [[Option<usize>; 3]; 2],
    /// [side][finger][bone].
    fingers: [[[Option<usize>; 3]; 5]; 2],
    middle_base: [Option<usize>; 2],
    index_base: [Option<usize>; 2],
    pinky_base: [Option<usize>; 2],
    eyes: [Option<usize>; 2],
    lid_upper: [Option<usize>; 2],
    lid_lower: [Option<usize>; 2],
    jaw: Option<usize>,
    /// Bones that only move (Bento face): by name.
    moved: Vec<(usize, &'static str)>,
    len: usize,
}

const SIDE_NAMES: [&str; 2] = ["Left", "Right"];

/// The face bones that slide, and what slides them (metres per unit of
/// expression, in the head's axes: x forward, y left, z up; "Left" names
/// are mirrored for the right side). Bento heads are rigged to these.
fn face_moves(bone: &str, s: &Shown, side: usize) -> Vec3 {
    let l = SIDE_NAMES[side];
    let y = if side == 0 { 1.0 } else { -1.0 };
    let sh = |n: &str| s.shape(&format!("{n}{l}"));
    let both = |n: &str| s.shape(n);
    match bone {
        "mFaceEyebrowInner" => Vec3::new(
            0.0,
            -0.002 * y * sh("browDown"),
            0.008 * both("browInnerUp") - 0.005 * sh("browDown"),
        ),
        "mFaceEyebrowCenter" => Vec3::new(
            0.0,
            0.0,
            0.005 * both("browInnerUp") + 0.005 * sh("browOuterUp") - 0.005 * sh("browDown"),
        ),
        "mFaceEyebrowOuter" => Vec3::new(0.0, 0.0, 0.008 * sh("browOuterUp") - 0.003 * sh("browDown")),
        "mFaceLipCorner" => Vec3::new(
            -0.002 * sh("mouthSmile") + 0.003 * (both("mouthPucker") + both("mouthFunnel")),
            y * (0.003 * sh("mouthSmile") + 0.004 * sh("mouthStretch") - 0.007 * both("mouthPucker") - 0.004 * both("mouthFunnel")),
            0.006 * sh("mouthSmile") - 0.005 * sh("mouthFrown") - 0.002 * sh("mouthPress"),
        ),
        "mFaceLipUpper" => Vec3::new(
            0.004 * both("mouthPucker") + 0.003 * both("mouthFunnel"),
            -0.002 * y * both("mouthPucker"),
            0.003 * sh("mouthUpperUp") - 0.003 * both("mouthClose"),
        ),
        "mFaceLipLower" => Vec3::new(
            0.004 * both("mouthPucker") + 0.003 * both("mouthFunnel"),
            -0.002 * y * both("mouthPucker"),
            -0.003 * sh("mouthLowerDown") + 0.004 * both("mouthClose"),
        ),
        "mFaceCheekLower" => Vec3::new(0.0, 0.006 * y * both("cheekPuff"), 0.0),
        "mFaceCheekUpper" => Vec3::new(
            0.0,
            0.002 * y * both("cheekPuff"),
            0.004 * sh("cheekSquint") + 0.002 * sh("mouthSmile"),
        ),
        "mFaceNose" => Vec3::new(0.0, 0.0, 0.003 * sh("noseSneer")),
        _ => Vec3::ZERO,
    }
}

const SIDED_MOVES: [&str; 8] = [
    "mFaceEyebrowInner",
    "mFaceEyebrowCenter",
    "mFaceEyebrowOuter",
    "mFaceLipCorner",
    "mFaceLipUpper",
    "mFaceLipLower",
    "mFaceCheekLower",
    "mFaceCheekUpper",
];

impl Joints {
    pub fn find(rig: &Rig) -> Self {
        let j = |name: &str| rig.names.get(name).copied();
        let sided = |base: &str| SIDE_NAMES.map(|s| j(&format!("{base}{s}")));
        let mut fingers = [[[None; 3]; 5]; 2];
        for (side, s) in SIDE_NAMES.iter().enumerate() {
            for (f, finger) in FINGER_JOINTS.iter().enumerate() {
                for (b, joint) in fingers[side][f].iter_mut().enumerate() {
                    *joint = j(&format!("mHand{finger}{}{s}", b + 1));
                }
            }
        }
        let mut moved = Vec::new();
        for base in SIDED_MOVES {
            for s in SIDE_NAMES {
                if let Some(i) = j(&format!("{base}{s}")) {
                    moved.push((i, base));
                }
            }
        }
        for (name, base) in [
            ("mFaceLipUpperCenter", "mFaceLipUpper"),
            ("mFaceLipLowerCenter", "mFaceLipLower"),
            ("mFaceNoseLeft", "mFaceNose"),
            ("mFaceNoseRight", "mFaceNose"),
        ] {
            if let Some(i) = j(name) {
                moved.push((i, base));
            }
        }
        let [sl, sr] = sided("mShoulder");
        let [el, er] = sided("mElbow");
        let [wl, wr] = sided("mWrist");
        Self {
            torso: j("mTorso"),
            chest: j("mChest"),
            neck: j("mNeck"),
            head: j("mHead"),
            arm: [[sl, el, wl], [sr, er, wr]],
            fingers,
            middle_base: sided("mHandMiddle1"),
            index_base: sided("mHandIndex1"),
            pinky_base: sided("mHandPinky1"),
            eyes: sided("mEye"),
            lid_upper: sided("mFaceEyeLidUpper"),
            lid_lower: sided("mFaceEyeLidLower"),
            jaw: j("mFaceJaw"),
            moved,
            len: rig.len(),
        }
    }

    pub fn fits(&self, rig: &Rig) -> bool {
        self.len == rig.len()
    }
}

enum Drive {
    /// A turn of the whole joint from its rest, in the body's axes.
    Turn(Quat, f32),
    /// A turn added to where the joint is, in the body's axes.
    Over(Quat, f32),
    /// Aim the bone (its rest direction in its own frame) at a direction.
    Aim(Vec3, Vec3, f32),
    /// Aim a finger's bone at a direction given in the hand's own frame:
    /// the wrist, that frame at rest, the bone, the direction.
    Finger(usize, Quat, Vec3, Vec3, f32),
    /// A turn in the joint's own frame, on top of its rest.
    Local(Quat, f32),
}

/// The pose to draw in Avatar Studio: `base` (the avatar's shape, its
/// joints' rest positions and scales) with the tracked joints turned and the
/// face bones moved.
pub fn apply(rig: &Rig, joints: &Joints, base: &SubjectPose, shown: &Shown) -> SubjectPose {
    let mut pose = base.clone();
    pose.rotations.clone_from(&rig.local_rot);
    pose.origin.clone_from(&rig.local_rot);
    lay(rig, joints, &base.positions, &mut pose.rotations, &mut pose.positions, shown, false);
    pose
}

/// The tracking as laid over our avatar's animation in the world
/// (`scene::anim::Controller`).
pub struct Layer {
    pub joints: Arc<Joints>,
    pub shown: Shown,
}

impl Layer {
    /// `rotations` and `positions`: the animated pose, each joint in its
    /// parent's frame; `rest`: the avatar's shape. None when they are not
    /// those of this skeleton, or the result could not be drawn.
    pub fn over(&self, rig: &Rig, rest: &[Vec3], rotations: &[Quat], positions: &[Vec3]) -> Option<(Vec<Quat>, Vec<Vec3>)> {
        let n = rig.len();
        if !self.joints.fits(rig) || rest.len() != n || rotations.len() != n || positions.len() != n {
            return None;
        }
        let mut rotations = rotations.to_vec();
        let mut positions = positions.to_vec();
        lay(rig, &self.joints, rest, &mut rotations, &mut positions, &self.shown, true);
        let drawable = rotations.iter().all(|q| q.is_finite()) && positions.iter().all(|p| p.is_finite());
        drawable.then_some((rotations, positions))
    }
}

/// How far the upper eyelid comes down, 0..1. Looking down lowers a
/// person's lid, which the face model counts as part of a blink: that part
/// is taken off, and the avatar's lid only follows its eye a little. A real
/// blink goes past it and still closes the eye.
fn lid_closed(blink: f32, look_down: f32) -> f32 {
    let down = look_down.clamp(0.0, 1.0);
    let lowered = 0.6 * down;
    // (0.85: as far as the model goes on many closed eyes)
    let closed = ((blink - lowered) / (0.85 - lowered)).clamp(0.0, 1.0);
    closed.max(0.2 * down)
}

/// The body's axes as the person facing the camera shares them, from how
/// the chest is turned. Slouching in a chair keeps the head and the arms
/// level, as the person's are; lying down, they go with the body.
fn body_axes(chest: Quat) -> Quat {
    let up = chest * Vec3::Z;
    let upright = (Quat::from_rotation_arc(up.normalize_or(Vec3::Z), Vec3::Z) * chest).normalize();
    let tilt = up.z.clamp(-1.0, 1.0).acos().to_degrees();
    let t = ((tilt - 35.0) / 35.0).clamp(0.0, 1.0);
    upright.slerp(chest, t * t * (3.0 - 2.0 * t)).normalize()
}

/// The joints the seat, the walk or the dance keeps in the world, whatever
/// a VMC app sends for them.
fn below_the_waist(joint: &str) -> bool {
    ["mPelvis", "mHip", "mKnee", "mAnkle", "mFoot", "mToe"]
        .iter()
        .any(|part| joint.starts_with(part))
}

/// Turns the tracked joints of a pose and moves its face bones. `live`: the
/// pose is an animation under way, and takes back what is not tracked; else
/// it is the rest pose, all of it the tracking's.
fn lay(rig: &Rig, joints: &Joints, rest_positions: &[Vec3], rotations: &mut [Quat], positions: &mut [Vec3], shown: &Shown, live: bool) {
    let n = rig.len();
    let weight = |tracked: f32| if live { tracked } else { 1.0 };
    // the rest pose's world turns and positions, and the pose's own turns,
    // in the avatar's axes
    let mut rest = vec![Quat::IDENTITY; n];
    let mut at = vec![Vec3::ZERO; n];
    let mut posed = vec![Quat::IDENTITY; n];
    for &j in &rig.order {
        match rig.parent[j] {
            Some(p) => {
                rest[j] = (rest[p] * rig.local_rot[j]).normalize();
                at[j] = at[p] + rest[p] * rest_positions[j];
                posed[j] = (posed[p] * rotations[j]).normalize();
            }
            None => {
                rest[j] = rig.local_rot[j];
                at[j] = rest_positions[j];
                posed[j] = rotations[j];
            }
        }
    }
    let axes = match joints.chest.filter(|_| live) {
        Some(chest) => body_axes((posed[chest] * rest[chest].inverse()).normalize()),
        None => Quat::IDENTITY,
    };
    // a bone's direction in its own frame: to its child, or (the last of
    // a finger) the way its parent pointed
    let bone_dir = |j: usize, child: Option<usize>| -> Vec3 {
        let d = child.map_or_else(|| rig.local_rot[j].inverse() * rest_positions[j], |c| rest_positions[c]);
        d.try_normalize().unwrap_or(Vec3::X)
    };
    let mut drives: Vec<Option<Drive>> = (0..n).map(|_| None).collect();
    let mut set = |j: Option<usize>, d: Drive| {
        if let Some(j) = j.filter(|j| *j < n) {
            drives[j] = Some(d);
        }
    };
    // the lean bends the torso and chest forward, half each
    let lean = Quat::from_rotation_y(shown.lean * 0.5);
    set(joints.torso, Drive::Over(lean * Quat::IDENTITY.slerp(shown.chest, 0.4), 1.0));
    set(joints.chest, Drive::Over(lean * lean * shown.chest, 1.0));
    let head = weight(shown.head_weight);
    set(joints.neck, Drive::Turn(shown.chest.slerp(shown.head, 0.4), head));
    set(joints.head, Drive::Turn(shown.head, head));
    let upper_face = weight(shown.upper_face_weight);
    for side in SIDES {
        let [shoulder, elbow, wrist] = joints.arm[side];
        let arm = weight(shown.arm_weight[side]);
        if let (Some(s), Some(e), Some(w)) = (shoulder, elbow, wrist) {
            set(Some(s), Drive::Aim(bone_dir(s, Some(e)), shown.arms[side][0], arm));
            set(Some(e), Drive::Aim(bone_dir(e, Some(w)), shown.arms[side][1], arm));
        }
        let hand = shown.hand_weight[side];
        if hand > 0.001
            && let (Some(w), Some(m), Some(i), Some(p)) =
                (wrist, joints.middle_base[side], joints.index_base[side], joints.pinky_base[side])
            && let Some(rest_frame) = basis(at[m] - at[w], at[i] - at[p])
        {
            // (a hand turned to the camera on an arm that is not tracked
            // would break its wrist: the arm's animation keeps it)
            set(Some(w), Drive::Turn(shown.hands[side] * rest_frame.inverse(), hand * arm));
            let in_hand = shown.hands[side].inverse();
            for (f, bones) in joints.fingers[side].iter().enumerate() {
                for b in 0..3 {
                    let Some(j) = bones[b] else { continue };
                    let child = bones.get(b + 1).copied().flatten();
                    let direction = in_hand * shown.fingers[side][f][b];
                    set(Some(j), Drive::Finger(w, rest_frame, bone_dir(j, child), direction, hand));
                }
            }
        }
        // the eyes, the eyelids
        let l = SIDE_NAMES[side];
        let y = if side == 0 { 1.0 } else { -1.0 };
        let look = Quat::from_rotation_z(y * 0.4 * (shown.shape(&format!("eyeLookOut{l}")) - shown.shape(&format!("eyeLookIn{l}"))))
            * Quat::from_rotation_y(0.35 * (shown.shape(&format!("eyeLookDown{l}")) - shown.shape(&format!("eyeLookUp{l}"))));
        set(joints.eyes[side], Drive::Local(look, upper_face));
        let blink = lid_closed(shown.shape(&format!("eyeBlink{l}")), shown.shape(&format!("eyeLookDown{l}")));
        let squint = shown.shape(&format!("eyeSquint{l}"));
        let wide = shown.shape(&format!("eyeWide{l}"));
        set(
            joints.lid_upper[side],
            Drive::Local(Quat::from_rotation_y(0.6 * blink + 0.15 * squint - 0.15 * wide), upper_face),
        );
        set(
            joints.lid_lower[side],
            Drive::Local(Quat::from_rotation_y(-0.15 * blink - 0.1 * squint), upper_face),
        );
    }
    let mouth = weight(shown.face_weight);
    let jaw = Quat::from_rotation_y(0.22 * shown.shape("jawOpen"))
        * Quat::from_rotation_z(0.1 * (shown.shape("jawLeft") - shown.shape("jawRight")));
    set(joints.jaw, Drive::Local(jaw, mouth));
    // a VMC app's joints, over everything else
    for (joint, (turn, weight)) in &shown.turns {
        if live && below_the_waist(joint) {
            continue;
        }
        let drive = if matches!(*joint, "mTorso" | "mChest") {
            Drive::Over(*turn, *weight)
        } else {
            Drive::Turn(*turn, *weight)
        };
        set(rig.names.get(*joint).copied(), drive);
    }

    let mut world = vec![Quat::IDENTITY; n];
    for &j in &rig.order {
        let parent = rig.parent[j].map_or(Quat::IDENTITY, |p| world[p]);
        let inherited = (parent * rotations[j]).normalize();
        let aim = |bone: Vec3, target: Vec3, weight: f32| {
            let now = inherited * bone;
            let aimed = (Quat::from_rotation_arc(now.normalize(), target.normalize()) * inherited).normalize();
            inherited.slerp(aimed, weight)
        };
        world[j] = match &drives[j] {
            None => inherited,
            Some(Drive::Turn(q, weight)) => inherited.slerp((axes * *q * rest[j]).normalize(), *weight),
            Some(Drive::Over(q, weight)) => inherited.slerp((axes * *q * axes.inverse() * posed[j]).normalize(), *weight),
            Some(Drive::Aim(bone, target, weight)) => aim(*bone, axes * *target, *weight),
            Some(Drive::Finger(wrist, frame, bone, target, weight)) => {
                let hand = world[*wrist] * rest[*wrist].inverse() * *frame;
                aim(*bone, hand * *target, *weight)
            }
            Some(Drive::Local(q, weight)) => inherited.slerp((parent * rig.local_rot[j] * *q).normalize(), *weight),
        }
        .normalize();
        if drives[j].is_some() {
            rotations[j] = (parent.inverse() * world[j]).normalize();
        }
    }
    for &(j, bone) in &joints.moved {
        let name = rig.canonical_names.get(j).map_or("", String::as_str);
        let mut moved = face_moves(bone, shown, usize::from(name.ends_with("Right")));
        // the middle of a lip does not slide sideways
        if name.ends_with("Center") {
            moved.y = 0.0;
        }
        let tracked = if bone.starts_with("mFaceLip") { mouth } else { upper_face };
        positions[j] = positions[j].lerp(rest_positions[j] + moved, tracked);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_s_axes_become_the_avatar_s() {
        // toward the camera is the avatar's forward, the picture's right
        // the person's left, the picture's down the avatar's down
        assert_eq!(avatar(Vec3::new(0.0, 0.0, -1.0)), Vec3::X);
        assert_eq!(avatar(Vec3::X), Vec3::Y);
        assert_eq!(avatar(Vec3::Y), -Vec3::Z);
    }

    #[test]
    fn a_frame_from_its_axes_turns_x_onto_the_main_axis() {
        let q = basis(Vec3::Y, -Vec3::X).expect("frame");
        assert!((q * Vec3::X - Vec3::Y).length() < 1e-5);
        assert!((q * Vec3::Y + Vec3::X).length() < 1e-5);
        assert!(basis(Vec3::X, Vec3::X).is_none());
    }

    /// An avatar sitting with its hands on its knees, in a chair that
    /// leans it back: hips, knees, chest, arms, head and a brow animated.
    fn seated(rig: &Rig) -> (Vec<Quat>, Vec<Vec3>) {
        let mut rotations = rig.local_rot.clone();
        let mut positions = rig.local_pos.clone();
        for (joint, turn) in [
            ("mPelvis", Quat::from_rotation_y(-0.15)),
            ("mHipLeft", Quat::from_rotation_y(-1.4)),
            ("mHipRight", Quat::from_rotation_y(-1.4)),
            ("mKneeLeft", Quat::from_rotation_y(1.5)),
            ("mKneeRight", Quat::from_rotation_y(1.5)),
            ("mChest", Quat::from_rotation_y(-0.1)),
            ("mShoulderLeft", Quat::from_rotation_x(-1.1)),
            ("mShoulderRight", Quat::from_rotation_x(1.1)),
            ("mHead", Quat::from_rotation_z(0.3)),
        ] {
            let j = rig.names[joint];
            rotations[j] = (turn * rotations[j]).normalize();
        }
        positions[rig.names["mFaceEyebrowInnerLeft"]].z += 0.01;
        (rotations, positions)
    }

    fn layer(rig: &Rig, shown: Shown) -> Layer {
        Layer {
            joints: Arc::new(Joints::find(rig)),
            shown,
        }
    }

    fn after(targets: &Targets) -> Shown {
        let mut shown = Shown::default();
        for _ in 0..600 {
            shown.ease(targets, &Calibration::default(), 1.0 / 60.0);
        }
        shown
    }

    fn turns(rig: &Rig, rotations: &[Quat]) -> Vec<Quat> {
        let mut world = vec![Quat::IDENTITY; rig.len()];
        for &j in &rig.order {
            world[j] = rig.parent[j].map_or(Quat::IDENTITY, |p| world[p]) * rotations[j];
        }
        world
    }

    #[test]
    fn in_the_world_what_is_not_seen_keeps_its_animation() {
        let library = crate::scene::avatar::AvatarLibrary::load();
        let rig = &library.rig;
        let (rotations, positions) = seated(rig);
        let (r, p) = layer(rig, after(&Targets::default()))
            .over(rig, &rig.local_pos, &rotations, &positions)
            .expect("laid");
        for j in 0..rig.len() {
            assert!(r[j].angle_between(rotations[j]) < 2e-3, "{}", rig.canonical_names[j]);
            assert!(p[j].distance(positions[j]) < 1e-5, "{}", rig.canonical_names[j]);
        }
    }

    #[test]
    fn a_tracked_arm_and_head_leave_the_seat_its_legs() {
        let library = crate::scene::avatar::AvatarLibrary::load();
        let rig = &library.rig;
        let (rotations, positions) = seated(rig);
        let raised = Vec3::new(0.3, 0.6, 0.7).normalize();
        let targets = Targets {
            head: Some(Quat::IDENTITY),
            arms: [Some([raised; 2]), None],
            // an app's hips and knees stay out of it
            turns: vec![("mPelvis", Quat::from_rotation_z(1.0)), ("mKneeLeft", Quat::from_rotation_y(1.0))],
            ..Targets::default()
        };
        let (r, _) = layer(rig, after(&targets))
            .over(rig, &rig.local_pos, &rotations, &positions)
            .expect("laid");
        for joint in [
            "mPelvis",
            "mHipLeft",
            "mKneeLeft",
            "mKneeRight",
            "mChest",
            "mShoulderRight",
            "mElbowRight",
        ] {
            let j = rig.names[joint];
            assert!(r[j].angle_between(rotations[j]) < 2e-3, "{joint}");
        }
        let world = turns(rig, &r);
        let rest = turns(rig, &rig.local_rot);
        // the arm points where the person's does, level though the chair
        // leans the chest back
        let elbow = rig.names["mElbowLeft"];
        let arm = world[rig.names["mShoulderLeft"]] * rig.local_pos[elbow].normalize();
        assert!(arm.dot(raised) > 0.999, "{arm:?}");
        // and the head looks straight ahead, not where the chair turned it
        let head = rig.names["mHead"];
        assert!(world[head].angle_between(rest[head]) < 0.01);
    }

    #[test]
    fn the_voice_alone_leaves_the_eyes_and_brows() {
        let library = crate::scene::avatar::AvatarLibrary::load();
        let rig = &library.rig;
        let (mut rotations, positions) = seated(rig);
        let (eye, lid, jaw) = (rig.names["mEyeLeft"], rig.names["mFaceEyeLidUpperLeft"], rig.names["mFaceJaw"]);
        rotations[eye] = Quat::from_rotation_z(0.2);
        rotations[lid] = Quat::from_rotation_y(0.5);
        let mut shapes = [0.0; 52];
        shapes[blendshape("jawOpen").expect("shape")] = 1.0;
        let targets = Targets {
            shapes: Some(shapes),
            mouth_only: true,
            ..Targets::default()
        };
        let (r, p) = layer(rig, after(&targets))
            .over(rig, &rig.local_pos, &rotations, &positions)
            .expect("laid");
        assert!(r[eye].angle_between(rotations[eye]) < 2e-3 && r[lid].angle_between(rotations[lid]) < 2e-3);
        let brow = rig.names["mFaceEyebrowInnerLeft"];
        assert!(p[brow].distance(positions[brow]) < 1e-5);
        assert!(r[jaw].angle_between(rotations[jaw]) > 0.15);
    }

    #[test]
    fn looking_down_does_not_close_the_eyes_and_a_blink_does() {
        // looking down: the lid follows the eye, no more
        assert!(lid_closed(0.5, 0.8) < 0.25);
        assert!(lid_closed(0.6, 0.9) < 0.25);
        // a blink, looking ahead or down
        assert!(lid_closed(0.8, 0.1) > 0.9);
        assert!(lid_closed(0.8, 0.7) > 0.8);
        assert_eq!(lid_closed(1.0, 1.0), 1.0);
        assert_eq!(lid_closed(0.0, 0.0), 0.0);
        // never less closed for a stronger blink
        for down in [0.0, 0.5, 1.0] {
            let lids: Vec<f32> = (0..=20).map(|i| lid_closed(i as f32 / 20.0, down)).collect();
            assert!(lids.windows(2).all(|w| w[1] >= w[0]));
        }
    }

    #[test]
    fn slouching_stays_level_and_lying_down_goes_with_the_body() {
        let slouch = body_axes(Quat::from_rotation_z(1.0) * Quat::from_rotation_y(-0.4));
        assert!((slouch * Vec3::Z).z > 0.999);
        assert!(slouch.angle_between(Quat::from_rotation_z(1.0)) < 0.01);
        let lying = Quat::from_rotation_y(-1.5);
        assert!(body_axes(lying).angle_between(lying) < 0.01);
    }

    #[test]
    fn another_skeleton_s_pose_is_left_alone() {
        let library = crate::scene::avatar::AvatarLibrary::load();
        let rig = &library.rig;
        assert!(
            layer(rig, Shown::default())
                .over(rig, &rig.local_pos, &rig.local_rot[1..], &rig.local_pos)
                .is_none()
        );
    }

    #[test]
    fn lost_arms_glide_down_and_a_lost_face_fades() {
        let mut shown = Shown {
            arms: [[Vec3::Y; 2], [-Vec3::Y; 2]],
            face_weight: 1.0,
            ..Shown::default()
        };
        let calibration = Calibration::default();
        for _ in 0..200 {
            shown.ease(&Targets::default(), &calibration, 1.0 / 60.0);
        }
        assert!(shown.arms[0][0].z < -0.9 && shown.arms[1][0].z < -0.9);
        assert!(shown.face_weight < 0.01);
    }

    #[test]
    fn the_neutral_face_is_taken_off_the_expressions() {
        let mut shown = Shown::default();
        let mut calibration = Calibration::default();
        let smile = blendshape("mouthSmileLeft").expect("shape");
        calibration.shapes[smile] = 0.4;
        let mut shapes = [0.0; 52];
        shapes[smile] = 0.4;
        let targets = Targets {
            shapes: Some(shapes),
            ..Targets::default()
        };
        for _ in 0..200 {
            shown.ease(&targets, &calibration, 1.0 / 60.0);
        }
        assert!(shown.shape("mouthSmileLeft") < 0.01);
        shapes[smile] = 1.0;
        let targets = Targets {
            shapes: Some(shapes),
            ..Targets::default()
        };
        for _ in 0..200 {
            shown.ease(&targets, &calibration, 1.0 / 60.0);
        }
        assert!(shown.shape("mouthSmileLeft") > 0.95);
    }
}
