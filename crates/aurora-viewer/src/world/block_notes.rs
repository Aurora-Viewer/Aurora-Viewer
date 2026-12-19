//! Local notes and dates of the block list (People › Blocked), an Aurora
//! addition behind the `block_notes` setting (off by default, #6782).
//!
//! The server's block list keeps only `type id name|flags` per entry, so
//! the note ("why") and the date are kept on this PC only, in
//! `<cache>/<agent>.block_notes` next to the block list's own cache
//! (`<agent>.cached_mute`). Nothing of it is ever sent to the server nor
//! written into an entry's name (AGENTS.md section 2, "No data of our own
//! in shared places"). None of the Second Life viewer, Firestorm or Alchemy
//! has block notes; the nearest precedent is the Second Life viewer's
//! LLRenderMuteList, which keeps the date of each "do not render" avatar
//! in a local file the same way.
//!
//! A note is a reason from a short list (spam, harassment…), stored as a
//! code so that it reads in the interface's language, and an optional text.
//!
//! An entry blocked from Aurora while the setting is on gets its real
//! date; one Aurora first finds on the list (blocked before, or in another
//! viewer) gets the day it was first seen, marked as such. An entry that
//! leaves the list loses its note at the next sync. While the setting is
//! off nothing is read or written.

use super::mutes::{LoadState, Mute, MuteList, MuteType};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// Longest note kept, in characters.
pub const NOTE_MAX: usize = 500;

/// First line of the file.
const HEADER: &str = "# Aurora block notes v1";

/// A block list entry: its id, or its name for a by-name entry.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Key {
    Id(Uuid),
    Name(String),
}

impl Key {
    pub fn of(id: &Uuid, name: &str) -> Key {
        if id.is_nil() { Key::Name(name.to_owned()) } else { Key::Id(*id) }
    }

    pub fn of_mute(m: &Mute) -> Key {
        if m.kind == MuteType::ByName {
            Key::Name(m.name.clone())
        } else {
            Key::Id(m.id)
        }
    }
}

/// Why an entry was blocked, from the "Why?" dialog's list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Spam,
    Harassment,
    Griefing,
    Scam,
    Noisy,
    Personal,
    /// The text says why.
    Other,
}

impl Reason {
    pub const ALL: [Reason; 7] = [
        Reason::Spam,
        Reason::Harassment,
        Reason::Griefing,
        Reason::Scam,
        Reason::Noisy,
        Reason::Personal,
        Reason::Other,
    ];

    /// The list offered for an entry: an object's starts with Noisy, and
    /// harassment (a person's doing) is not offered for it.
    pub fn choices(object: bool) -> Vec<Reason> {
        if object {
            let mut list = vec![Reason::Noisy];
            list.extend(Reason::ALL.into_iter().filter(|r| !matches!(r, Reason::Noisy | Reason::Harassment)));
            list
        } else {
            Reason::ALL.to_vec()
        }
    }

    /// The code kept in the file.
    pub fn code(self) -> &'static str {
        match self {
            Reason::Spam => "spam",
            Reason::Harassment => "harassment",
            Reason::Griefing => "griefing",
            Reason::Scam => "scam",
            Reason::Noisy => "noisy",
            Reason::Personal => "personal",
            Reason::Other => "other",
        }
    }

    pub fn from_code(code: &str) -> Option<Reason> {
        Reason::ALL.into_iter().find(|r| r.code() == code)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    /// Seconds since the epoch.
    pub date: i64,
    /// `date` is the day Aurora first saw the entry, not when it was blocked.
    pub first_seen: bool,
    pub reason: Option<Reason>,
    pub text: String,
}

impl Note {
    fn dated(date: i64, first_seen: bool) -> Note {
        Note {
            date,
            first_seen,
            reason: None,
            text: String::new(),
        }
    }
}

/// A block just made from Aurora: the "Why?" dialog asks for its note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub key: Key,
    pub name: String,
    /// An object (or a by-name entry): its own list of reasons.
    pub object: bool,
}

