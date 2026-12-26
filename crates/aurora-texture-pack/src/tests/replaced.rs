//! The files whose place records take: when they go, and which ones.

use super::*;
use crate::disk::full;
use crate::replaced::{Folders, Replaced};
use std::time::SystemTime;

/// A file of its own, as a viewer of before left it.
fn file(folder: &Folder, name: &str) -> PathBuf {
    let file = folder.path().join(name);
    std::fs::write(&file, name).unwrap();
    file
}

/// Gives a record that takes the place of this file.
fn give(b: &Bench, t: &Texture, file: &Path) -> bool {
    b.shared().put_instead_of(file.into(), SystemTime::now(), &t.as_new(), t.bytes())
}

/// Does all there is to do, a quiet moment being there.
fn work(b: &mut Bench) {
    b.pack.rest();
    b.work();
}

/// What a file of its own held goes into the pack: at any moment one of the two
/// has it on the disk, though the disk be full.
#[test]
fn a_file_stays_until_its_record_is_on_the_disk() {
    let folder = Folder::new("instead");
    let mut b = Bench::open(folder.path(), &options());
    let [old, other] = ["old", "other"].map(|name| file(&folder, name));
    let t = |grade| Texture::new(1, grade, &[100, 5000]);
    let is_written = |b: &Bench, grade| b.find(&t(grade)).is_some_and(|found| found.is_written());
    // it waits, and answers already
    assert!(give(&b, &t(1), &old) && b.has(&t(1)));
    b.pack.rest();
    assert!(matches!(b.step(Instant::now()), Step::Wait(_)) && old.exists() && !is_written(&b, 1));
    // the disk refuses it
    full::after(Some(0));
    work(&mut b);
    full::after(None);
    assert!(old.exists() && b.find(&t(1)).is_none());
    b.pack.leave_alone(Duration::ZERO);
    // a finer one, which takes its place before it is written, has a file of its own
    assert!(give(&b, &t(1), &old) && give(&b, &t(2), &other));
    work(&mut b);
    assert!(old.exists() && !other.exists() && b.has(&t(2)) && is_written(&b, 2));
    // one that is not taken changes nothing
    assert!(!give(&b, &t(2), &old));
    work(&mut b);
    assert!(old.exists());
    assert!(give(&b, &t(3), &old));
    work(&mut b);
    assert!(!old.exists());
    // nor does it matter that the file is there no more
    assert!(give(&b, &t(4), &old));
    work(&mut b);
    // one whose place another takes on its way to the disk is not written with the
    // rest
    let last = file(&folder, "last");
    let mut b = Bench::open(folder.path(), &options());
    assert!(give(&b, &t(5), &last) && Texture::new(2, 1, &[10]).put(&b.pack));
    let on_its_way = b.step(Instant::now() + LONG);
    assert!(t(6).put(&b.pack) && !matches!(b.step(Instant::now()), Step::Write(_)));
    b.writer.act(&b.pack, on_its_way);
    work(&mut b);
    assert!(last.exists() && b.pack.stats().written == 2);
    drop(b);
    assert!(Bench::open(folder.path(), &options()).has(&t(6)));
}

