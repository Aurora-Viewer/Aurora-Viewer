//! Languages and the detection that skips a line already in the target
//! language (whatlang: trigrams and scripts, pure Rust, MIT).

use whatlang::{Detector, Lang};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Language {
    English,
    German,
    French,
    Japanese,
    Spanish,
    /// Brazilian Portuguese; whatlang does not tell it from Portugal's.
    Portuguese,
}

impl Language {
    pub const ALL: [Language; 6] = [
        Language::English,
        Language::German,
        Language::French,
        Language::Japanese,
        Language::Spanish,
        Language::Portuguese,
    ];

    /// ISO 639-1, the codes of the Legacy Viewer's `TranslateLanguage`.
    pub fn code(self) -> &'static str {
        match self {
            Language::English => "en",
            Language::German => "de",
            Language::French => "fr",
            Language::Japanese => "ja",
            Language::Spanish => "es",
            Language::Portuguese => "pt",
        }
    }

    /// The name the prompt gives the model.
    pub fn english_name(self) -> &'static str {
        match self {
            Language::English => "English",
            Language::German => "German",
            Language::French => "French",
            Language::Japanese => "Japanese",
            Language::Spanish => "Spanish",
            Language::Portuguese => "Brazilian Portuguese",
        }
    }

    fn whatlang(self) -> Lang {
        match self {
            Language::English => Lang::Eng,
            Language::German => Lang::Deu,
            Language::French => Lang::Fra,
            Language::Japanese => Lang::Jpn,
            Language::Spanish => Lang::Spa,
            Language::Portuguese => Lang::Por,
        }
    }

    fn from_whatlang(lang: Lang) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.whatlang() == lang)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Detection {
    /// whatlang's three-letter code (`deu`), any of its 70 languages.
    pub code: &'static str,
    /// The language when it is one of ours.
    pub language: Option<Language>,
    pub confidence: f64,
    pub reliable: bool,
}

/// The text the detector sees: without URLs, the `/me` prefix and
/// SLURL-like tokens, which are not words of any language.
pub fn detection_text(text: &str) -> String {
    let (_, text) = crate::prompt::split_emote(text);
    text.split_whitespace()
        .filter(|w| !(w.contains("://") || w.starts_with("www.") || w.starts_with("secondlife:")))
        .collect::<Vec<_>>()
        .join(" ")
}

fn detection(info: whatlang::Info) -> Detection {
    Detection {
        code: info.lang().code(),
        language: Language::from_whatlang(info.lang()),
        confidence: info.confidence(),
        reliable: info.is_reliable(),
    }
}

/// Any of whatlang's languages.
pub fn detect(text: &str) -> Option<Detection> {
    whatlang::detect(&detection_text(text)).map(detection)
}

/// Among the given languages only (the chat's likely ones): fewer wrong
/// guesses on short lines.
pub fn detect_among(text: &str, among: &[Language]) -> Option<Detection> {
    let detector = Detector::with_allowlist(among.iter().map(|l| l.whatlang()).collect());
    detector.detect(&detection_text(text)).map(detection)
}

/// The confidence from which a line detected among our languages stays
/// untranslated. whatlang's own `is_reliable` refuses half of the spike's
/// chat lines, short and long; among the 6 languages, the lines at 0.8 or more
/// were all detected right, the mixed German / English one at 0.19.
pub const SKIP_CONFIDENCE: f64 = 0.8;

/// Whether a line can stay untranslated: detected as the target, among our
/// languages, with [`SKIP_CONFIDENCE`]. A doubtful guess translates (the
/// model returns the same text, which the caller then hides, like the Legacy
/// Viewer's `translateSuccess`).
pub fn already_in(text: &str, target: Language) -> bool {
    detect_among(text, &Language::ALL).is_some_and(|d| d.language == Some(target) && d.confidence >= SKIP_CONFIDENCE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_and_emote_prefix_are_not_detected() {
        assert_eq!(
            detection_text("/me looks at https://example.com/x and www.example.com"),
            "looks at and"
        );
    }

    #[test]
    fn plain_sentences_are_detected() {
        let de = detect("Ich habe heute den ganzen Nachmittag an meinem Haus gebaut und bin jetzt müde.");
        assert_eq!(de.map(|d| d.language), Some(Some(Language::German)));
        let ja = detect("こんばんは、このドレスはどこで買えますか？");
        assert_eq!(ja.map(|d| d.language), Some(Some(Language::Japanese)));
    }

    #[test]
    fn a_confident_target_line_is_skipped() {
        let en = "I have been building my house all afternoon and now I am really tired.";
        assert!(already_in(en, Language::English));
        assert!(!already_in(en, Language::German));
    }

    #[test]
    fn a_doubtful_line_is_translated() {
        // German and English mixed: whatlang leans to English at 0.19.
        let mixed = "Ich hab grad voll das lag, the sim is crashing again, sorry guys";
        assert!(!already_in(mixed, Language::English));
        assert!(!already_in(mixed, Language::German));
    }
}
