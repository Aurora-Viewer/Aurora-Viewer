//! What waits for the writer and what wakes it, at moments that a pack at work
//! seldom meets.

use super::*;
use crate::Options;
use crate::tests::{KEY, LONG, Toy, options};
use std::sync::Barrier;
use std::sync::atomic::{AtomicBool, AtomicUsize};

/// Threads that give records overtake each other between the stamp and the
/// queue: the records are kept in their order all the same, by which the
/// coarser version of a texture is found again.
#[test]
fn records_that_overtake_each_other_are_kept_in_order() {
    let pack = Inner::new(&std::env::temp_dir(), Arc::new(Toy(KEY)), &options());
    let made = |n: u8, grade: u32| {
        let new = New {
            id: [n; 16],
            kind: 0,
            grade,
            meta: &[],
            sizes: &[u32::from(n)],
        };
        pack.counts.waiting.fetch_add(n.into(), Relaxed);
        made(&pack, &new, Box::new(vec![0; n.into()]), None).expect("it is right")
    };
    let mut all = [made(1, 1), made(2, 1), made(3, 1), made(4, 1), made(2, 2)];
    all.swap(0, 2);
    let (mut queue, mut table, mut gone) = (pack.queue(), pack.table_mut(), Vec::new());
    for record in all {
        queue.enter(&pack, &mut table, record, &mut gone);
    }
    let left = |records: &mut dyn Iterator<Item = &Waiting>| records.map(|w| (w.len, w.entry().grade())).collect::<Vec<_>>();
    assert_eq!(left(&mut queue.waiting.iter()), [(1, 1), (3, 1), (4, 1), (2, 2)]);
    assert_eq!(left(&mut gone.iter()), [(2, 1)]);
    assert_eq!(pack.counts.waiting.load(Relaxed), 1 + 3 + 4 + 2);
}

/// A record is given at every moment of the writer's falling asleep, for some
/// time or for good: each one is taken in, without another that would wake it.
#[test]
fn a_record_given_while_the_writer_falls_asleep_wakes_it() {
    let pack = Inner::new(&std::env::temp_dir(), Arc::new(Toy(KEY)), &options());
    let over = AtomicBool::new(false);
    let taken_in = std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let _ = pack.writer.set(std::thread::current());
            for time in [None, Some(2 * LONG)].into_iter().cycle() {
                if over.load(Relaxed) {
                    break;
                }
                pack.queue().take_in(&pack, &mut Vec::new());
                pack.sleep(time);
            }
        });
        // each one replaces the one before
        let finer = |grade: u32| New {
            id: [1; 16],
            kind: 0,
            grade,
            meta: &[],
            sizes: &[1],
        };
        let begin = Instant::now();
        let mut all = (0..100_000).take_while(|_| begin.elapsed() < Duration::from_millis(300));
        let taken_in = all.all(|n| {
            assert!(put(&pack, &finer(n), Box::new([0]), None));
            let given = Instant::now();
            while !pack.inbox.is_empty() && given.elapsed() < LONG {
                std::hint::spin_loop();
            }
            (0..n % 100).for_each(|_| std::hint::spin_loop());
            pack.inbox.is_empty()
        });
        over.store(true, Relaxed);
        writer.thread().unpark();
        taken_in
    });
    assert!(taken_in);
}

/// The same at the one moment that matters, without a second thread: given after
/// the writer's last look, before it says that it sleeps. Nobody wakes it for that
/// one, and it does not sleep.
#[test]
fn a_record_given_just_before_the_writer_sleeps_keeps_it_awake() {
    let pack = Inner::new(&std::env::temp_dir(), Arc::new(Toy(KEY)), &options());
    let _ = pack.writer.set(std::thread::current());
    let new = New {
        id: [1; 16],
        kind: 0,
        grade: 1,
        meta: &[],
        sizes: &[1],
    };
    assert!(put(&pack, &new, Box::new([0]), None));
    let begin = Instant::now();
    pack.sleep(Some(LONG));
    assert!(begin.elapsed() < LONG);
}

/// What is forgotten is for the other viewers too: the writer does not wait for
/// another reason to tell them.
#[test]
fn a_texture_that_is_forgotten_wakes_the_writer() {
    let pack = Inner::new(&std::env::temp_dir(), Arc::new(Toy(KEY)), &options());
    let _ = pack.writer.set(std::thread::current());
    // (it need not sleep already: who is woken before it sleeps does not)
    forget(&pack, [1; 16], None);
    let begin = Instant::now();
    pack.sleep(Some(LONG));
    assert!(begin.elapsed() < LONG);
}

/// A folder that takes long to look at, on a busy PC, is looked at less often:
/// meanwhile nothing is written.
#[test]
fn looks_are_as_far_apart_as_they_are_long() {
    let pack = Inner::new(&std::env::temp_dir(), Arc::new(Toy(KEY)), &options());
    let looks = |now: Instant| {
        pack.missed.store(true, Relaxed);
        matches!(pack.queue().step(&pack, now), Step::Look)
    };
    let begin = Instant::now();
    assert!(looks(begin) && !looks(begin));
    std::thread::sleep(Duration::from_millis(40));
    pack.queue().look_over();
    let took = begin.elapsed();
    let after = |time: Duration| looks(begin + time);
    // (it took 40 ms at least, `took` at most)
    assert!(!after(Duration::from_millis(399)) && after(10 * took));
    // one that is quick is not followed by another at once either
    assert!(!looks(begin + 10 * took + LOOK / 2) && looks(begin + 10 * took + LOOK));
}

