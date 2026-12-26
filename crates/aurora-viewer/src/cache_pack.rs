//! The store's pack of meshes (crate `aurora-texture-pack`): thousands of assets
//! in a few large files instead of files of their own. What is in it and its
//! sizes are answered from memory; its pieces are sealed under keys of the
//! installation, like the files of the store.
//!
//! It has the meshes as they were received, with what the viewer made of them
//! (`scene/mesh_pack.rs`). A pack that is full lets its oldest records go. It has a
//! part of the store and no more; the files of the other assets share the rest.

use aurora_assets::sealed::PackKey;
use aurora_texture_pack::{Options, Pack};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// A pack of the store.
struct Place {
    /// Its folder in the store, which the walks of the store do not see
    /// ([`Place::path`]).
    folder: &'static str,
    /// The name of its thread.
    thread: &'static str,
    /// Bytes that may wait for the disk, on a PC with little memory
    /// ([`waiting`]).
    waiting: usize,
    pack: OnceLock<Option<Arc<Pack>>>,
}

static MESHES: Place = Place {
    folder: "pack-mesh",
    thread: "aurora-meshpack",
    waiting: 64 << 20,
    pack: OnceLock::new(),
};

/// Bytes that may wait for the disk in a pack, on a PC with `memory` bytes of it:
/// `least`, or more than any arrival has needed. With every processor taken by
/// others, a pack's thread took five seconds to open the two files of a new
/// segment, once ten, and 160 MB came meanwhile (December 2026).
fn waiting(least: usize, memory: Option<u64>) -> usize {
    // (a PC of 16 GB says a little less)
    if memory.is_some_and(|total| total >= 15 << 30) {
        256 << 20
    } else {
        least
    }
}

impl Place {
    /// Its folder in the store `root`. The demo has one of its own: the packs of the
    /// real sessions stay as they are when it is given their store
    /// (`AURORA_DEMO_STORE`).
    fn path(&self, root: &Path, demo: bool) -> PathBuf {
        if demo {
            root.join(format!("{}-demo", self.folder))
        } else {
            root.join(self.folder)
        }
    }

    /// Some milliseconds of another thread's work.
    fn open(&self, root: &Path, budget: u64) {
        self.pack.get_or_init(|| {
            let memory = crate::sys_probe::system_memory().map(|m| m.total);
            let options = Options {
                budget,
                waiting: waiting(self.waiting, memory),
                name: self.thread,
                started: Some(crate::scene::jobs::background_pool_thread),
                ..Options::default()
            };
            let demo = super::demo();
            Pack::open(&self.path(root, demo), Arc::new(Seal::of(super::key(), demo)), &options)
                .inspect_err(|e| log::warn!("cache: the folder {} not opened: {e}", self.folder))
                .map(Arc::new)
                .ok()
        });
    }

    fn pack(&self) -> Option<&Arc<Pack>> {
        self.pack.get()?.as_ref()
    }

    /// Bytes that it takes of the store.
    fn bytes(&self) -> u64 {
        self.pack().map_or(0, |pack| pack.bytes())
    }
}

/// The keys of the packs, all made from this one.
struct Seal(aurora_assets::sealed::Key);

impl Seal {
    /// A demo reads nothing of what the real sessions keep, wherever their files are
    /// copied: a published build serves the user's cache to nothing.
    fn of(installation: &aurora_assets::sealed::Key, demo: bool) -> Seal {
        Seal(if demo { installation.for_demo() } else { installation.clone() })
    }
}

impl aurora_texture_pack::Seal for Seal {
    fn salt(&self) -> Option<[u8; 16]> {
        aurora_assets::sealed::Key::pack_salt()
    }

    fn key(&self, salt: &[u8; 16]) -> Option<Box<dyn aurora_texture_pack::Key>> {
        Some(Box::new(Key(self.0.pack(salt)?)))
    }
}

struct Key(PackKey);

impl aurora_texture_pack::Key for Key {
    fn seal(&self, nonce: [u8; 12], bound: &[u8], data: &mut [u8]) -> Option<[u8; 16]> {
        self.0.seal(nonce, bound, data)
    }

    fn open(&self, nonce: [u8; 12], bound: &[u8], data: &mut [u8], tag: &[u8; 16]) -> bool {
        self.0.open(nonce, bound, data, tag)
    }
}

