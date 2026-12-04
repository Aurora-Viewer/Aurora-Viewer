//! Persisted settings types for local chat translation (`settings.rs`).
//! Kept separate from `translate.rs` so builds without the `translate` Cargo
//! feature still preserve the user's saved translation settings in `settings.json`.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// The `TranslateLanguage` value that follows the interface language.
pub const DEFAULT_LANGUAGE: &str = "default";

/// Per-conversation override for incoming chat translation (only active while
/// global `Settings::incoming` is enabled).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConversationMode {
    #[default]
    Default,
    Always,
    Never,
}

fn is_default_mode(mode: &ConversationMode) -> bool {
    *mode == ConversationMode::Default
}

/// Per-conversation translation override (`None` / absent = global defaults).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ConversationRule {
    #[serde(default, skip_serializing_if = "is_default_mode")]
    pub mode: ConversationMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_language: Option<String>,
}

impl ConversationRule {
    #[cfg(feature = "translate")]
    pub fn is_empty(&self) -> bool {
        self.mode == ConversationMode::Default && self.peer_language.is_none()
    }
}

/// Preferences › Chat › Translation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// TranslateChat: incoming lines translated (off, as in the Legacy
    /// Viewer).
    pub incoming: bool,
    /// TranslateLanguage: a language code, or "default", the interface's
    /// (LLTranslate::getTranslateLanguage).
    pub language: String,
    /// Incoming languages left untranslated in addition to `language`
    /// (ISO 639-1 codes).
    pub skip_languages: Vec<String>,
    /// Show the translate button beside the conversations' fields and allow
    /// outgoing field translations (Aurora's; on by default when a model is
    /// set).
    pub outgoing: bool,
    /// The language the field's button translates into (Aurora's; the last
    /// one chosen in its menu).
    pub outgoing_language: String,
    /// The model file, on this PC; empty: none.
    pub model: String,
    /// The card that offers to download a model was shown and answered:
    /// it never comes again (Preferences keeps its Download button).
    pub download_offered: bool,
    /// Per-conversation overrides (IM / group / conference UUID -> rule).
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub conversations: HashMap<uuid::Uuid, ConversationRule>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            incoming: false,
            language: DEFAULT_LANGUAGE.to_owned(),
            skip_languages: Vec::new(),
            outgoing: true,
            outgoing_language: "en".to_owned(),
            model: String::new(),
            download_offered: false,
            conversations: HashMap::new(),
        }
    }
}
