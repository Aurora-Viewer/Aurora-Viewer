//! Settings shared by ordinary and experimental builds, so switching builds
//! preserves the user's configuration.

use serde::{Deserialize, Serialize};

#[cfg(feature = "chat-translation")]
mod azure;
#[cfg(feature = "chat-translation")]
pub use azure::{DEMO_ORIGINAL, Nearby, Outcome, detect_source, eligible_body, targets_source};

#[derive(Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub automatic_nearby: bool,
    pub target: String,
    pub azure_key: String,
    pub azure_region: String,
    pub use_deepl: bool,
    #[serde(skip)]
    pub deepl_key: String,
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Settings")
            .field("enabled", &self.enabled)
            .field("target", &self.target)
            .field("azure_region", &self.azure_region)
            .finish_non_exhaustive()
    }
}

#[cfg(feature = "chat-translation")]
impl Settings {
    /// An empty override follows the active interface language, which already
    /// follows the system language when the viewer language is set to default.
    pub fn default_target(&self) -> &'static str {
        interface_target(aurora_i18n::language(), self.use_deepl)
    }

    pub fn target_language(&self) -> &str {
        let target = self.target.trim();
        if target.is_empty() { self.default_target() } else { target }
    }

    pub fn ready(&self) -> bool {
        let target = self.target_language();
        (2..=24).contains(&target.len())
            && target
                .split('-')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric()))
            && !self.active_key().is_empty()
            && self.active_key().len() <= 256
            && self.active_key().bytes().all(|b| b.is_ascii_graphic())
            && (self.use_deepl
                || (self.azure_region.trim().len() <= 64
                    && self.azure_region.trim().bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')))
    }

    pub fn active_key(&self) -> &str {
        if self.use_deepl {
            self.deepl_key.trim()
        } else {
            self.azure_key.trim()
        }
    }

    pub fn automatic_nearby(&self) -> bool {
        !self.use_deepl && self.automatic_nearby
    }
}

#[cfg(feature = "chat-translation")]
fn interface_target(language: &str, use_deepl: bool) -> &str {
    match (language, use_deepl) {
        ("en-GB" | "en-AU", true) => "en-GB",
        ("en", true) => "en-US",
        ("zh" | "zh-Hans", _) => "zh-Hans",
        ("zh-Hant" | "pt-BR" | "pt-PT", _) => language,
        _ => aurora_i18n::grid_code(language),
    }
}

#[cfg(all(test, feature = "chat-translation"))]
#[test]
fn automatic_target_preserves_supported_language_variants() {
    for (locale, azure, deepl) in [
        ("en-AU", "en", "en-GB"),
        ("en", "en", "en-US"),
        ("fr", "fr", "fr"),
        ("zh", "zh-Hans", "zh-Hans"),
        ("zh-Hant", "zh-Hant", "zh-Hant"),
        ("pt-PT", "pt-PT", "pt-PT"),
    ] {
        assert_eq!(interface_target(locale, false), azure);
        assert_eq!(interface_target(locale, true), deepl);
    }
    let settings = Settings {
        target: " ja ".into(),
        ..Default::default()
    };
    assert_eq!(settings.target_language(), "ja");
}
