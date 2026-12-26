//! The files whose place records have taken: they go when there is nothing better
//! to do.
//!
//! What a viewer makes again may have a version of before in a file of its own.
//! Most of the time there is none, and to find that out costs as much as to remove
//! one, since whatever guards the PC looks first: 1 ms on a PC at rest, 3 to 6
//! while eight to twenty other threads open files (i9-12900K, December 2026). Done
//! with each write, this was 97 % of what the pack's thread did at an arrival: the
//! records behind it passed their limit, and a third of the new ones were refused.
//!
//! So the names of a folder are read once, when the first of its files is to go
//! (75,000 of them: 24 to 53 ms), and only those that it had then are removed. A
//! file that comes later stays, like those that are left at the exit: it does no
//! harm, since the pack answers first, and it leaves with the others when the
//! viewer makes room in that folder. One in which somebody has written since its
//! record was given stays too: what the pack had no room for is there. And so does
//! one whose record no longer answers from the disk when its turn comes.

use crate::Id;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A file whose place a record takes.
#[derive(Clone)]
pub struct Replaced {
    /// The texture of the record.
    pub id: Id,
    pub file: PathBuf,
    /// When the record was given.
    pub given: SystemTime,
}

impl Replaced {
    /// By a record that is given now.
    pub fn new(id: Id, file: PathBuf) -> Replaced {
        let given = SystemTime::now();
        Replaced { id, file, given }
    }

    /// Whether the record has all that is in the file: nobody has written there
    /// since. (No, when the disk does not say, or when the PC's clock was set back in
    /// between: then the file stays. The time that a write leaves may be some 15 ms
    /// late: what comes that soon after its record goes with the file, and is made or
    /// downloaded again.)
    fn has_all(&self) -> bool {
        let written = self.file.metadata().and_then(|about| about.modified());
        self.given <= SystemTime::now() && written.is_ok_and(|at| at <= self.given)
    }
}

/// What was in the folders of these files.
#[derive(Default)]
pub struct Folders(HashMap<PathBuf, Vec<u64>>);

impl Folders {
    /// Removes a file, if it was there and nothing is lost with it.
    pub fn remove(&mut self, replaced: &Replaced) {
        let file = &replaced.file;
        let (Some(folder), Some(name)) = (file.parent(), file.file_name()) else {
            return;
        };
        if !self.0.contains_key(folder) {
            self.0.insert(folder.into(), names(folder));
        }
        let had = |names: &Vec<u64>| names.binary_search(&hash(name)).is_ok();
        if self.0.get(folder).is_some_and(had) && replaced.has_all() {
            // (another viewer may have done it)
            let _ = std::fs::remove_file(file);
        }
    }
}

/// The names of a folder, eight bytes each, in order: there may be a hundred
/// thousand. Two that are the same cost a search for nothing. (One that is not
/// there has none, nor has one that cannot be read: its files stay.)
fn names(folder: &Path) -> Vec<u64> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().map_while(Result::ok);
    let mut names: Vec<u64> = entries.map(|entry| hash(&entry.file_name())).collect();
    names.sort_unstable();
    names.shrink_to_fit();
    names
}

fn hash(name: &OsStr) -> u64 {
    let mut hasher = DefaultHasher::new();
    name.hash(&mut hasher);
    hasher.finish()
}
