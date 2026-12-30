//! Files that are cut, changed, of another time or of another installation, and
//! a disk that is full: what comes back is right or missing, and the pack goes
//! on.

use super::*;
use crate::disk::{Disk, Way, full};
use crate::index;
use crate::pages::{PAGE, Pages};
use std::io::Write;

/// The files of a folder and their bytes, the index of a segment first.
type Files = Vec<(PathBuf, Vec<u8>)>;

fn files(folder: &Path) -> Files {
    let paths = std::fs::read_dir(folder).unwrap().map(|file| file.unwrap().path());
    let mut all: Files = paths.map(|path| (path.clone(), std::fs::read(path).unwrap())).collect();
    all.sort_by_key(|(path, _)| !is_index(path));
    all
}

fn restore(folder: &Path, files: &[(PathBuf, Vec<u8>)]) {
    for file in std::fs::read_dir(folder).unwrap() {
        std::fs::remove_file(file.unwrap().path()).unwrap();
    }
    for (path, bytes) in files {
        std::fs::write(path, bytes).unwrap();
    }
}

fn is_index(path: &Path) -> bool {
    path.extension().unwrap() == "index"
}

/// Writes a few textures in three runs, and gives them.
fn three_runs(folder: &Path) -> Vec<Texture> {
    let sizes: [&[u32]; 5] = [&[300, 5000], &[16, 1000, 70_000], &[], &[9000], &[64, 64]];
    let textures: Vec<Texture> = sizes.iter().zip(20..).map(|(sizes, n)| Texture::new(n, 1, sizes)).collect();
    for some in textures.chunks(2) {
        let mut b = Bench::open(folder, &options());
        for t in some {
            assert!(t.put(&b.pack));
        }
        b.work();
    }
    assert_eq!(
        segment::names(folder).unwrap().len(),
        1,
        "a run goes on in the segment of the one before"
    );
    textures
}

/// Opens what is left in `folder`, wants every texture right or missing, then
/// wants the pack to work on. Gives how many were there.
fn still_sound(folder: &Path, textures: &[Texture]) -> usize {
    let mut b = Bench::open(folder, &options());
    let there = textures.iter().filter(|t| b.has(t)).count();
    // what was found damaged is gone, and all of them can be written again
    for t in textures {
        let had = b.find(t).is_some();
        assert_eq!(t.put(&b.pack), !had);
    }
    b.work();
    for t in textures {
        assert!(b.has(t));
    }
    drop(b);
    let b = Bench::open(folder, &options());
    for t in textures {
        assert!(b.has(t), "{:?} did not stay", t.sizes);
    }
    there
}

/// Where the blocks of an index file start, and its end.
fn blocks(index: &[u8]) -> Vec<usize> {
    let mut all = vec![index::MAGIC.len()];
    while let Some(head) = index[all[all.len() - 1]..].first_chunk::<8>() {
        let body = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
        all.push(all[all.len() - 1] + 24 + body as usize);
    }
    all
}

/// A viewer killed while it writes, or the power gone: the files end anywhere.
fn cut(name: &str, places: impl Fn(&Path, &[u8]) -> Vec<usize>) {
    let folder = Folder::new(name);
    let textures = three_runs(folder.path());
    let whole = files(folder.path());
    let mut seen = [0; 6];
    for (i, (path, bytes)) in whole.iter().enumerate() {
        for place in places(path, bytes) {
            let mut cut = whole.clone();
            cut[i].1.truncate(place);
            restore(folder.path(), &cut);
            seen[still_sound(folder.path(), &textures)] += 1;
        }
    }
    let cases = seen.iter().filter(|&&times| times > 0).count();
    assert!(cases >= 4, "{seen:?}: the cuts did not meet every case");
}