/// How the bytes that the store may take are shared out, its folders with a
/// limit of their own apart.
///
/// The meshes have a fifth of them at most, and the files of the other assets
/// whatever their pack does not take. The meshes that an earlier version kept are
/// in files until each is seen again: they have what their pack has not taken of
/// this fifth. Among the other files alone they were the oldest ones, and went for
/// new textures before anyone came back to them, 2.6 GB of 4.4 for less than 3 that
/// came (the store of a day, worked out in December 2026). Those others keep a
/// tenth in their turn. In a small store neither part is under [`Shares::LEAST`],
/// nor over a quarter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shares {
    /// At most, in their pack and in files.
    meshes: u64,
    /// Whatever the meshes would like.
    files: u64,
    limit: u64,
}

impl Shares {
    /// Some eight segments of a pack, and the inventory and the objects of many
    /// regions.
    const LEAST: u64 = 128 << 20;

    fn of(limit: u64) -> Shares {
        let part = |one_in: u64| (limit / one_in).max(Self::LEAST).min(limit / 4);
        Shares {
            meshes: part(5),
            files: part(10),
            limit,
        }
    }

    /// What the files may take, with `in_pack` bytes in the pack of meshes. (It has
    /// more than its part for a moment, once the store was made smaller.)
    fn room(&self, in_pack: u64) -> Room {
        let in_pack = in_pack.min(self.meshes);
        Room {
            all: self.limit - in_pack,
            meshes: self.meshes - in_pack,
            others: self.files,
        }
    }
}

/// What the files may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Room {
    /// All of them. Over it some go, the least recently used first...
    pub all: u64,
    /// ... but no mesh while the meshes have no more than this, and none of the
    /// others while these have no more than that.
    pub meshes: u64,
    pub others: u64,
}

/// Opens the pack of the store `root`, which may take `limit` bytes in all.
pub(super) fn open(root: &Path, limit: u64) {
    MESHES.open(root, Shares::of(limit).meshes);
}

/// At each round of the store's thread.
pub(super) fn share_out(limit: u64) {
    if let Some(pack) = MESHES.pack() {
        pack.set_budget(Shares::of(limit).meshes);
    }
}

/// What the files of the store may take. Without a pack, all of it, whatever they
/// are.
pub(super) fn room(limit: u64) -> Room {
    if MESHES.pack().is_none() {
        return Room {
            all: limit,
            meshes: 0,
            others: 0,
        };
    }
    Shares::of(limit).room(MESHES.bytes())
}

/// None: it could not be opened, or this is no viewer but a test.
pub fn meshes() -> Option<Arc<Pack>> {
    MESHES.pack().cloned()
}

/// Bytes that it takes of the store.
pub(super) fn bytes() -> u64 {
    MESHES.bytes()
}

/// Those of what would otherwise be in the folder `dir` of the store.
pub(super) fn bytes_of(dir: &str) -> u64 {
    if dir == "mesh" { MESHES.bytes() } else { 0 }
}

/// Bytes of the files of meshes that their pack has removed since this was last asked:
/// it has them itself. (Counted in both, they would take room from the others until
/// the next walk.)
pub(super) fn moved() -> u64 {
    static SAID: AtomicU64 = AtomicU64::new(0);
    more_than(&SAID, MESHES.pack().map_or(0, |pack| pack.stats().freed))
}

/// What a count that only grows has more than it had when this was last asked.
fn more_than(said: &AtomicU64, count: u64) -> u64 {
    count.saturating_sub(said.swap(count, Ordering::Relaxed))
}

/// Removes all that is there, and waits until its files are gone: a minute at most.
pub(super) fn clear() {
    if let Some(pack) = MESHES.pack() {
        empty(pack);
    }
}

fn empty(pack: &Pack) {
    pack.clear();
    pack.flush(Duration::from_secs(60));
}

