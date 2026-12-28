//! The segments of a pack: pairs of files, and what this viewer has read of
//! them.
//!
//! Both files of a segment stay open, some 130 in all for a budget of 20 GB: a
//! read opens nothing, and a record in hand can be read whatever happens to the
//! files.

use crate::disk::{Disk, Way};
use crate::index::{self, Block, Item};
use crate::pages::PAGE;
use crate::seal::{Key, Seal};
use crate::{Bytes, Id};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// Bytes of an index file read at once, at most. The writer goes on in another
/// segment from 16 MB on, and no block is longer than 24 (`queue::MARKS`).
const LONG_INDEX: u64 = 64 << 20;

/// `<name>.data` and `<name>.index`.
pub fn file(folder: &Path, name: u64, kind: &str) -> PathBuf {
    folder.join(format!("{name:016x}.{kind}"))
}

/// The segments of a folder, oldest first.
pub fn names(folder: &Path) -> io::Result<Vec<u64>> {
    Ok(list(folder)?.into_iter().map(|(name, _)| name).collect())
}

/// The same with the size of each index file, as the folder tells it: behind
/// the truth for a file that is being written.
pub fn list(folder: &Path) -> io::Result<Vec<(u64, u64)>> {
    let size = |entry: std::fs::DirEntry| entry.metadata().map_or(0, |about| about.len());
    let mut all: Vec<(u64, u64)> = files(folder, ".index")?.map(|(name, entry)| (name, size(entry))).collect();
    all.sort_unstable();
    Ok(all)
}

/// The files of a kind, each with the name of its segment.
fn files(folder: &Path, kind: &str) -> io::Result<impl Iterator<Item = (u64, std::fs::DirEntry)>> {
    let segment = move |entry: io::Result<std::fs::DirEntry>| {
        let entry = entry.ok()?;
        let name = entry.file_name().into_string().ok()?;
        let hex = name.strip_suffix(kind).filter(|hex| hex.len() == 16)?;
        Some((u64::from_str_radix(hex, 16).ok()?, entry))
    };
    Ok(std::fs::read_dir(folder)?.filter_map(segment))
}

/// Removes the data that have no index: some program held them while everything was
/// removed, or a viewer was about to write there. Nobody could read them any more,
/// nor count what they take. How many had to stay: some program holds them still.
pub fn remove_orphans(folder: &Path) -> usize {
    let Ok(known) = names(folder) else { return 0 };
    let mut left = 0;
    for (name, _) in files(folder, ".data").into_iter().flatten() {
        // (an index is made before its data and removed after them; this one may be
        // younger than the list)
        if known.binary_search(&name).is_err() && matches!(file(folder, name, "index").try_exists(), Ok(false)) {
            let removed = std::fs::remove_file(file(folder, name, "data"));
            left += usize::from(removed.is_err_and(|e| e.kind() != io::ErrorKind::NotFound));
        }
    }
    left
}

/// The name for a segment made at `time` (ms since 1970, 44 bits), after `last`:
/// the order of the names is the order in which segments leave.
pub fn name_after(last: Option<u64>, time: u64, random: u64) -> u64 {
    const RANDOM: u32 = 20;
    // (a file with the last name of all is somebody's joke: names stay there)
    let time = time.max(last.map_or(0, |n| (n >> RANDOM) + 1)).min(u64::MAX >> RANDOM);
    time << RANDOM | random & ((1 << RANDOM) - 1)
}

/// A segment whose data can be read, whatever becomes of its files.
pub struct Segment {
    pub name: u64,
    pub data: Disk,
    /// In the older half of the budget: what is read there gets written again
    /// at the front.
    pub old: AtomicBool,
}

/// Opened entries, all of them checked, and where the bytes of their records
/// are.
pub struct Sheet {
    pub entries: Vec<u8>,
    /// The last stamp among them.
    pub stamp: u64,
    pub source: Source,
}

