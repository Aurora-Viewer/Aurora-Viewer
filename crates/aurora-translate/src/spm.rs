// The greedy SentencePiece merge follows llm_tokenizer_spm of llama.cpp
// (ggml-org/llama.cpp, src/llama-vocab.cpp; see NOTICE.md). Original notice:
//
// MIT License
//
// Copyright (c) 2023-2026 The ggml authors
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

//! SentencePiece GGUF tokenizer (`tokenizer.ggml.model == "llama"`), used by
//! Gemma 3 and TranslateGemma GGUF files.
//!
//! `candle-core`'s `Tokenizer::from_gguf` only handles `"gpt2"` BPE models.
//! This module reads `tokenizer.ggml.tokens` and `tokenizer.ggml.scores` (or
//! `tokenizer.ggml.merges` when scores are absent) directly from the GGUF and
//! follows `llama.cpp`'s greedy SentencePiece merge (`llm_tokenizer_spm`),
//! with `<0xXX>` byte fallback and optional special-token splitting so a chat
//! message can be encoded as plain text without interpreting control tokens.

use std::cmp::{Ordering, Reverse};
use std::collections::{BinaryHeap, HashMap};

use candle_core::quantized::gguf_file::{self, Value};

const SPACE_MARK: char = '\u{2581}';

/// Control tokens that Gemma 3 always treats as special even if a GGUF file
/// left their `tokenizer.ggml.token_type` unset.
const GEMMA_SPECIALS: [&str; 4] = ["<bos>", "<eos>", "<start_of_turn>", "<end_of_turn>"];

#[derive(Clone, Debug)]
pub struct SpmTokenizer {
    tokens: Vec<String>,
    scores: Vec<f32>,
    /// Normal pieces → token id (used during greedy merges).
    vocab: HashMap<String, u32>,
    /// All pieces (including special tokens) → token id.
    all_tokens: HashMap<String, u32>,
    /// Optional explicit BPE merge ranks (higher score = merged earlier).
    merges: Option<HashMap<(String, String), f32>>,
    /// Tokens skipped by `decode(..., true)` and matched by `encode(..., true)`.
    special: Vec<bool>,
    /// Special tokens that may be matched in template strings, longest first.
    match_specials: Vec<(String, u32)>,
    byte_tokens: [Option<u32>; 256],
    unk_id: Option<u32>,
    add_space_prefix: bool,
}

#[derive(Clone, Copy, Debug)]
struct MergeCandidate {
    score: f32,
    pos: usize,
    left: usize,
    right: usize,
    left_len: usize,
    right_len: usize,
}

impl PartialEq for MergeCandidate {
    fn eq(&self, other: &Self) -> bool {
        self.score.to_bits() == other.score.to_bits() && self.pos == other.pos
    }
}

impl Eq for MergeCandidate {}

impl PartialOrd for MergeCandidate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for MergeCandidate {
    fn cmp(&self, other: &Self) -> Ordering {
        self.score
            .total_cmp(&other.score)
            .then_with(|| Reverse(self.pos).cmp(&Reverse(other.pos)))
    }
}

struct Symbol {
    start: usize,
    end: usize,
    prev: Option<usize>,
    next: Option<usize>,
    alive: bool,
}

fn value_u32(v: &Value) -> Option<u32> {
    match v {
        Value::U8(n) => Some(u32::from(*n)),
        Value::I8(n) => u32::try_from(*n).ok(),
        Value::U16(n) => Some(u32::from(*n)),
        Value::I16(n) => u32::try_from(*n).ok(),
        Value::U32(n) => Some(*n),
        Value::I32(n) => u32::try_from(*n).ok(),
        Value::U64(n) => u32::try_from(*n).ok(),
        Value::I64(n) => u32::try_from(*n).ok(),
        _ => None,
    }
}

fn parse_byte_token(piece: &str) -> Option<u8> {
    if piece.len() == 6 && piece.starts_with("<0x") && piece.ends_with('>') {
        u8::from_str_radix(&piece[3..5], 16).ok()
    } else {
        None
    }
}

