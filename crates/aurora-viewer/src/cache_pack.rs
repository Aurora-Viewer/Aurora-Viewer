//! The store's packs (crate `aurora-texture-pack`): what it keeps of thousands
//! of assets, in a few large files instead of files of their own. What is in
//! them and its sizes are answered from memory; its pieces are sealed under keys
//! of the installation, like the files of the store.
//!
//! One has the textures, what each was received as and what the decoder read in
//! it (`scene/texture_pack.rs`); the other the meshes, as they were received
//! (`scene/mesh_pack.rs`). A pack that is full lets its oldest records go,
//! whatever they are. The textures of a quarter of an hour in a busy place fill
//! theirs (15 GB, December 2026): in one pack for all, they would take every
//! mesh of the other places with them.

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

static TEXTURES: Place = Place {
    folder: "pack",
    thread: "aurora-texcache",
    waiting: 128 << 20,
    pack: OnceLock::new(),
};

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
/// The meshes have a fifth of them at most, and the files (animations, sounds,
/// inventory, objects of the regions, and what earlier versions left) a tenth
/// when the packs want the rest. Whatever these two do not take goes to the
/// textures, which would fill any room. In a small store neither part is under
/// [`Shares::LEAST`], nor over a quarter: the textures have half of any store.
///
/// The meshes that an earlier version kept are in files until each is seen
/// again. They have the part of the meshes too, as long as their pack has not
/// taken it. Among the files alone they were the oldest ones, and went for new
/// textures before anyone came back to them, 2.6 GB of 4.4 for less than 3
/// that came (the store of a day, worked out in December 2026).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shares {
    /// At most, in their pack and in files.
    meshes: u64,
    /// Whatever the packs would like.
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

    /// What the files may take whatever the packs would like, with `in_pack`
    /// bytes in the pack of meshes: their part, and what those of the meshes find
    /// left of theirs.
    fn part_of(&self, files: Files, in_pack: u64) -> u64 {
        self.files + files.meshes.min(self.meshes.saturating_sub(in_pack))
    }

    /// What the textures may take.
    fn textures(&self, files: Files, in_pack: u64) -> u64 {
        let all = files.meshes.saturating_add(files.others);
        self.limit - in_pack.min(self.meshes) - all.min(self.part_of(files, in_pack))
    }

    /// What the files may take now, with `packs` bytes in the two packs.
    fn room(&self, files: Files, in_pack: u64, packs: u64) -> Room {
        Room {
            all: self.limit.saturating_sub(packs).max(self.part_of(files, in_pack)),
            meshes: self.meshes.saturating_sub(in_pack),
            others: self.files,
        }
    }
}

/// Bytes of the files of the store, those of the folders with a limit of their
/// own apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Files {
    /// Those of the meshes, which their pack does not have yet.
    pub meshes: u64,
    pub others: u64,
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

/// Opens the packs of the store `root`, which may take `limit` bytes in all.
pub(super) fn open(root: &Path, limit: u64) {
    // (the textures: what the others leave is known once the files are counted,
    // `share_out`, and none is to go for a share that was too small)
    TEXTURES.open(root, limit);
    MESHES.open(root, Shares::of(limit).meshes);
}

/// At each round of the store's thread.
pub(super) fn share_out(limit: u64, files: Files) {
    let shares = Shares::of(limit);
    if let Some(pack) = MESHES.pack() {
        pack.set_budget(shares.meshes);
    }
    if let Some(pack) = TEXTURES.pack() {
        pack.set_budget(shares.textures(files, MESHES.bytes()));
    }
}

/// What the files of the store may take. Without a pack, all of it, whatever they
/// are.
pub(super) fn room(limit: u64, files: Files) -> Room {
    if TEXTURES.pack().is_none() && MESHES.pack().is_none() {
        return Room {
            all: limit,
            meshes: 0,
            others: 0,
        };
    }
    Shares::of(limit).room(files, MESHES.bytes(), bytes())
}