#[test]
fn files_cut_where_something_ends_or_starts() {
    cut("cut", |path, bytes| {
        let mut places: Vec<usize> = if is_index(path) {
            let borders = blocks(bytes).into_iter().flat_map(|at| [at - 1, at, at + 1]);
            borders.chain((0..bytes.len()).step_by(331)).collect()
        } else {
            (0..bytes.len())
                .step_by(7 * PAGE)
                .flat_map(|at| [at, at + 1, at + PAGE - 1])
                .collect()
        };
        places.retain(|&place| place <= bytes.len());
        places
    });
}

#[test]
#[ignore = "every byte of the index and every page of the data: some minutes"]
fn files_cut_anywhere() {
    cut("cut-anywhere", |path, bytes| {
        let step = if is_index(path) { 1 } else { PAGE };
        let around = |at: usize| [at.saturating_sub(1), at, at + 1];
        let mut places: Vec<usize> = (0..=bytes.len()).step_by(step).flat_map(around).collect();
        places.sort_unstable();
        places.dedup();
        places.retain(|&place| place <= bytes.len());
        places
    });
}

/// Bits that turn, pages that come back as zeros, bytes of another place.
fn change(name: &str, places: usize) {
    let folder = Folder::new(name);
    let textures = three_runs(folder.path());
    let whole = files(folder.path());
    let mut rng = Rng(77);
    for (i, (_, bytes)) in whole.iter().enumerate() {
        for at in (0..bytes.len()).step_by(bytes.len().div_ceil(places)) {
            let mut changed = whole.clone();
            let bytes = &mut changed[i].1;
            let left = bytes.len() - at;
            match rng.below(3) {
                0 => bytes[at] ^= 1 << rng.below(8),
                1 => bytes[at..][..left.min(1 + rng.below(6000))].fill(0),
                _ => {
                    let from = rng.below(bytes.len());
                    let len = (1 + rng.below(300)).min(left).min(bytes.len() - from);
                    bytes.copy_within(from..from + len, at);
                }
            }
            restore(folder.path(), &changed);
            still_sound(folder.path(), &textures);
        }
    }
}

#[test]
fn files_changed_here_and_there() {
    change("changed", 16);
}

#[test]
#[ignore = "a thousand places: half a minute"]
fn files_changed_anywhere() {
    change("changed-anywhere", 500);
}

#[test]
fn files_of_another_time_or_another_segment() {
    let folder = Folder::new("time");
    let textures = three_runs(folder.path());
    let old = files(folder.path());
    let more: Vec<Texture> = (40..44).map(|n| Texture::new(n, 1, &[500, 30_000])).collect();
    let write_more = |folder: &Path| {
        let mut b = Bench::open(folder, &options());
        for t in &more {
            t.put(&b.pack);
        }
        b.work();
        drop(b);
        files(folder)
    };
    let new = write_more(folder.path());
    let elsewhere = Folder::new("time-elsewhere");
    let other = write_more(elsewhere.path());
    let all = [&textures[..], &more].concat();
    let sound_with = |files: &[(PathBuf, Vec<u8>)]| {
        restore(folder.path(), files);
        still_sound(folder.path(), &all)
    };
    let [(old_index, old_data), (new_index, new_data)] = [&old, &new].map(|f| (f[0].clone(), f[1].clone()));
    assert_eq!(sound_with(&[old_index, new_data.clone()]), textures.len());
    assert_eq!(sound_with(&[new_index.clone(), old_data]), textures.len());
    sound_with(&[new_index.clone(), (new_data.0.clone(), other[1].1.clone())]);
    assert_eq!(sound_with(&[new_index]), 0);
    assert_eq!(sound_with(&[new_data]), 0);
}

/// The key of the installation is lost, or the folder is that of another one.
#[test]
fn files_of_another_key_are_nobodys_and_left_alone() {
    let folder = Folder::new("key");
    let textures = three_runs(folder.path());
    let theirs = files(folder.path());
    let mut b = Bench::with_key(folder.path(), &options(), KEY + 1);
    assert_eq!(b.pack.stats().textures, 0);
    textures[0].put(&b.pack);
    b.work();
    assert!(b.has(&textures[0]));
    b.look();
    drop(b);
    for file in theirs {
        assert!(files(folder.path()).contains(&file), "not written over");
    }
    assert_eq!(still_sound(folder.path(), &textures), textures.len());
}

