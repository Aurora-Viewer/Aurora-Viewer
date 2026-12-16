//! The models built into the viewer, and running one with tract.

use tract_onnx::prelude::*;

/// Google's MediaPipe models (Apache-2.0), converted from their .tflite
/// files with tf2onnx; NOTICE.md says where each comes from.
pub mod files {
    pub const FACE_DETECTOR: &[u8] = include_bytes!("../models/face_detector.onnx");
    pub const FACE_LANDMARKS: &[u8] = include_bytes!("../models/face_landmarks_detector.onnx");
    pub const FACE_BLENDSHAPES: &[u8] = include_bytes!("../models/face_blendshapes.onnx");
    pub const HAND_DETECTOR: &[u8] = include_bytes!("../models/hand_detector.onnx");
    pub const HAND_LANDMARKS: &[u8] = include_bytes!("../models/hand_landmarks_detector.onnx");
    pub const POSE_LANDMARKS: &[u8] = include_bytes!("../models/pose_landmarks_detector.onnx");
    /// OpenSeeFace's (BSD-2-Clause): NOTICE.md.
    pub const OSF_DETECTOR: &[u8] = include_bytes!("../models/osf_detector.onnx");
    pub const OSF_LANDMARKS: &[u8] = include_bytes!("../models/osf_landmarks.onnx");
    pub const OSF_GAZE: &[u8] = include_bytes!("../models/osf_gaze.onnx");
}

pub struct Model {
    plan: std::sync::Arc<TypedSimplePlan>,
    shape: Vec<usize>,
}

impl Model {
    /// Optimised for one input shape (a few hundred milliseconds: on the
    /// tracker's own thread).
    pub fn load(bytes: &[u8], shape: &[usize]) -> TractResult<Self> {
        let plan = tract_onnx::onnx()
            .model_for_read(&mut std::io::Cursor::new(bytes))?
            .with_input_fact(0, f32::fact(shape).into())?
            .into_optimized()?
            .into_runnable()?;
        Ok(Self {
            plan,
            shape: shape.to_vec(),
        })
    }

    /// Every output, flattened.
    pub fn run(&self, input: Vec<f32>) -> TractResult<Vec<Vec<f32>>> {
        let tensor: Tensor = tract_ndarray::ArrayD::from_shape_vec(self.shape.clone(), input)?.into();
        let outputs = self.plan.run(tvec!(tensor.into()))?;
        outputs
            .iter()
            .map(|o| Ok(o.to_plain_array_view::<f32>()?.iter().copied().collect()))
            .collect()
    }
}
