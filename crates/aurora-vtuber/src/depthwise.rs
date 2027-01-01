//! Depthwise convolution (one small kernel per channel) for the trackers'
//! models. tract computes a kernel that reaches over the picture's edge
//! value by value, and on these models' 8 to 32 pixel wide layers most
//! kernels do. Here each channel is copied with its zero border, then every
//! output takes the same vector path.

use tract_onnx::prelude::*;
use tract_onnx::tract_core::ops::cnn::{Conv, KernelFormat};
use tract_onnx::tract_hir::internal::*;

/// Puts `Depthwise` in the place of the model's depthwise convolutions it
/// can compute; the others stay tract's.
pub fn replace(model: &mut TypedModel) -> TractResult<()> {
    for id in 0..model.nodes.len() {
        let Some(op) = Depthwise::of(model, id)? else { continue };
        let node = &model.nodes[id];
        TypedModelPatch::replace_single_op(model, node, &node.inputs[..1], op)?.apply(model)?;
    }
    Ok(())
}

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
struct Depthwise {
    /// channels × 1 × height × width
    kernel: Arc<Tensor>,
    /// One value, or one per channel.
    bias: Arc<Tensor>,
    channels: usize,
    input: [usize; 2],
    output: [usize; 2],
    /// Zeros above and to the left of the picture.
    before: [usize; 2],
    stride: [usize; 2],
    shape: TVec<usize>,
}

impl Depthwise {
    fn of(model: &TypedModel, id: usize) -> TractResult<Option<Self>> {
        let node = &model.nodes[id];
        let Some(conv) = node.op_as::<Conv>() else { return Ok(None) };
        let pool = &conv.pool_spec;
        let channels = pool.input_channels;
        let fact = model.outlet_fact(node.inputs[0])?;
        let (Some(kernel), Some(bias)) = (
            model.outlet_fact(node.inputs[1])?.konst.clone(),
            model.outlet_fact(node.inputs[2])?.konst.clone(),
        ) else {
            return Ok(None);
        };
        let Some(input) = fact.shape.as_concrete() else { return Ok(None) };
        let ours = conv.q_params.is_none()
            && conv.kernel_fmt == KernelFormat::OIHW
            && conv.group == channels
            && pool.output_channels == channels
            && pool.rank() == 2
            && pool.dilations().iter().all(|&d| d == 1)
            && !pool.data_format.c_is_last()
            && [fact.datum_type, kernel.datum_type(), bias.datum_type()]
                .iter()
                .all(|&t| t == f32::datum_type())
            && input.iter().product::<usize>() == channels * input[input.len() - 2..].iter().product::<usize>()
            && kernel.len() == channels * pool.kernel_shape.iter().product::<usize>()
            && (bias.len() == 1 || bias.len() == channels);
        if !ours {
            return Ok(None);
        }
        let input = [input[input.len() - 2], input[input.len() - 1]];
        let pads = pool.computed_padding(&input);
        let Some(shape) = node.outputs[0].fact.shape.as_concrete() else {
            return Ok(None);
        };
        Ok(Some(Self {
            kernel,
            bias,
            channels,
            input,
            output: [pads[0].convoluted, pads[1].convoluted],
            before: [pads[0].pad_before, pads[1].pad_before],
            stride: [pool.stride(0), pool.stride(1)],
            shape: shape.into(),
        }))
    }
}

impl Op for Depthwise {
    fn name(&self) -> StaticName {
        "AuroraDepthwise".into()
    }

    op_as_typed_op!();
}

impl EvalOp for Depthwise {
    op_out_of_plan!();

    fn eval(&self, _ctx: &EvalContext, inputs: TVec<TValue>) -> TractResult<TVec<TValue>> {
        let input = inputs[0].try_as_plain_ram()?;
        let kernel = self.kernel.try_as_plain_ram()?;
        let bias = self.bias.try_as_plain_ram()?;
        let mut out = Tensor::zero::<f32>(&self.shape)?;
        self.run(
            input.as_slice::<f32>()?,
            kernel.as_slice::<f32>()?,
            bias.as_slice::<f32>()?,
            out.try_as_plain_ram_mut()?.as_slice_mut::<f32>()?,
        );
        Ok(tvec!(out.into()))
    }
}

