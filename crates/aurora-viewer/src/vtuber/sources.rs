//! The other tracking sources, read into the same `Targets` as MediaPipe:
//! OpenSeeFace's face (its 66 points, pupils and expressions) and a VMC app
//! (bones and expressions) — and the One Euro filter all of them go
//! through.

use super::retarget::Targets;
use aurora_vtuber::{blendshape, osf, vmc};
use glam::{Quat, Vec2, Vec3};
use std::collections::HashMap;

fn set(shapes: &mut [f32; 52], name: &str, value: f32) {
    if let Some(i) = blendshape(name) {
        shapes[i] = shapes[i].max(value.clamp(0.0, 1.0));
    }
}

/// OpenSeeFace's face: the head from its points (a turn from where the
/// nose sits between the jaw's sides, a nod from where it sits between the
/// eyes and the chin, a tilt from the eyes' line), the expressions from
/// its self-calibrating measures, the gaze from its pupils.
pub fn openseeface(t: &mut Targets, face: &osf::OsfFace) {
    let p = &face.points;
    let width = p[osf::point::JAW_LEFT].x - p[osf::point::JAW_RIGHT].x;
    if width.abs() < 1.0 {
        return;
    }
    let across = (p[osf::point::NOSE_TIP].x - p[osf::point::JAW_RIGHT].x) / width;
    let yaw = ((across - 0.5) * 2.0).clamp(-1.0, 1.0).asin() * 0.9;
    let eyes = (p[osf::point::RIGHT_EYE_OUTER] + p[osf::point::LEFT_EYE_OUTER]) * 0.5;
    let down = (p[osf::point::NOSE_TIP].y - eyes.y) / (p[osf::point::CHIN].y - eyes.y).max(1.0);
    let pitch = ((down - 0.42) * 2.2).clamp(-1.0, 1.0).asin();
    let line = p[osf::point::LEFT_EYE_OUTER] - p[osf::point::RIGHT_EYE_OUTER];
    let roll = -line.y.atan2(line.x);
    t.head = Some((Quat::from_rotation_z(yaw) * Quat::from_rotation_y(pitch) * Quat::from_rotation_x(roll)).normalize());

    let f = &face.features;
    let mut s = [0.0; 52];
    for (side, eye, brow, corner) in [
        ("Left", f.eye_left, f.brow_left, f.corner_left),
        ("Right", f.eye_right, f.brow_right, f.corner_right),
    ] {
        set(&mut s, &format!("eyeBlink{side}"), -eye);
        set(&mut s, &format!("eyeWide{side}"), eye * 0.6);
        set(&mut s, &format!("browOuterUp{side}"), brow);
        set(&mut s, &format!("browDown{side}"), -brow);
        set(&mut s, &format!("mouthSmile{side}"), -corner);
        set(&mut s, &format!("mouthFrown{side}"), corner * 0.6);
        set(&mut s, &format!("mouthStretch{side}"), f.mouth_wide * 0.6);
    }
    set(&mut s, "browInnerUp", (f.brow_left + f.brow_right) * 0.5);
    set(&mut s, "jawOpen", f.mouth_open);
    set(&mut s, "mouthPucker", -f.mouth_wide * 0.8);
    // the pupils between each eye's corners
    for (side, pupil, outer, inner) in [
        ("Right", face.pupils[0], osf::point::RIGHT_EYE_OUTER, osf::point::RIGHT_EYE_INNER),
        ("Left", face.pupils[1], osf::point::LEFT_EYE_OUTER, osf::point::LEFT_EYE_INNER),
    ] {
        let Some(pupil) = pupil else { continue };
        let (o, i) = (p[outer], p[inner]);
        let span = i - o;
        let length = span.length_squared().max(1.0);
        let along = (pupil - o).dot(span) / length - 0.5;
        let normal = Vec2::new(-span.y, span.x).normalize_or_zero();
        let below = (pupil - (o + i) * 0.5).dot(normal) / length.sqrt();
        set(&mut s, &format!("eyeLookIn{side}"), along * 4.0);
        set(&mut s, &format!("eyeLookOut{side}"), -along * 4.0);
        set(&mut s, &format!("eyeLookDown{side}"), below * 6.0);
        set(&mut s, &format!("eyeLookUp{side}"), -below * 6.0);
    }
    t.shapes = Some(s);
}

