//! The face: BlazeFace to find it, the 478-point face mesh (with the irises)
//! inside a crop turned with the eyes, and the 52 expressions from 146 of
//! those points. Follows MediaPipe's face_landmarker graph
//! (face_detector_graph, face_landmarks_detector_graph,
//! face_blendshapes_graph): crop 1.5 times the face, squared on its long
//! side, rotated so the eyes (33 and 263) lie level, the next crop from
//! this frame's landmarks.

use crate::{
    anchors::{self, Detection},
    frame::Frame,
    model::{Model, files},
    roi::{self, Roi},
};
use glam::{Vec2, Vec3};
use tract_onnx::prelude::TractResult;

/// The points the expression model reads (face_blendshapes_graph.cc,
/// kLandmarksSubsetIdxs), in pixels.
pub const BLENDSHAPE_POINTS: [usize; 146] = [
    0, 1, 4, 5, 6, 7, 8, 10, 13, 14, 17, 21, 33, 37, 39, 40, 46, 52, 53, 54, 55, 58, 61, 63, 65, 66, 67, 70, 78, 80, 81, 82, 84, 87, 88,
    91, 93, 95, 103, 105, 107, 109, 127, 132, 133, 136, 144, 145, 146, 148, 149, 150, 152, 153, 154, 155, 157, 158, 159, 160, 161, 162,
    163, 168, 172, 173, 176, 178, 181, 185, 191, 195, 197, 234, 246, 249, 251, 263, 267, 269, 270, 276, 282, 283, 284, 285, 288, 291, 293,
    295, 296, 297, 300, 308, 310, 311, 312, 314, 317, 318, 321, 323, 324, 332, 334, 336, 338, 356, 361, 362, 365, 373, 374, 375, 377, 378,
    379, 380, 381, 382, 384, 385, 386, 387, 388, 389, 390, 397, 398, 400, 402, 405, 409, 415, 454, 466, 468, 469, 470, 471, 472, 473, 474,
    475, 476, 477,
];

/// Points of the mesh the trackers use by name. "Right" is the person's.
pub mod point {
    pub const FOREHEAD: usize = 10;
    pub const CHIN: usize = 152;
    pub const NOSE_TIP: usize = 1;
    pub const RIGHT_CHEEK: usize = 234;
    pub const LEFT_CHEEK: usize = 454;
    pub const RIGHT_EYE_OUTER: usize = 33;
    pub const RIGHT_EYE_INNER: usize = 133;
    pub const RIGHT_EYE_TOP: usize = 159;
    pub const RIGHT_EYE_BOTTOM: usize = 145;
    pub const LEFT_EYE_INNER: usize = 362;
    pub const LEFT_EYE_OUTER: usize = 263;
    pub const LEFT_EYE_TOP: usize = 386;
    pub const LEFT_EYE_BOTTOM: usize = 374;
    pub const RIGHT_IRIS: usize = 468;
    pub const LEFT_IRIS: usize = 473;
    pub const MOUTH_RIGHT: usize = 61;
    pub const MOUTH_LEFT: usize = 291;
    pub const LIP_TOP: usize = 13;
    pub const LIP_BOTTOM: usize = 14;
}

#[derive(Clone, Debug)]
pub struct Face {
    /// 478 points, the picture's pixels (z on x's scale, smaller nearer).
    pub landmarks: Vec<Vec3>,
    pub blendshapes: [f32; 52],
    pub presence: f32,
}

impl Face {
    /// The crop the next frame starts from.
    pub fn next_roi(&self) -> Option<Roi> {
        let l = &self.landmarks;
        let angle = roi::rotation(l[point::RIGHT_EYE_OUTER].truncate(), l[point::LEFT_EYE_OUTER].truncate(), 0.0);
        // MediaPipe takes the axis-aligned box of every point
        let (lo, hi) = l.iter().fold((Vec2::splat(f32::MAX), Vec2::splat(f32::MIN)), |(lo, hi), p| {
            (lo.min(p.truncate()), hi.max(p.truncate()))
        });
        Roi::from_box((lo + hi) * 0.5, hi - lo, angle, 1.5, Vec2::ZERO)
    }

    /// Forehead to chin, pixels: the face's size for the body's first guess.
    pub fn height(&self) -> f32 {
        self.landmarks[point::FOREHEAD]
            .truncate()
            .distance(self.landmarks[point::CHIN].truncate())
    }
}

pub struct Detector {
    model: Model,
    anchors: Vec<Vec2>,
}

impl Detector {
    pub fn load() -> TractResult<Self> {
        Ok(Self {
            model: Model::load(files::FACE_DETECTOR, &[1, 128, 128, 3])?,
            anchors: anchors::centers(128, &[8, 16, 16, 16]),
        })
    }

    /// The most confident face, if any, as the crop the mesh reads: BlazeFace
    /// reads the letterboxed picture in [-1, 1]; keypoints 0 and 1 are the
    /// right and left eyes.
    pub fn find(&self, frame: &Frame) -> TractResult<Option<Roi>> {
        let whole = Roi::whole(frame);
        let out = self.model.run(whole.crop(frame, 128, -1.0, 1.0))?;
        let found = anchors::decode(&out[0], &out[1], &self.anchors, 6, 128.0, 0.5);
        Ok(found.first().and_then(|d| detection_roi(&whole, d)))
    }
}

fn detection_roi(whole: &Roi, d: &Detection) -> Option<Roi> {
    let at = |p: Vec2| whole.to_image(p.x, p.y);
    let center = at(d.center);
    let extent = d.extent * whole.size;
    let angle = roi::rotation(at(d.keypoints[0]), at(d.keypoints[1]), 0.0);
    Roi::from_box(center, extent, angle, 1.5, Vec2::ZERO)
}

pub struct Tracker {
    detector: Detector,
    mesh: Model,
    blend: Model,
    roi: Option<Roi>,
}

impl Tracker {
    pub fn load() -> TractResult<Self> {
        Ok(Self {
            detector: Detector::load()?,
            mesh: Model::load(files::FACE_LANDMARKS, &[1, 256, 256, 3])?,
            blend: Model::load(files::FACE_BLENDSHAPES, &[1, 146, 2])?,
            roi: None,
        })
    }

    pub fn process(&mut self, frame: &Frame) -> TractResult<Option<Face>> {
        let roi = match self.roi {
            Some(roi) => roi,
            None => match self.detector.find(frame)? {
                Some(roi) => roi,
                None => return Ok(None),
            },
        };
        let out = self.mesh.run(roi.crop(frame, 256, 0.0, 1.0))?;
        let presence = crate::sigmoid(out[1].first().copied().unwrap_or(-100.0));
        if presence < 0.5 || out[0].len() < 478 * 3 {
            self.roi = None;
            return Ok(None);
        }
        let landmarks: Vec<Vec3> = out[0]
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| roi.landmark(Vec3::new(p[0], p[1], p[2]), 256.0))
            .collect();
        let points: Vec<f32> = BLENDSHAPE_POINTS.iter().flat_map(|&i| [landmarks[i].x, landmarks[i].y]).collect();
        let scores = self.blend.run(points)?;
        let mut blendshapes = [0.0; 52];
        for (b, s) in blendshapes.iter_mut().zip(scores[0].iter()) {
            *b = *s;
        }
        let face = Face {
            landmarks,
            blendshapes,
            presence,
        };
        self.roi = face.next_roi();
        Ok(Some(face))
    }

    /// Forget the face: the next frame looks for it again.
    pub fn reset(&mut self) {
        self.roi = None;
    }
}
