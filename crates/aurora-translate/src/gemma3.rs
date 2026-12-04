// Follows candle's quantized Gemma 3 (huggingface/candle, candle-transformers
// 0.11.1, src/models/quantized_gemma3.rs), dual-licensed MIT OR Apache-2.0 and
// used here under MIT. candle's licence and that file name no copyright holder:
// it is credited to the candle contributors (see NOTICE.md). Original notice:
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

//! Quantized Gemma 3 GGUF loader (including TranslateGemma).
//!
//! Kept in-crate instead of `candle_transformers::models::quantized_gemma3`
//! for three reasons:
//! - candle 0.11.1 allocates 131k-position RoPE tables per layer (~4.35 GiB
//!   for 34 layers), where two shared tables capped to [`GEMMA3_CONTEXT`]
//!   take ~4 MiB;
//! - candle 0.11.1 applies `silu` in the MLP instead of Gemma 3's GeGLU
//!   (`gelu`, the tanh approximation);
//! - candle 0.11.1 ignores `gemma3.rope.scaling.factor` on the global
//!   attention layers (linear scaling of 8× on the 4B / 12B / 27B models).

use std::io::{Read, Seek};
use std::sync::Arc;

use candle_core::quantized::QTensor;
use candle_core::quantized::gguf_file::{self, Value};
use candle_core::{D, DType, Device, IndexOp, Module, Result, Tensor};
use candle_transformers::quantized_nn::RmsNorm;
use candle_transformers::utils::repeat_kv;

/// Context cap for Gemma 3 chat translation (same bound as `QWEN3_CONTEXT`).
pub const GEMMA3_CONTEXT: usize = 4096;

const DEFAULT_SLIDING_WINDOW: usize = 1024;
const DEFAULT_SLIDING_WINDOW_PATTERN: usize = 6;
const DEFAULT_ROPE_FREQ_GLOBAL: f32 = 1_000_000.0;
const DEFAULT_ROPE_FREQ_LOCAL: f32 = 10_000.0;
const DEFAULT_RMS_EPS: f64 = 1e-6;

#[derive(Debug, Clone)]
struct QMatMul {
    inner: candle_core::quantized::QMatMul,
}

impl QMatMul {
    fn from_qtensor(qtensor: QTensor) -> Result<Self> {
        Ok(Self {
            inner: candle_core::quantized::QMatMul::from_qtensor(qtensor)?,
        })
    }

    fn forward(&self, xs: &Tensor) -> Result<Tensor> {
        self.inner.forward(xs)
    }
}

#[derive(Debug, Clone)]
struct Mlp {
    gate: QMatMul,
    up: QMatMul,
    down: QMatMul,
}

impl Mlp {
    fn forward(&self, xs: &Tensor) -> Result<Tensor> {
        // Gemma 3 uses GeGLU with the tanh GELU approximation (`Tensor::gelu`).
        let gate = self.gate.forward(xs)?.gelu()?;
        let up = self.up.forward(xs)?;
        self.down.forward(&(gate * up)?)
    }
}

#[derive(Debug, Clone)]
struct RotaryEmbedding {
    cos: Tensor,
    sin: Tensor,
}

impl RotaryEmbedding {
    fn new(head_dim: usize, max_seq_len: usize, rope_base: f32, scale_factor: f32, device: &Device) -> Result<Self> {
        let half = head_dim / 2;
        let scale = if scale_factor > 0.0 { scale_factor } else { 1.0 };
        let inv_freq: Vec<f32> = (0..head_dim)
            .step_by(2)
            .map(|i| 1.0f32 / (scale * rope_base.powf(i as f32 / head_dim as f32)))
            .collect();
        let inv_freq = Tensor::new(inv_freq.as_slice(), device)?.reshape((1, half))?;
        let positions = Tensor::arange(0u32, max_seq_len as u32, device)?
            .to_dtype(DType::F32)?
            .reshape((max_seq_len, 1))?;
        let freqs = positions.matmul(&inv_freq)?;
        let cos = freqs.cos()?;
        let sin = freqs.sin()?;
        Ok(Self { cos, sin })
    }