/// To remove a file takes a millisecond or a second: nothing waits behind it, and
/// nobody waits for it.
#[test]
fn files_go_one_at_a_time_when_there_is_nothing_better_to_do() {
    let folder = Folder::new("replaced");
    let mut b = Bench::open(folder.path(), &options());
    let files = ["1", "2", "3"].map(|name| file(&folder, name));
    let left = || files.iter().filter(|file| file.exists()).count();
    for (n, file) in files.iter().enumerate() {
        assert!(give(&b, &Texture::new(n as u64, 1, &[100]), file));
    }
    // (at the time when their records are due)
    let later = Instant::now() + LONG;
    let written = b.step(later);
    assert!(matches!(&written, Step::Write(records) if records.len() == 3));
    b.writer.act(&b.pack, written);
    assert_eq!((b.pack.stats().written, b.pack.stats().replaced, left()), (3, 3, 3));
    let next = |b: &Bench, now: Instant| match b.step(now) {
        Step::Wait(time) => time,
        Step::Remove(_) => None,
        _ => panic!("there is nothing else to do"),
    };
    // the viewer reads, or has just done so, or is busy: they wait, and are looked at
    // again soon
    let begin = Instant::now();
    let soon = Some(Duration::from_millis(250));
    b.pack.reading.fetch_add(1, Relaxed);
    assert_eq!(next(&b, later), soon);
    b.pack.reading.fetch_sub(1, Relaxed);
    b.pack.read_ended();
    assert_eq!(next(&b, begin), soon);
    assert_eq!(next(&b, begin + Duration::from_millis(900)), soon);
    b.pack.busy.store(true, Relaxed);
    assert_eq!(next(&b, later), soon);
    b.pack.busy.store(false, Relaxed);
    // so do they while a lot is on its way to the disk
    b.pack.counts.waiting.fetch_add(BLOCK, Relaxed);
    assert_eq!(next(&b, later), soon);
    b.pack.counts.waiting.fetch_sub(BLOCK, Relaxed);
    // whoever waits for all to be written has not to wait for them
    assert!(b.pack.queue().is_empty(&b.pack));
    for there in [2, 1, 0] {
        let step = b.step(later);
        assert!(matches!(step, Step::Remove(_)) && b.pack.queue().is_empty(&b.pack));
        b.writer.act(&b.pack, step);
        assert_eq!((b.pack.stats().replaced, left()), (there, there));
    }
    assert_eq!(b.pack.stats().freed, 3);
    assert!(matches!(b.step(later), Step::Wait(None | Some(_))));
}

/// The pack had no room for what came next, and the viewer has written it in the
/// file, which was to go: nothing else has that.
#[test]
fn a_file_written_again_since_its_record_was_given_stays() {
    let folder = Folder::new("written-again");
    let mut b = Bench::open(folder.path(), &options());
    let [again, other] = ["again", "other"].map(|name| file(&folder, name));
    assert!(give(&b, &Texture::new(1, 1, &[100]), &again) && give(&b, &Texture::new(2, 1, &[100]), &other));
    let written = b.step(Instant::now() + LONG);
    b.writer.act(&b.pack, written);
    // (an exact time: the one that a write leaves may be some milliseconds late)
    let writes = std::fs::File::options().write(true).open(&again).unwrap();
    writes.set_modified(SystemTime::now()).unwrap();
    drop(writes);
    work(&mut b);
    assert!(again.exists() && !other.exists());
    // (one that stays gives nothing back)
    assert_eq!((b.pack.stats().replaced, b.pack.stats().freed), (0, "other".len() as u64));
    // (a date still to come, the PC's clock having been set back: nobody can tell)
    let before = Replaced {
        id: [0; 16],
        file: again.clone(),
        date: SystemTime::now() + Duration::from_secs(3600),
    };
    assert!(Folders::default().remove(&before).is_none() && again.exists());
    // it goes once the pack has that too
    assert!(give(&b, &Texture::new(1, 2, &[200]), &again));
    work(&mut b);
    assert!(!again.exists());
}

/// Another viewer has written in the file between the moment when its bytes were read
/// and the one when they are given here.
#[test]
fn a_file_written_again_since_it_was_read_stays() {
    let folder = Folder::new("written-since-read");
    let mut b = Bench::open(folder.path(), &options());
    let read = SystemTime::now() - Duration::from_secs(60);
    let files = [("same", 0), ("changed", 1)].map(|(name, later)| {
        let file = file(&folder, name);
        let handle = std::fs::File::options().write(true).open(&file).unwrap();
        handle.set_modified(read + Duration::from_secs(later)).unwrap();
        file
    });
    for (n, file) in files.iter().enumerate() {
        let t = Texture::new(n as u64, 1, &[100]);
        assert!(b.shared().put_instead_of(file.clone(), read, &t.as_new(), t.bytes()));
    }
    work(&mut b);
    assert_eq!(files.map(|file| file.exists()), [false, true]);
    assert_eq!((b.pack.stats().replaced, b.pack.stats().freed), (0, "same".len() as u64));
}

