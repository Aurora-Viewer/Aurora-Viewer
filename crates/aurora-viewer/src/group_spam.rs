//! Group chat anti-spam: a group message with a link to a region is spam.
//! While the filter is on for its group, the message is hidden in the
//! group's chat and notifies nothing; it is kept, and shows again once
//! the filter is off. Aurora's own (Firestorm's Omnifilter, `omnifilter`,
//! drops or rewrites by rules, for every kind of message).
//!
//! One switch for every group in Preferences, and one per group in the
//! group chat's ⋯ menu, which overrides it:
//!
//!   Preferences: on ──┬── Group A (follows) ──── on
//!                     └── Group B (its ⋯: off) ─ off
//!
//! The Preferences switch sets every group again (the overrides are
//! cleared).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

/// The schemes a bare place link is written without.
const BARE_HOSTS: [&str; 2] = ["maps.secondlife.com/", "slurl.com/"];

/// What wraps a link in a sentence: `(see <url>!)`.
const WRAPPING: &[char] = &['<', '>', '(', ')', '[', ']', '"', '\'', ',', '.', '!', '?', ';', ':'];

/// Whether `text` links to a region: a SLURL, a teleport or region app
/// link, a map link (with or without its `https://`) or a hypergrid one.
pub fn has_region_link(text: &str) -> bool {
    text.split_whitespace().any(|word| {
        // a trailing ':' or '/' stays: `secondlife:///app/...` starts with them
        let word = word
            .trim_start_matches(WRAPPING)
            .trim_end_matches(|c| WRAPPING.contains(&c) && c != ':');
        let lower = word.to_ascii_lowercase();
        if BARE_HOSTS.iter().any(|host| lower.starts_with(host)) {
            return crate::slurl::place_link(&format!("https://{word}")).is_some();
        }
        crate::slurl::place_link(word).is_some()
    })
}

/// The filter's switches, kept in the settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpamFilter {
    /// Every group's, unless the group says otherwise.
    pub on: bool,
    /// The groups switched apart from `on` in their ⋯ menu.
    pub groups: HashMap<Uuid, bool>,
}

impl SpamFilter {
    /// Whether the filter is on for `group`.
    pub fn active(&self, group: Uuid) -> bool {
        self.groups.get(&group).copied().unwrap_or(self.on)
    }

    /// The Preferences switch: every group on or off.
    pub fn set_all(&mut self, on: bool) {
        self.on = on;
        self.groups.clear();
    }

    /// The group's ⋯ menu entry. A group back to the common state keeps no
    /// override, so the next Preferences change reaches it as the others.
    pub fn toggle(&mut self, group: Uuid) {
        let on = !self.active(group);
        if on == self.on {
            self.groups.remove(&group);
            return;
        }
        self.groups.insert(group, on);
    }

    /// Whether a message of `group` is hidden and notifies nothing.
    pub fn blocks(&self, group: Uuid, text: &str) -> bool {
        self.active(group) && has_region_link(text)
    }
}

#[cfg(test)]
#[path = "group_spam_tests.rs"]
mod tests;
