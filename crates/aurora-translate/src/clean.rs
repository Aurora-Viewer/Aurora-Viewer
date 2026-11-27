//! Cleaning of the model's answer: the preambles ("Here is the
//! translation:") and the quotes a small model adds around the text.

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
    let mut text = text.trim();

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
    fn unchanged_ignores_case_and_spaces() {
        assert!(is_unchanged(" Hello World ", "hello world"));
        assert!(!is_unchanged("Hallo Welt", "hello world"));
    }
}