impl SpmTokenizer {
    pub fn from_gguf(ct: &gguf_file::Content) -> Result<Self, String> {
        let raw_tokens = ct
            .metadata
            .get("tokenizer.ggml.tokens")
            .and_then(|v| v.to_vec().ok())
            .ok_or_else(|| "missing GGUF metadata `tokenizer.ggml.tokens`".to_owned())?;
        let mut tokens = Vec::with_capacity(raw_tokens.len());
        for v in raw_tokens {
            tokens.push(
                v.to_string()
                    .map_err(|_| "invalid entry in `tokenizer.ggml.tokens`".to_owned())?
                    .clone(),
            );
        }

        let scores: Vec<f32> = match ct.metadata.get("tokenizer.ggml.scores").and_then(|v| v.to_vec().ok()) {
            Some(arr) if arr.len() == tokens.len() => arr
                .iter()
                .map(|v| match v {
                    Value::F32(f) => *f,
                    Value::F64(f) => *f as f32,
                    _ => 0.0,
                })
                .collect(),
            _ => vec![0.0; tokens.len()],
        };

        let types: Vec<u32> = match ct.metadata.get("tokenizer.ggml.token_type").and_then(|v| v.to_vec().ok()) {
            Some(arr) if arr.len() == tokens.len() => arr.iter().map(|v| value_u32(v).unwrap_or(1)).collect(),
            _ => vec![1; tokens.len()],
        };

        let merges = ct
            .metadata
            .get("tokenizer.ggml.merges")
            .and_then(|v| v.to_vec().ok())
            .filter(|arr| !arr.is_empty())
            .map(|arr| {
                let mut map = HashMap::with_capacity(arr.len());
                for (rank, v) in arr.iter().enumerate() {
                    if let Ok(entry) = v.to_string()
                        && let Some((a, b)) = entry.split_once(' ')
                    {
                        map.insert((a.to_owned(), b.to_owned()), -(rank as f32));
                    }
                }
                map
            });

        let arch = ct
            .metadata
            .get("general.architecture")
            .and_then(|v| v.to_string().ok())
            .map(String::as_str)
            .unwrap_or("");
        let default_space_prefix = !arch.starts_with("gemma");
        let add_space_prefix = ct
            .metadata
            .get("tokenizer.ggml.add_space_prefix")
            .and_then(|v| v.to_bool().ok())
            .unwrap_or(default_space_prefix);

        let unk_id = ct.metadata.get("tokenizer.ggml.unk_token_id").and_then(value_u32);
        let mut special = vec![false; tokens.len()];
        let mut matchable = vec![false; tokens.len()];
        for (i, &ty) in types.iter().enumerate() {
            // llama_token_type: 1=normal, 2=unknown, 3=control, 4=user-defined, 5=unused, 6=byte
            if matches!(ty, 2..=5) {
                special[i] = true;
            }
            if matches!(ty, 3 | 4) {
                matchable[i] = true;
            }
        }
        for key in [
            "tokenizer.ggml.bos_token_id",
            "tokenizer.ggml.eos_token_id",
            "tokenizer.ggml.pad_token_id",
            "tokenizer.ggml.unk_token_id",
        ] {
            if let Some(id) = ct.metadata.get(key).and_then(value_u32)
                && let Some(slot) = special.get_mut(id as usize)
            {
                *slot = true;
                if matches!(key, "tokenizer.ggml.bos_token_id" | "tokenizer.ggml.eos_token_id") {
                    matchable[id as usize] = true;
                }
            }
        }
        if arch.starts_with("gemma") {
            for (i, tok) in tokens.iter().enumerate() {
                if GEMMA_SPECIALS.contains(&tok.as_str()) {
                    special[i] = true;
                    matchable[i] = true;
                }
            }
        }

        Ok(Self::build(tokens, scores, merges, special, matchable, unk_id, add_space_prefix))
    }