pub enum Source {
    /// In the data of a segment, sealed under the key of one run.
    Disk(Arc<Segment>, Arc<dyn Key>),
    /// In memory, on their way to the disk: the sheet has one record.
    Memory(Bytes),
}

impl Sheet {
    /// The segment, if it is in one. (A record that is in memory comes before
    /// the same one on the disk: this one takes its place.)
    pub fn segment(&self) -> Option<&Segment> {
        match &self.source {
            Source::Disk(segment, _) => Some(segment),
            Source::Memory(_) => None,
        }
    }

    /// The bytes of its record, if they are still in memory.
    pub fn waiting(&self) -> Option<&[u8]> {
        match &self.source {
            Source::Disk(..) => None,
            Source::Memory(bytes) => Some((**bytes).as_ref()),
        }
    }
}

/// A segment as this viewer has read it so far.
pub struct Known {
    pub segment: Arc<Segment>,
    index: Disk,
    pub key: Option<Arc<dyn Key>>,
    /// Where the next block goes in the index file; 0: nothing there is ours.
    pub end: u64,
    /// Where the next record goes in the data file.
    pub data_end: u64,
    pub sheets: Vec<Arc<Sheet>>,
    /// The size of an index file that turned out not to be ours: it is not read
    /// again as long as it stays so. An installation that lost its key has a
    /// whole budget of them, and at an arrival the folder is looked at four times
    /// a second: 134 ms of processor a second for 50,000 textures, 12 this way.
    foreign: Option<u64>,
}

impl Known {
    pub fn open(folder: &Path, name: u64, direct: bool) -> io::Result<Known> {
        let index = Disk::open(&file(folder, name, "index"), Way::Read, false)?;
        let data = Disk::open(&file(folder, name, "data"), Way::Read, direct)?;
        let old = AtomicBool::new(false);
        Ok(Known {
            segment: Arc::new(Segment { name, data, old }),
            index,
            key: None,
            end: 0,
            data_end: 0,
            sheets: Vec::new(),
            foreign: None,
        })
    }

    /// Bytes it takes on the disk.
    pub fn size(&self) -> u64 {
        if self.end > 0 {
            self.end + self.data_end
        } else {
            self.index_size() + self.segment.data.len().unwrap_or(0)
        }
    }

    /// Whether nothing was ever written there; no, for files that do not say
    /// their size.
    pub fn empty(&self) -> bool {
        let short = |disk: &Disk| disk.len().is_ok_and(|len| len < index::BEGUN);
        self.end == 0 && short(&self.index) && short(&self.segment.data)
    }

    pub fn index_size(&self) -> u64 {
        self.index.len().unwrap_or(0)
    }

    /// The textures it says are forgotten, each with its stamp.
    pub fn forgotten(&self) -> impl Iterator<Item = (Id, u64)> {
        self.sheets
            .iter()
            .flat_map(|s| index::items(&s.entries))
            .filter_map(|(_, item)| match item {
                Item::Forgotten { id, stamp } => Some((id, stamp)),
                Item::Record(_) => None,
            })
    }

    /// Reads what was added to the index file since the last time. The new
    /// sheets are the last ones, from the place given back on. `bytes`: memory
    /// to use again.
    pub fn grow(&mut self, seal: &dyn Seal, bytes: &mut Vec<u8>) -> io::Result<usize> {
        let had = self.sheets.len();
        let size = self.index.len()?;
        let len = size.saturating_sub(self.end).min(LONG_INDEX) as usize;
        if len == 0 || self.foreign == Some(size) {
            return Ok(had);
        }
        if bytes.len() < len {
            bytes.resize(len, 0);
        }
        let bytes = &mut bytes[..len];
        self.index.read(self.end, bytes, 4)?;
        let mut from = 0;
        if self.end == 0 {
            // (it was read; what cannot be read now is read again later)
            self.foreign = Some(size);
            if !bytes.starts_with(&index::MAGIC) {
                return Ok(had);
            }
            from = index::MAGIC.len();
        }
        // (all of it at once: growing step by step would copy it twice)
        let mut entries = Vec::with_capacity(len);
        while let Some((block, next)) = index::block(bytes, self.end, from, self.key.as_deref(), seal) {
            match block {
                Block::Run(key) => {
                    self.add(std::mem::take(&mut entries));
                    self.key = Some(key.into());
                }
                Block::Entries(range) => entries.extend(&bytes[range]),
            }
            from = next;
        }
        self.add(entries);
        // a file of ours starts with a run: without one there is nothing to go
        // on from
        if self.key.is_some() {
            self.end += from as u64;
            self.foreign = None;
        }
        Ok(had)
    }

