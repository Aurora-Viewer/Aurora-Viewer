//! The files that the store holds, kept in memory: a search for one that is
//! not there costs no disk access.
//!
//! Each such search takes a millisecond on a Windows PC whose file system is
//! watched (0.9 ms one at a time, 5.6 ms with 22 threads at it, measured on
//! 2026-12-23: opening a file is what is slow, found or not). An arrival in a
//! new region searches several files for each of its textures before asking the
//! grid for them, and thousands of textures held every worker for two seconds
//! before the first decode.
//!
//! The list comes from each walk of the store, then follows what this viewer
//! writes. It only ever says that a file is *not* there, and only in the
//! folders whose files all come through [`super::write`] and its like, as long
//! as the walk could read them whole. A file removed since stays in the list:
//! the search then goes to the disk, as before. Another viewer writes in the
//! same store without a word: while there is one, a list is believed for ten
//! seconds only (longer when the walk itself took that long), and the store is
//! listed again when many searches had to go to the disk. What the other wrote
//! meanwhile is fetched once more, which costs less than all these searches.

use parking_lot::RwLock;
use std::hash::{BuildHasherDefault, DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{LazyLock, OnceLock};
use std::time::Instant;

type Set = std::collections::HashSet<u64, BuildHasherDefault<DefaultHasher>>;

/// The folders of [`super::DIRS`] of which every file is written by
/// `cache::publish` or `cache::write_streamed`, under its last name.
const FOLDERS: [&str; 6] = ["tex", "mesh", "mat", "anim", "sound", "settings"];

/// How long a list is believed while another viewer writes in the store, from
/// the start of its walk; twice as long as the walk of a slow disk at least,
/// whose list would be too old before it is there.
const BELIEVED_MS: u64 = 10_000;
/// Searches on the disk that are worth a walk of the store.
const WORTH_A_WALK: usize = 64;

pub(super) static NAMES: Names = Names::new();

pub(super) struct Names {
    /// The store the list is of.
    root: OnceLock<PathBuf>,
    held: RwLock<Held>,
    /// The whole store was listed since the last time that another viewer
    /// could write in it.
    listed: AtomicBool,
    /// This viewer is known to be the only one (not known at the start).
    alone: AtomicBool,
    /// Another viewer is there.
    others: AtomicBool,
    /// Until when the list is believed while there is another, in
    /// milliseconds.
    until: AtomicU64,
    /// Searches that this list, too old, sent to the disk.
    searches: AtomicUsize,
    /// A walk was asked for because of them.
    asked: AtomicBool,
}

/// Milliseconds, of a clock that begins at 1.
fn now() -> u64 {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    START.elapsed().as_millis() as u64 + 1
}

/// The folder and the name of each file, hashed: two that meet only cost a
/// search on the disk.
#[derive(Default)]
struct Held {
    files: Set,
    /// The folders of [`FOLDERS`] that the walk could not read whole: nobody knows
    /// what is not there.
    unread: [bool; FOLDERS.len()],
    /// Those written since the walk under way began, which may not see them.
    since: Vec<u64>,
    /// When the walk under way began.
    walking: Option<u64>,
}

impl Held {
    /// None of these files, all of the folder `at` of [`FOLDERS`], is there.
    fn lacks(&self, at: usize, mut files: impl Iterator<Item = u64>) -> bool {
        !self.unread[at] && !files.any(|hash| self.files.contains(&hash))
    }
}

fn hash(folder: &str, stem: &[u8], ext: &[u8]) -> u64 {
    let mut hash = DefaultHasher::new();
    (folder, stem, ext).hash(&mut hash);
    hash.finish()
}

/// Which folder of [`FOLDERS`] a file is in, and its hash.
fn hash_of(path: &Path) -> Option<(usize, u64)> {
    let folder = path.parent()?.file_name()?;
    let at = FOLDERS.iter().position(|f| folder == *f)?;
    let (stem, ext) = (path.file_stem()?, path.extension().unwrap_or_default());
    Some((at, hash(FOLDERS[at], stem.as_encoded_bytes(), ext.as_encoded_bytes())))
}

impl Names {
    pub const fn new() -> Self {
        Self {
            root: OnceLock::new(),
            held: RwLock::new(Held {
                files: Set::with_hasher(BuildHasherDefault::new()),
                unread: [false; FOLDERS.len()],
                since: Vec::new(),
                walking: None,
            }),
            listed: AtomicBool::new(false),
            alone: AtomicBool::new(false),
            others: AtomicBool::new(false),
            until: AtomicU64::new(0),
            searches: AtomicUsize::new(0),
            asked: AtomicBool::new(false),
        }
    }

    /// A walk of the store begins, whose files go to [`Names::list`].
    pub fn follow(&self, root: &Path) {
        self.follow_at(root, now());
    }

    fn follow_at(&self, root: &Path, now: u64) {
        // (a run has one store, which never moves; the tests have several)
        if self.root.get_or_init(|| root.to_owned()) != root {
            return;
        }
        let mut held = self.held.write();
        held.walking = Some(now);
        held.since.clear();
    }

    /// The files that the walk of `root` found, and the folders that it could not
    /// read whole.
    pub fn list<'a>(&self, root: &Path, files: impl Iterator<Item = &'a Path>, unread: &[&str]) {
        self.list_at(root, files, unread, now());
    }

    fn list_at<'a>(&self, root: &Path, files: impl Iterator<Item = &'a Path>, unread: &[&str], now: u64) {
        if self.root.get().is_none_or(|r| r != root) {
            return;
        }
        let mut files: Set = files.filter_map(hash_of).map(|(_, hash)| hash).collect();
        let mut held = self.held.write();
        held.unread = FOLDERS.map(|folder| unread.contains(&folder));
        files.extend(held.since.drain(..));
        // (freed out of the lock)
        let before = std::mem::replace(&mut held.files, files);
        let until = held.walking.take().map_or(0, |begun| {
            let walked = now.saturating_sub(begun);
            begun + BELIEVED_MS.max(2 * walked)
        });
        self.until.store(until, Ordering::Release);
        // (another viewer may have written behind the walk)
        self.listed.store(!self.others.load(Ordering::Relaxed), Ordering::Release);
        drop(held);
        drop(before);
        self.searches.store(0, Ordering::Relaxed);
        self.asked.store(false, Ordering::Relaxed);
    }

    /// `path` was written.
    pub fn add(&self, path: &Path) {
        if self.root.get().is_none() {
            return;
        }
        let Some((_, hash)) = hash_of(path) else { return };
        let mut held = self.held.write();
        held.files.insert(hash);
        if held.walking.is_some() {
            held.since.push(hash);
        }
    }

    /// Whether this viewer is the only one that writes in the store: said at
    /// each frame. Returns true when the store has to be listed again: the
    /// others are gone, and left files, or many searches went to the disk
    /// because of them.
    pub fn set_alone(&self, alone: bool) -> bool {
        if self.others.load(Ordering::Relaxed) == alone || self.alone.load(Ordering::Relaxed) != alone {
            // (one came or left, or this is the first frame; a walk that ends
            // now sees it, or is seen)
            let held = self.held.write();
            let left = self.others.swap(!alone, Ordering::Relaxed);
            self.alone.store(alone, Ordering::Relaxed);
            if !alone {
                self.listed.store(false, Ordering::Release);
            }
            // (a walk under way does for one that was alone all along)
            let missing = self.root.get().is_some() && !self.listed.load(Ordering::Acquire);
            return alone && missing && (left || held.walking.is_none());
        }
        !alone && self.searches.load(Ordering::Relaxed) >= WORTH_A_WALK && !self.asked.swap(true, Ordering::Relaxed)
    }

    fn knows(&self, root: &Path, now: u64) -> bool {
        if self.root.get().is_none_or(|r| r != root) {
            return false;
        }
        if self.alone.load(Ordering::Relaxed) {
            return self.listed.load(Ordering::Acquire);
        }
        let believed = now < self.until.load(Ordering::Acquire);
        if !believed {
            self.searches.fetch_add(1, Ordering::Relaxed);
        }
        believed
    }

    /// `path` is not in the store.
    pub fn absent(&self, path: &Path) -> bool {
        self.absent_at(path, now())
    }

    fn absent_at(&self, path: &Path, now: u64) -> bool {
        let Some(root) = path.parent().and_then(Path::parent) else {
            return false;
        };
        hash_of(path).is_some_and(|(at, hash)| self.knows(root, now) && self.held.read().lacks(at, std::iter::once(hash)))
    }

    /// None of the files `<stem>.<ext>` of `folder` is in the store `root`.
    pub fn lacks(&self, root: &Path, folder: &str, stem: &str, exts: &[&str]) -> bool {
        let Some(at) = FOLDERS.iter().position(|f| *f == folder) else {
            return false;
        };
        let files = exts.iter().map(|ext| hash(folder, stem.as_bytes(), ext.as_bytes()));
        self.knows(root, now()) && self.held.read().lacks(at, files)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_file_that_was_neither_found_nor_written_is_absent() {
        let names = Names::new();
        let root = Path::new("store");
        let (found, written, never) = ("tex/aa.bc7", "tex/bb.j2c", "tex/cc.part");
        let absent = |p: &str| names.absent(&root.join(p));
        assert!(!absent(never), "nothing is known yet");
        names.follow(root);
        names.add(&root.join(written));
        assert!(!absent(never), "the walk is not over");
        names.list(root, [root.join(found)].iter().map(PathBuf::as_path), &[]);
        assert!(!names.set_alone(true), "listed already");
        assert!(absent(never));
        assert!(!absent(found) && !absent(written));
        // the same file under the other separator, and the same name elsewhere
        assert!(!names.absent(&root.join("tex").join("aa.bc7")));
        assert!(absent("mesh/aa.bc7"));
        // folders whose files come by another way, and other places
        assert!(!absent("inventory/x.inv") && !absent("tex/sub/x.bc7"));
        assert!(!names.absent(Path::new("elsewhere/tex/cc.part")));
        // the same by the parts of the name
        assert!(names.lacks(root, "tex", "cc", &["bc7", "j2c", "part"]));
        assert!(!names.lacks(root, "tex", "bb", &["bc7", "j2c", "part"]));
        assert!(names.lacks(root, "tex", "bb", &["bc7", "part"]));
        assert!(!names.lacks(root, "inventory", "cc", &["inv"]));
        assert!(!names.lacks(Path::new("elsewhere"), "tex", "cc", &["bc7"]));
    }

    #[test]
    fn the_store_is_listed_again_once_the_other_viewers_are_gone() {
        let names = Names::new();
        let root = Path::new("store");
        let theirs = root.join("mesh").join("dd.mesh");
        names.follow_at(root, 5);
        assert!(!names.set_alone(true), "the walk under way does");
        names.list_at(root, std::iter::empty(), &[], 6);
        assert!(!names.set_alone(true) && names.absent(&theirs));
        assert!(!names.set_alone(false));
        assert!(!names.absent_at(&theirs, 5 + BELIEVED_MS), "they may have written it");
        assert!(names.set_alone(true), "to list again");
        assert!(!names.absent(&theirs), "until then, the disk is asked");
        names.follow(root);
        names.list(root, [theirs.clone()].iter().map(PathBuf::as_path), &[]);
        assert!(!names.absent(&theirs));
        assert!(names.absent(&root.join("mesh").join("ee.mesh")));
        assert!(!names.set_alone(true), "nothing changed");
    }

    #[test]
    fn with_another_viewer_a_list_is_believed_for_a_while_and_made_again() {
        let names = Names::new();
        let root = Path::new("store");
        let file = |n: usize| root.join("tex").join(format!("{n}.j2c"));
        assert!(!names.set_alone(false), "nothing was looked for");
        assert!(!names.absent_at(&file(0), 1), "there is no list yet");
        names.follow_at(root, 100);
        names.list_at(root, [file(7)].iter().map(PathBuf::as_path), &[], 110);
        assert!(names.absent_at(&file(0), 100 + BELIEVED_MS - 1));
        assert!(!names.absent_at(&file(7), 100));
        // too old: the disk is asked, and after many searches a walk
        let old = 100 + BELIEVED_MS;
        for n in 1..WORTH_A_WALK {
            assert!(!names.absent_at(&file(100 + n), old));
        }
        assert!(!names.set_alone(false));
        assert!(!names.absent_at(&file(0), old));
        assert!(names.set_alone(false), "worth a walk");
        assert!(!names.set_alone(false), "asked for once");
        names.follow_at(root, old + 50);
        assert!(!names.absent_at(&file(0), old + 60), "it is under way");
        names.list_at(root, [file(7), file(8)].iter().map(PathBuf::as_path), &[], old + 65);
        assert!(names.absent_at(&file(0), old + 70) && !names.absent_at(&file(8), old + 70));
        assert!(!names.set_alone(false));
        // the other is gone: what it wrote behind this walk has to be seen
        assert!(names.set_alone(true), "to list again");
        assert!(!names.absent_at(&file(0), old + 80));
        // what cannot be known is not looked for here
        assert!(!names.set_alone(false));
        for n in 0..2 * WORTH_A_WALK {
            assert!(!names.absent_at(&root.join("inventory").join(format!("{n}.inv")), 2 * old));
            assert!(!names.absent_at(&Path::new("elsewhere").join("tex").join(format!("{n}.j2c")), 2 * old));
        }
        assert!(!names.set_alone(false));
    }

    #[test]
    fn a_list_that_took_long_to_make_is_believed_as_long_again() {
        let names = Names::new();
        let root = Path::new("store");
        let file = root.join("tex").join("1.j2c");
        names.set_alone(false);
        names.follow_at(root, 100);
        let (walk, there) = (3 * BELIEVED_MS, 100 + 3 * BELIEVED_MS);
        names.list_at(root, std::iter::empty(), &[], there);
        assert!(names.absent_at(&file, there) && names.absent_at(&file, there + walk - 1));
        assert!(!names.absent_at(&file, there + walk));
    }

    #[test]
    fn a_walk_forgets_what_was_removed_and_keeps_what_was_written_meanwhile() {
        let names = Names::new();
        let root = Path::new("store");
        let file = |n: &str| root.join("sound").join(n);
        names.set_alone(true);
        names.follow(root);
        names.list(root, [file("old.ogg")].iter().map(PathBuf::as_path), &[]);
        names.add(&file("cleared.ogg"));
        names.follow(root);
        names.add(&file("new.ogg"));
        names.list(root, std::iter::empty(), &[]);
        assert!(names.absent(&file("old.ogg")) && names.absent(&file("cleared.ogg")));
        assert!(!names.absent(&file("new.ogg")));
    }

    /// (a viewer has one store, the tests have several)
    #[test]
    fn the_walk_of_another_store_changes_nothing() {
        let names = Names::new();
        let (root, other) = (Path::new("store"), Path::new("other"));
        names.set_alone(true);
        for (store, file) in [(root, "1.j2c"), (other, "2.j2c")] {
            names.follow(store);
            names.list(store, [store.join("tex").join(file)].iter().map(PathBuf::as_path), &[]);
        }
        let absent = |store: &Path, file: &str| names.absent(&store.join("tex").join(file));
        assert!(!absent(root, "1.j2c") && absent(root, "2.j2c"));
        assert!(!absent(other, "1.j2c") && !absent(other, "2.j2c"), "nothing is known of that one");
        // one that begins during a walk of the store
        names.follow(root);
        names.add(&root.join("tex").join("3.j2c"));
        names.follow(other);
        names.list(root, std::iter::empty(), &[]);
        assert!(absent(root, "1.j2c") && !absent(root, "3.j2c"), "written meanwhile");
    }

    /// A folder may let its files be read and not its list.
    #[test]
    fn nothing_is_absent_from_a_folder_that_could_not_be_read_whole() {
        let names = Names::new();
        let root = Path::new("store");
        names.set_alone(true);
        for (unread, is_known) in [(&["mesh"][..], false), (&[], true)] {
            names.follow(root);
            names.list(root, std::iter::empty(), unread);
            assert_eq!(names.absent(&root.join("mesh").join("1.mesh")), is_known);
            assert_eq!(names.lacks(root, "mesh", "1", &["mesh"]), is_known);
            assert!(names.absent(&root.join("tex").join("1.j2c")));
        }
    }
}