/// Both sides of a sided expression.
fn both(shapes: &mut [f32; 52], name: &str, value: f32) {
    set(shapes, &format!("{name}Left"), value);
    set(shapes, &format!("{name}Right"), value);
}

/// Unity's axes (x right, y up, z forward, left-handed) to the avatar's (x
/// forward, y left, z up): vectors as (z, -x, y); a rotation's axis turns
/// the same way and its angle changes sign with the handedness.
pub fn unity_quat(q: Quat) -> Quat {
    Quat::from_xyzw(-q.z, q.x, -q.y, q.w).normalize()
}

/// Unity's humanoid bones VMC names, their parent, and our joint.
const BONES: [(&str, &str, &str); 54] = [
    ("Hips", "", "mPelvis"),
    ("Spine", "Hips", "mTorso"),
    ("Chest", "Spine", "mChest"),
    ("UpperChest", "Chest", ""),
    ("Neck", "UpperChest", "mNeck"),
    ("Head", "Neck", "mHead"),
    ("LeftEye", "Head", "mEyeLeft"),
    ("RightEye", "Head", "mEyeRight"),
    ("LeftShoulder", "UpperChest", "mCollarLeft"),
    ("LeftUpperArm", "LeftShoulder", "mShoulderLeft"),
    ("LeftLowerArm", "LeftUpperArm", "mElbowLeft"),
    ("LeftHand", "LeftLowerArm", "mWristLeft"),
    ("RightShoulder", "UpperChest", "mCollarRight"),
    ("RightUpperArm", "RightShoulder", "mShoulderRight"),
    ("RightLowerArm", "RightUpperArm", "mElbowRight"),
    ("RightHand", "RightLowerArm", "mWristRight"),
    ("LeftUpperLeg", "Hips", "mHipLeft"),
    ("LeftLowerLeg", "LeftUpperLeg", "mKneeLeft"),
    ("LeftFoot", "LeftLowerLeg", "mAnkleLeft"),
    ("LeftToes", "LeftFoot", "mFootLeft"),
    ("RightUpperLeg", "Hips", "mHipRight"),
    ("RightLowerLeg", "RightUpperLeg", "mKneeRight"),
    ("RightFoot", "RightLowerLeg", "mAnkleRight"),
    ("RightToes", "RightFoot", "mFootRight"),
    ("LeftThumbProximal", "LeftHand", "mHandThumb1Left"),
    ("LeftThumbIntermediate", "LeftThumbProximal", "mHandThumb2Left"),
    ("LeftThumbDistal", "LeftThumbIntermediate", "mHandThumb3Left"),
    ("LeftIndexProximal", "LeftHand", "mHandIndex1Left"),
    ("LeftIndexIntermediate", "LeftIndexProximal", "mHandIndex2Left"),
    ("LeftIndexDistal", "LeftIndexIntermediate", "mHandIndex3Left"),
    ("LeftMiddleProximal", "LeftHand", "mHandMiddle1Left"),
    ("LeftMiddleIntermediate", "LeftMiddleProximal", "mHandMiddle2Left"),
    ("LeftMiddleDistal", "LeftMiddleIntermediate", "mHandMiddle3Left"),
    ("LeftRingProximal", "LeftHand", "mHandRing1Left"),
    ("LeftRingIntermediate", "LeftRingProximal", "mHandRing2Left"),
    ("LeftRingDistal", "LeftRingIntermediate", "mHandRing3Left"),
    ("LeftLittleProximal", "LeftHand", "mHandPinky1Left"),
    ("LeftLittleIntermediate", "LeftLittleProximal", "mHandPinky2Left"),
    ("LeftLittleDistal", "LeftLittleIntermediate", "mHandPinky3Left"),
    ("RightThumbProximal", "RightHand", "mHandThumb1Right"),
    ("RightThumbIntermediate", "RightThumbProximal", "mHandThumb2Right"),
    ("RightThumbDistal", "RightThumbIntermediate", "mHandThumb3Right"),
    ("RightIndexProximal", "RightHand", "mHandIndex1Right"),
    ("RightIndexIntermediate", "RightIndexProximal", "mHandIndex2Right"),
    ("RightIndexDistal", "RightIndexIntermediate", "mHandIndex3Right"),
    ("RightMiddleProximal", "RightHand", "mHandMiddle1Right"),
    ("RightMiddleIntermediate", "RightMiddleProximal", "mHandMiddle2Right"),
    ("RightMiddleDistal", "RightMiddleIntermediate", "mHandMiddle3Right"),
    ("RightRingProximal", "RightHand", "mHandRing1Right"),
    ("RightRingIntermediate", "RightRingProximal", "mHandRing2Right"),
    ("RightRingDistal", "RightRingIntermediate", "mHandRing3Right"),
    ("RightLittleProximal", "RightHand", "mHandPinky1Right"),
    ("RightLittleIntermediate", "RightLittleProximal", "mHandPinky2Right"),
    ("RightLittleDistal", "RightLittleIntermediate", "mHandPinky3Right"),
];