/// Everything is removed from the pack: it has nothing more to put in their place.
#[test]
fn files_stay_when_the_pack_is_cleared() {
    let folder = Folder::new("cleared-instead");
    let mut b = Bench::open(folder.path(), &options());
    let old = file(&folder, "old");
    assert!(give(&b, &Texture::new(1, 1, &[100]), &old));
    let written = b.step(Instant::now() + LONG);
    b.writer.act(&b.pack, written);
    assert_eq!(b.pack.stats().written, 1);
    b.shared().clear();
    assert_eq!(b.pack.stats().replaced, 0);
    work(&mut b);
    assert!(old.exists());
    // nor does it go if its record was being written just then, and is said to be on the
    // disk after that
    let written = Replaced {
        id: Texture::new(1, 1, &[]).id,
        file: old.clone(),
        date: SystemTime::now(),
    };
    b.pack.queue().replace(&b.pack, [written].into_iter());
    work(&mut b);
    assert!(old.exists() && b.pack.stats().replaced == 0);
}

/// Another viewer removes everything, and this one has not looked since.
#[test]
fn a_file_stays_when_another_viewer_removed_its_record() {
    let folder = Folder::new("cleared-by-another");
    let mut b = Bench::open(folder.path(), &options());
    let old = file(&folder, "old");
    b.shared().busy(true);
    assert!(give(&b, &Texture::new(1, 1, &[100]), &old));
    b.work();
    assert!((b.pack.stats().written, b.pack.stats().replaced) == (1, 1));
    let mut a = Bench::open(folder.path(), &options());
    a.shared().clear();
    a.work();
    b.shared().busy(false);
    work(&mut b);
    assert!(old.exists() && b.pack.stats().replaced == 0);
}

/// The oldest records leave the pack when it has no more room, and one may do so while
/// its file still waits for a quiet moment.
#[test]
fn a_file_whose_record_has_left_stays() {
    let folder = Folder::new("left-before");
    let budget = 64 * SEGMENT;
    let mut b = Bench::open(folder.path(), &Options { budget, ..options() });
    let (old, t) = (file(&folder, "old"), Texture::new(1, 1, &[100]));
    b.shared().busy(true);
    assert!(give(&b, &t, &old));
    b.work();
    let first = segments(&folder)[0];
    assert!((2..20).all(|n| Texture::new(n, 1, &[62_000]).put(&b.pack)));
    b.work();
    b.writer.remove(&b.pack, first).unwrap();
    assert!(b.find(&t).is_none() && b.pack.stats().replaced == 1);
    b.shared().busy(false);
    work(&mut b);
    assert!(old.exists() && b.pack.stats().replaced == 0);
}

/// The exit does not wait for them: a file that is left does no harm, since the
/// pack answers first.
#[test]
fn files_left_at_the_exit_stay() {
    let folder = Folder::new("left");
    let mut b = Bench::open(folder.path(), &options());
    let (old, t) = (file(&folder, "old"), Texture::new(1, 1, &[100]));
    assert!(give(&b, &t, &old));
    b.pack.queue().end = Some(Instant::now() + LONG);
    b.writer.work(&b.pack, true);
    assert!(old.exists() && b.pack.stats().written == 1);
    drop(b);
    assert!(Bench::open(folder.path(), &options()).has(&t));
}

/// A folder is read once, and a file that was not there is not looked for. The
/// price: one that somebody writes there afterwards stays.
#[test]
fn only_files_that_a_folder_had_are_removed() {
    let folder = Folder::new("had");
    let mut b = Bench::open(folder.path(), &options());
    let first = file(&folder, "first");
    let others: Vec<PathBuf> = (0..40).map(|n| file(&folder, &format!("other-{n}"))).collect();
    let mut number = 0;
    let mut replace = |file: &Path| {
        number += 1;
        assert!(give(&b, &Texture::new(number, 1, &[100]), file));
        work(&mut b);
        !file.exists()
    };
    assert!(replace(&first) && others.iter().all(|other| replace(other)));
    let later = file(&folder, "later");
    assert!(!replace(&later));
    // a folder that is not there has none; each has its own names
    let nowhere = folder.path().join("nowhere");
    assert!(replace(&nowhere.join("file")));
    std::fs::create_dir(&nowhere).unwrap();
    std::fs::write(nowhere.join("file"), []).unwrap();
    assert!(!replace(&nowhere.join("file")));
    let elsewhere = folder.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("later"), []).unwrap();
    assert!(replace(&elsewhere.join("later")) && later.exists());
    // (what has no name is no file)
    assert!(!replace(Path::new("..")));
}
