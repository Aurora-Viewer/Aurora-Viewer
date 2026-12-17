// Follows modeling_m2m_100.py of Hugging Face transformers
// (huggingface/transformers, src/transformers/models/m2m_100/; see NOTICE.md).
// Original notice:
//
// Copyright 2021 The Fairseq Authors and The HuggingFace Inc. team. All rights reserved.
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

//! NLLB-200 (`M2M100ForConditionalGeneration`) safetensors loader and greedy
//! encoder-decoder inference in pure `candle-core`.
//!
//! Follows Hugging Face `transformers`' `modeling_m2m_100.py`:
//! - shared token embeddings scaled by `sqrt(d_model)` and tied to `lm_head`
//!   (evaluated as `shared @ last.t()` so the 256k × 1024 table is never
//!   copied for transposition);
//! - Fairseq sinusoidal positional embeddings (`offset = 2`, `half_dim - 1`
//!   frequency denominator);
//! - pre-LayerNorm encoder and decoder blocks with ReLU FFN (`fc1`, `fc2`);
//! - decoder self-attention KV cache and per-sentence precomputed
//!   cross-attention KV cache.

use std::collections::HashMap;
use std::path::Path;

use candle_core::{D, DType, Device, IndexOp, Result, Tensor};

/// Default attention heads for NLLB-200 (600M, 1.3B and 3.3B all use 16).
const DEFAULT_HEADS: usize = 16;
const MAX_POSITIONS: usize = 1024;
const PAD_ID: usize = 1;
const POS_OFFSET: usize = 2;
const LAYER_NORM_EPS: f64 = 1e-5;

pub const EOS_ID: u32 = 2;
pub const DECODER_START_ID: u32 = 2;

struct LayerNorm {
    weight: Tensor,
    bias: Tensor,
    eps: f64,
}

impl LayerNorm {
    fn load(tensors: &HashMap<String, Tensor>, prefix: &str) -> Result<Self> {
        Ok(Self {
            weight: req_f32(tensors, &format!("{prefix}.weight"))?,
            bias: req_f32(tensors, &format!("{prefix}.bias"))?,
            eps: LAYER_NORM_EPS,
        })
    }

    fn forward(&self, xs: &Tensor) -> Result<Tensor> {
        let mean = xs.mean_keepdim(D::Minus1)?;
        let centered = xs.broadcast_sub(&mean)?;
        let var = centered.sqr()?.mean_keepdim(D::Minus1)?;
        let normed = centered.broadcast_div(&(var + self.eps)?.sqrt()?)?;
        normed.broadcast_mul(&self.weight)?.broadcast_add(&self.bias)
    }
}

struct Linear {
    /// Pre-transposed `(in_dim, out_dim)` so matmul avoids transposing per step.
    weight_t: Tensor,
    bias: Tensor,
}

impl Linear {
    fn load(tensors: &HashMap<String, Tensor>, prefix: &str) -> Result<Self> {
        let weight = req_f32(tensors, &format!("{prefix}.weight"))?;
        let bias = req_f32(tensors, &format!("{prefix}.bias"))?;
        Ok(Self {
            weight_t: weight.t()?.contiguous()?,
            bias,
        })
    }

    fn forward(&self, xs: &Tensor) -> Result<Tensor> {
        xs.broadcast_matmul(&self.weight_t)?.broadcast_add(&self.bias)
    }
}

struct Attention {
    q_proj: Linear,
    k_proj: Linear,
    v_proj: Linear,
    out_proj: Linear,
    num_heads: usize,
    head_dim: usize,
    scale: f64,
}

impl Attention {
    fn load(tensors: &HashMap<String, Tensor>, prefix: &str, num_heads: usize, head_dim: usize) -> Result<Self> {
        Ok(Self {
            q_proj: Linear::load(tensors, &format!("{prefix}.q_proj"))?,
            k_proj: Linear::load(tensors, &format!("{prefix}.k_proj"))?,
            v_proj: Linear::load(tensors, &format!("{prefix}.v_proj"))?,
            out_proj: Linear::load(tensors, &format!("{prefix}.out_proj"))?,
            num_heads,
            head_dim,
            scale: 1.0 / (head_dim as f64).sqrt(),
        })
    }

    fn project_kv(&self, xs: &Tensor) -> Result<(Tensor, Tensor)> {
        let (b_sz, seq_len, _) = xs.dims3()?;
        let k = self
            .k_proj
            .forward(xs)?
            .reshape((b_sz, seq_len, self.num_heads, self.head_dim))?
            .transpose(1, 2)?
            .contiguous()?;
        let v = self
            .v_proj
            .forward(xs)?
            .reshape((b_sz, seq_len, self.num_heads, self.head_dim))?
            .transpose(1, 2)?
            .contiguous()?;
        Ok((k, v))
    }