/// What a VMC app sent: each bone's turn from its rest (VRM models rest in
/// the T, as our skeleton does), in the avatar's axes, and its expressions.
pub fn vmc(t: &mut Targets, state: &vmc::State) {
    let mut world: HashMap<&str, Quat> = HashMap::new();
    for (name, parent, joint) in BONES.iter() {
        // a parent the app does not send (UpperChest often) passes its own
        // parent's turn on
        let above = if parent.is_empty() {
            Quat::IDENTITY
        } else {
            world.get(parent).copied().unwrap_or(Quat::IDENTITY)
        };
        let turn = match state.bones.get(*name) {
            Some(local) => (above * *local).normalize(),
            None => above,
        };
        world.insert(name, turn);
        if !joint.is_empty() && state.bones.contains_key(*name) {
            t.turns.push((joint, unity_quat(turn)));
        }
    }
    if !state.shapes.is_empty() {
        t.shapes = Some(vmc_shapes(&state.shapes));
    }
}

/// VRM's expressions (0.x presets, 1.0 names) or ARKit's 52 ("perfect
/// sync", any case) as the 52 the face uses.
pub fn vmc_shapes(sent: &HashMap<String, f32>) -> [f32; 52] {
    let mut s = [0.0; 52];
    let lower: HashMap<String, &str> = aurora_vtuber::BLENDSHAPES.iter().map(|n| (n.to_lowercase(), *n)).collect();
    for (name, &v) in sent {
        let key = name.to_lowercase();
        if let Some(arkit) = lower.get(&key) {
            set(&mut s, arkit, v);
            continue;
        }
        match key.as_str() {
            "blink" => both(&mut s, "eyeBlink", v * 1.0),
            "blink_l" | "blinkleft" => set(&mut s, "eyeBlinkLeft", v),
            "blink_r" | "blinkright" => set(&mut s, "eyeBlinkRight", v),
            "joy" | "happy" => {
                both(&mut s, "mouthSmile", v * 1.0);
                both(&mut s, "cheekSquint", v * 0.6);
            }
            "fun" | "relaxed" => both(&mut s, "mouthSmile", v * 0.6),
            "angry" => both(&mut s, "browDown", v * 1.0),
            "sorrow" | "sad" => {
                set(&mut s, "browInnerUp", v);
                both(&mut s, "mouthFrown", v * 0.8);
            }
            "surprised" => {
                set(&mut s, "browInnerUp", v);
                both(&mut s, "eyeWide", v * 1.0);
                set(&mut s, "jawOpen", v * 0.5);
            }
            "a" | "aa" => set(&mut s, "jawOpen", v),
            "i" | "ih" => {
                set(&mut s, "jawOpen", v * 0.3);
                both(&mut s, "mouthStretch", v * 0.6);
            }
            "u" | "ou" => {
                set(&mut s, "jawOpen", v * 0.2);
                set(&mut s, "mouthPucker", v * 0.8);
            }
            "e" | "ee" => {
                set(&mut s, "jawOpen", v * 0.5);
                both(&mut s, "mouthStretch", v * 0.3);
            }
            "o" | "oh" => {
                set(&mut s, "jawOpen", v * 0.7);
                set(&mut s, "mouthFunnel", v * 0.6);
            }
            "lookup" => both(&mut s, "eyeLookUp", v * 1.0),
            "lookdown" => both(&mut s, "eyeLookDown", v * 1.0),
            // the avatar's left: its left eye looks out, its right one in
            "lookleft" => {
                set(&mut s, "eyeLookOutLeft", v);
                set(&mut s, "eyeLookInRight", v);
            }
            "lookright" => {
                set(&mut s, "eyeLookOutRight", v);
                set(&mut s, "eyeLookInLeft", v);
            }
            _ => {}
        }
    }
    s
}