    /// Non-interleaved (NeoX split-half) RoPE used by Gemma 3.
    fn apply(&self, x: &Tensor, offset: usize) -> Result<Tensor> {
        let (_b_sz, _n_head, seq_len, head_dim) = x.dims4()?;
        let half = head_dim / 2;
        let cos = self.cos.narrow(0, offset, seq_len)?.reshape((1, 1, seq_len, half))?;
        let sin = self.sin.narrow(0, offset, seq_len)?.reshape((1, 1, seq_len, half))?;
        let x1 = x.narrow(D::Minus1, 0, half)?;
        let x2 = x.narrow(D::Minus1, half, half)?;
        let r1 = (x1.broadcast_mul(&cos)? - x2.broadcast_mul(&sin)?)?;
        let r2 = (x1.broadcast_mul(&sin)? + x2.broadcast_mul(&cos)?)?;
        Tensor::cat(&[&r1, &r2], D::Minus1)
    }
}

fn softmax_last_dim(xs: &Tensor) -> Result<Tensor> {
    let max = xs.max_keepdim(D::Minus1)?;
    let exp = xs.broadcast_sub(&max)?.exp()?;
    let sum = exp.sum_keepdim(D::Minus1)?;
    exp.broadcast_div(&sum)
}

fn attention_mask(q_len: usize, total_len: usize, offset: usize, sliding_window: Option<usize>, device: &Device) -> Result<Tensor> {
    let mut data = vec![0.0f32; q_len * total_len];
    for i in 0..q_len {
        let q_pos = offset + i;
        let row = &mut data[i * total_len..(i + 1) * total_len];
        for (j, cell) in row.iter_mut().enumerate() {
            let future = j > q_pos;
            let outside_window = sliding_window.is_some_and(|w| q_pos >= j + w);
            if future || outside_window {
                *cell = f32::NEG_INFINITY;
            }
        }
    }
    Tensor::from_vec(data, (1, 1, q_len, total_len), device)
}

#[derive(Debug, Clone)]
struct Layer {
    wq: QMatMul,
    wk: QMatMul,
    wv: QMatMul,
    wo: QMatMul,
    q_norm: RmsNorm,
    k_norm: RmsNorm,
    attn_norm: RmsNorm,
    post_attn_norm: RmsNorm,
    ffn_norm: RmsNorm,
    post_ffn_norm: RmsNorm,
    mlp: Mlp,
    n_head: usize,
    n_kv_head: usize,
    head_dim: usize,
    q_dim: usize,
    attn_scale: f64,
    sliding_window: Option<usize>,
    rope: Arc<RotaryEmbedding>,
    kv_cache: Option<(Tensor, Tensor)>,
}

