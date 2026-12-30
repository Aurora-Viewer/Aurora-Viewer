//! The models built into the viewer, and running one with tract.

use tract_onnx::prelude::*;
use tract_onnx::tract_hir::internal::*;
use tract_onnx::tract_hir::ops::math;

/// Google's MediaPipe models (Apache-2.0), converted from their .tflite
/// files with tf2onnx; NOTICE.md says where each comes from.
pub mod files {
    pub const FACE_DETECTOR: &[u8] = include_bytes!("../models/face_detector.onnx");
    pub const FACE_LANDMARKS: &[u8] = include_bytes!("../models/face_landmarks_detector.onnx");
    pub const FACE_BLENDSHAPES: &[u8] = include_bytes!("../models/face_blendshapes.onnx");
    pub const HAND_DETECTOR: &[u8] = include_bytes!("../models/hand_detector.onnx");
    pub const HAND_LANDMARKS: &[u8] = include_bytes!("../models/hand_landmarks_detector.onnx");
    pub const POSE_LANDMARKS: &[u8] = include_bytes!("../models/pose_landmarks_detector.onnx");
}

/// PRelu as `x + (slope - 1) * min(x, 0)`: tract's own compares, then picks,
/// value by value through its generic paths, most of these models' time;
/// these three operations have vector kernels.
#[derive(Debug, Clone, Hash, PartialEq, Eq)]
struct FastPrelu;

impl Expansion for FastPrelu {
    fn name(&self) -> StaticName {
        "FastPrelu".into()
    }

    fn rules<'r, 'p: 'r, 's: 'r>(&'s self, s: &mut Solver<'r>, inputs: &'p [TensorProxy], outputs: &'p [TensorProxy]) -> InferenceResult {
        check_input_arity(inputs, 2)?;
        check_output_arity(outputs, 1)?;
        s.equals(&inputs[0].datum_type, &outputs[0].datum_type)?;
        s.equals(&inputs[0].shape, &outputs[0].shape)?;
        Ok(())
    }

    fn wire(&self, name: &str, model: &mut TypedModel, inputs: &[OutletId]) -> TractResult<TVec<OutletId>> {
        let x = inputs[0];
        let mut slope = inputs[1];
        let fact = model.outlet_fact(x)?;
        let (rank, dt) = (fact.rank(), fact.datum_type);
        while model.outlet_fact(slope)?.rank() < rank {
            let axis = model.outlet_fact(slope)?.rank();
            slope = model.wire_node(format!("{name}.add-axis-{axis}"), AxisOp::Add(0), &[slope])?[0];
        }
        let scalar = |v: f32| tensor0(v).cast_to_dt(dt)?.into_owned().broadcast_into_rank(rank);
        let zero = model.add_const(format!("{name}.zero"), scalar(0.0)?)?;
        let one = model.add_const(format!("{name}.one"), scalar(1.0)?)?;
        let slope = model.wire_node(format!("{name}.slope"), math::sub(), &[slope, one])?[0];
        let below = model.wire_node(format!("{name}.below"), math::min(), &[x, zero])?[0];
        let bend = model.wire_node(format!("{name}.bend"), math::mul(), &[below, slope])?[0];
        model.wire_node(name, math::add(), &[x, bend])
    }
}

pub struct Model {
    plan: std::sync::Arc<TypedSimplePlan>,
    shape: Vec<usize>,
}

impl Model {
    /// Optimised for one input shape (a few hundred milliseconds: on the
    /// tracker's own thread).
    pub fn load(bytes: &[u8], shape: &[usize]) -> TractResult<Self> {
        Self::load_outputs(bytes, shape, None)
    }

    /// The same, giving only these of the file's outputs, in this order:
    /// what only the others need is never computed.
    pub fn load_outputs(bytes: &[u8], shape: &[usize], keep: Option<&[usize]>) -> TractResult<Self> {
        let mut onnx = tract_onnx::onnx();
        onnx.op_register.insert("PRelu", |_, _| Ok((expand(FastPrelu), vec![])));
        let mut model = onnx.model_for_read(&mut std::io::Cursor::new(bytes))?;
        if let Some(keep) = keep {
            let outputs = model.output_outlets()?.to_vec();
            let kept = keep
                .iter()
                .map(|&i| outputs.get(i).copied().with_context(|| format!("no output {i}")))
                .collect::<TractResult<Vec<_>>>()?;
            model.select_output_outlets(&kept)?;
        }
        let mut model = model
            .with_input_fact(0, f32::fact(shape).into())?
            .into_typed()?
            .into_decluttered()?;
        crate::depthwise::replace(&mut model)?;
        let plan = model.into_optimized()?.into_runnable()?;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The quicker PReLU and depthwise convolution, and the outputs left
    /// out, change nothing in what the models find.
    #[test]
    fn the_models_give_what_tract_alone_gives() {
        for (name, bytes, side, keep) in [
            ("face", files::FACE_LANDMARKS, 256usize, None),
            ("palm", files::HAND_DETECTOR, 192, None),
            ("hand", files::HAND_LANDMARKS, 224, None),
            ("pose", files::POSE_LANDMARKS, 256, Some(&crate::body::OUTPUTS[..])),
        ] {
            let shape = [1, side, side, 3];
            let input: Vec<f32> = (0..side * side * 3).map(|k| ((k * 31 + k / 97) % 251) as f32 / 251.0).collect();
            let tensor: Tensor = tract_ndarray::ArrayD::from_shape_vec(shape.to_vec(), input.clone())
                .expect("shape")
                .into();
            let stock = tract_onnx::onnx()
                .model_for_read(&mut std::io::Cursor::new(bytes))
                .and_then(|m| m.with_input_fact(0, f32::fact(shape).into()))
                .and_then(|m| m.into_optimized())
                .and_then(|m| m.into_runnable())
                .and_then(|m| m.run(tvec!(tensor.into())))
                .expect("tract");
            let ours = Model::load_outputs(bytes, &shape, keep).and_then(|m| m.run(input)).expect("ours");
            assert_eq!(ours.len(), keep.map_or(stock.len(), <[usize]>::len));
            for (i, ours) in ours.iter().enumerate() {
                let stock = stock[keep.map_or(i, |k| k[i])].to_plain_array_view::<f32>().expect("floats");
                assert_eq!(stock.len(), ours.len(), "{name} {i}");
                let largest = stock.iter().fold(1.0f32, |a, v| a.max(v.abs()));
                for (a, b) in stock.iter().zip(ours) {
                    assert!((a - b).abs() < 1e-4 * largest, "{name} {i}: {a} {b}");
                }
            }
        }
    }
}