    fn attend(&self, q_in: &Tensor, k: &Tensor, v: &Tensor, causal: bool) -> Result<Tensor> {
        let (b_sz, q_len, _) = q_in.dims3()?;
        let q = self
            .q_proj
            .forward(q_in)?
            .reshape((b_sz, q_len, self.num_heads, self.head_dim))?
            .transpose(1, 2)?
            .contiguous()?;
        let mut scores = (q.matmul(&k.transpose(2, 3)?)? * self.scale)?;
        if causal && q_len > 1 {
            let k_len = k.dim(2)?;
            let mask = causal_mask(q_len, k_len, q_in.device())?;
            scores = scores.broadcast_add(&mask)?;
        }
        let probs = softmax_last_dim(&scores)?;
        let out = probs
            .matmul(v)?
            .transpose(1, 2)?
            .reshape((b_sz, q_len, self.num_heads * self.head_dim))?;
        self.out_proj.forward(&out)
    }
}

struct EncoderLayer {
    self_attn: Attention,
    self_attn_norm: LayerNorm,
    final_norm: LayerNorm,
    fc1: Linear,
    fc2: Linear,
}

impl EncoderLayer {
    fn load(tensors: &HashMap<String, Tensor>, idx: usize, num_heads: usize, head_dim: usize) -> Result<Self> {
        let p = format!("model.encoder.layers.{idx}");
        Ok(Self {
            self_attn: Attention::load(tensors, &format!("{p}.self_attn"), num_heads, head_dim)?,
            self_attn_norm: LayerNorm::load(tensors, &format!("{p}.self_attn_layer_norm"))?,
            final_norm: LayerNorm::load(tensors, &format!("{p}.final_layer_norm"))?,
            fc1: Linear::load(tensors, &format!("{p}.fc1"))?,
            fc2: Linear::load(tensors, &format!("{p}.fc2"))?,
        })
    }

    fn forward(&self, xs: &Tensor) -> Result<Tensor> {
        let h = self.self_attn_norm.forward(xs)?;
        let (k, v) = self.self_attn.project_kv(&h)?;
        let attn = self.self_attn.attend(&h, &k, &v, false)?;
        let xs = (xs + attn)?;

        let h = self.final_norm.forward(&xs)?;
        let ffn = self.fc2.forward(&self.fc1.forward(&h)?.relu()?)?;
        xs + ffn
    }
}

struct DecoderLayer {
    self_attn: Attention,
    self_attn_norm: LayerNorm,
    encoder_attn: Attention,
    encoder_attn_norm: LayerNorm,
    final_norm: LayerNorm,
    fc1: Linear,
    fc2: Linear,
    self_kv: Option<(Tensor, Tensor)>,
    cross_kv: Option<(Tensor, Tensor)>,
}

impl DecoderLayer {
    fn load(tensors: &HashMap<String, Tensor>, idx: usize, num_heads: usize, head_dim: usize) -> Result<Self> {
        let p = format!("model.decoder.layers.{idx}");
        Ok(Self {
            self_attn: Attention::load(tensors, &format!("{p}.self_attn"), num_heads, head_dim)?,
            self_attn_norm: LayerNorm::load(tensors, &format!("{p}.self_attn_layer_norm"))?,
            encoder_attn: Attention::load(tensors, &format!("{p}.encoder_attn"), num_heads, head_dim)?,
            encoder_attn_norm: LayerNorm::load(tensors, &format!("{p}.encoder_attn_layer_norm"))?,
            final_norm: LayerNorm::load(tensors, &format!("{p}.final_layer_norm"))?,
            fc1: Linear::load(tensors, &format!("{p}.fc1"))?,
            fc2: Linear::load(tensors, &format!("{p}.fc2"))?,
            self_kv: None,
            cross_kv: None,
        })
    }

    fn prepare_cross(&mut self, encoder_out: &Tensor) -> Result<()> {
        self.cross_kv = Some(self.encoder_attn.project_kv(encoder_out)?);
        Ok(())
    }

