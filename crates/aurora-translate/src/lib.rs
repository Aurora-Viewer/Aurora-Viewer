//! Local chat translation: a small instruction-tuned language model
//! (Qwen2.5, quantized GGUF) run on the CPU with candle, so that no chat line
//! leaves the PC.
//!
//! Feasibility spike (phase 1): the library holds the prompt, the output
//! cleaning, the language detection and the generation loop; the viewer does
//! not use it yet. `examples/spike.rs` measures it.
//!
//! The Legacy Viewer sends incoming nearby chat and IMs to a web service
//! (`LLTranslate::translateMessage`, indra/newview/lltranslate.cpp) and
//! appends the translation in parentheses; it never translates outgoing chat.

pub mod clean;
pub mod engine;
pub mod lang;
pub mod prompt;

pub use engine::{Engine, Error, Translation};
pub use lang::Language;
