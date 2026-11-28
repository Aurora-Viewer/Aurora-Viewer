//! The model and the generation loop: greedy decoding (temperature 0) on the
//! CPU, one line at a time.
//!
//! Threads: candle runs the quantized matmuls on its own pool, sized once by
//! the `CANDLE_NUM_THREADS` environment variable (`threads.rs`), and the f32
//! work on the current rayon pool: every call goes through a pool of the
//! caller's (`worker.rs`, examples/spike.rs), the load included.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use candle_core::quantized::gguf_file;
use candle_core::quantized::tokenizer::TokenizerFromGguf;
use candle_core::{D, DType, Device, Tensor};
use candle_transformers::models::quantized_qwen2::ModelWeights;
use tokenizers::Tokenizer;

use crate::Language;
use crate::clean::clean_output;
use crate::prompt::{END_OF_TEXT, IM_END, chat_prompt_parts, max_new_tokens, split_emote};
use crate::validate::{self, Discard};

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
    #[error("this model's architecture ({0}) is not supported")]
    Unsupported(String),
}

/// The model families the engine loads, told by the GGUF's
/// `general.architecture`: each is a candle loader, a chat template and its
/// stop tokens (`prompt.rs`). A file chosen by hand is read the same way as
/// a downloaded one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Architecture {
    /// Qwen2 and Qwen2.5 (candle's `quantized_qwen2`).
    Qwen2,
}

impl Architecture {
    pub const ALL: [Architecture; 1] = [Architecture::Qwen2];

    /// The value of `general.architecture`.
    pub fn gguf_name(self) -> &'static str {
        match self {
            Architecture::Qwen2 => "qwen2",
        }
    }

    pub fn from_gguf_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.gguf_name() == name)
    }

    /// The family of a GGUF; one that names none is taken as Qwen2, the
    /// files this engine was written for.
    fn of(content: &gguf_file::Content) -> Result<Self, Error> {
        match content.metadata.get("general.architecture").and_then(|v| v.to_string().ok()) {
            Some(name) => Self::from_gguf_name(name).ok_or_else(|| Error::Unsupported(name.clone())),
            None => Ok(Architecture::Qwen2),
        }
    }
}

fn tokenizer_error(e: tokenizers::Error) -> Error {
    Error::Tokenizer(e.to_string())
}

/// One translated line and how long it took.
#[derive(Clone, Debug)]
pub struct Translation {
    /// The cleaned translation, `/me ` put back in front.
    pub text: String,
    /// The cleaned translation alone, without the emote prefix.
    pub body: String,
    /// The model's answer as decoded.
    pub raw: String,
    /// Whether it may be shown (`validate::check`).
    pub verdict: Result<(), Discard>,
    pub prompt_tokens: usize,
    pub generated_tokens: usize,
    /// The token budget ran out before the end-of-turn token.
    pub hit_limit: bool,
    /// The caller asked to stop before the end (feature turned off, the
    /// request cancelled): `text` is a part, never to be shown.
    pub aborted: bool,
    /// Prompt processing and the first token.
    pub first_token: Duration,
    pub total: Duration,
}

pub struct Engine {
    model: ModelWeights,
    tokenizer: Tokenizer,
    device: Device,
    stop: [u32; 2],
    /// Where the tokenizer came from, for the log.
    pub tokenizer_source: TokenizerSource,
}

/// The tokenizer used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokenizerSource {
    /// A `tokenizer.json`.
    File(PathBuf),
    /// Built by candle from the GGUF's own metadata (`tokenizer.ggml.*`):
    /// the same ids as Qwen's `tokenizer.json` on whole prompts, special
    /// tokens included (examples/spike.rs, "Tokenizer").
    Gguf,
}

/// The `tokenizer.json` next to a model file, when there is one.
pub fn tokenizer_beside(model_path: &Path) -> Option<PathBuf> {
    let path = model_path.with_file_name("tokenizer.json");
    path.is_file().then_some(path)
}