#[derive(Debug, Default)]
pub struct BlockNotes {
    /// The `block_notes` setting, copied every frame.
    pub enabled: bool,
    notes: BTreeMap<Key, Note>,
    /// Whose file `notes` holds (nil: none read yet).
    agent: Uuid,
    /// The block list version last synced.
    synced: Option<u64>,
    dirty: bool,
    /// The demo's notes: kept in memory, never written.
    memory_only: bool,
    /// Bumped on every change.
    pub version: u64,
    /// The "Why?" dialog to open, taken by the interface.
    pub prompt: Option<Prompt>,
}

impl BlockNotes {
    pub fn cache_file(cache_dir: &Path, agent: &Uuid) -> PathBuf {
        cache_dir.join(format!("{agent}.block_notes"))
    }

    pub fn get(&self, key: &Key) -> Option<&Note> {
        self.notes.get(key)
    }

    /// Per frame: read the account's file once, date the entries first
    /// seen, drop the notes of entries no longer blocked, save a change.
    pub fn tick(&mut self, mutes: &MuteList, agent: Uuid, cache_dir: Option<&Path>, now: i64) {
        if !self.enabled || agent.is_nil() {
            return;
        }
        if self.agent != agent {
            self.load(cache_dir, agent);
        }
        // only the server's list (or the cache it said to use) is the
        // truth: the timeout's local copy may be old
        if mutes.state == LoadState::Loaded && self.synced != Some(mutes.version) {
            self.synced = Some(mutes.version);
            self.sync(&mutes.entries(), now);
        }
        if self.dirty {
            self.dirty = false;
            self.save(cache_dir);
        }
    }

    fn load(&mut self, cache_dir: Option<&Path>, agent: Uuid) {
        let mut notes = cache_dir
            .and_then(|dir| std::fs::read_to_string(Self::cache_file(dir, &agent)).ok())
            .map(|text| parse(&text))
            .unwrap_or_default();
        // a block made before this first reading (still nobody's notes)
        // keeps its date and note; another account's never mix in
        if self.agent.is_nil() {
            self.dirty |= !self.notes.is_empty();
            notes.append(&mut self.notes);
        }
        self.notes = notes;
        self.agent = agent;
        self.synced = None;
        self.version += 1;
    }

    /// The demo's notes for `agent`, for the run: no file is read or written.
    pub fn seed(&mut self, agent: Uuid, notes: Vec<(Key, Note)>) {
        self.agent = agent;
        self.synced = None;
        self.memory_only = true;
        self.notes = notes.into_iter().collect();
        self.version += 1;
    }

    fn save(&self, cache_dir: Option<&Path>) {
        let Some(dir) = cache_dir.filter(|_| !self.memory_only) else {
            return;
        };
        let (dir, path, text) = (dir.to_owned(), Self::cache_file(dir, &self.agent), to_text(&self.notes));
        crate::saves::replace(path.clone(), move || {
            let _ = std::fs::create_dir_all(&dir);
            if let Err(e) = crate::atomic_file::publish(&path, text.as_bytes()) {
                log::warn!("block notes: {e}");
            }
        });
    }

    /// Match the notes to the block list: a date for each entry not seen
    /// yet, no note for an entry that left it.
    pub fn sync(&mut self, entries: &[Mute], now: i64) {
        let keys: BTreeSet<Key> = entries.iter().map(Key::of_mute).collect();
        let before = self.notes.len();
        self.notes.retain(|k, _| keys.contains(k));
        let mut changed = self.notes.len() != before;
        for key in keys {
            self.notes.entry(key).or_insert_with(|| {
                changed = true;
                Note::dated(now, true)
            });
        }
        if changed {
            self.changed();
        }
    }

    /// A new entry blocked from Aurora: its real date, and the "Why?"
    /// dialog when `ask`.
    pub fn blocked(&mut self, key: Key, name: &str, object: bool, now: i64, ask: bool) {
        if !self.enabled {
            return;
        }
        self.notes.insert(key.clone(), Note::dated(now, false));
        self.changed();
        if ask {
            self.prompt = Some(Prompt {
                key,
                name: name.to_owned(),
                object,
            });
        }
    }

    /// Set an entry's reason and text (trimmed, at most NOTE_MAX
    /// characters). An entry the notes do not know yet is dated now, as
    /// first seen.
    pub fn set_note(&mut self, key: Key, reason: Option<Reason>, text: &str, now: i64) {
        let text = clean(text);
        let note = self.notes.entry(key).or_insert_with(|| Note::dated(now, true));
        if note.text != text || note.reason != reason {
            note.text = text;
            note.reason = reason;
            self.changed();
        }
    }

