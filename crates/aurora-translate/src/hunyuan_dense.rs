// Follows modeling_hunyuan_v1_dense.py of Hugging Face transformers
// (huggingface/transformers, src/transformers/models/hunyuan_v1_dense/; see
// NOTICE.md). Original notice:
//
// Copyright (C) 2025 THL A29 Limited, a Tencent company and the HuggingFace Inc. team. All rights reserved.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! Quantized Hunyuan Dense (`hunyuan-dense`) GGUF loader (used by Tencent
//! Hy-MT3-1.8B and HY-MT1.5-1.8B).
//!
//! Follows Hugging Face `transformers`' `modeling_hunyuan_v1_dense.py`:
//! - NeoX split-half RoPE with `hunyuan-dense.rope.freq_base` (capped to
//!   [`HUNYUAN_CONTEXT`] positions to avoid allocating a 262k-position table);
//! - per-head Q/K RMSNorm (`attn_q_norm`, `attn_k_norm`) applied **after**
//!   RoPE (unlike Qwen3, which applies Q/K norm before RoPE);
//! - GQA causal attention with per-layer KV cache;
//! - SiLU SwiGLU MLP (`ffn_gate`, `ffn_up`, `ffn_down`) and tied
//!   `token_embd.weight` output head fallback.

use std::io::{Read, Seek};
use std::sync::Arc;

use candle_core::quantized::QTensor;
use candle_core::quantized::gguf_file::{self, Value};
use candle_core::{D, DType, Device, IndexOp, Module, Result, Tensor};
use candle_transformers::quantized_nn::RmsNorm;
use candle_transformers::utils::repeat_kv;

/// Context cap for Hunyuan Dense chat translation (same bound as `QWEN3_CONTEXT`).
pub const HUNYUAN_CONTEXT: usize = 4096;

const DEFAULT_ROPE_FREQ_BASE: f32 = 10_000.0;
const DEFAULT_RMS_EPS: f64 = 1e-5;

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
        let gate = self.gate.forward(xs)?.silu()?;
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
    fn new(head_dim: usize, max_seq_len: usize, rope_base: f32, device: &Device) -> Result<Self> {
        let half = head_dim / 2;
        let inv_freq: Vec<f32> = (0..head_dim)
            .step_by(2)
            .map(|i| 1.0f32 / rope_base.powf(i as f32 / head_dim as f32))
            .collect();
        let inv_freq = Tensor::new(inv_freq.as_slice(), device)?.reshape((1, half))?;
        let positions = Tensor::arange(0u32, max_seq_len as u32, device)?
            .to_dtype(DType::F32)?
            .reshape((max_seq_len, 1))?;
        let freqs = positions.matmul(&inv_freq)?;
        Ok(Self {
            cos: freqs.cos()?,
            sin: freqs.sin()?,
        })
    }

    /// Non-interleaved (NeoX split-half) RoPE matching Hugging Face
    /// `apply_rotary_pos_emb`.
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

fn causal_mask(q_len: usize, total_len: usize, offset: usize, device: &Device) -> Result<Tensor> {
    let mut data = vec![0.0f32; q_len * total_len];
    for i in 0..q_len {
        let q_pos = offset + i;
        let row = &mut data[i * total_len..(i + 1) * total_len];
        for (j, cell) in row.iter_mut().enumerate() {
            if j > q_pos {
                *cell = f32::NEG_INFINITY;
            }
        }
    }
    Tensor::from_vec(data, (1, 1, q_len, total_len), device)
}

#[derive(Debug, Clone)]
struct Layer {
    attn_norm: RmsNorm,
    q_proj: QMatMul,
    k_proj: QMatMul,
    v_proj: QMatMul,
    o_proj: QMatMul,
    q_norm: RmsNorm,
    k_norm: RmsNorm,
    ffn_norm: RmsNorm,
    mlp: Mlp,
    n_head: usize,
    n_kv_head: usize,
    head_dim: usize,
    attn_scale: f64,
    rotary: Arc<RotaryEmbedding>,
    kv_cache: Option<(Tensor, Tensor)>,
}