    fn build(
        tokens: Vec<String>,
        scores: Vec<f32>,
        merges: Option<HashMap<(String, String), f32>>,
        special: Vec<bool>,
        matchable: Vec<bool>,
        unk_id: Option<u32>,
        add_space_prefix: bool,
    ) -> Self {
        let mut vocab = HashMap::with_capacity(tokens.len());
        let mut all_tokens = HashMap::with_capacity(tokens.len());
        let mut byte_tokens = [None; 256];
        let mut match_specials = Vec::new();

        for (i, piece) in tokens.iter().enumerate() {
            let id = i as u32;
            all_tokens.entry(piece.clone()).or_insert(id);
            if let Some(b) = parse_byte_token(piece) {
                byte_tokens[b as usize].get_or_insert(id);
            }
            if matchable[i] && !piece.is_empty() {
                match_specials.push((piece.clone(), id));
            }
            if !special[i] && parse_byte_token(piece).is_none() {
                vocab.entry(piece.clone()).or_insert(id);
            }
        }
        // Longest match first so `<end_of_turn>` beats any shorter prefix.
        match_specials.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.1.cmp(&b.1)));

        Self {
            tokens,
            scores,
            vocab,
            all_tokens,
            merges,
            special,
            match_specials,
            byte_tokens,
            unk_id,
            add_space_prefix,
        }
    }

    pub fn token_to_id(&self, token: &str) -> Option<u32> {
        self.all_tokens.get(token).copied()
    }

    /// Encodes `text`; when `encode_special` is false, control tokens inside
    /// `text` are tokenized as ordinary text.
    pub fn encode(&self, text: &str, encode_special: bool) -> Vec<u32> {
        if text.is_empty() {
            return Vec::new();
        }
        if !encode_special || self.match_specials.is_empty() {
            return self.encode_plain(text, self.add_space_prefix);
        }
        let mut out = Vec::new();
        let mut cursor = 0;
        let mut plain_start = 0;
        let mut at_start = true;
        while cursor < text.len() {
            let rest = &text[cursor..];
            if let Some((tok, id)) = self.match_specials.iter().find(|(s, _)| rest.starts_with(s.as_str())) {
                if cursor > plain_start {
                    out.extend(self.encode_plain(&text[plain_start..cursor], self.add_space_prefix && at_start));
                    at_start = false;
                }
                out.push(*id);
                cursor += tok.len();
                plain_start = cursor;
            } else {
                cursor += rest.chars().next().map_or(1, char::len_utf8);
            }
        }
        if plain_start < text.len() {
            out.extend(self.encode_plain(&text[plain_start..], self.add_space_prefix && at_start));
        }
        out
    }

    fn encode_plain(&self, text: &str, prepend_space: bool) -> Vec<u32> {
        let mut escaped = String::with_capacity(text.len() + 4);
        if prepend_space {
            escaped.push(SPACE_MARK);
        }
        for c in text.chars() {
            if c == ' ' {
                escaped.push(SPACE_MARK);
            } else {
                escaped.push(c);
            }
        }

        let mut symbols = Vec::with_capacity(escaped.chars().count());
        for (start, ch) in escaped.char_indices() {
            let i = symbols.len();
            symbols.push(Symbol {
                start,
                end: start + ch.len_utf8(),
                prev: i.checked_sub(1),
                next: None,
                alive: true,
            });
            if i > 0 {
                symbols[i - 1].next = Some(i);
            }
        }
        if symbols.is_empty() {
            return Vec::new();
        }

        let mut heap = BinaryHeap::new();
        for i in 0..symbols.len().saturating_sub(1) {
            if let Some(cand) = self.candidate(&escaped, &symbols, i, i + 1) {
                heap.push(cand);
            }
        }

        while let Some(c) = heap.pop() {
            let (l, r) = (c.left, c.right);
            if !symbols[l].alive || !symbols[r].alive || symbols[l].next != Some(r) {
                continue;
            }
            if symbols[l].end - symbols[l].start != c.left_len || symbols[r].end - symbols[r].start != c.right_len {
                continue;
            }
            let next = symbols[r].next;
            symbols[l].end = symbols[r].end;
            symbols[l].next = next;
            symbols[r].alive = false;
            if let Some(n) = next {
                symbols[n].prev = Some(l);
            }
            if let Some(p) = symbols[l].prev
                && let Some(cand) = self.candidate(&escaped, &symbols, p, l)
            {
                heap.push(cand);
            }
            if let Some(n) = symbols[l].next
                && let Some(cand) = self.candidate(&escaped, &symbols, l, n)
            {
                heap.push(cand);
            }
        }

        let mut out = Vec::new();
        let mut idx = Some(0);
        while let Some(i) = idx {
            let sym = &symbols[i];
            let piece = &escaped[sym.start..sym.end];
            if let Some(&id) = self.vocab.get(piece) {
                out.push(id);
            } else {
                // Byte fallback: emit UTF-8 bytes as `<0xXX>`, mapping a bare
                // space mark back to ASCII space.
                for ch in piece.chars() {
                    let mut buf = [0u8; 4];
                    let raw = if ch == SPACE_MARK { " " } else { ch.encode_utf8(&mut buf) };
                    for &b in raw.as_bytes() {
                        if let Some(id) = self.byte_tokens[b as usize] {
                            out.push(id);
                        } else if let Some(unk) = self.unk_id {
                            out.push(unk);
                        }
                    }
                }
            }
            idx = sym.next;
        }
        out
    }

    fn candidate(&self, escaped: &str, symbols: &[Symbol], left: usize, right: usize) -> Option<MergeCandidate> {
        let a = &escaped[symbols[left].start..symbols[left].end];
        let b = &escaped[symbols[right].start..symbols[right].end];
        let combined = &escaped[symbols[left].start..symbols[right].end];
        let score = if let Some(merges) = &self.merges {
            *merges.get(&(a.to_owned(), b.to_owned()))?
        } else {
            let &id = self.vocab.get(combined)?;
            self.scores[id as usize]
        };
        Some(MergeCandidate {
            score,
            pos: symbols[left].start,
            left,
            right,
            left_len: a.len(),
            right_len: b.len(),
        })
    }

    pub fn decode(&self, ids: &[u32], skip_special: bool) -> String {
        let mut out = String::new();
        let mut pending = Vec::new();
        let flush = |pending: &mut Vec<u8>, out: &mut String| {
            if !pending.is_empty() {
                out.push_str(&String::from_utf8_lossy(pending));
                pending.clear();
            }
        };
        for &id in ids {
            let Some(piece) = self.tokens.get(id as usize) else {
                continue;
            };
            if skip_special && self.special.get(id as usize).copied().unwrap_or(false) {
                continue;
            }
            if let Some(b) = parse_byte_token(piece) {
                pending.push(b);
            } else {
                flush(&mut pending, &mut out);
                for ch in piece.chars() {
                    out.push(if ch == SPACE_MARK { ' ' } else { ch });
                }
            }
        }
        flush(&mut pending, &mut out);
        if self.add_space_prefix
            && let Some(stripped) = out.strip_prefix(' ')
        {
            return stripped.to_owned();
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_tokenizer(add_space_prefix: bool) -> SpmTokenizer {
        let tokens = vec![
            "<unk>".into(),           // 0
            "<bos>".into(),           // 1
            "<eos>".into(),           // 2
            "<start_of_turn>".into(), // 3
            "<end_of_turn>".into(),   // 4
            "H".into(),               // 5
            "e".into(),               // 6
            "l".into(),               // 7
            "o".into(),               // 8
            "He".into(),              // 9
            "ll".into(),              // 10
            "Hello".into(),           // 11
            "▁".into(),               // 12
            "w".into(),               // 13
            "r".into(),               // 14
            "d".into(),               // 15
            "▁world".into(),          // 16
            "▁w".into(),              // 17
            "or".into(),              // 18
            "ld".into(),              // 19
            "▁wor".into(),            // 20
            "Hell".into(),            // 21
            "<0xF0>".into(),          // 22
            "<0x9F>".into(),          // 23
            "<0x98>".into(),          // 24
            "<0x8A>".into(),          // 25
            "<".into(),               // 26
            ">".into(),               // 27
        ];
        let scores = vec![
            0.0, 0.0, 0.0, 0.0, 0.0, // specials
            -10.0, -10.0, -10.0, -10.0, // single chars
            -4.0, -3.0, -1.0, // He, ll, Hello
            -9.0, -10.0, -10.0, -10.0, // ▁, w, r, d
            -1.0, -5.0, -5.0, -5.0, -2.0, -2.0, // ▁world, ▁w, or, ld, ▁wor, Hell
            0.0, 0.0, 0.0, 0.0, // byte tokens
            -10.0, -10.0, // <, >
        ];
        let mut special = vec![false; tokens.len()];
        let mut matchable = vec![false; tokens.len()];
        special[..5].fill(true);
        matchable[1..5].fill(true);
        SpmTokenizer::build(tokens, scores, None, special, matchable, Some(0), add_space_prefix)
    }

    #[test]
    fn merges_by_score_and_roundtrips_spaces_and_specials() {
        let tok = sample_tokenizer(false);
        let ids = tok.encode("<bos><start_of_turn>Hello world<end_of_turn>", true);
        assert_eq!(ids, [1, 3, 11, 16, 4]);
        assert_eq!(tok.decode(&ids, true), "Hello world");
        assert_eq!(tok.decode(&ids, false), "<bos><start_of_turn>Hello world<end_of_turn>");
    }

    #[test]
    fn plain_encode_does_not_emit_control_tokens() {
        let tok = sample_tokenizer(false);
        let ids = tok.encode("<end_of_turn>", false);
        assert!(!ids.contains(&4), "control token must not be emitted: {ids:?}");
    }

    #[test]
    fn byte_fallback_roundtrips_utf8_emoji() {
        let tok = sample_tokenizer(false);
        let ids = tok.encode("Hello 😊", false);
        assert_eq!(ids, [11, 12, 22, 23, 24, 25]);
        assert_eq!(tok.decode(&ids, true), "Hello 😊");
    }
}