/// The disk takes so many bytes and no more. `rooms`: how many, from where each
/// write ends when there is room for all.
fn fill(name: &str, rooms: impl Fn(Vec<usize>) -> Vec<usize>) {
    let folder = Folder::new(name);
    let sizes: [&[u32]; 4] = [&[300, 5000], &[16, 9000], &[], &[64, 64]];
    let textures: Vec<Texture> = sizes.iter().zip(60..).map(|(sizes, n)| Texture::new(n, 1, sizes)).collect();
    let later = Texture::new(70, 1, &[100, 100_000]);
    let write = |room: Option<usize>| {
        restore(folder.path(), &[]);
        let mut b = Bench::open(folder.path(), &options());
        full::after(room);
        for t in &textures {
            t.put(&b.pack);
            b.work();
        }
        b
    };
    drop(write(None));
    let ends = full::ends();
    let all = ends[ends.len() - 1];
    for room in rooms(ends) {
        let mut b = write(Some(room));
        full::after(None);
        let there = textures.iter().filter(|t| b.has(t)).count();
        assert_eq!(there == textures.len(), room >= all, "room for {room} of {all}");
        // nothing is taken for a while after a failure; then the pack goes on,
        // under another key
        assert_eq!(later.put(&b.pack), room >= all);
        b.pack.leave_alone(Duration::ZERO);
        later.put(&b.pack);
        b.work();
        assert!(b.has(&later));
        drop(b);
        assert!(Bench::open(folder.path(), &options()).has(&later));
        still_sound(folder.path(), &textures);
    }
}

#[test]
fn a_disk_full_where_a_write_ends_or_starts() {
    fill("full", |ends| ends.into_iter().flat_map(|end| [end - 1, end, end + 1]).collect());
}

#[test]
#[ignore = "every byte of the small files: some minutes"]
fn a_disk_full_at_any_byte() {
    fill("full-anywhere", |ends| {
        (0..1500).chain((1500..ends[ends.len() - 1]).step_by(97)).collect()
    });
}

/// As long as the disk is full, a viewer tries again now and then: this must
/// not leave a trail of empty files.
#[test]
fn a_full_disk_leaves_no_empty_files() {
    let folder = Folder::new("empty");
    let mut b = Bench::open(folder.path(), &options());
    for room in (0..80).step_by(3) {
        full::after(Some(room));
        Texture::new(room as u64, 1, &[100, 5000]).put(&b.pack);
        b.work();
        b.pack.leave_alone(Duration::ZERO);
    }
    full::after(None);
    let t = Texture::new(1000, 1, &[100, 5000]);
    t.put(&b.pack);
    b.work();
    assert!(b.has(&t));
    let size = |name: u64| std::fs::metadata(segment::file(folder.path(), name, "index")).unwrap().len();
    let left: Vec<u64> = segments(&folder).into_iter().map(size).collect();
    assert!(left.len() <= 12 && left.iter().all(|&size| size >= index::BEGUN), "{left:?}");
}

/// A disk that refuses is left alone for a while: the other records that wait
/// are given up without a try.
#[test]
fn a_full_disk_is_left_alone() {
    let folder = Folder::new("left-alone");
    let mut b = Bench::open(folder.path(), &options());
    for n in 0..20 {
        Texture::new(n, 1, &[62_000]).put(&b.pack);
    }
    full::after(Some(0));
    b.work();
    assert_eq!((full::ends().len(), b.pack.stats().waiting), (1, 0));
}

