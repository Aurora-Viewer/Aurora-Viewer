// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/exogroupmutelist.cpp
//     Copyright (C) 2012 Katharine Berry
//     originally LGPL 2.1 only
//   newview/llmutelist.cpp, newview/llmutelist.h, newview/llviewermessage.cpp,
//   newview/llvoavatar.cpp, newview/llvoavatar.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Darl (the mute list's fallback to its cached copy)
//     and Ansariel Hiller (FS:Ansariel, never muting oneself)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Block (mute) list, ported from Firestorm's LLMuteList (llmutelist.cpp,
//! originally LGPL 2.1): agents, objects and groups blocked by id, legacy blocks by name
//! (also used for group chat, exoGroupMuteList's "Group:<id>"), per-entry
//! flags, the server copy (MuteListRequest / UpdateMuteListEntry /
//! RemoveMuteListEntry) and the `<agent>.cached_mute` cache file.

use aurora_net::NetCommand;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Instant;
use uuid::Uuid;

/// LLMute::EType.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MuteType {
    ByName = 0,
    Agent = 1,
    Object = 2,
    Group = 3,
    External = 4,
}

impl MuteType {
    fn from_i32(v: i32) -> MuteType {
        match v {
            1 => MuteType::Agent,
            2 => MuteType::Object,
            3 => MuteType::Group,
            4 => MuteType::External,
            _ => MuteType::ByName,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            MuteType::ByName => aurora_i18n::tr!("common-by-name"),
            MuteType::Agent => aurora_i18n::tr!("common-resident"),
            MuteType::Object => aurora_i18n::tr!("common-object"),
            MuteType::Group => aurora_i18n::tr!("common-group"),
            MuteType::External => aurora_i18n::tr!("world-mutes-external"),
        }
    }
}

/// Entry flags: a set bit means this property is NOT muted (inverted so
/// that old entries without flags mute everything). LL's comment says the
/// object sounds bit is the other way round, but isMuted treats it alike.
pub mod flag {
    pub const TEXT_CHAT: u32 = 0x1;
    pub const VOICE_CHAT: u32 = 0x2;
    pub const PARTICLES: u32 = 0x4;
    pub const OBJECT_SOUNDS: u32 = 0x8;
    pub const ALL: u32 = 0xF;
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mute {
    pub id: Uuid,
    /// Avatar name ("Resident" last name left out), or the object's or
    /// group's whole name.
    pub name: String,
    pub kind: MuteType,
    pub flags: u32,
}

/// Load state (LLMuteList::EMuteListState / EMuteListSource).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadState {
    Initial,
    Requested(Instant),
    /// Loaded from the server (or the cache it told us to use).
    Loaded,
    /// Only our cached copy (server silent): never written back.
    Degraded,
}

/// MuteListLimit.
pub const MUTE_LIMIT: usize = 1000;
/// LLMuteList::updateLoadState: wait this long for the server.
const REQUEST_TIMEOUT_SECS: u64 = 30;

#[derive(Debug)]
pub struct MuteList {
    mutes: BTreeMap<Uuid, Mute>,
    legacy: BTreeSet<String>,
    pub state: LoadState,
    /// Bumped on every change (cheap "did it change" checks).
    pub version: u64,
    agent: Uuid,
    /// The list came from the server: its file, its "use your cache" or
    /// its "empty" (MLS_SERVER, MLS_SERVER_CACHE, MLS_SERVER_EMPTY). Not
    /// the cached copy of a timeout (MLS_FALLBACK_CACHE), nor a list that
    /// is only loaded because the user changed it first (updateAdd keeps
    /// MLS_NONE).
    from_server: bool,
}

impl Default for MuteList {
    fn default() -> Self {
        MuteList {
            mutes: BTreeMap::new(),
            legacy: BTreeSet::new(),
            state: LoadState::Initial,
            version: 0,
            agent: Uuid::nil(),
            from_server: false,
        }
    }
}

/// Why an entry could not be added (LLMuteList::add notifications).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddError {
    Linden,
    Myself,
    Limit,
    Empty,
    Duplicate,
}