impl Layer {
    fn forward_attn(&mut self, xs: &Tensor, offset: usize, device: &Device) -> Result<Tensor> {
        let (b_sz, seq_len, _) = xs.dims3()?;
        let q = self
            .wq
            .forward(xs)?
            .reshape((b_sz, seq_len, self.n_head, self.head_dim))?
            .transpose(1, 2)?
            .contiguous()?;
        let k = self
            .wk
            .forward(xs)?
            .reshape((b_sz, seq_len, self.n_kv_head, self.head_dim))?
            .transpose(1, 2)?
            .contiguous()?;
        let v = self
            .wv
            .forward(xs)?
            .reshape((b_sz, seq_len, self.n_kv_head, self.head_dim))?
            .transpose(1, 2)?
            .contiguous()?;

        let q = self.q_norm.forward(&q)?;
        let k = self.k_norm.forward(&k)?;
        let q = self.rope.apply(&q, offset)?;
        let k = self.rope.apply(&k, offset)?;

        let (k, v) = match &self.kv_cache {
            Some((k_cache, v_cache)) if offset > 0 => (Tensor::cat(&[k_cache, &k], 2)?, Tensor::cat(&[v_cache, &v], 2)?),
            _ => (k, v),
        };
        let total_len = k.dim(2)?;
        // During single-token decode on a sliding-window layer, keep only the
        // window's tail so attention never sees stale tokens and needs no mask.
        let (k, v, trimmed) = match self.sliding_window {
            Some(win) if seq_len == 1 && total_len > win => {
                let drop = total_len - win;
                (k.narrow(2, drop, win)?.contiguous()?, v.narrow(2, drop, win)?.contiguous()?, true)
            }
            _ => (k, v, false),
        };
        self.kv_cache = Some((k.clone(), v.clone()));

        let kv_groups = self.n_head / self.n_kv_head;
        let k = repeat_kv(k, kv_groups)?.contiguous()?;
        let v = repeat_kv(v, kv_groups)?.contiguous()?;

        let mut scores = (q.matmul(&k.transpose(2, 3)?)? * self.attn_scale)?;
        if seq_len > 1 && !trimmed {
            let mask = attention_mask(seq_len, k.dim(2)?, offset, self.sliding_window, device)?;
            scores = scores.broadcast_add(&mask)?;
        }
        let probs = softmax_last_dim(&scores)?;
        let out = probs.matmul(&v)?.transpose(1, 2)?.reshape((b_sz, seq_len, self.q_dim))?;
        self.wo.forward(&out)
    }

    fn forward(&mut self, xs: &Tensor, offset: usize, device: &Device) -> Result<Tensor> {
        let residual = xs;
        let h = self.attn_norm.forward(xs)?;
        let h = self.forward_attn(&h, offset, device)?;
        let h = self.post_attn_norm.forward(&h)?;
        let h = (h + residual)?;

        let residual = &h;
        let ffn = self.ffn_norm.forward(&h)?;
        let ffn = self.mlp.forward(&ffn)?;
        let ffn = self.post_ffn_norm.forward(&ffn)?;
        ffn + residual
    }
}

pub struct ModelWeights {
    tok_embeddings: Tensor,
    embedding_length: usize,
    embedding_scale: f64,
    layers: Vec<Layer>,
    norm: RmsNorm,
    output: QMatMul,
    context: usize,
}

fn md_u64(ct: &gguf_file::Content, key: &str) -> Option<u64> {
    match ct.metadata.get(key)? {
        Value::U8(v) => Some(u64::from(*v)),
        Value::I8(v) => u64::try_from(*v).ok(),
        Value::U16(v) => Some(u64::from(*v)),
        Value::I16(v) => u64::try_from(*v).ok(),
        Value::U32(v) => Some(u64::from(*v)),
        Value::I32(v) => u64::try_from(*v).ok(),
        Value::U64(v) => Some(*v),
        Value::I64(v) => u64::try_from(*v).ok(),
        _ => None,
    }
}

fn md_f32(ct: &gguf_file::Content, key: &str) -> Option<f32> {
    match ct.metadata.get(key)? {
        Value::F32(v) => Some(*v),
        Value::F64(v) => Some(*v as f32),
        _ => md_u64(ct, key).map(|v| v as f32),
    }
}

fn req_usize(ct: &gguf_file::Content, key: &str) -> Result<usize> {
    md_u64(ct, key)
        .map(|v| v as usize)
        .ok_or_else(|| candle_core::Error::Msg(format!("missing GGUF metadata key `{key}`")))
}

