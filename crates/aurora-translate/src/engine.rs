//! The model and the generation loop: greedy decoding (temperature 0) on the
//! CPU, one line at a time.
//!
//! Threads: candle runs the quantized matmuls on its own pool, sized once by
//! the `CANDLE_NUM_THREADS` environment variable (else `RAYON_NUM_THREADS`,
//! else the physical cores), and the f32 work on the current rayon pool. The
//! caller sets the first and runs [`Engine::translate`] inside a rayon pool
//! of its own (see examples/spike.rs).

use std::fs::File;
use std::path::Path;
use std::time::{Duration, Instant};

use candle_core::quantized::gguf_file;
use candle_core::quantized::tokenizer::TokenizerFromGguf;
use candle_core::{D, DType, Device, Tensor};
use candle_transformers::models::quantized_qwen2::ModelWeights;
use tokenizers::Tokenizer;

use crate::Language;
use crate::clean::{clean_output, is_unchanged};
use crate::prompt::{END_OF_TEXT, IM_END, chat_prompt_parts, max_new_tokens, split_emote};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot open {path}: {source}")]
    Open { path: String, source: std::io::Error },
    #[error("model: {0}")]
    Candle(#[from] candle_core::Error),
    #[error("tokenizer: {0}")]
    Tokenizer(String),
    #[error("the tokenizer has no {0} token")]
    MissingToken(&'static str),
}

fn tokenizer_error(e: tokenizers::Error) -> Error {
    Error::Tokenizer(e.to_string())
}

/// One translated line and how long it took.
#[derive(Clone, Debug)]
pub struct Translation {
    /// The cleaned translation, `/me ` put back in front.
    pub text: String,
    /// The model's answer as decoded.
    pub raw: String,
    /// The answer only repeats the message (the Legacy Viewer then shows
    /// nothing).
    pub unchanged: bool,
    pub prompt_tokens: usize,
    pub generated_tokens: usize,
    /// The token budget ran out before the end-of-turn token.
    pub hit_limit: bool,
    /// Prompt processing and the first token.
    pub first_token: Duration,
    pub total: Duration,
}

pub struct Engine {
    model: ModelWeights,
    tokenizer: Tokenizer,
    device: Device,
    stop: [u32; 2],
}

impl Engine {
    /// Loads a Qwen2 GGUF model and its `tokenizer.json`.
    pub fn load(model_path: &Path, tokenizer_path: &Path) -> Result<Self, Error> {
        let tokenizer = Tokenizer::from_file(tokenizer_path).map_err(tokenizer_error)?;
        let device = Device::Cpu;
        let mut file = open(model_path)?;
        let content = gguf_file::Content::read(&mut file)?;
        let model = ModelWeights::from_gguf(content, &mut file, &device)?;
        let stop = [
            tokenizer.token_to_id(IM_END).ok_or(Error::MissingToken(IM_END))?,
            tokenizer.token_to_id(END_OF_TEXT).ok_or(Error::MissingToken(END_OF_TEXT))?,
        ];
        Ok(Self {
            model,
            tokenizer,
            device,
            stop,
        })
    }

    pub fn tokenizer(&self) -> &Tokenizer {
        &self.tokenizer
    }

    /// The token ids of a chat message, special tokens read as plain text:
    /// a `<|im_end|>` typed in chat stays a few ordinary tokens.
    pub fn encode_message(&mut self, text: &str) -> Result<Vec<u32>, Error> {
        self.tokenizer.set_encode_special_tokens(true);
        let ids = self.tokenizer.encode(text, false).map(|e| e.get_ids().to_vec());
        self.tokenizer.set_encode_special_tokens(false);
        ids.map_err(tokenizer_error)
    }

    fn encode_template(&self, text: &str) -> Result<Vec<u32>, Error> {
        Ok(self.tokenizer.encode(text, false).map_err(tokenizer_error)?.get_ids().to_vec())
    }

    /// Translates one chat line into `target`.
    pub fn translate(&mut self, message: &str, target: Language) -> Result<Translation, Error> {
        let start = Instant::now();
        let (emote, body) = split_emote(message.trim());
        let (before, after) = chat_prompt_parts(target);
        let message_ids = self.encode_message(body)?;
        let mut prompt = self.encode_template(&before)?;
        prompt.extend_from_slice(&message_ids);
        prompt.extend(self.encode_template(&after)?);
        let budget = max_new_tokens(message_ids.len());

        self.model.clear_kv_cache();
        let input = Tensor::new(prompt.as_slice(), &self.device)?.unsqueeze(0)?;
        let mut next = argmax(&self.model.forward(&input, 0)?)?;
        let first_token = start.elapsed();

        let mut generated = Vec::with_capacity(budget);
        let mut hit_limit = false;
        while !self.stop.contains(&next) {
            generated.push(next);
            if generated.len() >= budget {
                hit_limit = true;
                break;
            }
            let input = Tensor::new(&[next], &self.device)?.unsqueeze(0)?;
            next = argmax(&self.model.forward(&input, prompt.len() + generated.len() - 1)?)?;
        }
        let raw = self.tokenizer.decode(&generated, true).map_err(tokenizer_error)?;
        let cleaned = clean_output(&raw, body);
        let unchanged = is_unchanged(&cleaned, body);
        Ok(Translation {
            text: format!("{emote}{cleaned}"),
            raw,
            unchanged,
            prompt_tokens: prompt.len(),
            generated_tokens: generated.len(),
            hit_limit,
            first_token,
            total: start.elapsed(),
        })
    }
}

fn open(path: &Path) -> Result<File, Error> {
    File::open(path).map_err(|source| Error::Open {
        path: path.display().to_string(),
        source,
    })
}

fn argmax(logits: &Tensor) -> Result<u32, Error> {
    Ok(logits.squeeze(0)?.to_dtype(DType::F32)?.argmax(D::Minus1)?.to_scalar::<u32>()?)
}

/// The tokenizer candle builds from the GGUF's own metadata
/// (`tokenizer.ggml.*`), to check whether the model file alone is enough.
pub fn tokenizer_from_gguf(model_path: &Path) -> Result<Tokenizer, Error> {
    let mut file = open(model_path)?;
    let content = gguf_file::Content::read(&mut file)?;
    Ok(Tokenizer::from_gguf(&content)?)
}