impl AddError {
    pub fn message(&self) -> String {
        match self {
            AddError::Linden => aurora_i18n::tr!("world-mutes-cannot-block-a-linden-s-chat").into(),
            AddError::Myself => aurora_i18n::tr!("world-mutes-you-cannot-block-yourself").into(),
            AddError::Limit => aurora_i18n::tr!("world-mutes-block-list-full-entries", MUTE_LIMIT = format!("{}", MUTE_LIMIT)),
            AddError::Empty => aurora_i18n::tr!("world-mutes-empty-name").into(),
            AddError::Duplicate => aurora_i18n::tr!("world-mutes-already-on-the-block-list").into(),
        }
    }
}

/// Group chat blocks are legacy by-name entries (exoGroupMuteList).
pub fn group_chat_name(group: &Uuid) -> String {
    format!("Group:{group}")
}

/// "First Linden" / "first.linden" (LLMuteList::isLinden).
pub fn is_linden(name: &str) -> bool {
    let n = name.replace('.', " ");
    let mut it = n.split_whitespace();
    it.next();
    it.next().is_some_and(|last| last.eq_ignore_ascii_case("linden"))
}

impl MuteList {
    pub fn reset(&mut self, agent: Uuid) {
        *self = MuteList {
            agent,
            ..Default::default()
        };
    }

    pub fn is_loaded(&self) -> bool {
        matches!(self.state, LoadState::Loaded | LoadState::Degraded)
    }

    /// The list is the server's, not a fallback: what lets the grid's
    /// direct-IM history be fetched (LLMuteList::isLoadedFromServer,
    /// indra/newview/llmutelist.h, LL viewer 26.5).
    pub fn is_loaded_from_server(&self) -> bool {
        self.is_loaded() && self.from_server
    }

    /// `<cache>/<agent>.cached_mute` (LLMuteList::getCacheFilename).
    pub fn cache_file(cache_dir: &Path, agent: &Uuid) -> PathBuf {
        cache_dir.join(format!("{agent}.cached_mute"))
    }

    /// MuteListRequest with the CRC of our cached copy.
    pub fn request(&mut self, cache_dir: Option<&Path>) -> NetCommand {
        let crc = Self::read_cache(cache_dir, &self.agent)
            .map(|b| aurora_net::social::ll_crc(&b))
            .unwrap_or(0);
        self.state = LoadState::Requested(Instant::now());
        NetCommand::RequestMuteList { crc }
    }

    /// The server did not answer in time: our cached copy, if any
    /// (LLMuteList::tryLoadCacheFallback). True when the state changed.
    pub fn check_timeout(&mut self, cache_dir: Option<&Path>) -> bool {
        let LoadState::Requested(t) = self.state else {
            return false;
        };
        if t.elapsed().as_secs() < REQUEST_TIMEOUT_SECS {
            return false;
        }
        log::warn!("mute list request timed out; using the cached copy");
        let text = Self::read_cache(cache_dir, &self.agent).and_then(|b| String::from_utf8(b).ok());
        self.load_text(text.as_deref().unwrap_or(""));
        self.state = LoadState::Degraded;
        self.from_server = false;
        true
    }

    /// From the server (file, "use your cache" or "empty").
    pub fn on_server(&mut self, src: aurora_net::MuteListSource, cache_dir: Option<&Path>) {
        let text = match src {
            aurora_net::MuteListSource::File(t) => t,
            aurora_net::MuteListSource::UseCache => Self::read_cache(cache_dir, &self.agent)
                .and_then(|b| String::from_utf8(b).ok())
                .unwrap_or_default(),
            aurora_net::MuteListSource::ServerEmpty => {
                self.on_server_empty(cache_dir);
                return;
            }
        };
        // entries added before the list arrived stay (they were sent already)
        let pending: Vec<Mute> = if self.is_loaded() {
            Vec::new()
        } else {
            self.mutes.values().cloned().collect()
        };
        self.load_text(&text);
        for m in pending {
            self.mutes.entry(m.id).or_insert(m);
        }
        self.state = LoadState::Loaded;
        self.from_server = true;
        log::info!("mute list: {} entries, {} by name", self.mutes.len(), self.legacy.len());
        self.save(cache_dir);
    }