impl ModelWeights {
    pub fn from_gguf<R: Read + Seek>(ct: &gguf_file::Content, reader: &mut R, device: &Device) -> Result<Self> {
        let head_count = req_usize(ct, "gemma3.attention.head_count")?;
        let head_count_kv = req_usize(ct, "gemma3.attention.head_count_kv")?;
        let block_count = req_usize(ct, "gemma3.block_count")?;
        let embedding_length = req_usize(ct, "gemma3.embedding_length")?;
        let key_length = md_u64(ct, "gemma3.attention.key_length")
            .map(|v| v as usize)
            .unwrap_or(embedding_length / head_count);
        let rms_eps = md_f32(ct, "gemma3.attention.layer_norm_rms_epsilon").map_or(DEFAULT_RMS_EPS, f64::from);
        let sliding_window = md_u64(ct, "gemma3.attention.sliding_window")
            .map(|v| v as usize)
            .unwrap_or(DEFAULT_SLIDING_WINDOW);
        let sliding_pattern = md_u64(ct, "gemma3.attention.sliding_window_pattern")
            .or_else(|| md_u64(ct, "gemma3.attention.sliding_window_type"))
            .map(|v| v as usize)
            .unwrap_or(DEFAULT_SLIDING_WINDOW_PATTERN);
        let rope_global_base = md_f32(ct, "gemma3.rope.freq_base").unwrap_or(DEFAULT_ROPE_FREQ_GLOBAL);
        let rope_local_base = md_f32(ct, "gemma3.rope.local_freq_base").unwrap_or(DEFAULT_ROPE_FREQ_LOCAL);
        let scaling_type = ct
            .metadata
            .get("gemma3.rope.scaling.type")
            .and_then(|v| v.to_string().ok())
            .map(String::as_str);
        let rope_scaling = match scaling_type {
            None | Some("linear") => md_f32(ct, "gemma3.rope.scaling.factor").unwrap_or(1.0),
            _ => 1.0,
        };
        let context = md_u64(ct, "gemma3.context_length").map_or(GEMMA3_CONTEXT, |n| n.min(GEMMA3_CONTEXT as u64) as usize);
        let attn_scalar = md_f32(ct, "gemma3.attention.query_pre_attn_scalar").map_or(key_length as f64, f64::from);
        let attn_scale = 1.0 / attn_scalar.sqrt();
        let q_dim = head_count * key_length;

        let local_rope = Arc::new(RotaryEmbedding::new(key_length, context, rope_local_base, 1.0, device)?);
        let global_rope = Arc::new(RotaryEmbedding::new(key_length, context, rope_global_base, rope_scaling, device)?);

        let tok_embeddings = ct.tensor(reader, "token_embd.weight", device)?.dequantize(device)?;
        let norm = RmsNorm::from_qtensor(ct.tensor(reader, "output_norm.weight", device)?, rms_eps)?;
        let output_tensor = match ct.tensor(reader, "output.weight", device) {
            Ok(t) => t,
            Err(_) => ct.tensor(reader, "token_embd.weight", device)?,
        };
        let output = QMatMul::from_qtensor(output_tensor)?;

        let mut layers = Vec::with_capacity(block_count);
        for i in 0..block_count {
            let p = format!("blk.{i}");
            let is_sliding = sliding_pattern > 0 && !(i + 1).is_multiple_of(sliding_pattern);
            layers.push(Layer {
                wq: QMatMul::from_qtensor(ct.tensor(reader, &format!("{p}.attn_q.weight"), device)?)?,
                wk: QMatMul::from_qtensor(ct.tensor(reader, &format!("{p}.attn_k.weight"), device)?)?,
                wv: QMatMul::from_qtensor(ct.tensor(reader, &format!("{p}.attn_v.weight"), device)?)?,
                wo: QMatMul::from_qtensor(ct.tensor(reader, &format!("{p}.attn_output.weight"), device)?)?,
                q_norm: RmsNorm::from_qtensor(ct.tensor(reader, &format!("{p}.attn_q_norm.weight"), device)?, rms_eps)?,
                k_norm: RmsNorm::from_qtensor(ct.tensor(reader, &format!("{p}.attn_k_norm.weight"), device)?, rms_eps)?,
                attn_norm: RmsNorm::from_qtensor(ct.tensor(reader, &format!("{p}.attn_norm.weight"), device)?, rms_eps)?,
                post_attn_norm: RmsNorm::from_qtensor(ct.tensor(reader, &format!("{p}.post_attention_norm.weight"), device)?, rms_eps)?,
                ffn_norm: RmsNorm::from_qtensor(ct.tensor(reader, &format!("{p}.ffn_norm.weight"), device)?, rms_eps)?,
                post_ffn_norm: RmsNorm::from_qtensor(ct.tensor(reader, &format!("{p}.post_ffw_norm.weight"), device)?, rms_eps)?,
                mlp: Mlp {
                    gate: QMatMul::from_qtensor(ct.tensor(reader, &format!("{p}.ffn_gate.weight"), device)?)?,
                    up: QMatMul::from_qtensor(ct.tensor(reader, &format!("{p}.ffn_up.weight"), device)?)?,
                    down: QMatMul::from_qtensor(ct.tensor(reader, &format!("{p}.ffn_down.weight"), device)?)?,
                },
                n_head: head_count,
                n_kv_head: head_count_kv,
                head_dim: key_length,
                q_dim,
                attn_scale,
                sliding_window: is_sliding.then_some(sliding_window),
                rope: if is_sliding { local_rope.clone() } else { global_rope.clone() },
                kv_cache: None,
            });
        }

        Ok(Self {
            tok_embeddings,
            embedding_length,
            embedding_scale: (embedding_length as f64).sqrt(),
            layers,
            norm,
            output,
            context,
        })
    }