    fn forward(&mut self, xs: &Tensor, offset: usize) -> Result<Tensor> {
        let h = self.self_attn_norm.forward(xs)?;
        let (k, v) = self.self_attn.project_kv(&h)?;
        let (k, v) = match &self.self_kv {
            Some((k_prev, v_prev)) if offset > 0 => (Tensor::cat(&[k_prev, &k], 2)?, Tensor::cat(&[v_prev, &v], 2)?),
            _ => (k, v),
        };
        let attn = self.self_attn.attend(&h, &k, &v, true)?;
        self.self_kv = Some((k, v));
        let xs = (xs + attn)?;

        let h = self.encoder_attn_norm.forward(&xs)?;
        let (cross_k, cross_v) = self
            .cross_kv
            .as_ref()
            .ok_or_else(|| candle_core::Error::Msg("NLLB cross-attention cache not prepared".to_owned()))?;
        let cross = self.encoder_attn.attend(&h, cross_k, cross_v, false)?;
        let xs = (xs + cross)?;

        let h = self.final_norm.forward(&xs)?;
        let ffn = self.fc2.forward(&self.fc1.forward(&h)?.relu()?)?;
        xs + ffn
    }
}

pub struct ModelWeights {
    shared: Tensor,
    d_model: usize,
    vocab_size: usize,
    embed_scale: f64,
    positions: Tensor,
    encoder_layers: Vec<EncoderLayer>,
    encoder_norm: LayerNorm,
    decoder_layers: Vec<DecoderLayer>,
    decoder_norm: LayerNorm,
}

fn req_f32(tensors: &HashMap<String, Tensor>, key: &str) -> Result<Tensor> {
    let t = tensors
        .get(key)
        .ok_or_else(|| candle_core::Error::Msg(format!("missing safetensors tensor `{key}`")))?;
    if t.dtype() == DType::F32 {
        Ok(t.clone())
    } else {
        t.to_dtype(DType::F32)
    }
}

fn softmax_last_dim(xs: &Tensor) -> Result<Tensor> {
    let max = xs.max_keepdim(D::Minus1)?;
    let exp = xs.broadcast_sub(&max)?.exp()?;
    let sum = exp.sum_keepdim(D::Minus1)?;
    exp.broadcast_div(&sum)
}

fn causal_mask(q_len: usize, k_len: usize, device: &Device) -> Result<Tensor> {
    let offset = k_len.saturating_sub(q_len);
    let mut data = vec![0.0f32; q_len * k_len];
    for i in 0..q_len {
        let q_pos = offset + i;
        let row = &mut data[i * k_len..(i + 1) * k_len];
        for (j, cell) in row.iter_mut().enumerate() {
            if j > q_pos {
                *cell = f32::NEG_INFINITY;
            }
        }
    }
    Tensor::from_vec(data, (1, 1, q_len, k_len), device)
}

/// Fairseq / Hugging Face `M2M100SinusoidalPositionalEmbedding::get_embedding`.
fn sinusoidal_positions(num_embeddings: usize, d_model: usize, device: &Device) -> Result<Tensor> {
    let half = d_model / 2;
    let step = (10_000.0f64.ln()) / ((half - 1) as f64);
    let freqs: Vec<f64> = (0..half).map(|i| (-(i as f64) * step).exp()).collect();
    let mut data = vec![0.0f32; num_embeddings * d_model];
    for pos in 0..num_embeddings {
        if pos == PAD_ID {
            continue;
        }
        let row = &mut data[pos * d_model..(pos + 1) * d_model];
        let p = pos as f64;
        for (j, &freq) in freqs.iter().enumerate() {
            let angle = p * freq;
            row[j] = angle.sin() as f32;
            row[half + j] = angle.cos() as f32;
        }
    }
    Tensor::from_vec(data, (num_embeddings, d_model), device)
}

fn count_layers(tensors: &HashMap<String, Tensor>, prefix: &str) -> usize {
    let mut n = 0;
    while tensors.contains_key(&format!("{prefix}.{n}.fc1.weight")) {
        n += 1;
    }
    n
}