    fn changed(&mut self) {
        self.dirty = true;
        self.version += 1;
    }
}

/// Seconds since the epoch, now.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// A note as kept: trimmed, at most NOTE_MAX characters.
pub fn clean(text: &str) -> String {
    text.trim().chars().take(NOTE_MAX).collect()
}

/// One entry per line, tab-separated: `i` and an id, or `n` and a name;
/// the date; `b` (blocked) or `s` (first seen); the reason's code (empty:
/// none); the note's text. Tabs, line breaks and backslashes in a name or
/// a note are escaped.
fn to_text(notes: &BTreeMap<Key, Note>) -> String {
    let mut s = String::from(HEADER);
    s.push('\n');
    for (key, note) in notes {
        let (kind, key) = match key {
            Key::Id(id) => ('i', id.to_string()),
            Key::Name(name) => ('n', escape(name)),
        };
        let seen = if note.first_seen { 's' } else { 'b' };
        let reason = note.reason.map_or("", Reason::code);
        s.push_str(&format!("{kind}\t{key}\t{}\t{seen}\t{reason}\t{}\n", note.date, escape(&note.text)));
    }
    s
}

/// The file's lines; a line that does not read is skipped.
fn parse(text: &str) -> BTreeMap<Key, Note> {
    let mut notes = BTreeMap::new();
    for line in text.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let mut f = line.split('\t');
        let (Some(kind), Some(key), Some(date), Some(seen)) = (f.next(), f.next(), f.next(), f.next()) else {
            continue;
        };
        let key = match kind {
            "i" => match Uuid::parse_str(key) {
                Ok(id) if !id.is_nil() => Key::Id(id),
                _ => continue,
            },
            "n" if !key.is_empty() => Key::Name(unescape(key)),
            _ => continue,
        };
        let Ok(date) = date.parse::<i64>() else {
            continue;
        };
        notes.insert(
            key,
            Note {
                date,
                first_seen: seen != "b",
                // a code this version does not know reads as no reason
                reason: f.next().and_then(Reason::from_code),
                text: clean(&unescape(f.next().unwrap_or(""))),
            },
        );
    }
    notes
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(id: u128, name: &str) -> Mute {
        Mute {
            id: Uuid::from_u128(id),
            name: name.into(),
            kind: MuteType::Agent,
            flags: 0,
        }
    }

    fn by_name(name: &str) -> Mute {
        Mute {
            id: Uuid::nil(),
            name: name.into(),
            kind: MuteType::ByName,
            flags: 0,
        }
    }

    fn on() -> BlockNotes {
        BlockNotes {
            enabled: true,
            ..Default::default()
        }
    }

    #[test]
    fn the_file_keeps_notes_dates_and_awkward_text() {
        let mut notes = BTreeMap::new();
        notes.insert(
            Key::Id(Uuid::from_u128(7)),
            Note {
                date: 1_765_000_000,
                first_seen: false,
                reason: Some(Reason::Spam),
                text: "Spammed\tlinks\nin group chat \\o/".into(),
            },
        );
        notes.insert(Key::Name("Tip\\jar\tbox".into()), Note::dated(1_700_000_000, true));
        let text = to_text(&notes);
        assert!(text.starts_with(HEADER));
        // one line per entry, whatever the note holds
        assert_eq!(text.lines().count(), 3);
        assert_eq!(parse(&text), notes);
    }

    #[test]
    fn unreadable_lines_are_skipped() {
        let text = format!(
            "{HEADER}\ni\tnot-an-id\t1\tb\t\tx\ni\t{}\t2\tb\t\tnil\nn\t\t3\tb\t\tempty\ni\t{}\tsoon\tb\t\tdate\nn\tBox\t4\tb\tlater-code\tok\n",
            Uuid::nil(),
            Uuid::from_u128(1)
        );
        let notes = parse(&text);
        assert_eq!(notes.len(), 1);
        // a reason code from a later version reads as none, the text stays
        let b = &notes[&Key::Name("Box".into())];
        assert_eq!((b.reason, b.text.as_str()), (None, "ok"));
    }

    #[test]
    fn sync_dates_new_entries_as_first_seen_and_drops_the_unblocked() {
        let mut n = on();
        n.blocked(Key::Id(Uuid::from_u128(1)), "Ann", false, 100, false);
        n.set_note(Key::Id(Uuid::from_u128(1)), Some(Reason::Harassment), "rude", 100);
        n.set_note(Key::Id(Uuid::from_u128(9)), None, "gone", 100);
        n.sync(&[agent(1, "Ann"), agent(2, "Bob"), by_name("Spam box")], 500);
        let ann = n.get(&Key::Id(Uuid::from_u128(1))).expect("kept");
        assert_eq!(
            (ann.date, ann.first_seen, ann.reason, ann.text.as_str()),
            (100, false, Some(Reason::Harassment), "rude")
        );
        let bob = n.get(&Key::Id(Uuid::from_u128(2))).expect("dated");
        assert_eq!((bob.date, bob.first_seen), (500, true));
        assert!(n.get(&Key::Name("Spam box".into())).is_some_and(|x| x.first_seen));
        // unblocked elsewhere: its note goes
        assert!(n.get(&Key::Id(Uuid::from_u128(9))).is_none());
        // a later sync keeps the first-seen date
        n.sync(&[agent(2, "Bob")], 900);
        assert_eq!(n.get(&Key::Id(Uuid::from_u128(2))).map(|x| x.date), Some(500));
        assert!(n.get(&Key::Id(Uuid::from_u128(1))).is_none());
    }

    #[test]
    fn a_block_from_aurora_has_its_date_and_asks_why_only_when_on() {
        let mut off = BlockNotes::default();
        off.blocked(Key::Id(Uuid::from_u128(1)), "Ann", false, 100, true);
        assert!(off.get(&Key::Id(Uuid::from_u128(1))).is_none());
        assert!(off.prompt.is_none());
        let mut n = on();
        n.blocked(Key::Id(Uuid::from_u128(1)), "Ann", false, 100, true);
        assert_eq!(
            n.prompt,
            Some(Prompt {
                key: Key::Id(Uuid::from_u128(1)),
                name: "Ann".into(),
                object: false,
            })
        );
        assert_eq!(n.get(&Key::Id(Uuid::from_u128(1))).map(|x| x.first_seen), Some(false));
        // an automatic block (the omnifilter) is dated without a question
        let mut n = on();
        n.blocked(Key::Id(Uuid::from_u128(2)), "Box", true, 100, false);
        assert!(n.prompt.is_none());
        assert!(n.get(&Key::Id(Uuid::from_u128(2))).is_some());
    }

    #[test]
    fn notes_are_trimmed_and_capped() {
        let mut n = on();
        let key = Key::Id(Uuid::from_u128(1));
        n.set_note(key.clone(), Some(Reason::Other), &format!("  {}  ", "é".repeat(NOTE_MAX + 20)), 1);
        assert_eq!(n.get(&key).map(|x| x.text.chars().count()), Some(NOTE_MAX));
    }

    #[test]
    fn objects_get_their_own_list_of_reasons() {
        let person = Reason::choices(false);
        assert_eq!(person, Reason::ALL.to_vec());
        let object = Reason::choices(true);
        assert_eq!(object.first(), Some(&Reason::Noisy));
        assert!(!object.contains(&Reason::Harassment));
        assert_eq!(object.len(), Reason::ALL.len() - 1);
        assert_eq!(object.last(), Some(&Reason::Other));
        for r in Reason::ALL {
            assert_eq!(Reason::from_code(r.code()), Some(r));
        }
    }

    #[test]
    fn changing_only_the_reason_is_saved() {
        let mut n = on();
        let key = Key::Id(Uuid::from_u128(1));
        n.set_note(key.clone(), None, "x", 1);
        let v = n.version;
        n.set_note(key.clone(), Some(Reason::Scam), "x", 1);
        assert!(n.version > v);
        assert_eq!(n.get(&key).and_then(|x| x.reason), Some(Reason::Scam));
    }

    #[test]
    fn by_name_entries_are_keyed_by_name() {
        assert_eq!(Key::of_mute(&by_name("Spam box")), Key::Name("Spam box".into()));
        assert_eq!(Key::of_mute(&agent(3, "Cy")), Key::Id(Uuid::from_u128(3)));
        assert_eq!(Key::of(&Uuid::nil(), "Spam box"), Key::Name("Spam box".into()));
    }
}
