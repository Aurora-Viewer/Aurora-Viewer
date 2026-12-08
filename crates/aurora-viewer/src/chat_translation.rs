//! Settings shared by ordinary and experimental builds, so switching builds
//! preserves the user's configuration.

use serde::{Deserialize, Serialize};

#[cfg(feature = "chat-translation")]
mod azure;
#[cfg(feature = "chat-translation")]
pub use azure::{DEMO_ORIGINAL, Nearby, Outcome, detect_source, eligible_body, targets_source};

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
            target: "en".into(),
            azure_key: String::new(),
            azure_region: String::new(),
            use_deepl: false,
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
    pub fn ready(&self) -> bool {
        let target = self.target.trim();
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