impl Layer {
    fn forward(&mut self, xs: &Tensor, offset: usize) -> Result<Tensor> {
        let (b_sz, seq_len, _) = xs.dims3()?;
        let normed = self.attn_norm.forward(xs)?;

        let q = self
            .q_proj
            .forward(&normed)?
            .reshape((b_sz, seq_len, self.n_head, self.head_dim))?
            .transpose(1, 2)?;
        let k = self
            .k_proj
            .forward(&normed)?
            .reshape((b_sz, seq_len, self.n_kv_head, self.head_dim))?
            .transpose(1, 2)?;
        let v = self
            .v_proj
            .forward(&normed)?
            .reshape((b_sz, seq_len, self.n_kv_head, self.head_dim))?
            .transpose(1, 2)?;

        // HunYuanDenseV1Attention applies RoPE first, then per-head Q/K RMSNorm.
        let q = self.rotary.apply(&q, offset)?;
        let k = self.rotary.apply(&k, offset)?;
        let q = self
            .q_norm
            .forward(&q.flatten(0, 2)?)?
            .reshape((b_sz, self.n_head, seq_len, self.head_dim))?;
        let k = self
            .k_norm
            .forward(&k.flatten(0, 2)?)?
            .reshape((b_sz, self.n_kv_head, seq_len, self.head_dim))?;

        let (k, v) = match &self.kv_cache {
            Some((k_prev, v_prev)) if offset > 0 => (Tensor::cat(&[k_prev, &k], 2)?, Tensor::cat(&[v_prev, &v], 2)?),
            _ => (k, v),
        };
        self.kv_cache = Some((k.clone(), v.clone()));

        let k_rep = repeat_kv(k, self.n_head / self.n_kv_head)?.contiguous()?;
        let v_rep = repeat_kv(v, self.n_head / self.n_kv_head)?.contiguous()?;
        let mut scores = (q.contiguous()?.matmul(&k_rep.transpose(2, 3)?)? * self.attn_scale)?;
        if seq_len > 1 {
            let total_len = k_rep.dim(2)?;
            let mask = causal_mask(seq_len, total_len, offset, xs.device())?;
            scores = scores.broadcast_add(&mask)?;
        }
        let probs = softmax_last_dim(&scores)?;
        let attn = probs
            .matmul(&v_rep)?
            .transpose(1, 2)?
            .reshape((b_sz, seq_len, self.n_head * self.head_dim))?;
        let xs = (xs + self.o_proj.forward(&attn)?)?;

        let normed2 = self.ffn_norm.forward(&xs)?;
        let ffn = self.mlp.forward(&normed2)?;
        xs + ffn
    }

    fn clear_kv_cache(&mut self) {
        self.kv_cache = None;
    }
}

pub struct ModelWeights {
    embed_tokens: Tensor,
    hidden_size: usize,
    layers: Vec<Layer>,
    norm: RmsNorm,
    lm_head: QMatMul,
    context: usize,
}

fn md_usize(content: &gguf_file::Content, key: &str) -> Result<usize> {
    match content.metadata.get(key) {
        Some(Value::U32(v)) => Ok(*v as usize),
        Some(Value::I32(v)) if *v >= 0 => Ok(*v as usize),
        Some(Value::U64(v)) => Ok(*v as usize),
        Some(Value::I64(v)) if *v >= 0 => Ok(*v as usize),
        Some(other) => candle_core::bail!("unexpected type for GGUF key `{key}`: {other:?}"),
        None => candle_core::bail!("missing GGUF metadata key `{key}`"),
    }
}

fn md_f32(content: &gguf_file::Content, key: &str) -> Option<f32> {
    match content.metadata.get(key)? {
        Value::F32(v) => Some(*v),
        Value::F64(v) => Some(*v as f32),
        Value::U32(v) => Some(*v as f32),
        Value::I32(v) => Some(*v as f32),
        _ => None,
    }
}