/// None: it could not be opened, or this is no viewer but a test.
pub fn textures() -> Option<Arc<Pack>> {
    TEXTURES.pack().cloned()
}

/// As [`textures`].
pub fn meshes() -> Option<Arc<Pack>> {
    MESHES.pack().cloned()
}

/// Bytes that they take of the store.
pub(super) fn bytes() -> u64 {
    TEXTURES.bytes() + MESHES.bytes()
}

/// Those of what would otherwise be in the folder `dir` of the store.
pub(super) fn bytes_of(dir: &str) -> u64 {
    match dir {
        "tex" => TEXTURES.bytes(),
        "mesh" => MESHES.bytes(),
        _ => 0,
    }
}

/// Takes out what an earlier run kept of a texture (the scenarios that show it
/// being decoded, or missing), in the store that they use, Second Life's.
pub fn forget_texture(id: &uuid::Uuid) {
    use crate::scene::texture_pack;
    if let Some(pack) = TEXTURES.pack() {
        texture_pack::forget(&texture_pack::Pack::new(pack.clone(), None), id);
    }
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
    let packs: Vec<_> = [&TEXTURES, &MESHES].into_iter().filter_map(Place::pack).collect();
    if !empty(&packs, Duration::from_secs(60)) {
        log::warn!("cache: the packs are still removing their files after a minute");
        return;
    }
    let left: usize = packs.iter().map(|pack| pack.stats().left).sum();
    if left > 0 {
        log::warn!("cache: {left} files of the packs stay: another program holds them");
    }
}

/// False: they are not over with it in that time, and go on by themselves.
fn empty(packs: &[&Arc<Pack>], within: Duration) -> bool {
    packs.iter().for_each(|pack| pack.clear());
    finished(packs, within)
}

/// Waits until they have done all they had to. False as [`empty`].
fn finished(packs: &[&Arc<Pack>], within: Duration) -> bool {
    side_by_side(packs, &|pack| pack.flush(within))
}

/// Does `work` for each of them at once: one that has much to do takes nothing of
/// the time of the others. True when it is so for all.
fn side_by_side<T: Sync>(all: &[T], work: &(dyn Fn(&T) -> bool + Sync)) -> bool {
    std::thread::scope(|scope| {
        let begin = |one| std::thread::Builder::new().spawn_scoped(scope, move || work(one));
        let threads: Vec<_> = all.iter().map(begin).collect();
        // (each is waited for, whatever another one said; the system may have had no
        // thread to give for it)
        let ended = all.iter().zip(threads).map(|(one, thread)| match thread {
            Ok(thread) => thread.join().unwrap_or(false),
            Err(_) => work(one),
        });
        ended.filter(|&ended| ended).count() == all.len()
    })
}