/// Records can be made again, but nobody else says what was forgotten.
#[test]
fn what_is_forgotten_while_the_disk_is_full_is_said_later() {
    let folder = Folder::new("full-forgotten");
    let [t, kept] = [1, 2].map(|n| Texture::new(n, 1, &[100, 5000]));
    let mut b = Bench::open(folder.path(), &options());
    for t in [&t, &kept] {
        t.put(&b.pack);
    }
    b.work();
    full::after(Some(0));
    b.forget(&t);
    b.work();
    b.work();
    full::after(None);
    assert!(b.find(&t).is_none() && Bench::open(folder.path(), &options()).has(&t));
    b.pack.leave_alone(Duration::ZERO);
    b.work();
    drop(b);
    let b = Bench::open(folder.path(), &options());
    assert!(b.find(&t).is_none() && b.has(&kept));
}

/// A program that saves or scans the disk holds a file for a moment when the
/// pack is opened: this is not what a crash leaves nor somebody else's, nothing
/// is removed, and the textures are there again afterwards.
#[cfg(windows)]
#[test]
fn a_segment_that_is_held_for_a_moment_stays() {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_DELETE: u32 = 4;
    const FILE_SHARE_ALL: u32 = 7;
    let folder = Folder::new("held");
    let t = Texture::new(1, 1, &[100, 5000]);
    let mut b = Bench::open(folder.path(), &options());
    t.put(&b.pack);
    b.work();
    drop(b);
    let name = segments(&folder)[0];
    // refused to whoever opens it, then to whoever reads it
    for (kind, share) in [("data", FILE_SHARE_DELETE), ("index", FILE_SHARE_ALL)] {
        let mut way = std::fs::OpenOptions::new();
        way.read(true).share_mode(share);
        let held = way.open(segment::file(folder.path(), name, kind)).unwrap();
        held.lock().unwrap();
        let mut b = Bench::open(folder.path(), &options());
        assert!(b.find(&t).is_none());
        drop(held);
        b.look();
        assert!(b.has(&t), "{kind}");
    }
}

/// What a crash left at the end of an index is cut away by the next run, not
/// only written over: a run that lay there is never met again.
#[test]
fn the_end_that_a_crash_left_is_cut() {
    let folder = Folder::new("torn");
    three_runs(folder.path());
    let mut torn = files(folder.path());
    torn[0].1.extend([7; 5000]);
    restore(folder.path(), &torn);
    let mut b = Bench::open(folder.path(), &options());
    Texture::new(50, 1, &[9]).put(&b.pack);
    b.work();
    let index = &files(folder.path())[0].1;
    assert_eq!(blocks(index).pop(), Some(index.len()));
}

/// What another viewer added to an index cannot be read: the writer goes on
/// elsewhere.
#[test]
fn an_index_that_cannot_be_read_stops_nobody() {
    let folder = Folder::new("unreadable");
    let [first, theirs, mine] = [1, 2, 3].map(|n| Texture::new(n, 1, &[100, 5000]));
    let mut b = Bench::open(folder.path(), &options());
    first.put(&b.pack);
    b.work();
    drop(b);
    let [mut a, mut b] = [(); 2].map(|_| Bench::open(folder.path(), &options()));
    theirs.put(&a.pack);
    a.work();
    drop(a);
    let index = segment::file(folder.path(), segments(&folder)[0], "index");
    let locked = std::fs::File::open(index).unwrap();
    locked.lock().unwrap();
    mine.put(&b.pack);
    b.work();
    // (on the other systems this holds back a writer, not a reader)
    assert!(b.has(&mine) && (!cfg!(windows) || b.find(&theirs).is_none()));
    drop(locked);
    b.look();
    assert!(b.has(&first) && b.has(&theirs));
}