    /// LLDispatchEmptyMuteList (llmutelist.cpp): the server holds no block
    /// list. Entries we only have from our cached copy (the request timed
    /// out first) are outdated and dropped, as there; entries the user added
    /// before any list came (`changed` made it loaded) were sent already and
    /// stay. Then the list is loaded from the
    /// server (MLS_SERVER_EMPTY), so the cache file is written again, empty
    /// when nothing stays (LLMuteList::cache).
    fn on_server_empty(&mut self, cache_dir: Option<&Path>) {
        if self.state == LoadState::Degraded && !(self.mutes.is_empty() && self.legacy.is_empty()) {
            log::warn!("mute list: the server says it is empty, but our cached copy is not; dropping it");
            self.mutes.clear();
            self.legacy.clear();
        }
        self.version += 1;
        self.state = LoadState::Loaded;
        self.from_server = true;
        log::info!(
            "mute list: empty on the server, {} entries kept",
            self.mutes.len() + self.legacy.len()
        );
        self.save(cache_dir);
    }

    /// LLMuteList::loadFromFile: lines " %d %254s %254[^|]| %u".
    fn load_text(&mut self, text: &str) {
        self.mutes.clear();
        self.legacy.clear();
        for line in text.lines() {
            if let Some(m) = parse_line(line) {
                if m.id.is_nil() || m.kind == MuteType::ByName {
                    if !m.name.is_empty() {
                        self.legacy.insert(m.name);
                    }
                } else {
                    self.mutes.insert(m.id, m);
                }
            }
        }
        self.version += 1;
    }

    /// LLMuteList::saveToFile (never from the degraded state, like cache()).
    pub fn save(&self, cache_dir: Option<&Path>) {
        if self.state != LoadState::Loaded || self.agent.is_nil() {
            return;
        }
        let Some(dir) = cache_dir else {
            return;
        };
        // published whole: a write cut short (another viewer saving at the
        // same time, a crash) must not leave a partial list, which would
        // unmute people until the server answers (the fallback copy). Written
        // by the save thread (saves.rs), which waits for a file another
        // program holds; no disk flush, as before: the server holds the list.
        let (dir, path, text) = (dir.to_owned(), Self::cache_file(dir, &self.agent), self.to_text());
        crate::saves::replace(path.clone(), move || {
            let _ = std::fs::create_dir_all(&dir);
            if let Err(e) = crate::atomic_file::publish(&path, text.as_bytes()) {
                log::warn!("mute list cache: {e}");
            }
        });
    }

    /// Our cached copy, read without waiting for a save under way: the
    /// copy is published whole, so a read sees the last copy or the new one.
    /// The last one only makes the server send its list (another CRC) or
    /// stands in for it a little older, as a copy another viewer of the
    /// same account wrote would.
    fn read_cache(cache_dir: Option<&Path>, agent: &Uuid) -> Option<Vec<u8>> {
        std::fs::read(Self::cache_file(cache_dir?, agent)).ok()
    }

    fn to_text(&self) -> String {
        let mut s = String::new();
        for n in &self.legacy {
            s.push_str(&format!("{} {} {}|\n", MuteType::ByName as i32, Uuid::nil(), n));
        }
        for m in self.mutes.values().filter(|m| m.kind != MuteType::External) {
            s.push_str(&format!("{} {} {}|{}\n", m.kind as i32, m.id, m.name, m.flags));
        }
        s
    }

    /// LLMuteList::isMuted(id, name, flags): `flags` = the properties the
    /// caller cares about (0 = any). Legacy entries match by name.
    pub fn is_muted(&self, id: &Uuid, name: &str, flags: u32) -> bool {
        if *id == self.agent && !id.is_nil() {
            return false;
        }
        if let Some(m) = self.mutes.get(id) {
            // a set flag means this property is not muted
            return flags & m.flags == 0;
        }
        !name.is_empty() && self.legacy.contains(name)
    }

