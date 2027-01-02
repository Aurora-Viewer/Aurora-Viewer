// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fschathistory.cpp, newview/fschathistory.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! What a notice of the viewer in the nearby chat is about (#741): a
//! teleport, a resident, an item, the region, the music, a call… Its compact row
//! shows an icon of that kind instead of the same "i" for all of them.
//!
//! The topic is kept beside the lines, by each notice's time and text, so
//! that a chat line keeps its shape for everything else (transcripts,
//! conversations, the other notices); a notice whose topic was not noted
//! (one read back from a transcript, one of a conversation) is `Info`.

use super::ChatLine;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::time::SystemTime;

/// What a notice is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Topic {
    /// Anything else: the viewer's own information.
    #[default]
    Info,
    /// A resident: blocked, a bump.
    People,
    /// The radar's alerts: a resident entering or leaving the region, the
    /// chat range or the draw distance, and friends online or offline
    /// (CHAT_TYPE_RADAR). The chat keeps them out of the brackets, as
    /// FSChatHistory::appendMessage does.
    Radar,
    /// A teleport, its progress or its failure, home.
    Teleport,
    /// An item of the inventory or an object.
    Items,
    /// The region: its restart, its alerts.
    Region,
    /// The parcel's music.
    Media,
    /// A call: its start, its end, its errors.
    Call,
    /// Something refused or that failed.
    Warning,
}

/// Conversation notices kept independently of retained nearby notices.
const KEEP: usize = 512;

#[derive(Debug, Default)]
pub struct Topics {
    recent: VecDeque<(SystemTime, u64, Topic)>,
    nearby: HashMap<(SystemTime, u64), Topic>,
}

fn text_key(text: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

impl Topics {
    /// `line` is about `topic` (nothing to keep for `Info`).
    pub fn note(&mut self, line: &ChatLine, topic: Topic) {
        if topic == Topic::Info {
            return;
        }
        if self.recent.len() == KEEP {
            self.recent.pop_front();
        }
        self.recent.push_back((line.time, text_key(&line.text), topic));
    }

    /// Record a nearby notice after filtering its text.
    pub(super) fn note_nearby(&mut self, line: &ChatLine, topic: Topic) {
        if topic != Topic::Info {
            self.nearby.insert((line.time, text_key(&line.text)), topic);
        }
    }

    pub(super) fn forget_nearby(&mut self, line: &ChatLine) {
        self.nearby.remove(&(line.time, text_key(&line.text)));
    }

    pub(super) fn clear_nearby(&mut self) {
        self.nearby.clear();
    }

    /// What `line` is about.
    pub fn of(&self, line: &ChatLine) -> Topic {
        let key = text_key(&line.text);
        if let Some(topic) = self.nearby.get(&(line.time, key)) {
            return *topic;
        }
        self.recent
            .iter()
            .rev()
            .find(|(time, text, _)| *time == line.time && *text == key)
            .map_or(Topic::Info, |(_, _, topic)| *topic)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{ChatKind, Origin};
    use std::time::Duration;

    fn notice(secs: u64, text: &str) -> ChatLine {
        ChatLine {
            time: SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000 + secs),
            from: String::new(),
            text: text.into(),
            kind: ChatKind::System,
            source: uuid::Uuid::nil(),
            origin: Origin::Live,
            blocked: false,
            beyond_range: false,
            speaker: Default::default(),
            private_history: false,
        }
    }

    #[test]
    fn nearby_media_survives_conversation_notices_until_removed() {
        let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.system_notice("Now playing: a track", Topic::Media);
        let media = world.chat.back().unwrap().clone();

        for i in 0..KEEP + 1 {
            world.conversation_notice(uuid::Uuid::from_u128(7), format!("Conversation notice {i}"), Topic::Call);
        }

        assert_eq!(world.notice_topics.of(&media), Topic::Media);

        for _ in 0..crate::world::MAX_CHAT {
            world.system_message("Nearby message");
        }

        assert_eq!(world.notice_topics.of(&media), Topic::Info);
        assert!(world.notice_topics.nearby.is_empty());

        world.system_notice("Now playing: another track", Topic::Media);
        let media = world.chat.back().unwrap().clone();
        world.clear_nearby_chat();
        assert_eq!(world.notice_topics.of(&media), Topic::Info);
        assert!(world.notice_topics.nearby.is_empty());
    }

    #[test]
    fn a_notice_keeps_its_topic_and_an_unknown_one_is_info() {
        let mut topics = Topics::default();
        let online = notice(0, "Nova Example is online.");
        let tp = notice(1, "Teleporting to Aurora Demo…");
        let bump = notice(2, "Orion Example bumped you.");
        topics.note(&online, Topic::Radar);
        topics.note(&tp, Topic::Teleport);
        topics.note(&bump, Topic::People);
        assert_eq!(topics.of(&online), Topic::Radar);
        assert_eq!(topics.of(&tp), Topic::Teleport);
        assert_eq!(topics.of(&bump), Topic::People);
        // the same text at another time, another text at the same time
        assert_eq!(topics.of(&notice(5, "Nova Example is online.")), Topic::Info);
        assert_eq!(topics.of(&notice(0, "Orion Example is online.")), Topic::Info);
        // only so many are kept
        for i in 0..KEEP as u64 {
            topics.note(&notice(10 + i, "busy"), Topic::Region);
        }
        assert_eq!(topics.of(&online), Topic::Info);
        assert_eq!(topics.recent.len(), KEEP);
    }
}
