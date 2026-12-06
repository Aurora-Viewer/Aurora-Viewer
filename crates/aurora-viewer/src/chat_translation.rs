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
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            automatic_nearby: false,
            target: "en".into(),
            azure_key: String::new(),
            azure_region: String::new(),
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
            && !self.azure_key.trim().is_empty()
            && self.azure_key.trim().len() <= 256
            && self.azure_key.trim().bytes().all(|b| b.is_ascii_graphic())
            && self.azure_region.trim().len() <= 64
            && self.azure_region.trim().bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    }
}