    /// Adds a sheet to the current run.
    pub fn add(&mut self, entries: Vec<u8>) {
        let Some(key) = self.key.as_ref().filter(|_| !entries.is_empty()) else {
            return;
        };
        let mut last = 0;
        for (_, item) in index::items(&entries) {
            let stamp = match item {
                Item::Record(e) => {
                    // (what is written next starts on a page of its own)
                    let end = (e.place() + u64::from(e.len())).next_multiple_of(PAGE as u64);
                    self.data_end = self.data_end.max(end);
                    e.stamp()
                }
                Item::Forgotten { stamp, .. } => stamp,
            };
            last = last.max(stamp);
        }
        self.sheets.push(Arc::new(Sheet {
            entries,
            stamp: last,
            source: Source::Disk(self.segment.clone(), key.clone()),
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{Folder, KEY, Toy};
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    /// Counts the runs that are tried.
    struct Counting(AtomicUsize);

    impl Seal for Counting {
        fn salt(&self) -> Option<[u8; 16]> {
            Toy(KEY).salt()
        }

        fn key(&self, salt: &[u8; 16]) -> Option<Box<dyn Key>> {
            self.0.fetch_add(1, Relaxed);
            Toy(KEY).key(salt)
        }
    }

    /// The folder is looked at four times a second when textures are missing and
    /// get written, and an installation that lost its key has its whole old pack
    /// there.
    #[test]
    fn a_file_that_is_not_ours_is_read_once() {
        let folder = Folder::new("foreign");
        let path = |kind| file(folder.path(), 1, kind);
        let (run, _) = index::run(&Toy(KEY + 1), index::MAGIC.len() as u64, 0).unwrap();
        let theirs = [&index::MAGIC[..], &run].concat();
        std::fs::write(path("data"), []).unwrap();
        std::fs::write(path("index"), &theirs).unwrap();
        let (seal, mut known) = (Counting(0.into()), Known::open(folder.path(), 1, false).unwrap());
        let tried = |known: &mut Known| {
            for _ in 0..3 {
                assert_eq!(known.grow(&seal, &mut Vec::new()).unwrap(), 0);
            }
            (seal.0.swap(0, Relaxed), known.end)
        };
        assert_eq!(tried(&mut known), (1, 0));
        // their viewer goes on writing there
        std::fs::write(path("index"), [&theirs[..], &run].concat()).unwrap();
        assert_eq!(tried(&mut known), (1, 0));
        // it was emptied, and one of ours begins there: read once, then only
        // what is new
        let (run, _) = index::run(&Toy(KEY), index::MAGIC.len() as u64, 0).unwrap();
        std::fs::write(path("index"), [&index::MAGIC[..], &run].concat()).unwrap();
        assert_eq!(tried(&mut known), (1, index::BEGUN));
    }

    #[test]
    fn names_follow_each_other() {
        let (first, second) = (name_after(None, 1000, 0xf_ffff), name_after(None, 1001, 0));
        assert!(first < second);
        // a clock set back does not change the order in which segments leave
        assert!(name_after(Some(second), 500, 0) > second);
        assert_eq!(name_after(Some(second), 500, u64::MAX) >> 20, 1002);
        // nor does a file with the last name there can be start it again
        assert_eq!(name_after(Some(u64::MAX), 1000, 7) >> 20, u64::MAX >> 20);
    }
}
