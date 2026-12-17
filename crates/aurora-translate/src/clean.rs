// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llimview.cpp,
//   newview/llviewermessage.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Cleaning of the model's answer: a thinking block, the preambles ("Here
//! is the translation:") and the quotes a small model adds around the text.

use crate::prompt::{THINK, THINK_END};

/// A preamble names the translation ("Here is the translation:",
/// "Übersetzung:"): lower case, in the languages the model answers in.
const PREAMBLE_WORDS: [&str; 8] = [
    "translation",
    "translated",
    "übersetzung",
    "traduction",
    "traducción",
    "tradução",
    "traduzione",
    "翻訳",
];

/// Quote pairs a model wraps an answer in.
const QUOTES: [(char, char); 8] = [
    ('"', '"'),
    ('\'', '\''),
    ('“', '”'),
    ('„', '“'),
    ('«', '»'),
    ('「', '」'),
    ('『', '』'),
    ('‘', '’'),
];

/// The translation, from the decoded answer and the original message.
pub fn clean_output(raw: &str, original: &str) -> String {
    let mut text = raw;
    for stop in [crate::prompt::IM_END, crate::prompt::END_OF_TEXT] {
        if let Some(at) = text.find(stop) {
            text = &text[..at];
        }
    }
    let mut text = strip_thinking(text, original).trim();

    let original_names_it = is_preamble(original);
    // A preamble on a line of its own ("Translation:\n…").
    if let Some((first, rest)) = text.split_once('\n')
        && !original_names_it
        && is_preamble(first)
        && (first.trim_end().ends_with([':', '：']) || first.chars().count() <= 40)
        && !rest.trim().is_empty()
    {
        text = rest.trim();
    }
    // A preamble on the same line ("Translation: …"), up to its colon.
    if let Some(at) = text.find([':', '：'])
        && !original_names_it
        && text[..at].chars().count() <= 40
        && is_preamble(&text[..at])
    {
        text = text[at..].trim_start_matches([':', '：']).trim();
    }
    // Notes after a one-line message: keep its first paragraph.
    if !original.trim().contains('\n')
        && let Some((first, _)) = text.split_once('\n')
        && !first.trim().is_empty()
    {
        text = first.trim();
    }

    strip_quotes(text, original).to_string()
}

/// The answer after a thinking block in front of it (`<think>…</think>`),
/// as a tokenizer that reads the tags as text decodes it (candle's GGUF
/// tokenizer reads them as special tokens: `engine::without_thinking`). One
/// never closed is all thinking. A message that writes the tag itself keeps
/// it.
fn strip_thinking<'a>(text: &'a str, original: &str) -> &'a str {
    if original.contains(THINK) {
        return text;
    }
    match text.trim_start().strip_prefix(THINK) {
        Some(rest) => rest.split_once(THINK_END).map_or("", |(_, answer)| answer),
        None => text,
    }
}

fn is_preamble(line: &str) -> bool {
    let line = line.trim().to_lowercase();
    PREAMBLE_WORDS.iter().any(|w| line.contains(w))
}

fn is_quoted(text: &str) -> bool {
    text.chars().count() >= 2 && QUOTES.iter().any(|&(open, close)| text.starts_with(open) && text.ends_with(close))
}

fn strip_quotes<'a>(text: &'a str, original: &str) -> &'a str {
    if is_quoted(original.trim()) {
        return text;
    }
    for (open, close) in QUOTES {
        if text.chars().count() >= 2 && text.starts_with(open) && text.ends_with(close) {
            let inner = &text[open.len_utf8()..text.len() - close.len_utf8()];
            // "a" and "b" is two quotes, not one around the text.
            if !inner.contains(close) {
                return inner.trim();
            }
        }
    }
    text
}

/// Whether the translation only repeats the message, compared without case:
/// the Legacy Viewer then shows nothing (`translateSuccess`,
/// indra/newview/llviewermessage.cpp and llimview.cpp).
pub fn is_unchanged(translation: &str, original: &str) -> bool {
    translation.trim().to_lowercase() == original.trim().to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_answer_is_kept() {
        assert_eq!(clean_output("Hello everyone!", "Hallo zusammen!"), "Hello everyone!");
        assert_eq!(clean_output("  Thanks!<|im_end|>", "Danke!"), "Thanks!");
    }

    #[test]
    fn preambles_are_removed() {
        assert_eq!(clean_output("Translation: Hello everyone!", "Hallo zusammen!"), "Hello everyone!");
        assert_eq!(
            clean_output("Here is the translation:\nHello everyone!", "Hallo zusammen!"),
            "Hello everyone!"
        );
        assert_eq!(clean_output("Übersetzung: Hallo zusammen!", "Hello everyone!"), "Hallo zusammen!");
        assert_eq!(clean_output("翻訳：こんにちは", "Hallo"), "こんにちは");
    }

    #[test]
    fn a_colon_in_the_message_itself_stays() {
        assert_eq!(
            clean_output("Check my store: 50% off", "Schau in meinen Laden: 50% Rabatt"),
            "Check my store: 50% off"
        );
        assert_eq!(
            clean_output("Here is my store: 50% off", "Hier ist mein Laden: 50% Rabatt"),
            "Here is my store: 50% off"
        );
        assert_eq!(
            clean_output("Translation: is it any good?", "Übersetzung: taugt die was?"),
            "Translation: is it any good?"
        );
    }

    #[test]
    fn surrounding_quotes_are_removed_unless_the_original_had_them() {
        assert_eq!(clean_output("\"Hello everyone!\"", "Hallo zusammen!"), "Hello everyone!");
        assert_eq!(clean_output("「こんにちは」", "Hallo"), "こんにちは");
        assert_eq!(clean_output("„Hallo“", "\"Hello\""), "„Hallo“");
        assert_eq!(clean_output("\"Hello\"", "\"Hallo\""), "\"Hello\"");
        assert_eq!(clean_output("\"a\" and \"b\"", "„a“ und „b“"), "\"a\" and \"b\"");
    }

    #[test]
    fn notes_after_a_one_line_message_are_dropped() {
        assert_eq!(
            clean_output("Be right back!\n\n(Note: brb is an abbreviation.)", "bin gleich wieder da"),
            "Be right back!"
        );
    }

    #[test]
    fn a_thinking_block_is_dropped() {
        assert_eq!(
            clean_output(
                "<think>\nThe user wants English.\n</think>\n\nBe right back!",
                "bin gleich wieder da"
            ),
            "Be right back!"
        );
        // an empty one, as Qwen3's template writes it
        assert_eq!(clean_output("<think>\n\n</think>\n\nThanks!", "Danke!"), "Thanks!");
        // never closed: nothing to show
        assert_eq!(clean_output("<think>\nThe user wants", "Danke!"), "");
        // only in front of the answer, and kept when the message has it
        assert_eq!(clean_output("I <think> so", "Ich <denke> schon"), "I <think> so");
        assert_eq!(
            clean_output("<think> darüber nach</think>", "<think> about it</think>"),
            "<think> darüber nach</think>"
        );
    }

    #[test]
    fn unchanged_ignores_case_and_spaces() {
        assert!(is_unchanged(" Hello World ", "hello world"));
        assert!(!is_unchanged("Hallo Welt", "hello world"));
    }
}
