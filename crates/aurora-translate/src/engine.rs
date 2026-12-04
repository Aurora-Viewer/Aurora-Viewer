//! The model and the generation loop: greedy decoding (temperature 0) on the
//! CPU, one line at a time.
//!
//! Threads: candle runs the quantized matmuls on its own pool, sized once by
//! the `CANDLE_NUM_THREADS` environment variable (`threads.rs`), and the f32
//! work on the current rayon pool: every call goes through a pool of the
//! caller's (`worker.rs`, examples/spike.rs), the load included.

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use candle_core::quantized::gguf_file::{self, Value};
use candle_core::quantized::tokenizer::TokenizerFromGguf;
use candle_core::{D, DType, Device, Tensor};
use candle_transformers::models::{quantized_llama, quantized_qwen2, quantized_qwen3};
use tokenizers::Tokenizer;

use crate::Language;
use crate::clean::clean_output;
use crate::gemma3;
use crate::hunyuan_dense;
use crate::nllb;
use crate::prompt::{
    END_OF_TEXT, GEMMA_END_OF_TURN, GEMMA_EOS, HY_EOS, HY_EOS_ALT, HY_EOT, HY7B_EOS, HY7B_EXTRA0, HY7B_EXTRA4, IM_END, THINK, THINK_END,
    Template, chat_prompt_parts_with_skip, max_new_tokens, prompt_parts_for, split_emote,
};
use crate::spm::SpmTokenizer;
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
    #[error("the line takes {0} tokens, more than the model is loaded for")]
    TooLong(usize),
}

/// The model families the engine loads, told by the GGUF's
/// `general.architecture`: each is a candle loader, a chat template and its
/// stop tokens (`prompt.rs`). A file chosen by hand is read the same way as
/// a downloaded one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Architecture {
    /// Qwen2 and Qwen2.5 (candle's `quantized_qwen2`).
    Qwen2,
    /// Qwen3 (candle's `quantized_qwen3`): Qwen3-4B-Instruct-2507, which
    /// answers without a thinking block.
    Qwen3,
    /// Gemma 3 and TranslateGemma (`gemma3.rs`).
    Gemma3,
    /// Llama / Mistral / EuroLLM / SalamandraTA (`candle`'s `quantized_llama`).
    Llama,
    /// Tencent Hunyuan Dense (`hunyuan-dense`, used by Hy-MT3 / HY-MT1.5).
    HunyuanDense,
    /// NLLB-200 (`M2M100`, safetensors, `nllb.rs`).
    Nllb,
}

impl Architecture {
    pub const ALL: [Architecture; 6] = [
        Architecture::Qwen2,
        Architecture::Qwen3,
        Architecture::Gemma3,
        Architecture::Llama,
        Architecture::HunyuanDense,
        Architecture::Nllb,
    ];

