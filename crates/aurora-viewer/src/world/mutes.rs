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

/// MuteListLimit's default, the same in the Second Life viewer, Firestorm and
/// Alchemy (Firestorm's LLMuteList::add, llmutelist.cpp; the other two have
/// the same). Also Aurora's floor: a lower limit
/// would refuse blocks the reference viewers accept.
pub const MUTE_LIMIT_DEFAULT: usize = 1000;
/// Aurora's ceiling for MuteListLimit (#6780). The reference viewers take any
/// value; this one covers the largest lists reported on the grid (about 2000)
/// with room, and fits the mute list file download even at the longest avatar,
/// object and group names (`aurora_net::social::MAX_MUTE_FILE`, tested below).
/// By-name entries can be longer (254 bytes): `add` also refuses a new entry
/// that would take the file past that size. Only adding checks the limit: a
/// longer list from the server still loads in full, as in the reference
/// viewers.
pub const MUTE_LIMIT_MAX: usize = 5000;

/// MuteListLimit within Aurora's bounds.
pub fn clamp_limit(limit: usize) -> usize {
    limit.clamp(MUTE_LIMIT_DEFAULT, MUTE_LIMIT_MAX)
}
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
    /// The entries the user added, changed or removed before the server's
    /// list came, by id with the properties (`flag`) they chose, and by name:
    /// they win over the list it sends (`apply_early`).
    early: (BTreeMap<Uuid, u32>, BTreeSet<String>),
    /// When the list still awaited was asked for, once a change of the
    /// user's made the state Loaded meanwhile (`changed`): the cached copy
    /// still stands in for it when the server stays silent (`check_timeout`).
    unanswered: Option<Instant>,
    /// MuteListLimit: adding an entry past it is refused (`set_limit`).
    limit: usize,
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
            early: Default::default(),
            unanswered: None,
            limit: MUTE_LIMIT_DEFAULT,
        }
    }
}

/// Why an entry could not be added (LLMuteList::add notifications).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddError {
    Linden,
    Myself,
    /// The list is full with this many entries: its limit (MuteLimitReached),
    /// or fewer when one more would not fit the mute list file.
    Limit(usize),
    Empty,
    Duplicate,
}

impl AddError {
    pub fn message(&self) -> String {
        match self {
            AddError::Linden => aurora_i18n::tr!("world-mutes-cannot-block-a-linden-s-chat").into(),
            AddError::Myself => aurora_i18n::tr!("world-mutes-you-cannot-block-yourself").into(),
            AddError::Limit(limit) => aurora_i18n::tr!("world-mutes-block-list-full-entries", MUTE_LIMIT = format!("{limit}")),
            AddError::Empty => aurora_i18n::tr!("world-mutes-empty-name").into(),
            AddError::Duplicate => aurora_i18n::tr!("world-mutes-already-on-the-block-list").into(),
        }
    }
}

/// Bytes of a by-name entry's line in `MuteList::to_text`: "0 ", the nil id
/// (36), a space, the name, "|" and the line end.
fn by_name_line_len(name: &str) -> usize {
    2 + 36 + 1 + name.len() + 2
}