    pub fn is_muted_id(&self, id: &Uuid) -> bool {
        self.is_muted(id, "", 0)
    }

    /// Text chat / IM blocked.
    pub fn text_muted(&self, id: &Uuid, name: &str) -> bool {
        self.is_muted(id, name, flag::TEXT_CHAT)
    }

    /// Object sounds of an owner / object (process_sound_trigger: plain
    /// isMuted with flagObjectSounds).
    pub fn sounds_muted(&self, id: &Uuid) -> bool {
        self.is_muted(id, "", flag::OBJECT_SOUNDS)
    }

    pub fn group_chat_muted(&self, group: &Uuid) -> bool {
        self.legacy.contains(&group_chat_name(group))
    }

    /// Residents with an entry (any flags: LLVOAvatar::isInMuteList).
    pub fn blocked_ids(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.mutes.values().filter(|m| m.kind == MuteType::Agent).map(|m| m.id)
    }

    pub fn get(&self, id: &Uuid) -> Option<&Mute> {
        self.mutes.get(id)
    }

    pub fn len(&self) -> usize {
        self.mutes.len() + self.legacy.len()
    }

    /// Entries sorted by name (LLMuteList::getMutes), group chat blocks left out.
    pub fn entries(&self) -> Vec<Mute> {
        let mut v: Vec<Mute> = self.mutes.values().cloned().collect();
        v.extend(self.legacy.iter().filter(|n| !n.starts_with("Group:")).map(|n| Mute {
            id: Uuid::nil(),
            name: n.clone(),
            kind: MuteType::ByName,
            flags: 0,
        }));
        v.sort_by_key(|m| m.name.to_uppercase());
        v
    }

    /// LLMuteList::add: `flags` = properties to mute (0 = all). Returns the
    /// message for the server.
    pub fn add(&mut self, mute: Mute, flags: u32) -> Result<NetCommand, AddError> {
        if mute.kind == MuteType::Agent && is_linden(&mute.name) && (flags & flag::TEXT_CHAT != 0 || flags == 0) {
            return Err(AddError::Linden);
        }
        if mute.kind == MuteType::Agent && mute.id == self.agent {
            return Err(AddError::Myself);
        }
        if self.len() >= MUTE_LIMIT {
            return Err(AddError::Limit);
        }
        if mute.kind == MuteType::ByName {
            if mute.name.is_empty() {
                return Err(AddError::Empty);
            }
            if !self.legacy.insert(mute.name.clone()) {
                return Err(AddError::Duplicate);
            }
            self.changed();
            return Ok(NetCommand::UpdateMute {
                id: Uuid::nil(),
                name: mute.name,
                kind: 0,
                flags: 0,
            });
        }
        // an existing entry keeps its flags, a new one starts "nothing muted"
        let mut m = mute;
        m.flags = self.mutes.get(&m.id).map(|e| e.flags).unwrap_or(flag::ALL);
        if let (true, Some(e)) = (m.name.is_empty(), self.mutes.get(&m.id)) {
            m.name = e.name.clone();
        }
        m.flags = if flags != 0 { m.flags & !flags } else { 0 };
        let cmd = NetCommand::UpdateMute {
            id: m.id,
            name: m.name.clone(),
            kind: m.kind as i32,
            flags: m.flags,
        };
        self.mutes.insert(m.id, m);
        self.changed();
        Ok(cmd)
    }

    /// LLMuteList::remove: `flags` = properties to unmute (0 = the whole
    /// entry). Legacy entries are matched by name.
    pub fn remove(&mut self, id: &Uuid, name: &str, flags: u32) -> Option<NetCommand> {
        if let Some(mut m) = self.mutes.remove(id) {
            let cmd = if flags != 0 {
                m.flags |= flags;
                if m.flags == flag::ALL {
                    NetCommand::RemoveMute {
                        id: m.id,
                        name: m.name.clone(),
                    }
                } else {
                    let c = NetCommand::UpdateMute {
                        id: m.id,
                        name: m.name.clone(),
                        kind: m.kind as i32,
                        flags: m.flags,
                    };
                    self.mutes.insert(m.id, m);
                    c
                }
            } else {
                NetCommand::RemoveMute {
                    id: m.id,
                    name: m.name.clone(),
                }
            };
            self.changed();
            return Some(cmd);
        }
        if self.legacy.remove(name) {
            self.changed();
            return Some(NetCommand::RemoveMute {
                id: Uuid::nil(),
                name: name.to_owned(),
            });
        }
        None
    }

