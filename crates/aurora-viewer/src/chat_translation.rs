//! Settings shared by ordinary and experimental builds, so switching builds
//! preserves the user's configuration.

use serde::{Deserialize, Serialize};

#[cfg(feature = "chat-translation")]
mod azure;
#[cfg(feature = "chat-translation")]
mod quota;
#[cfg(feature = "chat-translation")]
pub use azure::{DEMO_ORIGINAL, Nearby, Outcome, detect_source, eligible_body, targets_source};
#[cfg(feature = "chat-translation")]
pub use quota::{Reading, Status};

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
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

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            automatic_nearby: false,
            target: String::new(),
            azure_key: String::new(),
            azure_region: String::new(),
            use_deepl: true,
            deepl_key: String::new(),
        }
    }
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
    /// Both Preferences and the chat menu share this opt-in boundary.
    pub fn provider_changed(&mut self, previous_deepl: bool) -> bool {
        let changed = previous_deepl != self.use_deepl;
        if changed {
            self.automatic_nearby = false;
        }
        changed
    }

    /// An empty override follows the active interface language, which already
    /// follows the system language when the viewer language is set to default.
    pub fn default_target(&self) -> &'static str {
        let language = aurora_i18n::language();
        known_target(language, self.use_deepl).unwrap_or_else(|| aurora_i18n::grid_code(language))
    }

    pub fn target_language(&self) -> &str {
        let target = self.target.trim();
        if target.is_empty() {
            self.default_target()
        } else {
            known_target(target, self.use_deepl).unwrap_or(target)
        }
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

#[cfg(all(test, feature = "chat-translation"))]
#[test]
fn changing_provider_disables_automatic_translation_and_keeps_setup() {
    let mut settings = Settings {
        enabled: true,
        automatic_nearby: true,
        target: "ja".into(),
        azure_key: "azure-fixture".into(),
        azure_region: "westus2".into(),
        use_deepl: false,
        deepl_key: "deepl-fixture".into(),
    };
    assert!(!settings.provider_changed(false));
    assert!(settings.automatic_nearby());

    settings.use_deepl = true;
    assert!(settings.provider_changed(false));
    assert!(settings.enabled);
    assert!(!settings.automatic_nearby);
    assert_eq!(settings.active_key(), "deepl-fixture");
    assert_eq!(settings.target_language(), "ja");

    settings.use_deepl = false;
    assert!(settings.provider_changed(true));
    assert!(!settings.automatic_nearby());
    assert_eq!(settings.active_key(), "azure-fixture");
    assert_eq!(settings.azure_region, "westus2");
}

#[cfg(feature = "chat-translation")]
fn known_target(language: &str, use_deepl: bool) -> Option<&'static str> {
    let has = |codes: &[&str]| codes.iter().any(|code| language.eq_ignore_ascii_case(code));
    if has(&["en-gb", "en-uk", "en-au", "en-nz", "en-ie"]) {
        Some(if use_deepl { "en-GB" } else { "en" })
    } else if has(&["en", "en-us", "en-ca"]) {
        Some(if use_deepl { "en-US" } else { "en" })
    } else if has(&["zh", "zh-cn", "zh-sg", "zh-hans", "zh-hans-cn", "zh-hans-sg"]) {
        Some("zh-Hans")
    } else if has(&["zh-tw", "zh-hk", "zh-mo", "zh-hant", "zh-hant-tw", "zh-hant-hk", "zh-hant-mo"]) {
        Some("zh-Hant")
    } else if has(&["pt", "pt-br"]) {
        Some(if use_deepl { "pt-BR" } else { "pt" })
    } else if has(&["pt-pt"]) {
        Some("pt-PT")
    } else if has(&["no", "nb", "nb-no"]) {
        Some("nb")
    } else {
        None
    }
}

#[cfg(all(test, feature = "chat-translation"))]
#[test]
fn automatic_target_preserves_supported_language_variants() {
    for (locale, azure, deepl) in [
        ("en-AU", "en", "en-GB"),
        ("en", "en", "en-US"),
        ("en-UK", "en", "en-GB"),
        ("EN-US", "en", "en-US"),
        ("zh", "zh-Hans", "zh-Hans"),
        ("zh-CN", "zh-Hans", "zh-Hans"),
        ("ZH-HANT-TW", "zh-Hant", "zh-Hant"),
        ("pt-BR", "pt", "pt-BR"),
        ("pt-PT", "pt-PT", "pt-PT"),
    ] {
        assert_eq!(known_target(locale, false), Some(azure));
        assert_eq!(known_target(locale, true), Some(deepl));
    }
    let settings = Settings {
        target: " ja ".into(),
        ..Default::default()
    };
    assert_eq!(settings.target_language(), "ja");
    assert!(Settings::default().use_deepl);
    let saved: Settings = serde_json::from_value(serde_json::json!({"use_deepl": false})).unwrap();
    assert!(!saved.use_deepl);
}
