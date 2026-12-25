//! What is not taken, why, and who waits for room.

use super::*;
use crate::disk::full;
use crate::stats::Stats;

/// Records of 100,000 bytes, of which three may wait.
fn bench(folder: &Folder) -> Bench {
    Bench::open(
        folder.path(),
        &Options {
            waiting: 300_000,
            ..options()
        },
    )
}

fn texture(n: u64) -> Texture {
    Texture::new(n, 1, &[100_000])
}

/// The four reasons, whose sum is said too.
fn reasons(stats: Stats) -> [u64; 4] {
    let all = [stats.slow, stats.held, stats.crowded, stats.failing];
    assert_eq!(stats.refused, all.iter().sum());
    all
}

#[test]
fn each_refusal_has_its_reason() {
    let folder = Folder::new("reasons");
    let mut b = bench(&folder);
    let give = |b: &Bench, all: std::ops::Range<u64>| all.filter(|&n| texture(n).put(&b.pack)).count();
    assert_eq!(give(&b, 0..5), 3);
    assert_eq!(reasons(b.pack.stats()), [2, 0, 0, 0]);
    // whoever looks in the table is stopped: what waits cannot be taken in
    let take_in = |b: &Bench| b.pack.queue().take_in(&b.pack, &mut Vec::new());
    let table = b.pack.table();
    std::thread::scope(|scope| scope.spawn(|| take_in(&b)).join().unwrap());
    drop(table);
    assert_eq!(give(&b, 5..6), 0);
    assert_eq!(reasons(b.pack.stats()), [2, 1, 0, 0]);
    // it goes on
    take_in(&b);
    assert_eq!(give(&b, 6..7), 0);
    assert_eq!(reasons(b.pack.stats()), [3, 1, 0, 0]);
    // the same for whoever waits until it can change the table
    let table = b.pack.table();
    std::thread::scope(|scope| {
        let changes = scope.spawn(|| drop(b.pack.table_mut()));
        let begin = Instant::now();
        while b.pack.stats().held == 1 && begin.elapsed() < LONG {
            assert_eq!(give(&b, 7..8), 0);
        }
        drop(table);
        changes.join().unwrap();
    });
    // (some came before that thread did)
    let slow = b.pack.stats().slow + 1;
    assert_eq!(give(&b, 8..9), 0);
    assert_eq!(reasons(b.pack.stats()), [slow, 2, 0, 0]);
    b.work();
    // many small ones in a moment
    let small = (0..5000).filter(|&n| Texture::new(100 + n, 1, &[1]).put(&b.pack)).count();
    assert_eq!((small, reasons(b.pack.stats())), (4096, [slow, 2, 904, 0]));
    b.work();
    // one that is there already, or that is none, is not among them
    assert!(!texture(0).put(&b.pack) && !b.shared().put(&texture(9).as_new(), [0; 3]));
    assert_eq!((reasons(b.pack.stats()), b.pack.stats().lost), ([slow, 2, 904, 0], 0));
    // the disk refuses a write: what was in it is lost, so is what was given
    // meanwhile, and what comes after is not taken
    assert_eq!(give(&b, 10..11), 1);
    let refused = b.step(Instant::now() + LONG);
    assert_eq!(give(&b, 11..12), 1);
    full::after(Some(0));
    b.writer.act(&b.pack, refused);
    full::after(None);
    assert_eq!(b.pack.stats().lost, 1);
    b.work();
    assert_eq!(give(&b, 12..13), 0);
    assert_eq!((reasons(b.pack.stats()), b.pack.stats().lost), ([slow, 2, 904, 1], 2));
}

/// A thread that only keeps what must not be lost waits until the writer has made
/// room.
#[test]
fn whoever_may_wait_has_room_in_the_end() {
    let folder = Folder::new("wait-for-room");
    let mut b = bench(&folder);
    let shared = b.shared();
    let room = |within: Duration| shared.wait_for_room(100_000, within);
    for n in 0..3 {
        assert!(room(Duration::ZERO) && texture(n).put(&b.pack));
    }
    // there is none for a while: that counts as one refused
    let begin = Instant::now();
    assert!(!room(Duration::ZERO) && !room(Duration::from_millis(50)));
    assert!(begin.elapsed() >= Duration::from_millis(50));
    assert_eq!(reasons(b.pack.stats()), [2, 0, 0, 0]);
    std::thread::scope(|scope| {
        let waits = scope.spawn(|| room(LONG));
        std::thread::sleep(Duration::from_millis(30));
        assert!(!waits.is_finished());
        b.work();
        assert!(waits.join().unwrap() && begin.elapsed() < LONG);
    });
    // nobody waits for more than may wait at all, nor for a disk that has refused
    let begin = Instant::now();
    assert!(!shared.wait_for_room(300_001, LONG));
    b.pack.leave_alone(LONG / 2);
    assert!(!room(LONG) && begin.elapsed() < LONG / 4);
    b.pack.leave_alone(Duration::ZERO);
    assert!(room(Duration::ZERO));
    assert_eq!(reasons(b.pack.stats()), [3, 0, 0, 1]);
}

/// Whoever waits for what was forgotten to be on the disk is told when it is not:
/// it is said later.
#[test]
fn what_the_disk_does_not_say_is_told() {
    let folder = Folder::new("not-said");
    let path = folder.path().join("pack");
    let pack = Pack::start(inner(&path, &options(), KEY)).unwrap();
    assert!(pack.wait(LONG) && pack.flush(LONG));
    // there is a file in the place of the folder
    std::fs::remove_dir(&path).unwrap();
    std::fs::write(&path, []).unwrap();
    pack.forget(&[1; 16]);
    let begin = Instant::now();
    assert!(!pack.flush(LONG) && begin.elapsed() < LONG);
    std::fs::remove_file(&path).unwrap();
    pack.inner.leave_alone(Duration::ZERO);
    assert!(pack.flush(LONG));
    pack.close(Duration::MAX);
    assert_eq!(Bench::open(&path, &options()).writer.marks(), 1);
}

/// The first write of a pack comes with an arrival behind it: the drive has been
/// measured before.
#[cfg(windows)]
#[test]
fn the_drive_is_measured_when_the_pack_opens() {
    let folder = Folder::new("measured");
    let note = folder.path().join("disk");
    let measured = Options { direct: None, ..options() };
    drop(Bench::open(folder.path(), &measured));
    let said = std::fs::read_to_string(&note).unwrap();
    assert!(["direct", "slow"].contains(&said.as_str()), "{said}");
    // (for who does not ask for it, nothing is)
    std::fs::remove_file(&note).unwrap();
    drop(Bench::open(folder.path(), &options()));
    assert!(!note.exists());
}