    /// The value of `general.architecture` (or `"nllb"` for NLLB safetensors).
    pub fn gguf_name(self) -> &'static str {
        match self {
            Architecture::Qwen2 => "qwen2",
            Architecture::Qwen3 => "qwen3",
            Architecture::Gemma3 => "gemma3",
            Architecture::Llama => "llama",
            Architecture::HunyuanDense => "hunyuan-dense",
            Architecture::Nllb => "nllb",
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

/// Whether a Gemma 3 GGUF is TranslateGemma (fine-tuned for the structured
/// source-to-target translation prompt).
fn is_translate_gemma(content: &gguf_file::Content, model_path: &Path) -> bool {
    let mentions = |s: &str| {
        let lower = s.to_ascii_lowercase();
        lower.contains("translategemma") || lower.contains("source_lang_code")
    };
    for key in ["general.name", "general.basename", "tokenizer.chat_template"] {
        if content
            .metadata
            .get(key)
            .and_then(|v| v.to_string().ok())
            .is_some_and(|s| mentions(s))
        {
            return true;
        }
    }
    model_path.file_name().and_then(|n| n.to_str()).is_some_and(mentions)
}

/// The positions a Qwen3 model is loaded for. Its GGUF says 262144, and
/// candle computes its rotary tables for that many; a chat line's prompt
/// and answer take at most about 1,700 (a 1023-byte line at a token a byte,
/// the system prompt, `prompt::MAX_NEW_TOKENS_CAP`). candle's decode cache
/// holds 4096 positions a layer from the load whatever this says
/// (`RawInterleavedKvCache` in `quantized_qwen3`: 32 MiB a layer, 1.1 GiB of
/// commit for the 4B's 36 layers), so a smaller number would save nothing.
pub const QWEN3_CONTEXT: u32 = 4096;

/// Sets the metadata `quantized_qwen3::ModelWeights::from_gguf` reads for
/// this engine, and returns the positions it is loaded for:
/// - `general.dtype` 0: rotary tables in F32. Without it candle makes them
///   F16, which holds positions exactly only up to 2048 and loses the
///   angles' precision;
/// - `qwen3.context_length` at most [`QWEN3_CONTEXT`].
fn prepare_qwen3(metadata: &mut HashMap<String, Value>) -> usize {
    metadata.insert("general.dtype".to_owned(), Value::U32(0));
    cap_context(metadata, "qwen3.context_length")
}

/// Sets the `qwen2.context_length` `quantized_qwen2::ModelWeights::from_gguf`
/// reads (its rotary tables are F32 already), and returns the positions the
/// model is loaded for: the same bound as Qwen3's. A GGUF that declares none
/// (candle refuses it) is loaded for [`QWEN3_CONTEXT`] positions.
fn prepare_qwen2(metadata: &mut HashMap<String, Value>) -> usize {
    cap_context(metadata, "qwen2.context_length")
}

/// Writes `key` as the GGUF's context, at most [`QWEN3_CONTEXT`] and that
/// many when it has none, as a U32 (candle's `to_u32` takes no other type),
/// and returns it.
fn cap_context(metadata: &mut HashMap<String, Value>, key: &str) -> usize {
    let declared = metadata.get(key).and_then(|v| v.to_u64().ok());
    let context = declared.map_or(QWEN3_CONTEXT, |n| n.min(u64::from(QWEN3_CONTEXT)) as u32);
    metadata.insert(key.to_owned(), Value::U32(context));
    context as usize
}

/// The weights of one family, behind the two calls of the generation.
enum Model {
    Qwen2(quantized_qwen2::ModelWeights),
    Qwen3(quantized_qwen3::ModelWeights),
    Gemma3(gemma3::ModelWeights),
    Llama(quantized_llama::ModelWeights),
    HunyuanDense(hunyuan_dense::ModelWeights),
    Nllb(nllb::ModelWeights),
}

impl Model {
    /// The logits of the last position, `(1, vocabulary)`.
    fn forward(&mut self, input: &Tensor, offset: usize) -> candle_core::Result<Tensor> {
        match self {
            Model::Qwen2(m) => m.forward(input, offset),
            Model::Qwen3(m) => m.forward(input, offset),
            Model::Gemma3(m) => m.forward(input, offset),
            Model::Llama(m) => m.forward(input, offset),
            Model::HunyuanDense(m) => m.forward(input, offset),
            Model::Nllb(m) => m.decode_step(input, offset),
        }
    }

    fn clear_kv_cache(&mut self) {
        match self {
            Model::Qwen2(m) => m.clear_kv_cache(),
            Model::Qwen3(m) => m.clear_kv_cache(),
            Model::Gemma3(m) => m.clear_kv_cache(),
            Model::Llama(m) => m.clear_kv_cache(),
            Model::HunyuanDense(m) => m.clear_kv_cache(),
            Model::Nllb(m) => m.clear_kv_cache(),
        }
    }
}

/// Tokenizer used by [`Engine`]: Hugging Face `tokenizers::Tokenizer` for
/// `tokenizer.json` and `"gpt2"` GGUFs (Qwen), or [`SpmTokenizer`] for
/// `"llama"` SentencePiece GGUFs (Gemma 3 / TranslateGemma).
enum TextTokenizer {
    Hf(Box<Tokenizer>),
    Spm(Box<SpmTokenizer>),
}

impl TextTokenizer {
    fn from_gguf(content: &gguf_file::Content) -> Result<Self, Error> {
        let model_kind = content
            .metadata
            .get("tokenizer.ggml.model")
            .and_then(|v| v.to_string().ok())
            .map(|s| s.to_ascii_lowercase());
        match model_kind.as_deref() {
            Some("llama") => Ok(TextTokenizer::Spm(Box::new(
                SpmTokenizer::from_gguf(content).map_err(Error::Tokenizer)?,
            ))),
            _ => {
                let mut tokenizer = Tokenizer::from_gguf(content)?;
                let pre = content
                    .metadata
                    .get("tokenizer.ggml.pre")
                    .and_then(|v| v.to_string().ok())
                    .map(|s| s.to_ascii_lowercase());
                if pre.as_deref() == Some("hunyuan-dense") {
                    apply_hunyuan_dense_pipeline(&mut tokenizer)?;
                } else if pre.as_deref() == Some("hunyuan") {
                    apply_hunyuan_7b_pipeline(&mut tokenizer)?;
                }
                Ok(TextTokenizer::Hf(Box::new(tokenizer)))
            }
        }
    }

    fn token_to_id(&self, token: &str) -> Option<u32> {
        match self {
            TextTokenizer::Hf(t) => t.token_to_id(token),
            TextTokenizer::Spm(t) => t.token_to_id(token),
        }
    }

    fn encode_template(&self, text: &str) -> Result<Vec<u32>, Error> {
        match self {
            TextTokenizer::Hf(t) => Ok(t.encode(text, false).map_err(tokenizer_error)?.get_ids().to_vec()),
            TextTokenizer::Spm(t) => Ok(t.encode(text, true)),
        }
    }

    fn encode_message(&mut self, text: &str) -> Result<Vec<u32>, Error> {
        match self {
            TextTokenizer::Hf(t) => encode_message(t, text),
            TextTokenizer::Spm(t) => Ok(t.encode(text, false)),
        }
    }

    fn decode(&self, ids: &[u32], skip_special: bool) -> Result<String, Error> {
        match self {
            TextTokenizer::Hf(t) => t.decode(ids, skip_special).map_err(tokenizer_error),
            TextTokenizer::Spm(t) => Ok(t.decode(ids, skip_special)),
        }
    }
}

/// The GGUF's added tokens: its control and user-defined ones (types 3 and
/// 4 of `tokenizer.ggml.token_type`), by id. None when it does not type its
/// tokens.
fn gguf_added_tokens(content: &gguf_file::Content) -> Option<Vec<(u32, String)>> {
    let tokens = content.metadata.get("tokenizer.ggml.tokens")?.to_vec().ok()?;
    let types = content.metadata.get("tokenizer.ggml.token_type")?.to_vec().ok()?;
    let mut added = Vec::new();
    for (id, (token, kind)) in tokens.iter().zip(types).enumerate() {
        let kind = match kind {
            Value::I32(k) => i64::from(*k),
            Value::U32(k) => i64::from(*k),
            _ => return None,
        };
        if matches!(kind, 3 | 4) {
            added.push((u32::try_from(id).ok()?, token.to_string().ok()?.clone()));
        }
    }
    Some(added)
}

/// Whether a `tokenizer.json`'s added tokens are the GGUF's, at the same
/// ids. Qwen2.5's and Qwen3's tokenizers share their vocabulary and merges
/// but for four ids (Qwen3's `<tool_response>`, `</tool_response>`,
/// `<think>`, `</think>`, padding in Qwen2.5's): neither the size nor the
/// merges tell them apart, the added tokens do.
fn added_tokens_agree(mut gguf: Vec<(u32, String)>, mut json: Vec<(u32, String)>) -> bool {
    gguf.sort_unstable();
    json.sort_unstable();
    gguf == json
}

/// Whether `tokenizer` (a `tokenizer.json`) is this GGUF's own; a GGUF that
/// does not type its tokens cannot tell, and keeps it.
fn tokenizer_fits(tokenizer: &Tokenizer, content: &gguf_file::Content) -> bool {
    let Some(gguf) = gguf_added_tokens(content) else {
        return true;
    };
    let json = tokenizer
        .get_added_tokens_decoder()
        .into_iter()
        .map(|(id, token)| (id, token.content))
        .collect();
    added_tokens_agree(gguf, json)
}

/// The answer's ids without a thinking block (`<think>` … `</think>`, the
/// tokenizer's ids of the two tags; one never closed takes the rest).
/// Qwen3's hybrid models open their answer with one (the 2507 instruct
/// never does), and candle's GGUF tokenizer decodes the tags as special
/// tokens, to nothing, which would leave the thinking in the text.
pub fn without_thinking(ids: &[u32], think: Option<(u32, u32)>) -> Vec<u32> {
    let Some((open, close)) = think else {
        return ids.to_vec();
    };
    let Some(start) = ids.iter().position(|&id| id == open) else {
        return ids.to_vec();
    };
    let mut answer = ids[..start].to_vec();
    if let Some(end) = ids[start..].iter().position(|&id| id == close) {
        answer.extend_from_slice(&ids[start + end + 1..]);
    }
    answer
}

fn tokenizer_error(e: tokenizers::Error) -> Error {
    Error::Tokenizer(e.to_string())
}

/// Replaces the fallback GPT-2 pre-tokenizer/decoder installed by
/// `Tokenizer::from_gguf` when `tokenizer.ggml.pre == "hunyuan-dense"` with
/// Hy-MT3's exact byte-level BPE regex pipeline (`tencent/Hy-MT3-1.8B`
/// `tokenizer.json`).
fn apply_hunyuan_dense_pipeline(tokenizer: &mut Tokenizer) -> Result<(), Error> {
    use tokenizers::decoders::byte_level::ByteLevel as ByteLevelDecoder;
    use tokenizers::pre_tokenizers::byte_level::ByteLevel as ByteLevelPre;
    use tokenizers::pre_tokenizers::sequence::Sequence;
    use tokenizers::pre_tokenizers::split::{Split, SplitPattern};
    use tokenizers::processors::byte_level::ByteLevel as ByteLevelProcessor;
    use tokenizers::tokenizer::SplitDelimiterBehavior;

    const RE_DIGITS: &str = r"\p{N}{1,3}";
    const RE_CJK: &str = "[一-龥぀-ゟ゠-ヿ]+";
    const RE_MAIN: &str = r##"[!"#$%&'()*+,\-./:;<=>?@\[\\\]^_`{|}~][A-Za-z]+|[^\r\n\p{L}\p{P}\p{S}]?[\p{L}\p{M}]+| ?[\p{P}\p{S}]+[\r\n]*|\s*[\r\n]+|\s+(?!\S)|\s+"##;

    let split_digits =
        Split::new(SplitPattern::Regex(RE_DIGITS.to_owned()), SplitDelimiterBehavior::Isolated, false).map_err(tokenizer_error)?;
    let split_cjk = Split::new(SplitPattern::Regex(RE_CJK.to_owned()), SplitDelimiterBehavior::Isolated, false).map_err(tokenizer_error)?;
    let split_main =
        Split::new(SplitPattern::Regex(RE_MAIN.to_owned()), SplitDelimiterBehavior::Isolated, false).map_err(tokenizer_error)?;
    let byte_pre = ByteLevelPre::new(false, true, false);
    tokenizer.with_pre_tokenizer(Some(Sequence::new(vec![
        split_digits.into(),
        split_cjk.into(),
        split_main.into(),
        byte_pre.into(),
    ])));
    tokenizer.with_decoder(Some(ByteLevelDecoder::new(true, true, true)));
    tokenizer.with_post_processor(Some(ByteLevelProcessor::new(true, false, true)));
    Ok(())
}

/// Installs the Qwen2-style byte-level BPE pre-tokenizer pipeline used by
/// `tencent/Hy-MT3-7B` (`tokenizer.ggml.pre == "hunyuan"`).
fn apply_hunyuan_7b_pipeline(tokenizer: &mut Tokenizer) -> Result<(), Error> {
    use tokenizers::decoders::byte_level::ByteLevel as ByteLevelDecoder;
    use tokenizers::pre_tokenizers::byte_level::ByteLevel as ByteLevelPre;
    use tokenizers::pre_tokenizers::sequence::Sequence;
    use tokenizers::pre_tokenizers::split::{Split, SplitPattern};
    use tokenizers::processors::byte_level::ByteLevel as ByteLevelProcessor;
    use tokenizers::tokenizer::SplitDelimiterBehavior;

    const RE_QWEN2: &str =
        r"(?i:'s|'t|'re|'ve|'m|'ll|'d)|[^\r\n\p{L}\p{N}]?\p{L}+|\p{N}| ?[^\s\p{L}\p{N}]+[\r\n]*|\s*[\r\n]+|\s+(?!\S)|\s+";
    let split = Split::new(SplitPattern::Regex(RE_QWEN2.to_owned()), SplitDelimiterBehavior::Isolated, false).map_err(tokenizer_error)?;
    let byte_pre = ByteLevelPre::new(false, false, false);
    tokenizer.with_pre_tokenizer(Some(Sequence::new(vec![split.into(), byte_pre.into()])));
    tokenizer.with_decoder(Some(ByteLevelDecoder::new(false, false, false)));
    tokenizer.with_post_processor(Some(ByteLevelProcessor::new(false, false, false)));
    Ok(())
}

/// One translated line and how long it took.
#[derive(Clone, Debug)]
pub struct Translation {
    /// The cleaned translation, `/me ` put back in front.
    pub text: String,
    /// The cleaned translation alone, without the emote prefix.
    pub body: String,
    /// The model's answer as decoded, its special tokens written out.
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
    model: Model,
    tokenizer: TextTokenizer,
    device: Device,
    stop: Vec<u32>,
    /// `<think>` and `</think>`, when the tokenizer has them (Qwen3).
    think: Option<(u32, u32)>,
    /// Chat template used by this model.
    template: Template,
    /// The positions the model is loaded for: prompt and answer together.
    context: usize,
    /// The family of the file.
    pub architecture: Architecture,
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
    /// The GGUF's own, the `tokenizer.json` given being another model's:
    /// its added tokens are not the GGUF's (Qwen2.5's beside a Qwen3 file).
    GgufInsteadOf(PathBuf),
}

/// The `tokenizer.json` next to a model file, when there is one.
pub fn tokenizer_beside(model_path: &Path) -> Option<PathBuf> {
    let path = model_path.with_file_name("tokenizer.json");
    path.is_file().then_some(path)
}

impl Engine {
    /// Loads a Qwen2, Qwen3 or Gemma 3 GGUF model, or an NLLB-200 safetensors
    /// model (`model.safetensors` with `tokenizer.json` beside it).
    pub fn load(model_path: &Path, tokenizer: Option<&Path>) -> Result<Self, Error> {
        if model_path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("safetensors"))
        {
            return Self::load_nllb(model_path, tokenizer);
        }
        let device = Device::Cpu;
        let mut file = open(model_path)?;
        let mut content = gguf_file::Content::read(&mut file)?;
        let architecture = Architecture::of(&content)?;
        let (tokenizer, tokenizer_source) = match tokenizer {
            Some(path) => {
                let json = Tokenizer::from_file(path).map_err(tokenizer_error)?;
                if tokenizer_fits(&json, &content) {
                    (TextTokenizer::Hf(Box::new(json)), TokenizerSource::File(path.to_path_buf()))
                } else {
                    (
                        TextTokenizer::from_gguf(&content)?,
                        TokenizerSource::GgufInsteadOf(path.to_path_buf()),
                    )
                }
            }
            None => (TextTokenizer::from_gguf(&content)?, TokenizerSource::Gguf),
        };
        let template = match architecture {
            Architecture::Qwen2 | Architecture::Qwen3 | Architecture::Llama => Template::ChatMl,
            Architecture::Gemma3 => {
                if is_translate_gemma(&content, model_path) {
                    Template::TranslateGemma
                } else {
                    Template::Gemma3
                }
            }
            Architecture::HunyuanDense => {
                if tokenizer.token_to_id(HY7B_EXTRA0).is_some() {
                    Template::HunyuanMt7b
                } else {
                    Template::HunyuanMt
                }
            }
            Architecture::Nllb => return Err(Error::Unsupported("nllb".to_owned())),
        };
        let gguf_eos = content.metadata.get("tokenizer.ggml.eos_token_id").and_then(|v| v.to_u32().ok());
        // (another family: its loader here, its template in prompt.rs)
        let (model, context) = match architecture {
            Architecture::Qwen2 => {
                let context = prepare_qwen2(&mut content.metadata);
                let model = quantized_qwen2::ModelWeights::from_gguf(content, &mut file, &device)?;
                (Model::Qwen2(model), context)
            }
            Architecture::Qwen3 => {
                let context = prepare_qwen3(&mut content.metadata);
                let model = quantized_qwen3::ModelWeights::from_gguf(content, &mut file, &device)?;
                (Model::Qwen3(model), context)
            }
            Architecture::Gemma3 => {
                let model = gemma3::ModelWeights::from_gguf(&content, &mut file, &device)?;
                let context = model.context();
                (Model::Gemma3(model), context)
            }
            Architecture::Llama => {
                let context = content
                    .metadata
                    .get("llama.context_length")
                    .and_then(|v| v.to_u64().ok())
                    .unwrap_or(4096)
                    .min(4096) as usize;
                let model = quantized_llama::ModelWeights::from_gguf(content, &mut file, &device)?;
                (Model::Llama(model), context)
            }
            Architecture::HunyuanDense => {
                let model = hunyuan_dense::ModelWeights::from_gguf(&content, &mut file, &device)?;
                let context = model.context();
                (Model::HunyuanDense(model), context)
            }
            Architecture::Nllb => return Err(Error::Unsupported("nllb".to_owned())),
        };
        let stop = match template {
            Template::ChatMl => {
                let mut ids = Vec::new();
                for tok in [IM_END, END_OF_TEXT] {
                    if let Some(id) = tokenizer.token_to_id(tok)
                        && !ids.contains(&id)
                    {
                        ids.push(id);
                    }
                }
                if let Some(id) = gguf_eos
                    && !ids.contains(&id)
                {
                    ids.push(id);
                }
                if ids.is_empty() {
                    return Err(Error::MissingToken(IM_END));
                }
                ids
            }
            Template::Gemma3 | Template::TranslateGemma => {
                let mut ids = Vec::new();
                for tok in [GEMMA_END_OF_TURN, GEMMA_EOS] {
                    if let Some(id) = tokenizer.token_to_id(tok)
                        && !ids.contains(&id)
                    {
                        ids.push(id);
                    }
                }
                if let Some(id) = gguf_eos
                    && !ids.contains(&id)
                {
                    ids.push(id);
                }
                if ids.is_empty() {
                    return Err(Error::MissingToken(GEMMA_END_OF_TURN));
                }
                ids
            }
            Template::HunyuanMt => {
                let mut ids = Vec::new();
                for tok in [HY_EOS, HY_EOS_ALT, HY_EOT] {
                    if let Some(id) = tokenizer.token_to_id(tok)
                        && !ids.contains(&id)
                    {
                        ids.push(id);
                    }
                }
                if let Some(id) = gguf_eos
                    && !ids.contains(&id)
                {
                    ids.push(id);
                }
                if ids.is_empty() {
                    return Err(Error::MissingToken(HY_EOS));
                }
                ids
            }
            Template::HunyuanMt7b => {
                let mut ids = Vec::new();
                for tok in [HY7B_EOS, END_OF_TEXT, HY7B_EXTRA4] {
                    if let Some(id) = tokenizer.token_to_id(tok)
                        && !ids.contains(&id)
                    {
                        ids.push(id);
                    }
                }
                if let Some(id) = gguf_eos
                    && !ids.contains(&id)
                {
                    ids.push(id);
                }
                if ids.is_empty() {
                    return Err(Error::MissingToken(HY7B_EOS));
                }
                ids
            }
        };
        let think = tokenizer.token_to_id(THINK).zip(tokenizer.token_to_id(THINK_END));
        Ok(Self {
            model,
            tokenizer,
            device,
            stop,
            think,
            template,
            context,
            architecture,
            tokenizer_source,
        })
    }

    fn load_nllb(model_path: &Path, tokenizer: Option<&Path>) -> Result<Self, Error> {
        let device = Device::Cpu;
        let tok_path = tokenizer
            .map(Path::to_path_buf)
            .or_else(|| tokenizer_beside(model_path))
            .ok_or_else(|| Error::Tokenizer("NLLB models require tokenizer.json beside the model file".to_owned()))?;
        let json = Tokenizer::from_file(&tok_path).map_err(tokenizer_error)?;
        let model = nllb::ModelWeights::from_safetensors(model_path, &device)?;
        let context = model.max_positions();
        Ok(Self {
            model: Model::Nllb(model),
            tokenizer: TextTokenizer::Hf(Box::new(json)),
            device,
            stop: vec![nllb::EOS_ID],
            think: None,
            template: Template::ChatMl,
            context,
            architecture: Architecture::Nllb,
            tokenizer_source: TokenizerSource::File(tok_path),
        })
    }

    /// The Hugging Face tokenizer when loaded from `tokenizer.json` or a
    /// `"gpt2"` GGUF; None when using the built-in SentencePiece tokenizer.
    pub fn tokenizer(&self) -> Option<&Tokenizer> {
        match &self.tokenizer {
            TextTokenizer::Hf(t) => Some(t),
            TextTokenizer::Spm(_) => None,
        }
    }

    /// The token ids of a chat message, special tokens read as plain text:
    /// a `<|im_end|>` or `<end_of_turn>` typed in chat stays ordinary tokens.
    pub fn encode_message(&mut self, text: &str) -> Result<Vec<u32>, Error> {
        self.tokenizer.encode_message(text)
    }

    /// Translates one chat line into `target`, its `/me` kept out of the
    /// translation. `keep_going` is asked before each token: false stops
    /// the generation (`Translation::aborted`).
    pub fn translate(&mut self, message: &str, target: Language, keep_going: &dyn Fn() -> bool) -> Result<Translation, Error> {
        self.translate_skipping(message, target, &[], keep_going)
    }

    /// Translates one chat line into `target`, asking the model and validator
    /// to leave lines already in `skip` unchanged too.
    pub fn translate_skipping(
        &mut self,
        message: &str,
        target: Language,
        skip: &[Language],
        keep_going: &dyn Fn() -> bool,
    ) -> Result<Translation, Error> {
        if matches!(self.model, Model::Nllb(_)) {
            return self.translate_nllb(message, target, skip, keep_going);
        }
        let start = Instant::now();
        let (emote, body) = split_emote(message.trim());
        let (before, after) = prompt_parts_for(self.template, body, target, skip);
        let message_ids = self.tokenizer.encode_message(body)?;
        let message_tokens = message_ids.len();
        let mut prompt = self.tokenizer.encode_template(&before)?;
        prompt.extend_from_slice(&message_ids);
        prompt.extend(self.tokenizer.encode_template(&after)?);
        let room = self.context.saturating_sub(prompt.len());
        if room == 0 {
            return Err(Error::TooLong(prompt.len()));
        }
        let budget = max_new_tokens(message_tokens).min(room);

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
        // a chat line that writes the tags itself keeps them in its answer
        let think = if body.contains(THINK) { None } else { self.think };
        let raw = self.tokenizer.decode(&generated, false)?;
        let answer = self.tokenizer.decode(&without_thinking(&generated, think), true)?;
        let cleaned = clean_output(&answer, body);
        let verdict = validate::check_with_skip(body, &cleaned, target, skip, hit_limit);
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

    fn translate_nllb(
        &mut self,
        message: &str,
        target: Language,
        skip: &[Language],
        keep_going: &dyn Fn() -> bool,
    ) -> Result<Translation, Error> {
        let start = Instant::now();
        let (emote, body) = split_emote(message.trim());
        // NLLB cannot be instructed to leave a skipped language unchanged, so
        // drop a line detected as a skipped language at moderate confidence.
        if !skip.is_empty()
            && let Some(d) = crate::lang::detect_among(body, &Language::ALL)
            && d.confidence >= validate::WRONG_LANGUAGE_CONFIDENCE
            && d.language.is_some_and(|l| skip.contains(&l))
        {
            return Ok(Translation {
                text: format!("{emote}{body}"),
                body: body.to_owned(),
                raw: body.to_owned(),
                verdict: Err(Discard::Unchanged),
                prompt_tokens: 0,
                generated_tokens: 0,
                hit_limit: false,
                aborted: false,
                first_token: start.elapsed(),
                total: start.elapsed(),
            });
        }
        let src_code = crate::lang::nllb_source_code(body, target);
        let tgt_code = target.nllb_code();
        let src_id = self.tokenizer.token_to_id(src_code).ok_or(Error::MissingToken(src_code))?;
        let tgt_id = self.tokenizer.token_to_id(tgt_code).ok_or(Error::MissingToken(tgt_code))?;
        let body_ids = self.tokenizer.encode_message(body)?;
        let mut encoder_ids = Vec::with_capacity(body_ids.len() + 2);
        encoder_ids.push(src_id);
        encoder_ids.extend_from_slice(&body_ids);
        encoder_ids.push(nllb::EOS_ID);
        if encoder_ids.len() > self.context {
            return Err(Error::TooLong(encoder_ids.len()));
        }
        let budget = max_new_tokens(body_ids.len()).min(self.context.saturating_sub(2));

        let Model::Nllb(model) = &mut self.model else {
            unreachable!();
        };
        let enc_tensor = Tensor::new(encoder_ids.as_slice(), &self.device)?.unsqueeze(0)?;
        model.encode(&enc_tensor)?;
        let dec_start = Tensor::new(&[nllb::DECODER_START_ID, tgt_id], &self.device)?.unsqueeze(0)?;
        let mut next = argmax(&model.decode_step(&dec_start, 0)?)?;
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
            next = argmax(&model.decode_step(&input, 2 + generated.len() - 1)?)?;
        }
        let raw = self.tokenizer.decode(&generated, false)?;
        let answer = self.tokenizer.decode(&generated, true)?;
        let cleaned = clean_output(&answer, body);
        let verdict = validate::check_with_skip(body, &cleaned, target, skip, hit_limit);
        Ok(Translation {
            text: format!("{emote}{cleaned}"),
            body: cleaned,
            raw,
            verdict,
            prompt_tokens: encoder_ids.len(),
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
    prompt_ids_with_skip(tokenizer, body, target, &[])
}

/// [`prompt_ids`] with additional languages to leave unchanged.
pub fn prompt_ids_with_skip(
    tokenizer: &mut Tokenizer,
    body: &str,
    target: Language,
    skip: &[Language],
) -> Result<(Vec<u32>, usize), Error> {
    let (before, after) = chat_prompt_parts_with_skip(target, skip);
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
        assert_eq!(Architecture::from_gguf_name("qwen3"), Some(Architecture::Qwen3));
        assert_eq!(Architecture::from_gguf_name("gemma3"), Some(Architecture::Gemma3));
        assert_eq!(Architecture::from_gguf_name("llama"), Some(Architecture::Llama));
        assert_eq!(Architecture::from_gguf_name("hunyuan-dense"), Some(Architecture::HunyuanDense));
        assert_eq!(Architecture::from_gguf_name("nllb"), Some(Architecture::Nllb));
        assert_eq!(Architecture::from_gguf_name("unknown_arch"), None);
        assert_eq!(Architecture::from_gguf_name("Qwen2"), None);
        assert_eq!(Architecture::from_gguf_name("qwen3moe"), None);
    }

    #[test]
    fn hunyuan_dense_pretokenizer_pipeline_compiles() {
        let bpe = tokenizers::models::bpe::BPE::default();
        let mut tok = Tokenizer::new(bpe);
        apply_hunyuan_dense_pipeline(&mut tok).expect("hunyuan-dense regex pipeline");
    }

    #[test]
    fn qwen3_loads_with_f32_rotary_tables_for_a_chat_line() {
        let mut metadata = HashMap::from([("qwen3.context_length".to_owned(), Value::U32(262_144))]);
        assert_eq!(prepare_qwen3(&mut metadata), QWEN3_CONTEXT as usize);
        // as quantized_qwen3 reads them: `to_u32`, which takes only U32
        assert_eq!(metadata["general.dtype"].to_u32().ok(), Some(0));
        assert_eq!(metadata["qwen3.context_length"].to_u32().ok(), Some(QWEN3_CONTEXT));

        // a smaller context stays; another integer type is written as U32
        let mut metadata = HashMap::from([("qwen3.context_length".to_owned(), Value::U64(2048))]);
        assert_eq!(prepare_qwen3(&mut metadata), 2048);
        assert_eq!(metadata["qwen3.context_length"].to_u32().ok(), Some(2048));
    }

    #[test]
    fn qwen2_without_a_context_length_loads_for_a_chat_line() {
        // none declared: the Qwen3 bound, written for candle (no room of 0)
        let mut metadata = HashMap::new();
        assert_eq!(prepare_qwen2(&mut metadata), QWEN3_CONTEXT as usize);
        assert_eq!(metadata["qwen2.context_length"].to_u32().ok(), Some(QWEN3_CONTEXT));

        // Qwen2.5's 32768 is capped; a smaller one stays, written as U32
        let mut metadata = HashMap::from([("qwen2.context_length".to_owned(), Value::U32(32_768))]);
        assert_eq!(prepare_qwen2(&mut metadata), QWEN3_CONTEXT as usize);
        let mut metadata = HashMap::from([("qwen2.context_length".to_owned(), Value::U64(2048))]);
        assert_eq!(prepare_qwen2(&mut metadata), 2048);
        assert_eq!(metadata["qwen2.context_length"].to_u32().ok(), Some(2048));
        assert!(!metadata.contains_key("general.dtype"), "Qwen2's tables are F32 already");
    }

    fn tokens(list: &[(u32, &str)]) -> Vec<(u32, String)> {
        list.iter().map(|&(id, t)| (id, t.to_owned())).collect()
    }

    #[test]
    fn another_models_tokenizer_json_is_told_by_its_added_tokens() {
        // the end of Qwen2.5's and Qwen3's lists (the GGUFs' types 3 and 4,
        // the tokenizer.json's added tokens)
        let qwen25 = [
            (151_643, "<|endoftext|>"),
            (151_644, "<|im_start|>"),
            (151_645, "<|im_end|>"),
            (151_664, "<|file_sep|>"),
        ];
        let mut qwen3 = qwen25.to_vec();
        qwen3.extend([
            (151_665, "<tool_response>"),
            (151_666, "</tool_response>"),
            (151_667, "<think>"),
            (151_668, "</think>"),
        ]);
        assert!(added_tokens_agree(tokens(&qwen25), tokens(&qwen25)));
        assert!(added_tokens_agree(tokens(&qwen3), tokens(&qwen3)));
        // in any order
        let mut shuffled = tokens(&qwen3);
        shuffled.reverse();
        assert!(added_tokens_agree(tokens(&qwen3), shuffled));
        // Qwen2.5's tokenizer.json beside a Qwen3 file, and the reverse
        assert!(!added_tokens_agree(tokens(&qwen3), tokens(&qwen25)));
        assert!(!added_tokens_agree(tokens(&qwen25), tokens(&qwen3)));
        // the same tokens at other ids
        let moved = [(1, "<|endoftext|>"), (2, "<|im_start|>"), (3, "<|im_end|>"), (4, "<|file_sep|>")];
        assert!(!added_tokens_agree(tokens(&qwen25), tokens(&moved)));
    }

    #[test]
    fn a_thinking_block_is_left_out_of_the_answer() {
        let think = Some((151_667, 151_668));
        // <think> \n reasoning \n </think> \n\n answer
        assert_eq!(without_thinking(&[151_667, 198, 42, 198, 151_668, 271, 7, 8], think), [271, 7, 8]);
        assert_eq!(without_thinking(&[7, 8], think), [7, 8]);
        // never closed: all thinking
        assert_eq!(without_thinking(&[151_667, 42, 43], think), Vec::<u32>::new());
        // a tokenizer without the tags (Qwen2.5)
        assert_eq!(without_thinking(&[151_667, 42, 151_668, 7], None), [151_667, 42, 151_668, 7]);
    }
}