impl TypedOp for Depthwise {
    fn output_facts(&self, inputs: &[&TypedFact]) -> TractResult<TVec<TypedFact>> {
        ensure!(inputs.len() == 1 && inputs[0].datum_type == f32::datum_type());
        Ok(tvec!(f32::fact(&self.shape)))
    }

    as_op!();
}

impl Depthwise {
    fn run(&self, input: &[f32], kernel: &[f32], bias: &[f32], out: &mut [f32]) {
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: the processor has AVX2, checked just above.
            return unsafe { self.run_avx2(input, kernel, bias, out) };
        }
        self.run_on(input, kernel, bias, out);
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    fn run_avx2(&self, input: &[f32], kernel: &[f32], bias: &[f32], out: &mut [f32]) {
        self.run_on(input, kernel, bias, out);
    }

    #[inline(always)]
    fn run_on(&self, input: &[f32], kernel: &[f32], bias: &[f32], out: &mut [f32]) {
        let ([h, w], [oh, ow], [sy, sx]) = (self.input, self.output, self.stride);
        let taps = kernel.len() / self.channels;
        let kh = self.kernel_height();
        let kw = taps / kh;
        // the channel with its border, each row as `sx` runs of every
        // `sx`-th column: outputs side by side then read inputs side by side
        // (a row's end is computed as a whole block too, on zeros)
        let (rows, run) = ((oh - 1) * sy + kh, ow.next_multiple_of(BLOCK) + kw.div_ceil(sx));
        // where each of the kernel's values reads, from the output's place
        let taps_at: Vec<usize> = (0..taps).map(|k| (k / kw) * sx * run + (k % kw % sx) * run + k % kw / sx).collect();
        let mut plane = vec![0.0f32; rows * sx * run];
        for c in 0..self.channels {
            let picture = &input[c * h * w..(c + 1) * h * w];
            for (y, line) in picture.chunks_exact(w).enumerate() {
                let y = y + self.before[0];
                if y >= rows {
                    break;
                }
                let row = &mut plane[y * sx * run..(y + 1) * sx * run];
                if sx == 1 {
                    let n = w.min(run.saturating_sub(self.before[1]));
                    row[self.before[1]..self.before[1] + n].copy_from_slice(&line[..n]);
                } else {
                    for (x, v) in line.iter().enumerate() {
                        let x = x + self.before[1];
                        if x / sx < run {
                            row[(x % sx) * run + x / sx] = *v;
                        }
                    }
                }
            }
            let kernel = &kernel[c * taps..(c + 1) * taps];
            let bias = if bias.len() == 1 { bias[0] } else { bias[c] };
            for (y, line) in out[c * oh * ow..(c + 1) * oh * ow].chunks_exact_mut(ow).enumerate() {
                let from = &plane[y * sy * sx * run..];
                for (x, line) in line.chunks_mut(BLOCK).enumerate() {
                    let sum = block(&from[x * BLOCK..], kernel, bias, &taps_at);
                    line.copy_from_slice(&sum[..line.len()]);
                }
            }
        }
    }

    fn kernel_height(&self) -> usize {
        self.kernel.shape()[self.kernel.rank() - 2]
    }
}

/// Outputs computed side by side: two AVX2 registers.
const BLOCK: usize = 16;

#[inline(always)]
fn block(from: &[f32], kernel: &[f32], bias: f32, taps_at: &[usize]) -> [f32; BLOCK] {
    let mut sum = [bias; BLOCK];
    for (&weight, &at) in kernel.iter().zip(taps_at) {
        let from = &from[at..at + BLOCK];
        for i in 0..BLOCK {
            sum[i] += from[i] * weight;
        }
    }
    sum
}