impl ModelWeights {
    pub fn from_safetensors(path: &Path, device: &Device) -> Result<Self> {
        let tensors = candle_core::safetensors::load(path, device)?;
        let shared = req_f32(&tensors, "model.shared.weight")?;
        let (vocab_size, d_model) = shared.dims2()?;
        let num_heads = DEFAULT_HEADS;
        if !d_model.is_multiple_of(num_heads) {
            candle_core::bail!("NLLB d_model {d_model} is not divisible by {num_heads} heads");
        }
        let head_dim = d_model / num_heads;
        let enc_count = count_layers(&tensors, "model.encoder.layers");
        let dec_count = count_layers(&tensors, "model.decoder.layers");
        if enc_count == 0 || dec_count == 0 {
            candle_core::bail!("not an NLLB / M2M100 safetensors model (encoder={enc_count}, decoder={dec_count} layers)");
        }

        let mut encoder_layers = Vec::with_capacity(enc_count);
        for i in 0..enc_count {
            encoder_layers.push(EncoderLayer::load(&tensors, i, num_heads, head_dim)?);
        }
        let encoder_norm = LayerNorm::load(&tensors, "model.encoder.layer_norm")?;

        let mut decoder_layers = Vec::with_capacity(dec_count);
        for i in 0..dec_count {
            decoder_layers.push(DecoderLayer::load(&tensors, i, num_heads, head_dim)?);
        }
        let decoder_norm = LayerNorm::load(&tensors, "model.decoder.layer_norm")?;

        let positions = sinusoidal_positions(MAX_POSITIONS + POS_OFFSET + 1, d_model, device)?;

        Ok(Self {
            shared,
            d_model,
            vocab_size,
            embed_scale: (d_model as f64).sqrt(),
            positions,
            encoder_layers,
            encoder_norm,
            decoder_layers,
            decoder_norm,
        })
    }

    pub fn max_positions(&self) -> usize {
        MAX_POSITIONS
    }

    pub fn clear_kv_cache(&mut self) {
        for layer in &mut self.decoder_layers {
            layer.self_kv = None;
            layer.cross_kv = None;
        }
    }

    fn embed(&self, ids: &Tensor, offset: usize) -> Result<Tensor> {
        let (b_sz, seq_len) = ids.dims2()?;
        let flat = ids.flatten_all()?;
        let tok = self.shared.index_select(&flat, 0)?.reshape((b_sz, seq_len, self.d_model))?;
        let scaled = (tok * self.embed_scale)?;
        let pos = self.positions.narrow(0, offset + POS_OFFSET, seq_len)?.unsqueeze(0)?;
        scaled.broadcast_add(&pos)
    }

    /// Runs the encoder and caches cross-attention K/V projections on every
    /// decoder layer.
    pub fn encode(&mut self, ids: &Tensor) -> Result<()> {
        self.clear_kv_cache();
        let mut h = self.embed(ids, 0)?;
        for layer in &self.encoder_layers {
            h = layer.forward(&h)?;
        }
        let encoder_out = self.encoder_norm.forward(&h)?;
        for layer in &mut self.decoder_layers {
            layer.prepare_cross(&encoder_out)?;
        }
        Ok(())
    }

    /// Runs one decoder forward step (prefill or single token) and returns the
    /// last position's `(1, vocab_size)` logits.
    pub fn decode_step(&mut self, ids: &Tensor, offset: usize) -> Result<Tensor> {
        let (_b_sz, seq_len) = ids.dims2()?;
        let mut h = self.embed(ids, offset)?;
        for layer in &mut self.decoder_layers {
            h = layer.forward(&h, offset)?;
        }
        let last = h.i((.., seq_len - 1, ..))?;
        let normed = self.decoder_norm.forward(&last)?;
        // Evaluate tied lm_head as `shared @ normed.t()` to avoid copying the
        // 256k × d_model embedding matrix (~1 GiB).
        self.shared.matmul(&normed.t()?)?.reshape((1, self.vocab_size))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sinusoidal_positions_match_m2m100_formula_and_zero_pad() {
        let pos = sinusoidal_positions(8, 8, &Device::Cpu).expect("positions");
        let rows = pos.to_vec2::<f32>().unwrap();
        // pad_id = 1 is all zeros
        assert!(rows[PAD_ID].iter().all(|&v| v == 0.0));
        // position 2, dim 0 -> sin(2.0), dim 4 -> cos(2.0)
        assert!((rows[2][0] - 2.0f32.sin()).abs() < 1e-5);
        assert!((rows[2][4] - 2.0f32.cos()).abs() < 1e-5);
        // last frequency (j = half - 1) has wavelength 10000: freq = 1 / 10000
        assert!((rows[2][3] - (2.0f32 / 10_000.0).sin()).abs() < 1e-5);
        assert!((rows[2][7] - (2.0f32 / 10_000.0).cos()).abs() < 1e-5);
    }

    #[test]
    fn causal_mask_blocks_only_future_positions() {
        let mask = causal_mask(3, 3, &Device::Cpu).expect("mask");
        let rows = mask.squeeze(0).unwrap().squeeze(0).unwrap().to_vec2::<f32>().unwrap();
        assert_eq!(rows[0][0], 0.0);
        assert!(rows[0][1].is_infinite());
        assert_eq!(rows[1][0], 0.0);
        assert_eq!(rows[1][1], 0.0);
        assert!(rows[1][2].is_infinite());
        assert!(rows[2].iter().all(|&v| v == 0.0));
    }
}