/// The One Euro filter (Casiez, Roussel and Vogel, CHI 2012), on a whole
/// vector at once: still, it smooths hard (no jitter); moving, its cutoff
/// rises with the speed (no lag). One per channel, by name.
#[derive(Default)]
pub struct Smoother {
    channels: HashMap<String, Channel>,
}

struct Channel {
    x: Vec<f32>,
    dx: Vec<f32>,
}

fn alpha(cutoff: f32, dt: f32) -> f32 {
    let r = std::f32::consts::TAU * cutoff * dt;
    r / (r + 1.0)
}

impl Smoother {
    /// `smoothing` 0: light (follows quick moves closely), 1: heavy.
    fn filter(&mut self, key: String, value: &[f32], dt: f32, smoothing: f32) -> Vec<f32> {
        let s = smoothing.clamp(0.0, 1.0);
        let min_cutoff = 2.5 + (0.35 - 2.5) * s;
        let beta = 1.2 + (0.25 - 1.2) * s;
        let Some(c) = self.channels.get_mut(&key).filter(|c| c.x.len() == value.len()) else {
            self.channels.insert(
                key,
                Channel {
                    x: value.to_vec(),
                    dx: vec![0.0; value.len()],
                },
            );
            return value.to_vec();
        };
        let dt = dt.clamp(1e-3, 0.5);
        let a_d = alpha(1.0, dt);
        for (i, v) in value.iter().enumerate() {
            let d = (v - c.x[i]) / dt;
            c.dx[i] += a_d * (d - c.dx[i]);
        }
        let speed = c.dx.iter().map(|d| d * d).sum::<f32>().sqrt();
        let a = alpha(min_cutoff + beta * speed, dt);
        for (i, v) in value.iter().enumerate() {
            c.x[i] += a * (v - c.x[i]);
        }
        c.x.clone()
    }

    fn vec3(&mut self, key: String, v: Vec3, dt: f32, s: f32, unit: bool) -> Vec3 {
        let f = self.filter(key, &v.to_array(), dt, s);
        let out = Vec3::new(f[0], f[1], f[2]);
        if unit { out.try_normalize().unwrap_or(v) } else { out }
    }

    fn quat(&mut self, key: String, q: Quat, dt: f32, s: f32) -> Quat {
        // the same hemisphere as before, or the filter would cross zero
        let q = match self.channels.get(&key) {
            Some(c) if c.x.len() == 4 && Quat::from_xyzw(c.x[0], c.x[1], c.x[2], c.x[3]).dot(q) < 0.0 => -q,
            _ => q,
        };
        let f = self.filter(key, &q.to_array(), dt, s);
        let out = Quat::from_xyzw(f[0], f[1], f[2], f[3]);
        if out.length_squared() > 1e-8 { out.normalize() } else { q }
    }