/// At the quit: what waits is written, for `within` at most.
pub fn flush(within: Duration) {
    let Some(pack) = MESHES.pack() else { return };
    pack.flush(within);
    let s = pack.stats();
    log::info!(
        "mesh pack: {} pieces, {} MB, {} written, {} refused (slow disk {}, index held {}, too many at once {}, \
         after a failed write {}), {} lost with a write, {} damaged, {} reads given up, {} files left to remove",
        s.textures,
        s.bytes >> 20,
        s.written,
        s.refused,
        s.slow,
        s.held,
        s.crowded,
        s.failing,
        s.lost,
        s.damaged,
        s.late,
        s.replaced
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;
    const GB: u64 = 1 << 30;

    #[test]
    fn a_demo_has_packs_of_its_own_whatever_store_it_is_given() {
        let (key, root) = (aurora_assets::sealed::Key::from_bytes([7; 32]), Path::new("store"));
        assert!(Seal::of(&key, false).0 == key);
        assert!(Seal::of(&key, true).0 == key.for_demo());
        assert_eq!(MESHES.path(root, false), root.join("pack-mesh"));
        assert_eq!(MESHES.path(root, true), root.join("pack-mesh-demo"));
    }

    #[test]
    fn the_files_have_what_the_pack_of_meshes_leaves() {
        let room = |in_pack: u64| {
            let room = Shares::of(20 * GB).room(in_pack * GB);
            (room.all / GB, room.meshes / GB, room.others / GB)
        };
        // (an empty pack, one in use, one that is full)
        assert_eq!([0, 1, 4].map(room), [(20, 4, 2), (19, 3, 2), (16, 0, 2)]);
    }

    #[test]
    fn a_smaller_store_has_smaller_parts_at_once() {
        // a fifth and a tenth of 10 GB; the pack was made for 20
        let room = Room {
            all: 8 * GB,
            meshes: 0,
            others: GB,
        };
        assert_eq!(Shares::of(10 * GB).room(4 * GB), room);
    }

    /// (No test opens the pack of the store.)
    #[test]
    fn without_a_pack_the_files_have_the_whole_store_whatever_they_are() {
        let room = Room {
            all: 20 * GB,
            meshes: 0,
            others: 0,
        };
        assert_eq!(super::room(20 * GB), room);
    }

    /// "Clear cache" is over once the files of the pack have left the disk too.
    #[test]
    fn what_is_emptied_has_no_file_left() {
        let folder = std::env::temp_dir().join(format!("aurora-pack-emptied-{}", uuid::Uuid::new_v4()));
        let key = aurora_assets::sealed::Key::from_bytes([7; 32]);
        let minute = Duration::from_secs(60);
        let options = Options {
            direct: Some(false),
            ..Options::default()
        };
        let pack = Pack::open(&folder, Arc::new(Seal::of(&key, false)), &options).unwrap();
        assert!(pack.wait(minute));
        let files = || std::fs::read_dir(&folder).unwrap().count();
        let before = files();
        let new = aurora_texture_pack::New {
            id: [1; 16],
            kind: 1,
            grade: 0,
            meta: &[],
            sizes: &[5],
        };
        assert!(pack.put(&new, vec![1; 5]) && pack.flush(minute) && files() > before);
        empty(&pack);
        assert_eq!(files(), before);
        drop(pack);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn what_a_count_has_more_is_said_once() {
        let said = AtomicU64::new(0);
        assert_eq!([0, 5, 5, 8].map(|count| more_than(&said, count)), [0, 5, 0, 3]);
    }

    #[test]
    fn a_small_store_keeps_a_part_for_each() {
        for (limit, meshes, files) in [(512, 128, 128), (1024, 204, 128), (4096, 819, 409)] {
            let shares = Shares::of(limit * MB);
            assert_eq!((shares.meshes / MB, shares.files / MB), (meshes, files), "{limit}");
        }
    }

    #[test]
    fn more_may_wait_for_the_disk_on_a_pc_that_has_the_memory() {
        assert_eq!([None, Some(8 * GB)].map(|memory| waiting(64 << 20, memory)), [64 << 20; 2]);
        // (one of 16 GB says a little less)
        let much = [16 * GB - 300 * MB, 64 * GB];
        assert_eq!(much.map(|memory| waiting(64 << 20, Some(memory))), [256 << 20; 2]);
    }

    #[test]
    fn no_store_is_shared_out_twice_over() {
        for limit in (0..200).map(|n| n * 97 * MB + 3) {
            let shares = Shares::of(limit);
            for in_pack in [0, 90 * MB, 3 * GB, u64::MAX] {
                let room = shares.room(in_pack);
                assert!(room.all + in_pack.min(shares.meshes) <= limit, "{limit}: {in_pack} in the pack");
                // what neither kind has to give fits in the room of all
                assert!(room.meshes + room.others <= room.all, "{limit}: {in_pack} in the pack");
            }
        }
    }
}