/// Somebody removes the folder while a viewer runs: what was there is gone, and
/// it goes on writing.
#[test]
fn the_folder_is_removed_by_hand() {
    let folder = Folder::new("removed");
    let mut b = Bench::open(folder.path(), &options());
    let [old, new] = [1, 2].map(|n| Texture::new(n, 1, &[100, 5000]));
    old.put(&b.pack);
    b.work();
    let held = b.find(&old).unwrap();
    std::fs::remove_dir_all(folder.path()).unwrap();
    b.look();
    assert!(b.find(&old).is_none() && b.pack.stats().textures == 0);
    // what is in hand can still be read, or is said to be lost: never anything
    // else
    old.check(Some(held));
    // (the first write may still go to the files that were removed)
    for _ in 0..2 {
        new.put(&b.pack);
        b.work();
        b.pack.leave_alone(Duration::ZERO);
    }
    assert!(b.has(&new));
    drop(b);
    assert!(Bench::open(folder.path(), &options()).has(&new));
}

/// A worker reads an old record after a finer one was given, and finds it
/// damaged: the finer one, which still waits, is written all the same.
#[test]
fn a_damaged_record_takes_no_finer_one_with_it() {
    let folder = Folder::new("finer");
    let [old, finer] = [1, 2].map(|grade| Texture::new(1, grade, &[100, 5000]));
    let mut b = Bench::open(folder.path(), &options());
    old.put(&b.pack);
    b.work();
    drop(b);
    let mut b = Bench::open(folder.path(), &options());
    let held = b.find(&old).unwrap();
    let data = segment::file(folder.path(), segments(&folder)[0], "data");
    let mut data = std::fs::OpenOptions::new().write(true).open(data).unwrap();
    data.write_all(&[7; 2 * PAGE]).unwrap();
    drop(data);
    finer.put(&b.pack);
    // it is taken in, and waits
    assert!(matches!(b.step(Instant::now()), Step::Wait(_)));
    assert!(held.read(..).is_err() && b.pack.stats().damaged == 1);
    b.work();
    drop(b);
    assert!(Bench::open(folder.path(), &options()).has(&finer));
}

/// A file that ends too soon, whatever the pieces it is read in: the read fails,
/// and does not leave to the seals to tell what the memory held before.
#[test]
fn a_read_that_is_not_whole_fails() {
    const PIECE: usize = 64 << 10;
    let folder = Folder::new("short");
    let path = folder.path().join("file");
    std::fs::write(&path, [1; 3 * PIECE]).unwrap();
    let disk = Disk::open(&path, Way::Read, false).unwrap();
    let len = 3 * PIECE;
    for (at, right) in [(0, true), (PIECE / 2, false), (PIECE, false), (len, false), (2 * len, false)] {
        for pieces in [1, 3] {
            let read = disk.read(at as u64, &mut vec![0; len], pieces).is_ok();
            let within = disk.read_within(at as u64, Pages::new(len), len, pieces, LONG).is_ok();
            assert_eq!((read, within), (right, right), "at {at}, {pieces} pieces");
        }
    }
    // (no piece of this one even begins: past the system's cache, Windows
    // refuses what does not start with a page)
    #[cfg(windows)]
    {
        let disk = Disk::open(&path, Way::Read, true).unwrap();
        for (at, right) in [(0, true), (100, false)] {
            let mut pages = Pages::new(PIECE);
            let read = disk.read(at, &mut pages[..], 1).is_ok();
            let within = disk.read_within(at, pages, PIECE, 1, LONG).is_ok();
            assert_eq!((read, within), (right, right), "at {at}");
        }
    }
}

/// The data of a segment whose index is gone: nobody can read them, nor count them.
/// They leave at the next start, and nothing else does.
#[test]
fn data_without_an_index_leave() {
    let folder = Folder::new("orphans");
    let [gone, there] = [1, 2].map(|n| Texture::new(n, 1, &[100, 5000]));
    let mut two = [(); 2].map(|_| Bench::open(folder.path(), &options()));
    for (b, t) in two.iter_mut().zip([&gone, &there]) {
        b.look();
        assert!(t.put(&b.pack));
        b.work();
    }
    drop(two);
    let path = |name, kind| segment::file(folder.path(), name, kind);
    let [first, second] = segments(&folder)[..] else {
        panic!("two viewers, two segments")
    };
    std::fs::remove_file(path(first, "index")).unwrap();
    let others = ["notes.data", "0123456789abcdef.txt"].map(|name| folder.path().join(name));
    others.iter().for_each(|other| std::fs::write(other, "?").unwrap());
    let b = Bench::open(folder.path(), &options());
    assert!(!path(first, "data").exists() && path(second, "data").exists());
    assert!(others.iter().all(|other| other.exists()) && b.has(&there) && b.find(&gone).is_none());
}