    /// The targets of one new reading, filtered; a part not seen this time
    /// starts afresh when it comes back.
    pub fn smooth(&mut self, mut t: Targets, dt: f32, s: f32) -> Targets {
        let mut seen: Vec<String> = Vec::new();
        let mut key = |name: String| {
            seen.push(name.clone());
            name
        };
        if let Some(h) = t.head {
            t.head = Some(self.quat(key("head".into()), h, dt, s));
        }
        if let Some(v) = t.shoulders {
            t.shoulders = Some(self.vec3(key("shoulders".into()), v, dt, s, false));
        }
        for side in 0..2 {
            if let Some(arm) = &mut t.arms[side] {
                for (b, dir) in arm.iter_mut().enumerate() {
                    *dir = self.vec3(key(format!("arm{side}{b}")), *dir, dt, s, true);
                }
            }
            if let Some((frame, fingers)) = &mut t.hands[side] {
                *frame = self.quat(key(format!("hand{side}")), *frame, dt, s);
                for (f, bones) in fingers.iter_mut().enumerate() {
                    for (b, dir) in bones.iter_mut().enumerate() {
                        *dir = self.vec3(key(format!("finger{side}{f}{b}")), *dir, dt, s, true);
                    }
                }
            }
        }
        if let Some(shapes) = &mut t.shapes {
            let f = self.filter(key("shapes".into()), shapes, dt, s);
            for (v, x) in shapes.iter_mut().zip(f) {
                *v = x.clamp(0.0, 1.0);
            }
        }
        for (joint, q) in &mut t.turns {
            *q = self.quat(key(format!("turn {joint}")), *q, dt, s);
        }
        self.channels.retain(|k, _| seen.contains(k));
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unity_turns_become_the_avatar_s() {
        // Unity's +90° about up turns forward (z) to the right (x): ours
        // turns forward (x) to the right (-y)
        let q = unity_quat(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2));
        assert!((q * Vec3::X - -Vec3::Y).length() < 1e-5, "{}", q * Vec3::X);
    }

    #[test]
    fn vrm_and_arkit_names_both_reach_the_face() {
        let sent: HashMap<String, f32> = [
            ("Blink_L".to_owned(), 1.0),
            ("A".to_owned(), 0.5),
            ("MouthSmileRight".to_owned(), 0.7),
        ]
        .into();
        let s = vmc_shapes(&sent);
        let v = |n: &str| s[blendshape(n).expect("name")];
        assert_eq!(v("eyeBlinkLeft"), 1.0);
        assert_eq!(v("eyeBlinkRight"), 0.0);
        assert_eq!(v("jawOpen"), 0.5);
        assert_eq!(v("mouthSmileRight"), 0.7);
    }

    #[test]
    fn the_filter_holds_still_through_jitter_and_follows_a_move() {
        let mut f = Smoother::default();
        let mut last = 0.0;
        for i in 0..60 {
            let jitter = if i % 2 == 0 { 0.01 } else { -0.01 };
            last = f.filter("x".into(), &[jitter], 1.0 / 30.0, 0.5)[0];
        }
        assert!(last.abs() < 0.004, "{last}");
        for _ in 0..10 {
            last = f.filter("x".into(), &[1.0], 1.0 / 30.0, 0.5)[0];
        }
        assert!(last > 0.9, "{last}");
    }

    #[test]
    fn every_vmc_bone_maps_to_a_skeleton_name() {
        let state = vmc::State {
            bones: BONES.iter().map(|(n, _, _)| (n.to_string(), Quat::IDENTITY)).collect(),
            ..Default::default()
        };
        let mut t = Targets::default();
        vmc(&mut t, &state);
        assert_eq!(t.turns.len(), 53);
        assert!(
            t.turns
                .iter()
                .all(|(j, q)| j.starts_with('m') && q.abs_diff_eq(Quat::IDENTITY, 1e-6))
        );
    }
}