/// Bytes of an avatar, object or group entry's line in `MuteList::to_text`:
/// as a by-name one, with the flags' digits after the "|".
fn entry_line_len(kind: MuteType, name: &str, flags: u32) -> usize {
    let digits = |n: u32| n.checked_ilog10().map_or(1, |d| d as usize + 1);
    digits(kind as i32 as u32) + 1 + 36 + 1 + name.len() + 1 + digits(flags) + 1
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
        // the limit is a setting, not the account's
        *self = MuteList {
            agent,
            limit: self.limit,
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
    /// (LLMuteList::tryLoadCacheFallback), under what the user changed since
    /// the request (the reference then keeps that change alone, the cached
    /// blocks missing for the session). None while there is nothing to do,
    /// else what the server is to be told (`apply_early`).
    pub fn check_timeout(&mut self, cache_dir: Option<&Path>) -> Option<Vec<NetCommand>> {
        let asked = match self.state {
            LoadState::Requested(at) => at,
            _ => self.unanswered?,
        };
        if asked.elapsed().as_secs() < REQUEST_TIMEOUT_SECS {
            return None;
        }
        log::warn!("mute list request timed out; using the cached copy");
        self.unanswered = None;
        let text = Self::read_cache(cache_dir, &self.agent).and_then(|b| String::from_utf8(b).ok());
        let (mutes, legacy) = (std::mem::take(&mut self.mutes), std::mem::take(&mut self.legacy));
        self.load_text(text.as_deref().unwrap_or(""));
        // (still the user's over the server's list, if it comes after all)
        let early = self.early.clone();
        let told = self.apply_early(&mutes, &legacy);
        self.early = early;
        self.state = LoadState::Degraded;
        self.from_server = false;
        Some(told)
    }

    /// From the server (file, "use your cache" or "empty"). What it is to be
    /// told in return (`apply_early`).
    pub fn on_server(&mut self, src: aurora_net::MuteListSource, cache_dir: Option<&Path>) -> Vec<NetCommand> {
        self.unanswered = None;
        let text = match src {
            aurora_net::MuteListSource::File(t) => t,
            aurora_net::MuteListSource::UseCache => Self::read_cache(cache_dir, &self.agent)
                .and_then(|b| String::from_utf8(b).ok())
                .unwrap_or_default(),
            aurora_net::MuteListSource::ServerEmpty => {
                return self.on_server_empty(cache_dir);
            }
        };
        let (mutes, legacy) = (std::mem::take(&mut self.mutes), std::mem::take(&mut self.legacy));
        self.load_text(&text);
        let told = self.apply_early(&mutes, &legacy);
        self.state = LoadState::Loaded;
        self.from_server = true;
        log::info!("mute list: {} entries, {} by name", self.mutes.len(), self.legacy.len());
        self.save(cache_dir);
        told
    }

    /// LLDispatchEmptyMuteList (llmutelist.cpp): the server holds no block
    /// list. Entries we only have from our cached copy (the request timed
    /// out first) are outdated and dropped, as there; entries the user added
    /// before any list came (`changed` made it loaded) were sent already and
    /// stay. Then the list is loaded from the
    /// server (MLS_SERVER_EMPTY), so the cache file is written again, empty
    /// when nothing stays (LLMuteList::cache).
    fn on_server_empty(&mut self, cache_dir: Option<&Path>) -> Vec<NetCommand> {
        let mut told = Vec::new();
        if self.state == LoadState::Degraded && !(self.mutes.is_empty() && self.legacy.is_empty()) {
            log::warn!("mute list: the server says it is empty, but our cached copy is not; dropping it");
            let (mutes, legacy) = (std::mem::take(&mut self.mutes), std::mem::take(&mut self.legacy));
            told = self.apply_early(&mutes, &legacy);
        }
        self.early = Default::default();
        self.version += 1;
        self.state = LoadState::Loaded;
        self.from_server = true;
        log::info!(
            "mute list: empty on the server, {} entries kept",
            self.mutes.len() + self.legacy.len()
        );
        self.save(cache_dir);
        told
    }

    /// What the user did before the server's list came (`early`), as the list
    /// had it then (`mutes`, `legacy`): kept over the one just read. A
    /// difference from LLMuteList::loadFromFile, which forgets it for the
    /// session: a resident just blocked was heard again.
    ///
    /// Of an entry both have, only the properties the user chose are theirs
    /// (blocking the voice of someone whose text the server's list blocks
    /// keeps both). The server was told the entry without what its list adds
    /// (UpdateMuteListEntry carries every property): the commands returned
    /// tell it the whole one.
    fn apply_early(&mut self, mutes: &BTreeMap<Uuid, Mute>, legacy: &BTreeSet<String>) -> Vec<NetCommand> {
        let (ids, names) = std::mem::take(&mut self.early);
        let mut told = Vec::new();
        for (id, chosen) in ids {
            let (ours, theirs) = (mutes.get(&id), self.mutes.get(&id));
            let Some(mut m) = ours.or(theirs).cloned() else {
                continue;
            };
            // (an entry that is not there blocks nothing)
            let flags = |m: Option<&Mute>| m.map_or(flag::ALL, |m| m.flags);
            m.flags = (flags(theirs) & !chosen) | (flags(ours) & chosen);
            let whole = m.flags & flag::ALL == flag::ALL;
            // A full early remove leaves `ours` as None, so flags(ours) is ALL
            // and equals the merged flags: still tell the server when its list
            // still has the entry (the RemoveMute from `remove` may have been
            // lost before this answer). Same for a flag change that differs
            // from what we held.
            let tell = m.flags != flags(ours) || (whole && theirs.is_some() && ours.is_none());
            if tell {
                told.push(if whole {
                    NetCommand::RemoveMute { id, name: m.name.clone() }
                } else {
                    NetCommand::UpdateMute {
                        id,
                        name: m.name.clone(),
                        kind: m.kind as i32,
                        flags: m.flags,
                    }
                });
            }
            if whole {
                self.mutes.remove(&id);
            } else {
                self.mutes.insert(id, m);
            }
        }
        for name in names {
            if legacy.contains(&name) {
                self.legacy.insert(name);
            } else if self.legacy.remove(&name) {
                // early by-name remove of an entry the server's list still has
                told.push(NetCommand::RemoveMute { id: Uuid::nil(), name });
            }
        }
        told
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

    /// LLMuteList::saveToFile (never from the degraded state, like cache(),
    /// nor before the server's list came: a file with the one block just
    /// added would replace the whole list kept for the next login).
    pub fn save(&self, cache_dir: Option<&Path>) {
        if self.state != LoadState::Loaded || !self.from_server || self.agent.is_nil() {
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

    /// The longest `to_text` can get without a new entry, without writing it.
    /// Each entry is priced at its widest flags: `remove` sets bits of
    /// `flag::ALL` with no size check (0 to 10 takes one more digit) and
    /// `add` only clears bits, so its flags never pass `flags | ALL`.
    fn text_len(&self) -> usize {
        let legacy: usize = self.legacy.iter().map(|n| by_name_line_len(n)).sum();
        let mutes: usize = self
            .mutes
            .values()
            .filter(|m| m.kind != MuteType::External)
            .map(|m| entry_line_len(m.kind, &m.name, m.flags | flag::ALL))
            .sum();
        legacy + mutes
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

    /// The MuteListLimit setting, kept within `clamp_limit`.
    pub fn set_limit(&mut self, limit: usize) {
        self.limit = clamp_limit(limit);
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
        // A difference from LLMuteList::add, which checks the size before
        // anything else: on a full list an existing entry can still block one
        // more property (People › Blocked's checkboxes), as that adds no entry.
        // For the same reason a by-name entry already on the list is a
        // duplicate, not "list full".
        if mute.kind == MuteType::ByName && self.legacy.contains(&mute.name) {
            return Err(AddError::Duplicate);
        }
        let existing = mute.kind != MuteType::ByName && self.mutes.contains_key(&mute.id);
        if !existing && self.len() >= self.limit {
            return Err(AddError::Limit(self.limit));
        }
        // Aurora's own check, the reference viewers have none: a new entry
        // that would take the list's file past the largest one the viewer
        // downloads is refused too. Past that size the next login would drop
        // the server's file and, with no cached copy, unblock everyone. Only
        // by-name entries (names up to 254 bytes) can get there under the
        // 5000 ceiling. An entry already on the list stays editable.
        if !existing {
            let line = match mute.kind {
                MuteType::ByName => by_name_line_len(&mute.name),
                MuteType::External => 0,
                kind => entry_line_len(kind, &mute.name, flag::ALL),
            };
            if self.text_len() + line > aurora_net::social::MAX_MUTE_FILE {
                return Err(AddError::Limit(self.len()));
            }
        }
        if mute.kind == MuteType::ByName {
            if mute.name.is_empty() {
                return Err(AddError::Empty);
            }
            if !self.legacy.insert(mute.name.clone()) {
                return Err(AddError::Duplicate);
            }
            if !self.from_server {
                self.early.1.insert(mute.name.clone());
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
        // LLMuteList::add (Second Life viewer and Firestorm, llmutelist.cpp)
        // re-adds an existing entry under the caller's name, so a renamed
        // object or resident takes its new name. Aurora keeps the stored name
        // when the caller has none, and when the longer name would take the
        // file past the download size (the check above prices new entries
        // only): the flag change still applies, as for any existing entry.
        // Lines are priced as `text_len` prices them (an External entry has
        // none in the file, so one re-added as an avatar, a voice block,
        // adds a whole line). A change that does not lengthen its line is
        // always taken, even when a loaded file is already at the size (the
        // estimate prices every entry at its widest flags); one that still
        // passes the size under the stored name is refused, as a new entry.
        if let Some(e) = self.mutes.get(&m.id) {
            let line = |kind: MuteType, name: &str| match kind {
                MuteType::External => 0,
                kind => entry_line_len(kind, name, e.flags | flag::ALL),
            };
            let old = line(e.kind, &e.name);
            // `text_len` counts `old`: no underflow
            let fits = |name: &str| {
                let new = line(m.kind, name);
                new <= old || self.text_len() - old + new <= aurora_net::social::MAX_MUTE_FILE
            };
            let name = if m.name.is_empty() || !fits(&m.name) {
                e.name.clone()
            } else {
                m.name.clone()
            };
            if !fits(&name) {
                return Err(AddError::Limit(self.len()));
            }
            m.name = name;
        }
        m.flags = if flags != 0 { m.flags & !flags } else { 0 };
        let cmd = NetCommand::UpdateMute {
            id: m.id,
            name: m.name.clone(),
            kind: m.kind as i32,
            flags: m.flags,
        };
        if !self.from_server {
            *self.early.0.entry(m.id).or_default() |= if flags != 0 { flags } else { flag::ALL };
        }
        self.mutes.insert(m.id, m);
        self.changed();
        Ok(cmd)
    }

    /// LLMuteList::remove: `flags` = properties to unmute (0 = the whole
    /// entry). Legacy entries are matched by name.
    pub fn remove(&mut self, id: &Uuid, name: &str, flags: u32) -> Option<NetCommand> {
        if let Some(mut m) = self.mutes.remove(id) {
            if !self.from_server {
                *self.early.0.entry(m.id).or_default() |= if flags != 0 { flags } else { flag::ALL };
            }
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
            if !self.from_server {
                self.early.1.insert(name.to_owned());
            }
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
            if let LoadState::Requested(at) = self.state {
                self.unanswered = Some(at);
            }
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
        assert!(m.check_timeout(None).is_some());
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
        assert!(m.check_timeout(Some(&dir)).is_some());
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

    /// What the user blocks or unblocks before the server's list comes stays
    /// done once it comes, also over the cached copy of a timeout, and that
    /// lone entry never replaces the cached copy.
    #[test]
    fn a_change_made_before_the_servers_list_outlives_it() {
        let dir = cache_dir("early");
        let [a, b, c] = [1, 2, 3].map(Uuid::from_u128);
        let block = |id, name: &str, kind| Mute {
            id,
            name: name.into(),
            kind,
            flags: 0,
        };
        let served = format!("1 {b} Jane Doe|0\n1 {c} John Doe|0\n0 {} Spammer Bob|\n", Uuid::nil());
        for timed_out in [false, true] {
            let mut m = list();
            let file = MuteList::cache_file(&dir, &Uuid::from_u128(99));
            std::fs::write(&file, &served).expect("cache file");
            m.request(Some(&dir));
            if timed_out {
                m.state = LoadState::Requested(Instant::now() - std::time::Duration::from_secs(REQUEST_TIMEOUT_SECS + 1));
                assert!(m.check_timeout(Some(&dir)).is_some());
                assert!(m.remove(&b, "Jane Doe", 0).is_some());
                assert!(m.remove(&Uuid::nil(), "Spammer Bob", 0).is_some());
            }
            m.add(block(a, "Jane Roe", MuteType::Agent), 0).unwrap();
            m.add(block(Uuid::nil(), "Loud Box", MuteType::ByName), 0).unwrap();
            m.save(Some(&dir));
            assert!(crate::saves::wait_for(&file, crate::saves::BEFORE_READ));
            assert_eq!(std::fs::read_to_string(&file).expect("cache"), served, "timed out: {timed_out}");
            m.on_server(aurora_net::MuteListSource::File(served.clone()), None);
            assert!(m.text_muted(&a, "") && m.text_muted(&c, ""), "timed out: {timed_out}");
            assert!(m.is_muted(&Uuid::nil(), "Loud Box", 0));
            assert_eq!(m.text_muted(&b, ""), !timed_out);
            assert_eq!(m.is_muted(&Uuid::nil(), "Spammer Bob", 0), !timed_out);
            // a later answer of the server is taken as it is
            m.on_server(aurora_net::MuteListSource::File(served.clone()), None);
            assert!(!m.text_muted(&a, "") && m.text_muted(&b, ""));
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A resident blocked while the server stays silent: the cached blocks
    /// still come at the timeout, under that change, and the server's own
    /// list later wins over the cached ones only.
    #[test]
    fn a_block_made_while_waiting_does_not_lose_the_cached_ones() {
        let dir = std::env::temp_dir().join(format!("aurora-mutes-waiting-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("folder");
        let [a, b, c] = [1, 2, 3].map(Uuid::from_u128);
        let block = |id, name: &str| Mute {
            id,
            name: name.into(),
            kind: MuteType::Agent,
            flags: 0,
        };
        let mut m = list();
        let file = MuteList::cache_file(&dir, &Uuid::from_u128(99));
        let cached = format!("1 {b} Jane Doe|0\n1 {c} John Doe|{}\n", flag::ALL & !flag::TEXT_CHAT);
        std::fs::write(&file, &cached).expect("cache file");
        m.request(Some(&dir));
        m.state = LoadState::Requested(Instant::now() - std::time::Duration::from_secs(REQUEST_TIMEOUT_SECS + 1));
        m.add(block(a, "Jane Roe"), 0).unwrap();
        m.add(block(c, "John Doe"), flag::VOICE_CHAT).unwrap();
        assert!(m.state == LoadState::Loaded && !m.text_muted(&b, ""));
        let told = m.check_timeout(Some(&dir)).expect("timed out");
        assert!(m.state == LoadState::Degraded && !m.is_loaded_from_server());
        assert!(m.text_muted(&a, "") && m.text_muted(&b, "") && m.text_muted(&c, ""));
        assert!(m.is_muted(&c, "", flag::VOICE_CHAT));
        // the voice block said nothing of the text one: told whole
        assert!(matches!(told.as_slice(), [NetCommand::UpdateMute { id, flags, .. }]
            if *id == c && *flags == flag::ALL & !(flag::TEXT_CHAT | flag::VOICE_CHAT)));
        assert!(m.check_timeout(Some(&dir)).is_none(), "once");
        // the server's list after all, without the resident only cached
        let served = format!("1 {c} John Doe|{}\n", flag::ALL & !(flag::TEXT_CHAT | flag::VOICE_CHAT));
        assert!(m.on_server(aurora_net::MuteListSource::File(served), None).is_empty());
        assert!(m.text_muted(&a, "") && !m.text_muted(&b, "") && m.text_muted(&c, ""));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// One property chosen before the server's list came leaves the others as
    /// that list has them, and the server is told the whole entry.
    #[test]
    fn a_property_chosen_early_keeps_the_others_of_the_servers_entry() {
        let a = Uuid::from_u128(1);
        let resident = || Mute {
            id: a,
            name: "Jane Doe".into(),
            kind: MuteType::Agent,
            flags: 0,
        };
        let served = |flags: u32| aurora_net::MuteListSource::File(format!("1 {a} Jane Doe|{flags}\n"));
        // the voice blocked here, the text there: both
        let mut m = list();
        m.request(None);
        m.add(resident(), flag::VOICE_CHAT).unwrap();
        let told = m.on_server(served(flag::ALL & !flag::TEXT_CHAT), None);
        assert!(m.text_muted(&a, "") && m.is_muted(&a, "", flag::VOICE_CHAT));
        assert!(!m.is_muted(&a, "", flag::PARTICLES));
        let both = flag::ALL & !flag::TEXT_CHAT & !flag::VOICE_CHAT;
        assert!(matches!(told[..], [NetCommand::UpdateMute { id, kind: 1, flags, .. }] if id == a && flags == both));
        // the server's list has it already: nothing to tell
        let mut m = list();
        m.request(None);
        m.add(resident(), flag::VOICE_CHAT).unwrap();
        assert!(m.on_server(served(flag::ALL & !flag::VOICE_CHAT), None).is_empty());
        // the text unblocked here, over a list that blocks everything
        let mut m = list();
        m.request(None);
        m.add(resident(), 0).unwrap();
        m.early = Default::default();
        m.remove(&a, "", flag::TEXT_CHAT);
        m.on_server(served(0), None);
        assert!(!m.text_muted(&a, "") && m.is_muted(&a, "", flag::VOICE_CHAT));
        // the whole block, added or removed, is whole
        let mut m = list();
        m.request(None);
        m.add(resident(), 0).unwrap();
        assert!(m.on_server(served(flag::ALL & !flag::TEXT_CHAT), None).is_empty());
        assert!(m.is_muted(&a, "", flag::VOICE_CHAT));
        let mut m = list();
        m.request(None);
        m.add(resident(), 0).unwrap();
        m.remove(&a, "", 0);
        let told = m.on_server(served(0), None);
        assert!(
            matches!(told.as_slice(), [NetCommand::RemoveMute { id, .. }] if *id == a),
            "early full remove must tell the server when its list still has them: {told:?}"
        );
        assert!(!m.is_muted(&a, "", 0));
    }

    /// An unblock before the server's list arrives must restate RemoveMute when
    /// that list still has the resident, so a grey silhouette (FIRE-11783) does
    /// not come back on the next login from a mute the server never dropped.
    #[test]
    fn an_early_unblock_retells_remove_when_the_server_still_has_them() {
        let a = Uuid::from_u128(1);
        let mut m = list();
        m.request(None);
        m.add(
            Mute {
                id: a,
                name: "Jane Doe".into(),
                kind: MuteType::Agent,
                flags: 0,
            },
            0,
        )
        .unwrap();
        assert!(m.remove(&a, "Jane Doe", 0).is_some());
        assert!(m.blocked_ids().next().is_none());
        let told = m.on_server(aurora_net::MuteListSource::File(format!("1 {a} Jane Doe|0\n")), None);
        assert!(matches!(told.as_slice(), [NetCommand::RemoveMute { id, name }] if *id == a && name == "Jane Doe"));
        assert!(!m.is_muted_id(&a));
        assert!(m.blocked_ids().next().is_none());
        let mut exceptions = std::collections::HashMap::new();
        for id in m.blocked_ids() {
            exceptions.insert(id, 3u8);
        }
        let rules = crate::scene::complexity::Rules {
            max: 0,
            max_area: 0.0,
            mode: 0,
            exceptions: &exceptions,
            friends: &Default::default(),
        };
        assert!(!rules.too_complex(&a, false, 0, 0.0), "unblocked: no silhouette");
    }

    /// Lifting blocked parts one by one (People › Blocked) matches full
    /// Unblock for drawing: while any mute entry remains, mode 3 keeps the
    /// silhouette; the last flag drops the entry and that silhouette. A
    /// hand-set Never fully render (mode 1) is untouched either way, as in
    /// the Second Life viewer and Firestorm.
    #[test]
    fn lifting_the_last_block_flag_drops_the_block_silhouette_not_mode_one() {
        let a = Uuid::from_u128(1);
        let mut m = list();
        m.add(
            Mute {
                id: a,
                name: "Jane Doe".into(),
                kind: MuteType::Agent,
                flags: 0,
            },
            0,
        )
        .unwrap();
        let mut settings = crate::settings::Settings::default();
        settings.set_render_exception(a, 1);
        let silhouette = |m: &MuteList, settings: &crate::settings::Settings| {
            let mut exceptions = settings.render_exceptions_map();
            for id in m.blocked_ids() {
                exceptions.insert(id, 3u8);
            }
            crate::scene::complexity::Rules {
                max: 0,
                max_area: 0.0,
                mode: 0,
                exceptions: &exceptions,
                friends: &Default::default(),
            }
            .too_complex(&a, false, u32::MAX, 100_000.0)
        };
        assert!(silhouette(&m, &settings), "full block: silhouette");
        m.remove(&a, "", flag::TEXT_CHAT).expect("chat");
        m.remove(&a, "", flag::VOICE_CHAT).expect("voice");
        m.remove(&a, "", flag::PARTICLES).expect("particles");
        assert!(m.is_muted_id(&a), "sounds part still blocked");
        assert!(silhouette(&m, &settings), "a remaining part keeps the block silhouette");
        assert_eq!(settings.render_exception(&a), 1);
        m.remove(&a, "", flag::OBJECT_SOUNDS).expect("last part");
        assert!(!m.is_muted_id(&a));
        assert!(m.blocked_ids().next().is_none());
        assert_eq!(settings.render_exception(&a), 1, "hand-set mode 1 stays");
        assert!(silhouette(&m, &settings), "mode 1 still silhouettes after the entry is gone");
        settings.set_render_exception(a, 0);
        assert!(!silhouette(&m, &settings), "block alone: no leftover silhouette");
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

    fn agent(n: u128) -> Mute {
        Mute {
            id: Uuid::from_u128(n),
            name: format!("Resident {n}"),
            kind: MuteType::Agent,
            flags: 0,
        }
    }

    fn fill(m: &mut MuteList, from: u128, count: usize) {
        for n in from..from + count as u128 {
            m.add(agent(n), 0).expect("room on the list");
        }
    }

    /// MuteListLimit (#6780): the reference viewers' default of 1000, never
    /// lower; up to Aurora's 5000, never higher.
    #[test]
    fn the_limit_stays_between_the_default_and_aurora_s_ceiling() {
        assert_eq!(clamp_limit(0), MUTE_LIMIT_DEFAULT);
        assert_eq!(clamp_limit(999), MUTE_LIMIT_DEFAULT);
        assert_eq!(clamp_limit(1000), 1000);
        assert_eq!(clamp_limit(2000), 2000);
        assert_eq!(clamp_limit(5000), MUTE_LIMIT_MAX);
        assert_eq!(clamp_limit(usize::MAX), MUTE_LIMIT_MAX);
        let mut m = list();
        m.set_limit(10);
        assert_eq!(m.limit, MUTE_LIMIT_DEFAULT);
        m.set_limit(1_000_000);
        assert_eq!(m.limit, MUTE_LIMIT_MAX);
    }

    /// LLMuteList::add: a full list refuses the next entry and names its
    /// limit; a raised limit lets it in.
    #[test]
    fn a_full_list_refuses_until_the_limit_is_raised() {
        let mut m = list();
        fill(&mut m, 1000, MUTE_LIMIT_DEFAULT);
        assert!(matches!(m.add(agent(5000), 0), Err(AddError::Limit(1000))));
        assert!(AddError::Limit(1000).message().contains("1000"));
        // an entry already on the full list can still block one more property
        m.remove(&Uuid::from_u128(1000), "", flag::OBJECT_SOUNDS).expect("sounds unblocked");
        assert!(!m.sounds_muted(&Uuid::from_u128(1000)));
        assert!(m.add(agent(1000), flag::OBJECT_SOUNDS).is_ok());
        assert!(m.sounds_muted(&Uuid::from_u128(1000)));
        assert_eq!(m.len(), MUTE_LIMIT_DEFAULT);
        m.set_limit(1500);
        assert!(m.add(agent(5000), 0).is_ok());
        assert_eq!(m.len(), MUTE_LIMIT_DEFAULT + 1);
        // the setting outlives a new login
        m.reset(Uuid::from_u128(98));
        assert_eq!(m.limit, 1500);
    }

    /// A full list at the ceiling, every avatar name as long as the grid
    /// allows (63 bytes, 31-character first and last names), still fits the
    /// file download: otherwise the next login would drop the list.
    #[test]
    fn a_full_list_of_the_longest_avatar_names_fits_the_download() {
        let mut m = list();
        m.set_limit(MUTE_LIMIT_MAX);
        for n in 0..MUTE_LIMIT_MAX {
            let name = format!("{n:04}{} {}", "x".repeat(27), "y".repeat(31));
            assert_eq!(name.len(), 63);
            let mute = Mute {
                id: Uuid::from_u128(1_000_000 + n as u128),
                name,
                kind: MuteType::Agent,
                flags: 0,
            };
            m.add(mute, 0).expect("room on the list");
        }
        assert_eq!(m.len(), MUTE_LIMIT_MAX);
        let file = m.to_text();
        assert!(file.len() <= aurora_net::social::MAX_MUTE_FILE, "{} bytes", file.len());
    }

    /// By-name entries can have 254-byte names: a list of those reaches the
    /// file download's size before the ceiling, and the entry that would pass
    /// it is refused, so the list always loads again at the next login. An
    /// entry already on the list can still change, and room freed lets a new
    /// one in.
    #[test]
    fn by_name_entries_stop_at_the_download_size() {
        let mut m = list();
        m.set_limit(MUTE_LIMIT_MAX);
        fill(&mut m, 1, 1);
        let name = |n: usize| format!("{n:04}{}", "z".repeat(250));
        let by_name = |n: usize| Mute {
            id: Uuid::nil(),
            name: name(n),
            kind: MuteType::ByName,
            flags: 0,
        };
        assert_eq!(name(0).len(), 254);
        let mut added = 0;
        let full = loop {
            match m.add(by_name(added), 0) {
                Ok(_) => added += 1,
                Err(e) => break e,
            }
        };
        assert!(added > 3000 && added < MUTE_LIMIT_MAX - 1, "{added} entries");
        assert_eq!(full, AddError::Limit(added + 1));
        assert!(m.to_text().len() <= m.text_len());
        assert!(m.text_len() <= aurora_net::social::MAX_MUTE_FILE);
        // a name already on the list is a duplicate, not "list full"
        assert!(matches!(m.add(by_name(0), 0), Err(AddError::Duplicate)));
        // an entry already on the list can still block one more property
        m.remove(&Uuid::from_u128(1), "", flag::OBJECT_SOUNDS).expect("sounds unblocked");
        assert!(m.add(agent(1), flag::OBJECT_SOUNDS).is_ok());
        assert!(m.to_text().len() <= m.text_len());
        // room freed lets the refused entry in
        m.remove(&Uuid::nil(), &name(0), 0).expect("removed");
        assert!(m.add(by_name(added), 0).is_ok());
        assert!(m.to_text().len() <= aurora_net::social::MAX_MUTE_FILE);
    }

    /// LLMuteList::add re-adds an existing entry under the caller's name: a
    /// rename that fits is taken, one that would take the file past the
    /// download size keeps the stored name, and the flag change applies
    /// either way.
    #[test]
    fn a_renamed_entry_never_takes_the_file_past_the_download_size() {
        let mut m = list();
        m.set_limit(MUTE_LIMIT_MAX);
        fill(&mut m, 1000, 1);
        let renamed = |name: String, flags: u32| Mute {
            id: Uuid::from_u128(1000),
            name,
            kind: MuteType::Agent,
            flags,
        };
        // a rename with room to spare is taken, like the reference viewers
        m.remove(&Uuid::from_u128(1000), "", flag::TEXT_CHAT).expect("chat unblocked");
        m.add(renamed("Resident Renamed".into(), 0), flag::TEXT_CHAT).expect("renamed");
        assert_eq!(m.get(&Uuid::from_u128(1000)).map(|e| e.name.as_str()), Some("Resident Renamed"));
        // fill the file with by-name entries up to the download size
        let mut n = 0;
        while m
            .add(
                Mute {
                    id: Uuid::nil(),
                    name: format!("{n:04}{}", "z".repeat(250)),
                    kind: MuteType::ByName,
                    flags: 0,
                },
                0,
            )
            .is_ok()
        {
            n += 1;
        }
        // a much longer name near the cap keeps the stored one, flags change
        m.remove(&Uuid::from_u128(1000), "", flag::OBJECT_SOUNDS).expect("sounds unblocked");
        let cmd = m.add(renamed("x".repeat(4000), 0), flag::OBJECT_SOUNDS).expect("flags changed");
        let e = m.get(&Uuid::from_u128(1000)).expect("entry");
        assert_eq!(e.name, "Resident Renamed");
        assert!(m.sounds_muted(&Uuid::from_u128(1000)));
        assert!(matches!(cmd, NetCommand::UpdateMute { ref name, .. } if name == "Resident Renamed"));
        assert!(
            m.to_text().len() <= aurora_net::social::MAX_MUTE_FILE,
            "{} bytes",
            m.to_text().len()
        );
        // a loaded file can already sit past the estimate (loading has no
        // size check): a name no longer than the stored one is still taken
        let past = (aurora_net::social::MAX_MUTE_FILE + 1).saturating_sub(m.text_len());
        m.legacy.insert("p".repeat(past.max(1)));
        assert!(m.text_len() > aurora_net::social::MAX_MUTE_FILE);
        m.remove(&Uuid::from_u128(1000), "", flag::OBJECT_SOUNDS).expect("sounds unblocked");
        m.add(renamed("Resident Shorter".into(), 0), flag::OBJECT_SOUNDS)
            .expect("same length");
        assert_eq!(m.get(&Uuid::from_u128(1000)).map(|e| e.name.as_str()), Some("Resident Shorter"));
        m.remove(&Uuid::from_u128(1000), "", flag::OBJECT_SOUNDS).expect("sounds unblocked");
        let cmd = m.add(renamed("Resident Short".into(), 0), flag::OBJECT_SOUNDS).expect("shorter");
        assert!(matches!(cmd, NetCommand::UpdateMute { ref name, .. } if name == "Resident Short"));
    }

    /// An External entry has no line in the file: re-added as an avatar (a
    /// voice block) it adds a whole one. On a short list that is no
    /// underflow; at the download size it is refused, and the entry stays.
    #[test]
    fn an_external_entry_blocked_as_an_avatar_is_priced_as_a_new_line() {
        let id = Uuid::from_u128(7);
        let external = |name: String| Mute {
            id,
            name,
            kind: MuteType::External,
            flags: 0,
        };
        let as_agent = |name: String| Mute {
            id,
            name,
            kind: MuteType::Agent,
            flags: 0,
        };
        let mut m = list();
        m.add(external("e".repeat(300)), 0).expect("external");
        m.add(as_agent("e".repeat(300)), 0).expect("room for the line");
        assert_eq!(m.get(&id).map(|e| e.kind), Some(MuteType::Agent));

        let mut m = list();
        m.set_limit(MUTE_LIMIT_MAX);
        m.add(external("e".repeat(254)), 0).expect("external");
        let mut n = 0;
        while m
            .add(
                Mute {
                    id: Uuid::nil(),
                    name: format!("{n:04}{}", "z".repeat(250)),
                    kind: MuteType::ByName,
                    flags: 0,
                },
                0,
            )
            .is_ok()
        {
            n += 1;
        }
        assert!(matches!(m.add(as_agent("e".repeat(254)), 0), Err(AddError::Limit(_))));
        assert_eq!(m.get(&id).map(|e| e.kind), Some(MuteType::External));
        assert!(m.text_len() <= aurora_net::social::MAX_MUTE_FILE);
    }

    /// `remove` widens an entry's flags with no size check (0 to 10 takes
    /// one more digit): the size check prices every entry at its widest
    /// flags, so a list filled to the download size stays under it however
    /// its entries' flags change afterwards.
    #[test]
    fn widened_flags_stay_under_the_download_size() {
        let mut m = list();
        m.set_limit(MUTE_LIMIT_MAX);
        fill(&mut m, 1000, 1000);
        let mut n = 0;
        while m
            .add(
                Mute {
                    id: Uuid::nil(),
                    name: format!("{n:04}{}", "z".repeat(250)),
                    kind: MuteType::ByName,
                    flags: 0,
                },
                0,
            )
            .is_ok()
        {
            n += 1;
        }
        let priced = m.text_len();
        for id in 1000..2000u128 {
            m.remove(&Uuid::from_u128(id), "", flag::VOICE_CHAT).expect("voice unblocked");
            m.remove(&Uuid::from_u128(id), "", flag::OBJECT_SOUNDS).expect("sounds unblocked");
            assert_eq!(m.get(&Uuid::from_u128(id)).map(|e| e.flags), Some(10));
        }
        assert_eq!(m.text_len(), priced);
        assert!(
            m.to_text().len() <= aurora_net::social::MAX_MUTE_FILE,
            "{} bytes",
            m.to_text().len()
        );
        // every entry at its widest flags is exactly the priced length
        for id in 1000..2000u128 {
            m.remove(&Uuid::from_u128(id), "", flag::TEXT_CHAT).expect("text unblocked");
        }
        assert_eq!(m.to_text().len(), priced);
    }

    /// LLMuteList::add's duplicate: a by-name entry already on the list is
    /// refused as one, on a full list too, and nothing changes.
    #[test]
    fn a_by_name_duplicate_on_a_full_list_is_a_duplicate() {
        let mut m = list();
        fill(&mut m, 1000, MUTE_LIMIT_DEFAULT - 1);
        let by_name = Mute {
            id: Uuid::nil(),
            name: "Spammer".into(),
            kind: MuteType::ByName,
            flags: 0,
        };
        assert!(m.add(by_name.clone(), 0).is_ok());
        assert_eq!(m.len(), MUTE_LIMIT_DEFAULT);
        let version = m.version;
        assert!(matches!(m.add(by_name, 0), Err(AddError::Duplicate)));
        assert_eq!(m.version, version);
        assert!(matches!(m.add(agent(9000), 0), Err(AddError::Limit(_))));
    }

    /// Only adding checks the limit: a list from the server longer than it
    /// loads in full (LLMuteList::loadFromFile has no limit).
    #[test]
    fn a_list_longer_than_the_limit_still_loads() {
        let text: String = (1..=1200u128)
            .map(|n| format!("1 {} Resident {n}|0\n", Uuid::from_u128(n)))
            .collect();
        let mut m = list();
        m.load_text(&text);
        assert_eq!(m.len(), 1200);
        assert!(matches!(m.add(agent(5000), 0), Err(AddError::Limit(1000))));
    }
}