/// A viewer that looks at the folder finds an index without its data, which are being
/// made: when it comes to remove it, they may be there, whole and closed.
#[test]
fn half_a_segment_that_is_whole_by_now_stays() {
    let folder = Folder::new("half");
    let t = Texture::new(1, 1, &[100, 5000]);
    let mut b = Bench::open(folder.path(), &options());
    assert!(t.put(&b.pack));
    b.work();
    drop(b);
    let pack = inner(folder.path(), &options(), KEY);
    let name = segments(&folder)[0];
    assert!(Writer::remove_half(&pack, name).is_err());
    assert!(Bench::open(folder.path(), &options()).has(&t));
    std::fs::remove_file(segment::file(folder.path(), name, "data")).unwrap();
    assert!(Writer::remove_half(&pack, name).is_ok() && segments(&folder).is_empty());
}

/// Some program reads the data of the newest segment, and lets nobody write there
/// meanwhile: what comes goes to another one.
#[cfg(windows)]
#[test]
fn data_that_nobody_may_write_in_cost_nothing() {
    use std::os::windows::fs::OpenOptionsExt;
    let folder = Folder::new("read-only");
    let all: Vec<Texture> = (0..10).map(|n| Texture::new(n, 1, &[100, 5000])).collect();
    let mut b = Bench::open(folder.path(), &options());
    assert!(all[0].put(&b.pack));
    b.work();
    drop(b);
    let data = segment::file(folder.path(), segments(&folder)[0], "data");
    let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(data).unwrap();
    let mut b = Bench::open(folder.path(), &options());
    assert!(all[1..].iter().all(|t| t.put(&b.pack)));
    b.work();
    assert_eq!((b.pack.stats().written, b.pack.stats().lost), (9, 0));
    drop(held);
    assert!(all.iter().all(|t| b.has(t)) && segments(&folder).len() == 2);
}

/// Another program holds the data of a segment while everything is removed: nothing is
/// found there any more, and the next start removes the file.
#[cfg(windows)]
#[test]
fn what_is_held_when_all_is_cleared_leaves_later() {
    use std::os::windows::fs::OpenOptionsExt;
    let folder = Folder::new("held-cleared");
    let mut b = Bench::open(folder.path(), &options());
    assert!(Texture::new(1, 1, &[5000]).put(&b.pack));
    b.work();
    let data = segment::file(folder.path(), segments(&folder)[0], "data");
    // (it shares the reading and the writing, not the removal)
    let held = std::fs::OpenOptions::new().read(true).share_mode(3).open(&data).unwrap();
    b.shared().clear();
    b.look();
    assert!(b.pack.stats().textures == 0 && data.exists());
    assert_eq!(b.pack.stats().left, 1);
    // (cleared again: it is still there, and still counted)
    b.shared().clear();
    b.look();
    assert_eq!(b.pack.stats().left, 1);
    drop(held);
    // (somebody removes the folder: it is not there any more)
    let moved = folder.path().with_extension("moved");
    std::fs::rename(folder.path(), &moved).unwrap();
    b.shared().clear();
    b.look();
    assert_eq!(b.pack.stats().left, 0);
    std::fs::rename(&moved, folder.path()).unwrap();
    drop(b);
    let b = Bench::open(folder.path(), &options());
    assert!(b.pack.stats().textures == 0 && !data.exists());
}
