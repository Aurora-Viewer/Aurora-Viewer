//! The body: BlazePose GHUM 3D (pose_landmarker_full's landmark model), 33
//! points on the picture and the same in metres around the hips, plus two
//! points that place the next crop (MediaPipe's pose_landmarks_to_roi:
//! centred on point 33, the hips, twice the distance to point 34, × 1.25,
//! turned so that 33 → 34 points up).
//!
//! The pose detector is not used: the first crop is guessed from the face
//! (hips about four faces below it, the whole body some twelve faces tall,
//! as MediaPipe's detector frames it), or is the whole picture when the
//! face is too small to find, then refined twice on that frame from the
//! body's own points.

use crate::{
    face,
    frame::Frame,
    model::{Model, files},
    roi::{self, Roi},
};
use glam::{Vec2, Vec3};
use std::f32::consts::FRAC_PI_2;
use tract_onnx::prelude::TractResult;

/// BlazePose's points by name. "Left" is the person's.
pub mod point {
    pub const NOSE: usize = 0;
    pub const LEFT_EAR: usize = 7;
    pub const RIGHT_EAR: usize = 8;
    pub const LEFT_SHOULDER: usize = 11;
    pub const RIGHT_SHOULDER: usize = 12;
    pub const LEFT_ELBOW: usize = 13;
    pub const RIGHT_ELBOW: usize = 14;
    pub const LEFT_WRIST: usize = 15;
    pub const RIGHT_WRIST: usize = 16;
    pub const LEFT_PINKY: usize = 17;
    pub const RIGHT_PINKY: usize = 18;
    pub const LEFT_INDEX: usize = 19;
    pub const RIGHT_INDEX: usize = 20;
    pub const LEFT_HIP: usize = 23;
    pub const RIGHT_HIP: usize = 24;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Point {
    /// The picture's pixels (z on x's scale).
    pub image: Vec3,
    /// Metres from the hips' centre, the picture's axes (x right, y down,
    /// z away from the camera).
    pub world: Vec3,
    /// Seen, not hidden (0..1).
    pub visibility: f32,
    /// Inside the picture (0..1).
    pub presence: f32,
}

#[derive(Clone, Debug)]
pub struct Body {
    pub points: [Point; 33],
    pub presence: f32,
    next: Option<Roi>,
}

impl Body {
    /// A point both seen and in the picture.
    pub fn seen(&self, i: usize) -> bool {
        self.points[i].visibility > 0.5 && self.points[i].presence > 0.5
    }
}

/// The model's image points, presence and world points; its silhouette and
/// heat map, a third of its time, are not used.
pub(crate) const OUTPUTS: [usize; 3] = [0, 1, 4];

pub struct Tracker {
    faces: face::Detector,
    model: Model,
    roi: Option<Roi>,
}

impl Tracker {
    pub fn load() -> TractResult<Self> {
        Ok(Self {
            faces: face::Detector::load()?,
            model: Model::load_outputs(files::POSE_LANDMARKS, &[1, 256, 256, 3], Some(&OUTPUTS))?,
            roi: None,
        })
    }

    pub fn process(&mut self, frame: &Frame) -> TractResult<Option<Body>> {
        let mut passes = 1;
        let mut roi = match self.roi {
            Some(roi) => roi,
            None => {
                passes = 3;
                // a face too small for the short-range detector: a body
                // seen whole, which the whole picture frames
                self.faces.find(frame)?.map_or_else(|| Roi::whole(frame), |face| from_face(&face))
            }
        };
        let mut body = None;
        for _ in 0..passes {
            body = self.landmarks(frame, roi)?;
            match body.as_ref().and_then(|b| b.next) {
                Some(next) => roi = next,
                None => break,
            }
        }
        self.roi = body.as_ref().and_then(|b| b.next);
        Ok(body)
    }

    fn landmarks(&self, frame: &Frame, roi: Roi) -> TractResult<Option<Body>> {
        let out = self.model.run(roi.crop(frame, 256, 0.0, 1.0))?;
        let presence = out[1].first().copied().unwrap_or(0.0);
        if presence < 0.5 || out[0].len() < 39 * 5 || out[2].len() < 39 * 3 {
            return Ok(None);
        }
        let image: Vec<Vec3> = out[0]
            .as_chunks::<5>()
            .0
            .iter()
            .map(|p| roi.landmark(Vec3::new(p[0], p[1], p[2]), 256.0))
            .collect();
        let mut points = [Point::default(); 33];
        for (i, p) in points.iter_mut().enumerate() {
            let raw = &out[0][i * 5..i * 5 + 5];
            let w = &out[2][i * 3..i * 3 + 3];
            *p = Point {
                image: image[i],
                world: roi.unrotate(Vec3::new(w[0], w[1], w[2])),
                visibility: crate::sigmoid(raw[3]),
                presence: crate::sigmoid(raw[4]),
            };
        }
        let (hips, top) = (image[33].truncate(), image[34].truncate());
        let next = Roi::from_box(
            hips,
            Vec2::splat(2.0 * hips.distance(top)),
            roi::rotation(hips, top, FRAC_PI_2),
            1.25,
            Vec2::ZERO,
        );
        Ok(Some(Body { points, presence, next }))
    }

    pub fn reset(&mut self) {
        self.roi = None;
    }
}

/// The body's crop guessed from the face's: the face's crop is 1.5 faces
/// wide, the hips some four faces below its centre along its own down.
fn from_face(face: &Roi) -> Roi {
    let face_size = face.size / 1.5;
    let (s, c) = face.angle.sin_cos();
    let down = Vec2::new(-s, c);
    Roi {
        center: face.center + down * (4.0 * face_size),
        size: 12.0 * face_size,
        angle: face.angle,
    }
}