    fn changed(&mut self) {
        self.version += 1;
        // LLMuteList::updateAdd: the server may never answer when it has no
        // file, so any change makes the list "loaded"
        if !self.is_loaded() {
            self.state = LoadState::Loaded;
        }
    }
}

fn parse_line(line: &str) -> Option<Mute> {
    let line = line.trim_start();
    let (kind, rest) = line.split_once(char::is_whitespace)?;
    let kind: i32 = kind.parse().ok()?;
    let rest = rest.trim_start();
    let (id, rest) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let id = Uuid::parse_str(id).unwrap_or(Uuid::nil());
    // One space comes before the name (saveToFile, and the server's file: it
    // matches our copy by its CRC); any other belongs to the name. The scanf
    // of LLMuteList::loadFromFile (Second Life viewer,
    // indra/newview/llmutelist.cpp; the same in Firestorm and Alchemy) skips
    // them all, so an entry that begins with a space is read back under
    // another name than the one blocked, and unblocking it asks the server to
    // remove that other name.
    let (name, flags) = match rest.split_once('|') {
        Some((n, f)) => (n, f.trim().parse::<u32>().unwrap_or(0)),
        None => (rest.trim_end(), 0),
    };
    Some(Mute {
        id,
        name: name.to_owned(),
        kind: MuteType::from_i32(kind),
        flags,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> MuteList {
        let mut m = MuteList::default();
        m.reset(Uuid::from_u128(99));
        m
    }

    /// LLMuteList::isLoadedFromServer: the server's file, its "use your
    /// cache" and its "empty" count; the timeout's cached copy and a list
    /// only the user's own change made loaded do not.
    #[test]
    fn only_the_servers_answer_makes_the_list_server_loaded() {
        for src in [
            aurora_net::MuteListSource::File(String::new()),
            aurora_net::MuteListSource::UseCache,
            aurora_net::MuteListSource::ServerEmpty,
        ] {
            let mut m = list();
            assert!(!m.is_loaded_from_server());
            m.request(None);
            assert!(!m.is_loaded_from_server());
            m.on_server(src, None);
            assert!(m.is_loaded_from_server());
        }
        // the timeout's fallback: loaded, not from the server
        let mut m = list();
        m.request(None);
        m.state = LoadState::Requested(Instant::now() - std::time::Duration::from_secs(REQUEST_TIMEOUT_SECS + 1));
        assert!(m.check_timeout(None));
        assert!(m.is_loaded() && !m.is_loaded_from_server());
        // the server answering late still makes it the server's
        m.on_server(aurora_net::MuteListSource::UseCache, None);
        assert!(m.is_loaded_from_server());
        // a block added before any list came (updateAdd): loaded only
        let mut m = list();
        let added = m.add(
            Mute {
                id: Uuid::from_u128(5),
                name: "Jane".into(),
                kind: MuteType::Agent,
                flags: 0,
            },
            0,
        );
        assert!(added.is_ok());
        assert!(m.is_loaded() && !m.is_loaded_from_server());
        // a new login forgets it
        m.on_server(aurora_net::MuteListSource::ServerEmpty, None);
        m.reset(Uuid::from_u128(99));
        assert!(!m.is_loaded_from_server());
    }

    #[test]
    fn file_round_trip() {
        let a = Uuid::from_u128(1);
        let text = format!(
            "0 {} Spammer Bob|\n1 {a} Jane Doe|0\n2 {} Noisy Box|3\n",
            Uuid::nil(),
            Uuid::from_u128(2)
        );
        let mut m = list();
        m.load_text(&text);
        assert!(m.is_muted(&Uuid::nil(), "Spammer Bob", 0));
        assert!(m.text_muted(&a, ""));
        // object 2 has text + voice allowed
        assert!(!m.text_muted(&Uuid::from_u128(2), ""));
        assert!(m.is_muted(&Uuid::from_u128(2), "", flag::PARTICLES));
        let mut again = list();
        again.load_text(&m.to_text());
        assert_eq!(again.entries(), m.entries());
    }

    /// The spaces at the ends of an object's name are part of it: a block by
    /// name matches the whole name.
    #[test]
    fn the_file_keeps_the_spaces_of_a_name() {
        let mut m = list();
        m.load_text(&format!("0 {} Greeter Resident|0\n0 {}  Bell  |0\n", Uuid::nil(), Uuid::nil()));
        assert!(m.is_muted(&Uuid::nil(), "Greeter Resident", 0));
        assert!(m.is_muted(&Uuid::nil(), " Bell  ", 0));
        assert!(!m.is_muted(&Uuid::nil(), "Bell", 0));
        let mut again = list();
        again.load_text(&m.to_text());
        assert_eq!(again.entries(), m.entries());
    }

    #[test]
    fn add_and_remove_flags() {
        let a = Uuid::from_u128(1);
        let mut m = list();
        let cmd = m
            .add(
                Mute {
                    id: a,
                    name: "Jane".into(),
                    kind: MuteType::Agent,
                    flags: 0,
                },
                flag::VOICE_CHAT,
            )
            .unwrap();
        assert!(matches!(cmd, NetCommand::UpdateMute { flags, .. } if flags == flag::ALL & !flag::VOICE_CHAT));
        assert!(m.is_muted(&a, "", flag::VOICE_CHAT));
        assert!(!m.text_muted(&a, ""));
        m.add(
            Mute {
                id: a,
                name: String::new(),
                kind: MuteType::Agent,
                flags: 0,
            },
            0,
        )
        .unwrap();
        assert!(m.text_muted(&a, ""));
        assert_eq!(m.get(&a).unwrap().name, "Jane");
        // unmuting voice only keeps the entry
        assert!(matches!(m.remove(&a, "", flag::VOICE_CHAT), Some(NetCommand::UpdateMute { .. })));
        assert!(m.text_muted(&a, ""));
        assert!(matches!(m.remove(&a, "", 0), Some(NetCommand::RemoveMute { .. })));
        assert!(!m.is_muted_id(&a));
    }

    #[test]
    fn refusals() {
        let mut m = list();
        let me = Uuid::from_u128(99);
        assert_eq!(
            m.add(
                Mute {
                    id: me,
                    name: "Me".into(),
                    kind: MuteType::Agent,
                    flags: 0
                },
                0
            )
            .err(),
            Some(AddError::Myself)
        );
        let l = Uuid::from_u128(5);
        assert_eq!(
            m.add(
                Mute {
                    id: l,
                    name: "Patch Linden".into(),
                    kind: MuteType::Agent,
                    flags: 0
                },
                0
            )
            .err(),
            Some(AddError::Linden)
        );
        assert!(
            m.add(
                Mute {
                    id: l,
                    name: "Patch Linden".into(),
                    kind: MuteType::Agent,
                    flags: 0
                },
                flag::VOICE_CHAT
            )
            .is_ok()
        );
        let g = Uuid::from_u128(7);
        m.add(
            Mute {
                id: Uuid::nil(),
                name: group_chat_name(&g),
                kind: MuteType::ByName,
                flags: 0,
            },
            0,
        )
        .unwrap();
        assert!(m.group_chat_muted(&g));
        assert!(m.entries().iter().all(|e| !e.name.starts_with("Group:")));
    }

    fn cache_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aurora-mutes-{tag}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("test cache dir");
        dir
    }

    #[test]
    fn server_empty_answers_the_request() {
        let dir = cache_dir("empty");
        let mut m = list();
        m.request(Some(&dir));
        assert!(!m.is_loaded());
        let version = m.version;
        m.on_server(aurora_net::MuteListSource::ServerEmpty, Some(&dir));
        assert_eq!(m.state, LoadState::Loaded);
        assert!(m.version > version);
        assert_eq!(m.len(), 0);
        // the answer stands for a server list: the cache is written, empty
        let file = MuteList::cache_file(&dir, &Uuid::from_u128(99));
        assert!(crate::saves::wait_for(&file, crate::saves::BEFORE_READ));
        assert_eq!(std::fs::read_to_string(&file).expect("cache written"), "");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The cache file is published whole, through a temporary file of this
    /// process that does not stay behind.
    #[test]
    fn the_mute_cache_is_published_whole() {
        let dir = cache_dir("whole");
        let mut m = list();
        m.request(Some(&dir));
        m.on_server(aurora_net::MuteListSource::ServerEmpty, Some(&dir));
        m.add(
            Mute {
                id: Uuid::from_u128(5),
                name: "Jane Doe".into(),
                kind: MuteType::Agent,
                flags: 0,
            },
            0,
        )
        .expect("muted");
        m.save(Some(&dir));
        let file = MuteList::cache_file(&dir, &Uuid::from_u128(99));
        assert!(
            crate::saves::wait_for(&file, crate::saves::BEFORE_READ),
            "written off the frame thread"
        );
        assert_eq!(std::fs::read_to_string(&file).expect("cache written"), m.to_text());
        let names: Vec<_> = std::fs::read_dir(&dir)
            .expect("cache dir")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert_eq!(
            names,
            vec![file.file_name().expect("file name").to_owned()],
            "no temporary file left"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn server_empty_drops_the_fallback_copy() {
        let dir = cache_dir("fallback");
        let me = Uuid::from_u128(99);
        let a = Uuid::from_u128(1);
        let file = MuteList::cache_file(&dir, &me);
        std::fs::write(&file, format!("1 {a} Jane Doe|0\n0 {} Spammer Bob|\n", Uuid::nil())).expect("cache file");
        let mut m = list();
        m.request(Some(&dir));
        // the request timed out: our cached copy, degraded
        m.state = LoadState::Requested(Instant::now() - std::time::Duration::from_secs(REQUEST_TIMEOUT_SECS + 1));
        assert!(m.check_timeout(Some(&dir)));
        assert_eq!(m.state, LoadState::Degraded);
        assert!(m.text_muted(&a, ""));
        // the late "emptymutelist": the cached entries are outdated
        m.on_server(aurora_net::MuteListSource::ServerEmpty, Some(&dir));
        assert_eq!(m.state, LoadState::Loaded);
        assert!(!m.text_muted(&a, ""));
        assert!(!m.is_muted(&Uuid::nil(), "Spammer Bob", 0));
        assert!(crate::saves::wait_for(&file, crate::saves::BEFORE_READ));
        assert_eq!(std::fs::read_to_string(&file).expect("cache rewritten"), "");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn server_empty_keeps_what_the_user_blocked_meanwhile() {
        let a = Uuid::from_u128(1);
        let mut m = list();
        m.request(None);
        m.add(
            Mute {
                id: a,
                name: "Jane".into(),
                kind: MuteType::Agent,
                flags: 0,
            },
            0,
        )
        .unwrap();
        m.on_server(aurora_net::MuteListSource::ServerEmpty, None);
        assert_eq!(m.state, LoadState::Loaded);
        assert!(m.text_muted(&a, ""));
    }

    #[test]
    fn sounds_follow_is_muted() {
        let a = Uuid::from_u128(1);
        let mut m = list();
        m.add(
            Mute {
                id: a,
                name: "Box".into(),
                kind: MuteType::Object,
                flags: 0,
            },
            0,
        )
        .unwrap();
        assert!(m.sounds_muted(&a));
        let b = Uuid::from_u128(2);
        m.add(
            Mute {
                id: b,
                name: "Bob".into(),
                kind: MuteType::Agent,
                flags: 0,
            },
            flag::TEXT_CHAT,
        )
        .unwrap();
        assert!(!m.sounds_muted(&b));
    }
}