/// At the quit: what waits is written, for `within` at most.
pub fn flush(within: Duration) {
    let places = [(&TEXTURES, "texture", "textures"), (&MESHES, "mesh", "pieces")];
    let packs: Vec<_> = places.iter().filter_map(|(place, ..)| place.pack()).collect();
    finished(&packs, within);
    for (place, what, records) in places {
        let Some(pack) = place.pack() else { continue };
        let s = pack.stats();
        log::info!(
            "{what} pack: {} {records}, {} MB, {} written, {} refused (slow disk {}, index held {}, too many at once {}, \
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    const MB: u64 = 1 << 20;
    const GB: u64 = 1 << 30;

    #[test]
    fn a_demo_has_packs_of_its_own_whatever_store_it_is_given() {
        let (key, root) = (aurora_assets::sealed::Key::from_bytes([7; 32]), Path::new("store"));
        assert!(Seal::of(&key, false).0 == key);
        assert!(Seal::of(&key, true).0 == key.for_demo());
        for (place, folder) in [(&TEXTURES, "pack"), (&MESHES, "pack-mesh")] {
            assert_eq!(place.path(root, false), root.join(folder));
            assert_eq!(place.path(root, true), root.join(format!("{folder}-demo")));
        }
    }

    fn in_files(meshes: u64, others: u64) -> Files {
        Files {
            meshes: meshes * GB,
            others: others * GB,
        }
    }

    /// No mesh is in a file: a store that this version made.
    #[test]
    fn the_textures_have_what_the_others_leave() {
        let shares = Shares::of(20 * GB);
        assert_eq!((shares.meshes, shares.files), (4 * GB, 2 * GB));
        // (an empty store, one in use, two with many files, one full, and one
        // that an earlier version had filled)
        for (meshes, others, textures) in [(0, 0, 20), (1, 1, 18), (1, 9, 17), (4, 2, 14), (5, 17, 14)] {
            assert_eq!(shares.textures(in_files(0, others), meshes * GB), textures * GB);
        }
        // the files give way to the packs, down to their own part
        for (packs, files) in [(0, 20), (12, 8), (18, 2), (20, 2), (21, 2)] {
            assert_eq!(shares.room(in_files(0, 9), 4 * GB, packs * GB).all, files * GB);
        }
    }

    /// With the pack of textures full, for the meshes in their pack, the meshes
    /// in files and the other files: what the textures take, and what is to go of
    /// the files.
    fn full(limit: u64, in_pack: u64, meshes: u64, others: u64) -> (u64, u64) {
        let (shares, files) = (Shares::of(limit * GB), in_files(meshes, others));
        let textures = shares.textures(files, in_pack * GB);
        let room = shares.room(files, in_pack * GB, textures + in_pack * GB);
        (textures / GB, (meshes + others).saturating_sub(room.all / GB))
    }

    #[test]
    fn the_files_of_an_earlier_version_have_the_part_that_no_pack_has_taken() {
        // nothing in the pack yet: every mesh stays, then as many as have a part
        assert_eq!(full(20, 0, 3, 1), (16, 0));
        assert_eq!(full(20, 0, 4, 2), (14, 0));
        assert_eq!(full(20, 0, 5, 2), (14, 1));
        // all of its store in files, most of them textures: these make room
        assert_eq!(full(20, 0, 4, 16), (14, 14));
        let room = Shares::of(20 * GB).room(in_files(4, 16), 0, 14 * GB);
        assert_eq!((room.meshes, room.others), (4 * GB, 2 * GB));
    }

    #[test]
    fn a_pack_of_meshes_that_is_half_full_leaves_the_other_half_to_the_files() {
        assert_eq!(full(20, 2, 2, 1), (15, 0));
        assert_eq!(full(20, 2, 4, 1), (14, 1));
        // the last ones have no more than any file
        assert_eq!(full(20, 4, 1, 1), (14, 0));
        assert_eq!(full(20, 4, 1, 2), (14, 1));
    }

    #[test]
    fn meshes_that_go_from_their_files_to_the_pack_change_nothing_for_the_textures() {
        for moved in 0..=4 {
            assert_eq!(full(20, moved, 4 - moved, 1), (15, 0), "{moved} GB are in the pack");
        }
    }

    #[test]
    fn a_smaller_store_has_smaller_parts_at_once() {
        // a fifth and a tenth of 10 GB; the packs were made for 20
        assert_eq!(full(10, 0, 3, 1), (7, 1));
        let (shares, files) = (Shares::of(10 * GB), in_files(3, 1));
        assert_eq!(shares.textures(files, 4 * GB), 7 * GB);
        let room = Room {
            all: GB,
            meshes: 0,
            others: GB,
        };
        assert_eq!(shares.room(files, 4 * GB, 18 * GB), room);
    }

    /// (No test opens the packs of the store.)
    #[test]
    fn without_a_pack_the_files_have_the_whole_store_whatever_they_are() {
        let room = Room {
            all: 20 * GB,
            meshes: 0,
            others: 0,
        };
        assert_eq!(super::room(20 * GB, in_files(4, 17)), room);
    }

    /// "Clear cache" is over once the files of the packs have left the disk too.
    #[test]
    fn what_is_emptied_has_no_file_left() {
        let folder = std::env::temp_dir().join(format!("aurora-pack-emptied-{}", uuid::Uuid::new_v4()));
        let key = aurora_assets::sealed::Key::from_bytes([7; 32]);
        let minute = Duration::from_secs(60);
        let [one, other] = ["one", "other"].map(|name| {
            let options = Options {
                direct: Some(false),
                ..Options::default()
            };
            let pack = Pack::open(&folder.join(name), Arc::new(Seal::of(&key, false)), &options).unwrap();
            assert!(pack.wait(minute));
            Arc::new(pack)
        });
        let files = || ["one", "other"].map(|name| std::fs::read_dir(folder.join(name)).unwrap().count());
        let before = files();
        let new = aurora_texture_pack::New {
            id: [1; 16],
            kind: 1,
            grade: 0,
            meta: &[],
            sizes: &[5],
        };
        let fill = || {
            for pack in [&one, &other] {
                assert!(pack.put(&new, vec![1; 5]) && pack.flush(minute));
            }
            assert!(files().iter().zip(before).all(|(now, before)| *now > before));
        };
        fill();
        assert!(empty(&[&one, &other], minute));
        assert_eq!(files(), before);
        // (their threads may be quick: not every time)
        let is_late = || {
            fill();
            !empty(&[&one, &other], Duration::ZERO)
        };
        assert!((0..100).any(|_| is_late()), "it says that it is not over");
        assert!([&one, &other].iter().all(|pack| pack.flush(minute)));
        drop((one, other));
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// At the quit a pack that has much to write takes nothing of the time of the
    /// other. Here each one ends only once the other has begun.
    #[test]
    fn what_one_has_to_do_takes_nothing_of_the_time_of_the_others() {
        let begun = [(); 2].map(|()| AtomicBool::new(false));
        let meet = |&one: &usize| {
            begun[one].store(true, Ordering::Relaxed);
            let begin = std::time::Instant::now();
            while !begun[1 - one].load(Ordering::Relaxed) && begin.elapsed() < Duration::from_secs(60) {
                std::thread::sleep(Duration::from_millis(1));
            }
            begun[1 - one].load(Ordering::Relaxed)
        };
        assert!(side_by_side(&[0, 1], &meet));
        // one that has not ended is told, and the others are waited for
        for (ended, all) in [([true, true], true), ([false, true], false), ([true, false], false)] {
            let count = AtomicU64::new(0);
            let work = |&ended: &bool| {
                count.fetch_add(1, Ordering::Relaxed);
                ended
            };
            assert_eq!((side_by_side(&ended, &work), count.into_inner()), (all, 2));
        }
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
        let some = [0, 90 * MB, 3 * GB, u64::MAX];
        for limit in (0..200).map(|n| n * 97 * MB + 3) {
            let shares = Shares::of(limit);
            // (the pack of meshes keeps to its part)
            for in_pack in some.map(|bytes| bytes.min(shares.meshes)) {
                for (meshes, others) in some.into_iter().flat_map(|meshes| some.map(|others| (meshes, others))) {
                    let files = Files { meshes, others };
                    let textures = shares.textures(files, in_pack);
                    assert!(textures >= limit / 2);
                    let room = shares.room(files, in_pack, textures + in_pack);
                    let left = room.all.min(meshes.saturating_add(others));
                    assert!(textures + in_pack + left <= limit, "{limit}: {in_pack} in the pack, {files:?}");
                    // what neither kind has to give fits in the room of all
                    assert!(meshes.min(room.meshes) + others.min(room.others) <= room.all);
                }
            }
        }
    }
}
