// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/lltranslate.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Local chat translation: a small instruction-tuned language model
//! (Qwen2.5, Qwen3, or Gemma 3 / TranslateGemma, quantized GGUF) run on the
//! CPU with candle, so that no chat line leaves the PC.
//!
//! - `prompt.rs`: the chat templates (ChatML, Gemma 3, TranslateGemma), the
//!   system prompt, the token budget, the `/me` split and the parts of an
//!   outgoing line to translate;
//! - `clean.rs`: a thinking block, the preambles and quotes the model adds;
//! - `validate.rs`: the answers never shown (empty, unchanged, mostly the
//!   original's words, another language, implausible length, a loop);
//! - `lang.rs`: the Legacy Viewer's 16 languages and their detection
//!   (whatlang), which skips a line already in the target language and
//!   checks more strictly the answer to a line that leans to it;
//! - `gemma3.rs`: quantized Gemma 3 / TranslateGemma GGUF loader;
//! - `nllb.rs`: NLLB-200 (`M2M100`) safetensors encoder-decoder loader;
//! - `spm.rs`: SentencePiece GGUF tokenizer (`tokenizer.ggml.model = "llama"`);
//! - `engine.rs`: the model's load (Qwen2, Qwen3, Gemma3 or NLLB) and greedy
//!   generation;
//! - `worker.rs`: the model on a thread of its own, the bounded queue, the
//!   status;
//! - `threads.rs`: the threads a translation takes.
//!
//! The Legacy Viewer sends incoming nearby chat and IMs to a web service
//! (`LLTranslate::translateMessage`, indra/newview/lltranslate.cpp) and
//! appends the translation in parentheses; it never translates outgoing chat.

pub mod clean;
pub mod engine;
pub mod gemma3;
pub mod hunyuan_dense;
pub mod lang;
pub mod nllb;
pub mod prompt;
pub mod spm;
pub mod threads;
pub mod validate;
pub mod worker;

pub use engine::{Architecture, Engine, Error, Translation};
pub use lang::Language;
pub use worker::{Config, Event, Kind, Outcome, Request, Status, Translator};