impl ModelWeights {
    pub fn from_gguf<R: Read + Seek>(content: &gguf_file::Content, reader: &mut R, device: &Device) -> Result<Self> {
        let block_count = md_usize(content, "hunyuan-dense.block_count")?;
        let hidden_size = md_usize(content, "hunyuan-dense.embedding_length")?;
        let n_head = md_usize(content, "hunyuan-dense.attention.head_count")?;
        let n_kv_head = md_usize(content, "hunyuan-dense.attention.head_count_kv")?;
        let head_dim = md_usize(content, "hunyuan-dense.attention.key_length").unwrap_or(hidden_size / n_head);
        let declared_context = md_usize(content, "hunyuan-dense.context_length").unwrap_or(HUNYUAN_CONTEXT);
        let context = declared_context.min(HUNYUAN_CONTEXT);
        let rms_eps = md_f32(content, "hunyuan-dense.attention.layer_norm_rms_epsilon")
            .map(f64::from)
            .unwrap_or(DEFAULT_RMS_EPS);
        let rope_freq_base = md_f32(content, "hunyuan-dense.rope.freq_base").unwrap_or(DEFAULT_ROPE_FREQ_BASE);

        let embed_qt = content.tensor(reader, "token_embd.weight", device)?;
        let embed_tokens = embed_qt.dequantize(device)?;
        let lm_head_qt = match content.tensor(reader, "output.weight", device) {
            Ok(qt) => qt,
            Err(_) => content.tensor(reader, "token_embd.weight", device)?,
        };
        let lm_head = QMatMul::from_qtensor(lm_head_qt)?;
        let norm = RmsNorm::from_qtensor(content.tensor(reader, "output_norm.weight", device)?, rms_eps)?;

        let rotary = Arc::new(RotaryEmbedding::new(head_dim, context, rope_freq_base, device)?);
        let attn_scale = 1.0 / (head_dim as f64).sqrt();

        let mut layers = Vec::with_capacity(block_count);
        for i in 0..block_count {
            let p = format!("blk.{i}");
            let attn_norm = RmsNorm::from_qtensor(content.tensor(reader, &format!("{p}.attn_norm.weight"), device)?, rms_eps)?;
            let q_proj = QMatMul::from_qtensor(content.tensor(reader, &format!("{p}.attn_q.weight"), device)?)?;
            let k_proj = QMatMul::from_qtensor(content.tensor(reader, &format!("{p}.attn_k.weight"), device)?)?;
            let v_proj = QMatMul::from_qtensor(content.tensor(reader, &format!("{p}.attn_v.weight"), device)?)?;
            let o_proj = QMatMul::from_qtensor(content.tensor(reader, &format!("{p}.attn_output.weight"), device)?)?;
            let q_norm = RmsNorm::from_qtensor(content.tensor(reader, &format!("{p}.attn_q_norm.weight"), device)?, rms_eps)?;
            let k_norm = RmsNorm::from_qtensor(content.tensor(reader, &format!("{p}.attn_k_norm.weight"), device)?, rms_eps)?;
            let ffn_norm = RmsNorm::from_qtensor(content.tensor(reader, &format!("{p}.ffn_norm.weight"), device)?, rms_eps)?;
            let mlp = Mlp {
                gate: QMatMul::from_qtensor(content.tensor(reader, &format!("{p}.ffn_gate.weight"), device)?)?,
                up: QMatMul::from_qtensor(content.tensor(reader, &format!("{p}.ffn_up.weight"), device)?)?,
                down: QMatMul::from_qtensor(content.tensor(reader, &format!("{p}.ffn_down.weight"), device)?)?,
            };
            layers.push(Layer {
                attn_norm,
                q_proj,
                k_proj,
                v_proj,
                o_proj,
                q_norm,
                k_norm,
                ffn_norm,
                mlp,
                n_head,
                n_kv_head,
                head_dim,
                attn_scale,
                rotary: rotary.clone(),
                kv_cache: None,
            });
        }

        Ok(Self {
            embed_tokens,
            hidden_size,
            layers,
            norm,
            lm_head,
            context,
        })
    }

    pub fn context(&self) -> usize {
        self.context
    }

    pub fn clear_kv_cache(&mut self) {
        for layer in &mut self.layers {
            layer.clear_kv_cache();
        }
    }

    pub fn forward(&mut self, input: &Tensor, offset: usize) -> Result<Tensor> {
        let (b_sz, seq_len) = input.dims2()?;
        let flat = input.flatten_all()?;
        let mut h = self
            .embed_tokens
            .index_select(&flat, 0)?
            .reshape((b_sz, seq_len, self.hidden_size))?;
        for layer in &mut self.layers {
            h = layer.forward(&h, offset)?;
        }
        let last = h.i((.., seq_len - 1, ..))?;
        let normed = self.norm.forward(&last)?;
        self.lm_head.forward(&normed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotary_embedding_preserves_norm_and_is_identity_at_pos_zero() {
        let rope = RotaryEmbedding::new(4, 8, 11_158_840.0, &Device::Cpu).expect("rope");
        let x = Tensor::from_vec(vec![1.0f32, 2.0, 3.0, 4.0], (1, 1, 1, 4), &Device::Cpu).unwrap();
        let at_zero = rope.apply(&x, 0).unwrap().flatten_all().unwrap().to_vec1::<f32>().unwrap();
        for (a, b) in at_zero.iter().zip([1.0f32, 2.0, 3.0, 4.0]) {
            assert!((a - b).abs() < 1e-5);
        }
        let at_five = rope.apply(&x, 5).unwrap().flatten_all().unwrap().to_vec1::<f32>().unwrap();
        let norm_in: f32 = [1.0f32, 2.0, 3.0, 4.0].iter().map(|v| v * v).sum();
        let norm_out: f32 = at_five.iter().map(|v| v * v).sum();
        assert!((norm_in - norm_out).abs() < 1e-4);
    }
}