impl Engine {
    /// Loads a Qwen2 GGUF model, with `tokenizer` or, without one, the
    /// tokenizer of its own metadata. The file is read once for both.
    pub fn load(model_path: &Path, tokenizer: Option<&Path>) -> Result<Self, Error> {
        let device = Device::Cpu;
        let mut file = open(model_path)?;
        let content = gguf_file::Content::read(&mut file)?;
        // (another family: its loader here, its template in prompt.rs)
        match Architecture::of(&content)? {
            Architecture::Qwen2 => {}
        }
        let (tokenizer, tokenizer_source) = match tokenizer {
            Some(path) => (
                Tokenizer::from_file(path).map_err(tokenizer_error)?,
                TokenizerSource::File(path.to_path_buf()),
            ),
            None => (Tokenizer::from_gguf(&content)?, TokenizerSource::Gguf),
        };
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
            tokenizer_source,
        })
    }

    pub fn tokenizer(&self) -> &Tokenizer {
        &self.tokenizer
    }

    /// The token ids of a chat message, special tokens read as plain text:
    /// a `<|im_end|>` typed in chat stays a few ordinary tokens.
    pub fn encode_message(&mut self, text: &str) -> Result<Vec<u32>, Error> {
        encode_message(&mut self.tokenizer, text)
    }

    /// Translates one chat line into `target`, its `/me` kept out of the
    /// translation. `keep_going` is asked before each token: false stops
    /// the generation (`Translation::aborted`).
    pub fn translate(&mut self, message: &str, target: Language, keep_going: &dyn Fn() -> bool) -> Result<Translation, Error> {
        let start = Instant::now();
        let (emote, body) = split_emote(message.trim());
        let (prompt, message_tokens) = prompt_ids(&mut self.tokenizer, body, target)?;
        let budget = max_new_tokens(message_tokens);

        self.model.clear_kv_cache();
        let input = Tensor::new(prompt.as_slice(), &self.device)?.unsqueeze(0)?;
        let mut next = argmax(&self.model.forward(&input, 0)?)?;
        let first_token = start.elapsed();

        let mut generated = Vec::with_capacity(budget);
        let (mut hit_limit, mut aborted) = (false, false);
        while !self.stop.contains(&next) {
            generated.push(next);
            if generated.len() >= budget {
                hit_limit = true;
                break;
            }
            if !keep_going() {
                aborted = true;
                break;
            }
            let input = Tensor::new(&[next], &self.device)?.unsqueeze(0)?;
            next = argmax(&self.model.forward(&input, prompt.len() + generated.len() - 1)?)?;
        }
        let raw = self.tokenizer.decode(&generated, true).map_err(tokenizer_error)?;
        let cleaned = clean_output(&raw, body);
        let verdict = validate::check(body, &cleaned, target, hit_limit);
        Ok(Translation {
            text: format!("{emote}{cleaned}"),
            body: cleaned,
            raw,
            verdict,
            prompt_tokens: prompt.len(),
            generated_tokens: generated.len(),
            hit_limit,
            aborted,
            first_token,
            total: start.elapsed(),
        })
    }
}

/// A chat message's ids, special tokens read as plain text.
fn encode_message(tokenizer: &mut Tokenizer, text: &str) -> Result<Vec<u32>, Error> {
    tokenizer.set_encode_special_tokens(true);
    let ids = tokenizer.encode(text, false).map(|e| e.get_ids().to_vec());
    tokenizer.set_encode_special_tokens(false);
    ids.map_err(tokenizer_error)
}

/// The ids of the whole prompt for `body` (the template's special tokens
/// read as such, the message's as text), and how many are the message's.
pub fn prompt_ids(tokenizer: &mut Tokenizer, body: &str, target: Language) -> Result<(Vec<u32>, usize), Error> {
    let (before, after) = chat_prompt_parts(target);
    let message = encode_message(tokenizer, body)?;
    let template =
        |text: &str| -> Result<Vec<u32>, Error> { Ok(tokenizer.encode(text, false).map_err(tokenizer_error)?.get_ids().to_vec()) };
    let mut prompt = template(&before)?;
    prompt.extend_from_slice(&message);
    prompt.extend(template(&after)?);
    Ok((prompt, message.len()))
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
/// (`tokenizer.ggml.*`), to check it against `tokenizer.json`.
pub fn tokenizer_from_gguf(model_path: &Path) -> Result<Tokenizer, Error> {
    let mut file = open(model_path)?;
    let content = gguf_file::Content::read(&mut file)?;
    Ok(Tokenizer::from_gguf(&content)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_family_is_told_by_its_gguf_name() {
        for a in Architecture::ALL {
            assert_eq!(Architecture::from_gguf_name(a.gguf_name()), Some(a));
        }
        assert_eq!(Architecture::from_gguf_name("qwen2"), Some(Architecture::Qwen2));
        assert_eq!(Architecture::from_gguf_name("llama"), None);
        assert_eq!(Architecture::from_gguf_name("Qwen2"), None);
    }
}
