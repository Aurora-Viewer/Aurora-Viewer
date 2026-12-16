//! Webcam tracking for VTuber mode: the face (478 points and the 52 ARKit
//! expressions), both hands (21 points each) and the upper body (33
//! points), from one ordinary webcam; OpenSeeFace's face tracker
//! (`osf`), a VMC receiver for tracking apps (`vmc`), the mouth from the
//! microphone (`lipsync`) and the arms' depth from one camera (`depth`).
//!
//! The models are Google's MediaPipe ones (face_landmarker, hand_landmarker,
//! pose_landmarker_full; Apache-2.0, see NOTICE.md), converted once to ONNX
//! and built into the viewer: nothing is downloaded or installed at run
//! time, nothing leaves the PC. tract runs them on the CPU, each tracker on
//! its own thread, so the face keeps its own rate whatever the body costs.
//! The pipeline follows MediaPipe's graphs (detection, a rotated crop around
//! the region of interest, the landmark model, the next crop from the
//! landmarks); the pose detector is left out (its file does not convert):
//! the body's first crop is guessed from the face, which a webcam always
//! frames, and then follows the body's own landmarks as in MediaPipe.

pub mod anchors;
pub mod body;
pub mod capture;
pub mod depth;
pub mod face;
pub mod frame;
pub mod hands;
pub mod lipsync;
pub mod model;
pub mod osf;
pub mod roi;
pub mod tracker;
pub mod vmc;

pub use frame::Frame;
pub use tracker::{FaceEngine, Parts, Source, Status, Tracked, Tracker};

/// The 52 blendshapes of `face::Face::blendshapes`, in the model's order
/// (MediaPipe's face_blendshapes, the ARKit names). "Left" is the person's
/// own left, as a webcam that does not mirror sees them.
pub const BLENDSHAPES: [&str; 52] = [
    "_neutral",
    "browDownLeft",
    "browDownRight",
    "browInnerUp",
    "browOuterUpLeft",
    "browOuterUpRight",
    "cheekPuff",
    "cheekSquintLeft",
    "cheekSquintRight",
    "eyeBlinkLeft",
    "eyeBlinkRight",
    "eyeLookDownLeft",
    "eyeLookDownRight",
    "eyeLookInLeft",
    "eyeLookInRight",
    "eyeLookOutLeft",
    "eyeLookOutRight",
    "eyeLookUpLeft",
    "eyeLookUpRight",
    "eyeSquintLeft",
    "eyeSquintRight",
    "eyeWideLeft",
    "eyeWideRight",
    "jawForward",
    "jawLeft",
    "jawOpen",
    "jawRight",
    "mouthClose",
    "mouthDimpleLeft",
    "mouthDimpleRight",
    "mouthFrownLeft",
    "mouthFrownRight",
    "mouthFunnel",
    "mouthLeft",
    "mouthLowerDownLeft",
    "mouthLowerDownRight",
    "mouthPressLeft",
    "mouthPressRight",
    "mouthPucker",
    "mouthRight",
    "mouthRollLower",
    "mouthRollUpper",
    "mouthShrugLower",
    "mouthShrugUpper",
    "mouthSmileLeft",
    "mouthSmileRight",
    "mouthStretchLeft",
    "mouthStretchRight",
    "mouthUpperUpLeft",
    "mouthUpperUpRight",
    "noseSneerLeft",
    "noseSneerRight",
];

/// The index of a blendshape by name.
pub fn blendshape(name: &str) -> Option<usize> {
    BLENDSHAPES.iter().position(|n| *n == name)
}

pub(crate) fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x.clamp(-100.0, 100.0)).exp())
}