/// What waits is written though the viewer reads all the time, once there is a
/// quarter of what may wait or 32 MB: a pack that may keep more does not wait for
/// more.
#[test]
fn the_writer_is_pressed_by_what_waits() {
    for (waiting, from) in [(64 << 20, 16 << 20), (128 << 20, 32 << 20), (256 << 20, 32 << 20)] {
        let pack = Inner::new(&std::env::temp_dir(), Arc::new(Toy(KEY)), &Options { waiting, ..options() });
        let new = New {
            id: [1; 16],
            kind: 0,
            grade: 1,
            meta: &[],
            sizes: &[1],
        };
        assert!(put(&pack, &new, Box::new([0]), None));
        pack.reading.fetch_add(1, Relaxed);
        pack.queue().take_in(&pack, &mut Vec::new());
        let writes = |others: usize| {
            pack.counts.waiting.store(others, Relaxed);
            matches!(pack.queue().step(&pack, Instant::now()), Step::Write(_))
        };
        assert!(!writes(from) && writes(from + 1), "{waiting}");
    }
}

/// What is written at once is one block of the index, which is read again as a whole:
/// it tells of so much at most, however small the records. The rest comes next.
#[test]
fn a_write_tells_of_so_much_at_most() {
    let pack = Inner::new(&std::env::temp_dir(), Arc::new(Toy(KEY)), &options());
    let id = |n: usize| (n as u128).to_le_bytes();
    let (mut queue, mut table) = (pack.queue(), pack.table_mut());
    queue.hurry = 1;
    for n in 0..RECORDS + 1 {
        let new = New {
            id: id(n),
            kind: 0,
            grade: 1,
            meta: &[],
            sizes: &[1],
        };
        pack.counts.waiting.fetch_add(1, Relaxed);
        let record = made(&pack, &new, Box::new([0]), None).expect("it is right");
        queue.enter(&pack, &mut table, record, &mut Vec::new());
    }
    let mut next = || match queue.step(&pack, Instant::now()) {
        Step::Write(records) => Some(records.len()),
        _ => None,
    };
    assert_eq!([next(), next(), next()], [Some(RECORDS), Some(1), None]);
    (0..MARKS + 1).for_each(|n| queue.mark(id(n), 1));
    let mut said = Marks::new();
    for len in [MARKS, 1] {
        assert!(matches!(queue.step(&pack, Instant::now()), Step::Write(records) if records.is_empty()));
        let some = queue.take_marks(&pack).expect("the disk is not left alone");
        assert_eq!(some.len(), len);
        said.extend(some);
    }
    assert!(said.len() == MARKS + 1 && queue.has_said_all());
    assert!(matches!(queue.step(&pack, Instant::now()), Step::Wait(_)));
}

/// Threads that give records at the same moment never have the same room: what waits
/// stays below its limit.
#[test]
fn the_same_room_is_never_given_twice() {
    let options = Options { waiting: 10, ..options() };
    let pack = Inner::new(&std::env::temp_dir(), Arc::new(Toy(KEY)), &options);
    let (barrier, most) = (Barrier::new(8), AtomicUsize::new(0));
    let live = |me: u8| {
        for grade in 1..=1000 {
            let new = New {
                id: [me; 16],
                kind: 0,
                grade,
                meta: &[],
                sizes: &[6],
            };
            barrier.wait();
            put(&pack, &new, Box::new([0; 6]), None);
            if barrier.wait().is_leader() {
                most.fetch_max(pack.counts.waiting.load(Relaxed), Relaxed);
                drop(pack.queue().clear(&pack, &mut pack.table_mut()));
            }
        }
    };
    std::thread::scope(|scope| (0..8).for_each(|me| drop(scope.spawn(move || live(me)))));
    assert_eq!((most.into_inner(), pack.counts.waiting.load(Relaxed)), (6, 0));
}

/// So many files wait for a quiet moment that they no longer do: their names do
/// not fill the memory of a viewer that is never quiet.
#[test]
fn too_many_files_wait_for_no_quiet_moment() {
    let pack = Inner::new(&std::env::temp_dir(), Arc::new(Toy(KEY)), &options());
    pack.reading.fetch_add(1, Relaxed);
    let files = (0..LEFT + 2).map(|n| Replaced {
        id: [0; 16],
        file: n.to_string().into(),
        date: SystemTime::now(),
    });
    pack.queue().replace(&pack, files);
    let mut removed = 0;
    while let Step::Remove(replaced) = pack.queue().step(&pack, Instant::now()) {
        assert_eq!(replaced.file, PathBuf::from(removed.to_string()));
        removed += 1;
    }
    assert_eq!((removed, pack.queue().replaced.len()), (2, LEFT));
}

/// The finer version of a texture is made first and taken in last: the coarser one,
/// which was made later, leaves the memory all the same.
#[test]
fn a_coarser_one_that_is_beaten_leaves_the_memory() {
    let pack = Inner::new(&std::env::temp_dir(), Arc::new(Toy(KEY)), &options());
    let given = |grade: u32| {
        let new = New {
            id: [1; 16],
            kind: 0,
            grade,
            meta: &[],
            sizes: &[1000],
        };
        pack.counts.waiting.fetch_add(1000, Relaxed);
        made(&pack, &new, Box::new(vec![0; 1000]), None).expect("it is right")
    };
    let [finer, coarser] = [2, 1].map(given);
    let memory = Arc::downgrade(&coarser.sheet);
    let (mut queue, mut table, mut gone) = (pack.queue(), pack.table_mut(), Vec::new());
    for record in [coarser, finer] {
        queue.enter(&pack, &mut table, record, &mut gone);
    }
    drop(gone);
    assert_eq!((pack.counts.waiting.load(Relaxed), memory.strong_count()), (1000, 0));
}
