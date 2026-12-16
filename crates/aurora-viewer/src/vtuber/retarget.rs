//! From the webcam's tracked points to our avatar's joints: an Aurora
//! addition. Everything here is drawn on our screen only,
//! as a poser layer: nothing is sent, other residents see the avatar as
//! before.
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
        if let Some(face) = &tracked.osf {
            super::sources::openseeface(&mut t, &face.value);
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
    shapes: [f32; 52],
    face_weight: f32,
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
            shapes: [0.0; 52],
            face_weight: 0.0,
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
        let chest = t
            .shoulders
            .and_then(Vec3::try_normalize)
            .map_or(Quat::IDENTITY, |s| Quat::from_rotation_arc(Vec3::Y, s));
        // the chest leans and turns no further than a person sitting does
        let chest = Quat::IDENTITY.slerp(chest, 0.8);
        self.chest = self.chest.slerp(chest, if t.shoulders.is_some() { k } else { slow });
        self.lean += (t.lean.unwrap_or(0.0) - self.lean) * if t.lean.is_some() { k } else { slow };
        for side in SIDES {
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
    /// A turn of the whole joint from its rest, in the avatar's axes.
    Turn(Quat, f32),
    /// Aim the bone (its rest direction in its own frame) at a direction.
    Aim(Vec3, Vec3, f32),
    /// A turn in the joint's own frame, on top of its rest.
    Local(Quat),
}

/// The pose to draw: `base` (the avatar's shape, its joints' rest
/// positions and scales) with the tracked joints turned and the face bones
/// moved.
pub fn apply(rig: &Rig, joints: &Joints, base: &SubjectPose, shown: &Shown) -> SubjectPose {
    let n = rig.len();
    let mut pose = base.clone();
    pose.rotations.clone_from(&rig.local_rot);
    pose.origin.clone_from(&rig.local_rot);
    // the rest pose's world turns and positions, in the avatar's axes
    let mut rest = vec![Quat::IDENTITY; n];
    let mut at = vec![Vec3::ZERO; n];
    for &j in &rig.order {
        match rig.parent[j] {
            Some(p) => {
                rest[j] = (rest[p] * rig.local_rot[j]).normalize();
                at[j] = at[p] + rest[p] * base.positions[j];
            }
            None => {
                rest[j] = rig.local_rot[j];
                at[j] = base.positions[j];
            }
        }
    }
    // a bone's direction in its own frame: to its child, or (the last of
    // a finger) the way its parent pointed
    let bone_dir = |j: usize, child: Option<usize>| -> Vec3 {
        let d = child.map_or_else(|| rig.local_rot[j].inverse() * base.positions[j], |c| base.positions[c]);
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
    set(joints.torso, Drive::Turn(lean * Quat::IDENTITY.slerp(shown.chest, 0.4), 1.0));
    set(joints.chest, Drive::Turn(lean * lean * shown.chest, 1.0));
    set(joints.neck, Drive::Turn(shown.chest.slerp(shown.head, 0.4), 1.0));
    set(joints.head, Drive::Turn(shown.head, 1.0));
    for side in SIDES {
        let [shoulder, elbow, wrist] = joints.arm[side];
        if let (Some(s), Some(e), Some(w)) = (shoulder, elbow, wrist) {
            set(Some(s), Drive::Aim(bone_dir(s, Some(e)), shown.arms[side][0], 1.0));
            set(Some(e), Drive::Aim(bone_dir(e, Some(w)), shown.arms[side][1], 1.0));
        }
        let weight = shown.hand_weight[side];
        if weight > 0.001 {
            let rest_frame = match (wrist, joints.middle_base[side], joints.index_base[side], joints.pinky_base[side]) {
                (Some(w), Some(m), Some(i), Some(p)) => basis(at[m] - at[w], at[i] - at[p]),
                _ => None,
            };
            if let (Some(w), Some(rest_frame)) = (wrist, rest_frame) {
                set(Some(w), Drive::Turn(shown.hands[side] * rest_frame.inverse(), weight));
            }
            for (f, bones) in joints.fingers[side].iter().enumerate() {
                for b in 0..3 {
                    let Some(j) = bones[b] else { continue };
                    let child = bones.get(b + 1).copied().flatten();
                    set(Some(j), Drive::Aim(bone_dir(j, child), shown.fingers[side][f][b], weight));
                }
            }
        }
        // the eyes, the eyelids
        let l = SIDE_NAMES[side];
        let y = if side == 0 { 1.0 } else { -1.0 };
        let look = Quat::from_rotation_z(y * 0.4 * (shown.shape(&format!("eyeLookOut{l}")) - shown.shape(&format!("eyeLookIn{l}"))))
            * Quat::from_rotation_y(0.35 * (shown.shape(&format!("eyeLookDown{l}")) - shown.shape(&format!("eyeLookUp{l}"))));
        set(joints.eyes[side], Drive::Local(look));
        let blink = shown.shape(&format!("eyeBlink{l}"));
        let squint = shown.shape(&format!("eyeSquint{l}"));
        let wide = shown.shape(&format!("eyeWide{l}"));
        set(
            joints.lid_upper[side],
            Drive::Local(Quat::from_rotation_y(0.6 * blink + 0.15 * squint - 0.15 * wide)),
        );
        set(
            joints.lid_lower[side],
            Drive::Local(Quat::from_rotation_y(-0.15 * blink - 0.1 * squint)),
        );
    }
    let jaw = Quat::from_rotation_y(0.22 * shown.shape("jawOpen"))
        * Quat::from_rotation_z(0.1 * (shown.shape("jawLeft") - shown.shape("jawRight")));
    set(joints.jaw, Drive::Local(jaw));
    // a VMC app's joints, over everything else
    for (joint, (turn, weight)) in &shown.turns {
        set(rig.names.get(*joint).copied(), Drive::Turn(*turn, *weight));
    }

    let mut world = vec![Quat::IDENTITY; n];
    for &j in &rig.order {
        let parent = rig.parent[j].map_or(Quat::IDENTITY, |p| world[p]);
        let inherited = (parent * rig.local_rot[j]).normalize();
        let turned = match &drives[j] {
            None => inherited,
            Some(Drive::Turn(q, weight)) => inherited.slerp((*q * rest[j]).normalize(), *weight),
            Some(Drive::Aim(dir, target, weight)) => {
                let now = inherited * *dir;
                let aimed = (Quat::from_rotation_arc(now.normalize(), target.normalize()) * inherited).normalize();
                inherited.slerp(aimed, *weight)
            }
            Some(Drive::Local(q)) => (inherited * *q).normalize(),
        };
        pose.rotations[j] = (parent.inverse() * turned).normalize();
        world[j] = (parent * pose.rotations[j]).normalize();
    }
    for &(j, bone) in &joints.moved {
        let name = rig.canonical_names.get(j).map_or("", String::as_str);
        let mut moved = face_moves(bone, shown, usize::from(name.ends_with("Right")));
        // the middle of a lip does not slide sideways
        if name.ends_with("Center") {
            moved.y = 0.0;
        }
        pose.positions[j] = base.positions[j] + moved;
    }
    pose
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