    pub fn context(&self) -> usize {
        self.context
    }

    pub fn clear_kv_cache(&mut self) {
        for layer in &mut self.layers {
            layer.kv_cache = None;
        }
    }

    pub fn forward(&mut self, ids: &Tensor, offset: usize) -> Result<Tensor> {
        let (b_sz, seq_len) = ids.dims2()?;
        let device = ids.device();
        let flat = ids.flatten_all()?;
        let mut h = self
            .tok_embeddings
            .index_select(&flat, 0)?
            .reshape((b_sz, seq_len, self.embedding_length))?;
        h = (h * self.embedding_scale)?;
        for layer in &mut self.layers {
            h = layer.forward(&h, offset, device)?;
        }
        let last = h.i((.., seq_len - 1, ..))?;
        let normed = self.norm.forward(&last)?;
        self.output.forward(&normed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sliding_window_mask_hides_future_and_stale_positions() {
        let mask = attention_mask(4, 4, 0, Some(2), &Device::Cpu).expect("mask");
        let rows = mask.squeeze(0).unwrap().squeeze(0).unwrap().to_vec2::<f32>().unwrap();
        // row 0: [0]
        assert_eq!(rows[0][0], 0.0);
        assert!(rows[0][1].is_infinite());
        // row 2 (window 2): positions 1 and 2 visible, 0 stale, 3 future
        assert!(rows[2][0].is_infinite());
        assert_eq!(rows[2][1], 0.0);
        assert_eq!(rows[2][2], 0.0);
        assert!(rows[2][3].is_infinite());
    }

    #[test]
    fn rotary_embedding_preserves_vector_norm() {
        let rope = RotaryEmbedding::new(8, 16, 10_000.0, 1.0, &Device::Cpu).expect("rope");
        let x = Tensor::from_vec(vec![1.0f32, 2.0, -1.0, 0.5, 0.25, -0.75, 1.5, -2.0], (1, 1, 1, 8), &Device::Cpu).unwrap();
        let rotated = rope.apply(&x, 5).expect("apply");
        let before: f32 = x.sqr().unwrap().sum_all().unwrap().to_scalar().unwrap();
        let after: f32 = rotated.sqr().unwrap().sum_all().unwrap().to_scalar().unwrap();
        assert!((before - after).abs() < 1e-4, "{before} vs {after}");
    }
}
