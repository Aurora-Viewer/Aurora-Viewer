//! What is used often in the command palette, so that it comes first among
//! the entries found by the start of a word (`order.rs`). Kept on this
//! computer only, for each account in a file of its own (a backup of the
//! settings does not carry it): at most [`MOST`] short ids with a number,
//! never what was typed. Preferences has a switch, one for every account like
//! its neighbours, and a button that empties the file of the account in use.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const FILE: &str = "command_search_usage.json";
/// Entries kept at most: the least used one makes room.
const MOST: usize = 64;
/// A use counts half after two weeks.
const HALF_LIFE: f64 = 14.0 * 24.0 * 3600.0;
/// A longer id is not one of ours.
const LONGEST_KEY: usize = 256;

/// The files the disk refused to write or to delete: tried again without
/// another use, and once more at exit. What was asked to be forgotten goes.
static OWED: crate::save_retry::OwedFiles = crate::save_retry::OwedFiles::new("aurora-command-search-usage", "command search usage");

/// The viewer closing: what is still owed is tried once more.
pub(crate) fn save_before_exit() {
    OWED.finish();
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Used {
    key: String,
    /// The uses, faded to `at`.
    score: f64,
    /// The last use, in seconds since 1970.
    at: f64,
}

impl Used {
    /// A clock put back does not make a use count for more.
    fn score(&self, now: f64) -> f64 {
        self.score * 0.5f64.powf((now - self.at).max(0.0) / HALF_LIFE)
    }
}

#[derive(Default)]
pub(crate) struct Usage {
    entries: Vec<Used>,
    /// Where it is kept; `None`: for the session only (nobody logged in,
    /// the tests, a demo).
    path: Option<PathBuf>,
    /// Another number after each change.
    changes: u64,
    /// The file that could not be read, in place of `path`: nothing is
    /// written over it until it is asked to go (`clear`).
    unread: Option<PathBuf>,
}

pub(crate) fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

impl Usage {
    /// What the file of an account holds (`folder`:
    /// `settings::account_dir`); nothing when it is missing.
    pub(crate) fn load(folder: &Path) -> Self {
        let path = folder.join(FILE);
        // logged out a moment ago: its last save first
        crate::saves::wait_for(&path, crate::saves::BEFORE_READ);
        Self::load_from(path)
    }

    fn load_from(path: PathBuf) -> Self {
        use crate::atomic_file::Published;
        // (forgotten, or saved, and the disk not told yet)
        let owed = OWED.owed(&path);
        if owed.is_some() || OWED.removal_owed(&path) {
            return Self {
                entries: owed.map(|bytes| parse(&bytes)).unwrap_or_default(),
                path: Some(path),
                changes: 0,
                unread: None,
            };
        }
        match crate::atomic_file::read_published(&path) {
            Published::Bytes(bytes) => Self {
                entries: parse(&bytes),
                path: Some(path),
                changes: 0,
                unread: None,
            },
            Published::Absent => Self {
                entries: Vec::new(),
                path: Some(path),
                changes: 0,
                unread: None,
            },
            // not replaced by what this session makes of it
            Published::Refused(e) => {
                log::warn!("command search usage not read, kept for this session only: {e}");
                Self {
                    unread: Some(path),
                    ..Self::default()
                }
            }
        }
    }

    /// `key` was used once more.
    pub(crate) fn record(&mut self, key: &str, now: f64) {
        if key.is_empty() || key.len() > LONGEST_KEY {
            return;
        }
        self.changes += 1;
        match self.entries.iter_mut().find(|used| used.key == key) {
            Some(used) => {
                used.score = used.score(now) + 1.0;
                used.at = now;
            }
            None => {
                if self.entries.len() >= MOST
                    && let Some(least) =
                        (0..self.entries.len()).min_by(|&a, &b| self.entries[a].score(now).total_cmp(&self.entries[b].score(now)))
                {
                    self.entries.swap_remove(least);
                }
                self.entries.push(Used {
                    key: key.to_owned(),
                    score: 1.0,
                    at: now,
                });
            }
        }
        self.save();
    }

    /// How much each key is used.
    pub(crate) fn scores(&self, now: f64) -> std::collections::HashMap<String, f64> {
        self.entries.iter().map(|used| (used.key.clone(), used.score(now))).collect()
    }

    /// The keys, the most used first.
    pub(crate) fn most_used(&self, now: f64) -> Vec<&str> {
        let mut entries: Vec<&Used> = self.entries.iter().collect();
        entries.sort_by(|a, b| b.score(now).total_cmp(&a.score(now)).then_with(|| a.key.cmp(&b.key)));
        entries.into_iter().map(|used| used.key.as_str()).collect()
    }

    /// Everything is forgotten, what a file that could not be read holds too:
    /// it goes, and what is used from here on is kept again.
    pub(crate) fn clear(&mut self) {
        self.path = self.path.take().or(self.unread.take());
        self.entries.clear();
        self.changes += 1;
        self.save();
    }

    pub(crate) fn changes(&self) -> u64 {
        self.changes
    }

    /// Written on the save thread; the file goes with its last entry.
    fn save(&self) {
        let Some(path) = self.path.clone() else { return };
        let bytes = if self.entries.is_empty() {
            None
        } else {
            match serde_json::to_vec(&self.entries) {
                Ok(bytes) => Some(bytes),
                Err(e) => {
                    log::warn!("command search usage not saved: {e}");
                    return;
                }
            }
        };
        let to = path.clone();
        crate::saves::replace(path, move || {
            let done = match bytes {
                Some(bytes) => OWED.write(&to, bytes),
                None => OWED.remove(&to),
            };
            if let Err(e) = done {
                log::warn!("command search usage not saved, tried again later: {e}");
            }
        });
    }
}

/// The entries of a file, whatever it holds: no more than are kept, without
/// numbers that would spoil the order.
fn parse(bytes: &[u8]) -> Vec<Used> {
    let mut entries: Vec<Used> = serde_json::from_slice(bytes).unwrap_or_default();
    entries.retain(|used| {
        !used.key.is_empty() && used.key.len() <= LONGEST_KEY && used.score.is_finite() && used.score > 0.0 && used.at.is_finite()
    });
    entries.truncate(MOST);
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: f64 = 24.0 * 3600.0;

    fn score(usage: &Usage, key: &str, now: f64) -> f64 {
        usage.scores(now).get(key).copied().unwrap_or_default()
    }

    #[test]
    fn a_use_fades_by_half_every_two_weeks() {
        let mut usage = Usage::default();
        usage.record("map", 0.0);
        assert_eq!(score(&usage, "map", 0.0), 1.0);
        assert!((score(&usage, "map", 14.0 * DAY) - 0.5).abs() < 1e-9);
        assert_eq!(score(&usage, "other", 0.0), 0.0);
        // used every day once, long ago, against twice this week
        for day in 0..10 {
            usage.record("old", f64::from(day) * DAY);
        }
        let now = 100.0 * DAY;
        usage.record("new", now - DAY);
        usage.record("new", now);
        assert_eq!(usage.most_used(now), ["new", "old", "map"]);
        // a clock put back
        assert_eq!(score(&usage, "new", 0.0), score(&usage, "new", now));
    }

    #[test]
    fn the_least_used_entry_makes_room() {
        let mut usage = Usage::default();
        for n in 0..MOST {
            usage.record(&format!("often {n}"), 0.0);
            usage.record(&format!("often {n}"), 0.0);
        }
        usage.record("once", 0.0);
        assert_eq!(usage.entries.len(), MOST);
        usage.record("last", 0.0);
        assert_eq!(usage.entries.len(), MOST);
        assert_eq!(score(&usage, "once", 0.0), 0.0, "the least used one went");
        assert_eq!(score(&usage, "last", 0.0), 1.0);
        usage.clear();
        assert!(usage.entries.is_empty());
    }

    #[test]
    fn a_file_that_cannot_be_read_is_left_alone() {
        let folder = std::env::temp_dir().join(format!("aurora-usage-{}", uuid::Uuid::new_v4()));
        assert_eq!(Usage::load_from(folder.join(FILE)).path, Some(folder.join(FILE)), "a first launch");
        // (a folder in its place: there, and not to be read)
        std::fs::create_dir_all(folder.join(FILE)).unwrap();
        assert_eq!(Usage::load_from(folder.join(FILE)).path, None);
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// A disk that refuses the deletion: what was asked to be forgotten is
    /// not read back, and goes as soon as the disk lets it.
    #[test]
    fn what_is_forgotten_goes_even_when_the_disk_refuses_at_first() {
        let folder = std::env::temp_dir().join(format!("aurora-usage-{}", uuid::Uuid::new_v4()));
        let path = folder.join(FILE);
        let mut usage = Usage::load_from(path.clone());
        usage.record("map", 0.0);
        assert!(crate::saves::wait_for(&path, crate::saves::BEFORE_READ));
        assert_eq!(Usage::load_from(path.clone()).entries, usage.entries);
        usage.clear();
        assert!(crate::saves::wait_for(&path, crate::saves::BEFORE_READ));
        assert!(!path.exists(), "gone");
        // (a folder in the file's place: it cannot be removed as a file,
        // and stays until the end, as the retry runs whenever it likes)
        std::fs::create_dir(&path).unwrap();
        usage.clear();
        assert!(crate::saves::wait_for(&path, crate::saves::BEFORE_READ));
        assert!(OWED.removal_owed(&path), "kept to be tried again");
        // not told as a file that cannot be read: `path` would be missing
        let again = Usage::load_from(path.clone());
        assert!(again.entries.is_empty() && again.path.is_some(), "forgotten all the same");
        OWED.retry_now();
        assert!(OWED.removal_owed(&path), "refused once more, and still kept");
        std::fs::remove_dir(&path).unwrap();
        OWED.retry_now();
        assert!(!OWED.removal_owed(&path), "nothing left to do");
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// Forgotten in a session that could not read the file: it does not come
    /// back at the next login.
    #[test]
    fn what_could_not_be_read_is_forgotten_too() {
        let folder = std::env::temp_dir().join(format!("aurora-usage-{}", uuid::Uuid::new_v4()));
        let path = folder.join(FILE);
        let mut usage = Usage::load_from(path.clone());
        usage.record("map", 0.0);
        assert!(crate::saves::wait_for(&path, crate::saves::BEFORE_READ));
        // (a folder in its place: no account may read one as a file, where
        // root reads a file of any mode)
        let aside = folder.join("aside");
        std::fs::rename(&path, &aside).unwrap();
        std::fs::create_dir(&path).unwrap();
        let mut usage = Usage::load_from(path.clone());
        std::fs::remove_dir(&path).unwrap();
        std::fs::rename(&aside, &path).unwrap();
        assert_eq!(usage.unread.as_ref(), Some(&path), "could not be read");
        usage.record("people", 0.0);
        assert!(crate::saves::wait_for(&path, crate::saves::BEFORE_READ));
        assert_eq!(Usage::load_from(path.clone()).most_used(0.0), ["map"], "not written over");
        usage.clear();
        assert!(crate::saves::wait_for(&path, crate::saves::BEFORE_READ));
        assert!(!path.exists(), "gone");
        usage.record("inventory", 0.0);
        assert!(crate::saves::wait_for(&path, crate::saves::BEFORE_READ));
        assert_eq!(Usage::load_from(path).most_used(0.0), ["inventory"], "kept again");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_broken_file_is_no_usage() {
        assert!(parse(b"not json").is_empty());
        assert!(parse(br#"{"key":"map"}"#).is_empty());
        let mixed = parse(br#"[{"key":"map","score":2.0,"at":5.0},{"key":"","score":1.0,"at":0.0},{"key":"low","score":-1.0,"at":0.0}]"#);
        assert_eq!(mixed.len(), 1);
        let many: Vec<Used> = (0..500)
            .map(|n| Used {
                key: n.to_string(),
                score: 1.0,
                at: 0.0,
            })
            .collect();
        assert_eq!(parse(&serde_json::to_vec(&many).unwrap()).len(), MOST);
    }
}
