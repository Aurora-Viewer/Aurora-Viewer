//! When the writer writes, and what the viewer's settings and its exit ask of
//! it.

use super::*;
use crate::disk::full;
use crate::pack::STOPPED;
use crate::writer::SETTLED;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Condvar, mpsc};
use std::time::Instant;

/// So long after the present moment, whatever the PC did meanwhile.
fn at(ms: u64) -> Instant {
    Instant::now() + Duration::from_millis(ms)
}

/// How long the writer waits, when it has nothing to do.
fn wait(step: Step) -> Option<Duration> {
    match step {
        Step::Wait(time) => time,
        _ => panic!("nothing had to be done"),
    }
}

/// Records of a step, by how many bytes they have.
fn written(step: Step) -> Option<Vec<usize>> {
    match step {
        Step::Write(records) => Some(records.iter().map(queue::Waiting::len).collect()),
        _ => None,
    }
}

#[test]
fn records_go_when_they_are_old_and_the_disk_is_quiet() {
    let folder = Folder::new("when");
    let waiting = 8 * BLOCK;
    let b = Bench::open(folder.path(), &Options { waiting, ..options() });
    let step = |now: Instant| {
        let step = b.step(now);
        if let Step::Write(records) = &step {
            b.pack.queue().over(&b.pack, records);
        }
        step
    };
    let put = |n: u64, size: usize| assert!(Texture::new(n, 1, &[size as u32]).put(&b.pack));
    assert!(wait(step(at(0))).is_none());
    // (what must not have happened yet is asked for a time before: the PC may
    // stop for seconds between any two lines)
    let before = Instant::now();
    put(1, 1000);
    put(2, 2000);
    // until its five seconds are over, a finer version may take its place; but
    // the writer looks how much waits: nobody wakes it for that
    assert_eq!(wait(step(before)), Some(Duration::from_millis(20)));
    assert_eq!(wait(step(before + Duration::from_millis(4900))), Some(Duration::from_millis(20)));
    assert_eq!(written(step(at(5100))), Some(vec![1000, 2000]));
    // it waits longer for a disk that is in use, or a viewer that is busy, but
    // not for ever
    let before = Instant::now();
    put(3, 3000);
    b.pack.busy.store(true, Relaxed);
    assert!(wait(step(before + Duration::from_millis(9900))).is_some());
    assert_eq!(written(step(at(10_100))), Some(vec![3000]));
    // when a lot waits it goes at once, the oldest first, a block at a time
    let before = Instant::now();
    let quarter = waiting / 4 / 50_000;
    for n in 0..=quarter as u64 {
        wait(step(before));
        put(10 + n, 50_000);
    }
    assert_eq!(written(step(before)), Some(vec![50_000; BLOCK / 50_000]));
    assert!(wait(step(before)).is_some());
    // and what is longer than a block goes alone
    let before = Instant::now();
    put(4, 2 * BLOCK);
    let many: Vec<usize> = std::iter::from_fn(|| Some(written(step(before))?.len())).collect();
    assert_eq!(many, [10, 1]);
    assert_eq!(written(step(at(20_000))), Some(vec![2 * BLOCK]));
    // one without a byte always fits: it takes no longer one with it
    let half = BLOCK / 2 + 1;
    for (n, size) in [(5, half), (6, half), (7, 0)] {
        put(n, size);
    }
    let many: Vec<_> = std::iter::from_fn(|| written(step(at(20_000)))).collect();
    assert_eq!(many, [vec![half], vec![half, 0]]);
    // at the exit nothing waits for its time
    let before = Instant::now();
    put(8, 4000);
    b.pack.queue().end = Some(before + LONG);
    assert_eq!(written(step(before)), Some(vec![4000]));
}

/// While the viewer reads, and a moment after, the writer leaves it the disk.
#[test]
fn a_read_keeps_the_writer_away() {
    let folder = Folder::new("calm");
    let mut b = Bench::open(folder.path(), &options());
    let t = Texture::new(1, 1, &[5000]);
    t.put(&b.pack);
    b.work();
    let quiet = |now: Instant| b.pack.quiet(now, Duration::ZERO);
    // (the end of a read is later than any moment before it)
    let before = Instant::now();
    assert!(quiet(before));
    assert!(b.has(&t));
    assert!(!quiet(before) && quiet(at(1000)));
    b.pack.reading.fetch_add(1, Relaxed);
    assert!(!quiet(at(1000)));
}

/// Seals nothing as long as it is told to: a disk that hangs in the middle of a write.
struct Hanging(Arc<(Mutex<bool>, Condvar)>);

impl Hanging {
    fn new() -> Hanging {
        Hanging(Arc::new((Mutex::new(true), Condvar::new())))
    }

    fn goes_on(&self) {
        *self.0.0.lock().unwrap() = false;
        self.0.1.notify_all();
    }
}

impl Seal for Hanging {
    fn salt(&self) -> Option<[u8; 16]> {
        let (hangs, told) = &*self.0;
        drop(told.wait_while(hangs.lock().unwrap(), |hangs| *hangs).unwrap());
        Toy(KEY).salt()
    }

    fn key(&self, salt: &[u8; 16]) -> Option<Box<dyn Key>> {
        Toy(KEY).key(salt)
    }
}

/// The disk hangs in the middle of a write: whoever gives a record or asks for
/// one goes on, until so much waits that no more is taken.
#[test]
fn nobody_waits_for_a_disk_that_hangs() {
    let folder = Folder::new("hangs");
    let disk = Hanging::new();
    let options = Options {
        waiting: 4 * BLOCK,
        ..options()
    };
    let mut slow = Inner::new(folder.path(), Arc::new(Hanging(disk.0.clone())), &options);
    slow.sizes = SMALL;
    slow.silence.patience = LONG;
    let pack = Pack::start(slow).unwrap();
    assert!(pack.wait(LONG));
    pack.inner.queue().hurry = 1;
    let all: Vec<Texture> = (0..60).map(|n| Texture::new(n, 1, &[50_000])).collect();
    let (done, taken) = mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let taken: Vec<bool> = all.iter().map(|t| pack.wants(&t.id, 1) && t.put(&pack.inner)).collect();
            let there: Vec<bool> = all.iter().map(|t| t.check(pack.find(&t.id))).collect();
            done.send((taken, there)).unwrap();
        });
        let answer = taken.recv_timeout(LONG);
        disk.goes_on();
        let (taken, there) = answer.expect("it waited for the disk");
        assert!(taken[..40].iter().all(|&taken| taken) && !taken[59]);
        assert_eq!(taken, there);
    });
    assert!(pack.flush(LONG));
    assert!(all[..40].iter().all(|t| t.check(pack.find(&t.id))));
}

/// The viewer is closed meanwhile: it ends all the same.
#[test]
fn the_exit_does_not_wait_for_a_disk_that_hangs() {
    let folder = Folder::new("exit-hangs");
    let disk = Hanging::new();
    let mut slow = inner(folder.path(), &options(), KEY);
    slow.seal = Arc::new(Hanging(disk.0.clone()));
    let pack = Pack::start(slow).unwrap();
    assert!(pack.wait(LONG));
    pack.inner.queue().hurry = 1;
    assert!(Texture::new(1, 1, &[1000]).put(&pack.inner));
    let inner = pack.inner.clone();
    assert!(until(&|| inner.queue().working));
    let (done, closed) = mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            pack.close(Duration::ZERO);
            done.send(()).unwrap();
        });
        let answer = closed.recv_timeout(LONG);
        disk.goes_on();
        answer.expect("it waited for the disk");
    });
    // (its thread goes on meanwhile: it would make the folder again)
    assert!(until(&|| Arc::strong_count(&inner) == 1));
}

/// A thread is stopped with the queue or the table in hand: whoever gives a
/// record goes on, and it is found.
#[test]
fn nobody_waits_for_a_thread_that_is_stopped() {
    let folder = Folder::new("stopped");
    let mut b = Bench::open(folder.path(), &options());
    // what another thread does meanwhile, all of it or nothing
    let elsewhere = |b: &Bench, t: &Texture| {
        let (pack, t, (done, given)) = (b.shared(), t.clone(), mpsc::channel());
        std::thread::spawn(move || {
            let given = pack.wants(&t.id, t.grade) && t.put(&pack.inner);
            let found = match pack.ask(&t.id) {
                Answer::Here(found) => Some(found),
                _ => None,
            };
            done.send((given, t.check(found)))
        });
        given.recv_timeout(LONG)
    };
    let [first, second, third] = [1, 2, 3].map(|n| Texture::new(n, 1, &[100, 5000]));
    let queue = b.pack.queue();
    assert_eq!(elsewhere(&b, &first), Ok((true, true)));
    drop(queue);
    // it was reading: so do the others, and the writer takes in the records later
    let table = b.pack.table();
    assert_eq!(elsewhere(&b, &second), Ok((true, true)));
    let (done, step) = mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| done.send(b.step(Instant::now())));
        let step = step.recv_timeout(LONG);
        drop(table);
        assert!(matches!(step, Ok(Step::Wait(Some(_)))) && !b.pack.inbox.is_empty());
    });
    // nor does whoever waits to change the table keep a frame from reading it
    let table = b.pack.table();
    let (begins, begun) = mpsc::channel();
    std::thread::scope(|scope| {
        let changes = scope.spawn(|| {
            begins.send(()).unwrap();
            queue::forget(&b.pack, [0; 16], None);
        });
        begun.recv_timeout(LONG).unwrap();
        let begin = Instant::now();
        while begin.elapsed() < Duration::from_millis(50) {
            assert!(b.pack.table_now().is_some());
        }
        assert!(!changes.is_finished());
        drop(table);
    });
    // it was changing the table: nothing is said of any texture meanwhile
    let table = b.pack.table_mut();
    assert_eq!(elsewhere(&b, &third), Ok((true, false)));
    drop(table);
    assert!(b.has(&first) && b.has(&second) && b.has(&third));
    b.work();
    let stats = b.pack.stats();
    assert_eq!((stats.written, stats.waiting, stats.refused), (3, 0, 0));
    drop(b);
    let b = Bench::open(folder.path(), &options());
    assert!(b.has(&first) && b.has(&second) && b.has(&third));
}

/// What was just given is like the rest: the best of a texture answers, what is
/// forgotten or cleared is gone, the writer takes it in, and there is an end to
/// it.
#[test]
fn what_was_just_given_is_like_the_rest() {
    let folder = Folder::new("inbox");
    let mut b = Bench::open(folder.path(), &options());
    let version = |n: u64, grade: u32| Texture::new(n, grade, &[100 * grade]);
    // a finer one after what is on the disk, what waits, and what was just given
    for n in 1..4 {
        assert!(version(n, 2).put(&b.pack));
        match n {
            1 => b.work(),
            2 => drop(b.step(Instant::now())),
            _ => {}
        }
        assert!(b.has(&version(n, 2)) && !version(n, 1).put(&b.pack) && !version(n, 2).put(&b.pack));
        assert!(version(n, 3).put(&b.pack) && b.has(&version(n, 3)));
    }
    // whoever asks for many finds all of them, in their order
    let ids = [1, 2, 3].map(|n| version(n, 3).id);
    let finest = |answer: &Answer| matches!(answer, Answer::Here(found) if found.grade() == 3);
    assert!(b.shared().ask_all(&ids).iter().all(finest));
    let found = b.shared().find_all(&[ids[2], ids[0], [9; 16]]);
    let grades: Vec<_> = found.iter().map(|found| found.as_ref().map(Found::grade)).collect();
    assert_eq!(grades, [Some(3), Some(3), None]);
    b.work();
    let stats = b.pack.stats();
    assert_eq!((stats.written, stats.waiting, stats.refused), (4, 0, 0));
    assert!((1..4).all(|n| b.has(&version(n, 3))));
    // a coarser one, of a thread that could not tell what was there: nobody sees it
    let table = b.pack.table_mut();
    std::thread::scope(|scope| assert!(scope.spawn(|| version(1, 1).put(&b.pack)).join().unwrap()));
    drop(table);
    assert!(!b.pack.inbox.is_empty() && b.has(&version(1, 3)));
    // forgotten before it was taken in, and made again after
    for grade in [3, 4] {
        assert!(version(4, grade).put(&b.pack) && b.has(&version(4, grade)));
        b.forget(&version(4, grade));
        assert!(b.find(&version(4, grade)).is_none());
    }
    assert!(version(4, 1).put(&b.pack) && b.has(&version(4, 1)));
    b.work();
    assert_eq!((b.has(&version(4, 1)), b.pack.stats().written), (true, 5));
    // everything is removed while some of it is there
    assert!(version(5, 1).put(&b.pack));
    b.shared().clear();
    b.work();
    assert!((1..6).all(|n| b.find(&version(n, 1)).is_none()) && segments(&folder).is_empty());
    // no more than so many, until the writer takes them in: then there is room again
    for turn in 1..3 {
        let taken = (10_000 * turn..10_000 * turn + 5000)
            .filter(|&n| version(n, 1).put(&b.pack))
            .count();
        assert_eq!((taken, b.pack.stats().refused), (4096, 904 * turn));
        b.work();
        assert_eq!((b.pack.stats().textures, b.pack.stats().waiting), (4096 * turn as usize, 0));
    }
    // nor more than may wait in memory
    let options = Options { waiting: 500, ..options() };
    let b = Bench::open(folder.path(), &options);
    assert!(version(100, 5).put(&b.pack) && !version(101, 6).put(&b.pack));
    assert_eq!((b.pack.stats().waiting, b.pack.stats().refused), (500, 1));
}

/// What has waited for minutes, on a PC that slept or in a thread that was stopped,
/// is not written: another viewer may have forgotten its texture, and what said so
/// may have left the disk since.
#[test]
fn what_has_waited_for_minutes_is_not_written() {
    let folder = Folder::new("minutes");
    let mut b = Bench::open(folder.path(), &options());
    let [old, new] = [1, 2].map(|n| Texture::new(n, 1, &[100, 5000]));
    let give = |b: &Bench, age: u64| {
        assert!(old.put(&b.pack));
        let mut given = b.pack.inbox.take(0, &mut b.pack.table_mut()).pop().unwrap();
        given.made -= age;
        assert!(b.pack.inbox.push(given));
    };
    give(&b, SETTLED);
    assert!(b.has(&old) && new.put(&b.pack));
    b.work();
    let stats = b.pack.stats();
    assert_eq!((stats.written, stats.lost, stats.waiting), (1, 1, 0));
    assert!(b.find(&old).is_none() && b.has(&new));
    // some seconds are what they all wait for
    give(&b, 30_000_000);
    b.work();
    assert!(b.pack.stats().written == 2 && b.has(&old));
    // the index was long to read, and tells of a clock that was ahead: that
    // gives another stamp to what waited, not another age
    b.pack.set_ahead(LONG);
    b.forget(&old);
    b.work();
    drop(b);
    let mut b = Bench {
        pack: Arc::new(inner(folder.path(), &options(), KEY)),
        writer: Writer::default(),
    };
    give(&b, SETTLED);
    b.writer.load(&b.pack);
    b.work();
    assert_eq!((b.pack.stats().written, b.pack.stats().lost), (0, 1));
    assert!(b.find(&old).is_none() && b.has(&new));
}

/// The PC sleeps once the writer has looked how long a record has waited, before it
/// is on the disk: after minutes of it, another viewer may have forgotten the texture,
/// and nothing may say so any more. The same for the copy of an old one. (A copy that
/// still waited is simply not made.)
#[test]
fn what_a_stop_brings_minutes_too_late_goes_again() {
    /// The PC stops for so long at the next key that is made: a viewer makes one at
    /// its first write.
    struct Stops(Arc<AtomicU64>);
    impl Seal for Stops {
        fn salt(&self) -> Option<[u8; 16]> {
            Toy(KEY).salt()
        }
        fn key(&self, salt: &[u8; 16]) -> Option<Box<dyn Key>> {
            STOPPED.set(STOPPED.get() + self.0.swap(0, Relaxed));
            Toy(KEY).key(salt)
        }
    }
    let [new, old] = [1, 2].map(|n| Texture::new(n, 1, &[100, 5000]));
    for (time, stays) in [(SETTLED / 2, true), (SETTLED, false)] {
        let (folder, stop) = (Folder::new("too-late"), Arc::new(AtomicU64::new(0)));
        let open = || {
            let mut pack = inner(folder.path(), &options(), KEY);
            pack.seal = Arc::new(Stops(stop.clone()));
            let pack = Arc::new(pack);
            let mut writer = Writer::default();
            writer.load(&pack);
            Bench { pack, writer }
        };
        let mut b = open();
        assert!(old.put(&b.pack));
        b.work();
        drop(b);
        for t in [&new, &old] {
            let mut b = open();
            match b.find(t) {
                Some(found) => assert!(b.pack.queue().renew(&found.sheet, found.at)),
                None => assert!(t.put(&b.pack)),
            }
            stop.store(time, Relaxed);
            b.work();
            assert_eq!((b.pack.stats().written, stop.load(Relaxed)), (1, 0));
            assert_eq!(b.find(t).is_some(), stays);
            drop(b);
            assert_eq!(open().find(t).is_some(), stays);
        }
    }
    // a copy that waited meanwhile is not made, and what it was made of stays
    let folder = Folder::new("too-late");
    let mut b = Bench::open(folder.path(), &options());
    assert!(old.put(&b.pack));
    b.work();
    let found = b.find(&old).unwrap();
    b.writer.act(&b.pack, queue::Step::Renew(found.sheet.clone(), found.at));
    assert!(b.pack.stats().waiting != 0);
    STOPPED.set(STOPPED.get() + 100 * SETTLED);
    b.work();
    let stats = b.pack.stats();
    assert_eq!((stats.waiting, stats.written, stats.copied, stats.lost), (0, 1, 0, 0));
    assert!(b.has(&old) && Bench::open(folder.path(), &options()).has(&old));
    STOPPED.set(0);
}

/// The disk refuses a record, or it has waited for minutes: what the disk has of the
/// same texture answers again, a coarser version of this viewer or one as good that
/// another viewer wrote meanwhile.
#[test]
fn what_the_disk_has_answers_again_when_a_record_is_lost() {
    let folder = Folder::new("answers-again");
    let t = |n: u64, grade: u32| Texture::new(n, grade, &[100, 5000]);
    let [mut a, mut b] = [(); 2].map(|_| Bench::open(folder.path(), &options()));
    for (turn, is_late) in [(0, false), (10, true)] {
        assert!(t(turn, 1).put(&b.pack));
        b.work();
        assert!(t(turn + 1, 1).put(&a.pack));
        a.work();
        assert!(t(turn, 2).put(&b.pack) && t(turn + 1, 1).put(&b.pack));
        if is_late {
            for mut given in b.pack.inbox.take(0, &mut b.pack.table_mut()) {
                given.made -= SETTLED;
                assert!(b.pack.inbox.push(given));
            }
        } else {
            full::after(Some(0));
        }
        b.look();
        full::after(None);
        b.pack.leave_alone(Duration::ZERO);
        assert_eq!((b.pack.stats().lost, b.pack.stats().waiting), (2 + turn / 5, 0));
        assert!(b.has(&t(turn, 1)) && b.has(&t(turn + 1, 1)));
    }
}

/// Everything is removed: from that moment on nothing of it is found, wherever
/// it was, and nothing comes back.
#[test]
fn what_is_cleared_is_gone_at_once() {
    let folder = Folder::new("cleared");
    let mut b = Bench::open(folder.path(), &options());
    let all = [1, 2, 3].map(|n| Texture::new(n, 1, &[100, 5000]));
    // on the disk, on its way there, and just given
    assert!(all[0].put(&b.pack));
    b.work();
    assert!(all[1].put(&b.pack));
    b.step(Instant::now());
    assert!(all[2].put(&b.pack));
    assert!(all.iter().all(|t| b.has(t)));
    b.shared().clear();
    let nothing = |b: &Bench| all.iter().all(|t| b.find(t).is_none()) && b.pack.stats().textures == 0;
    assert!(nothing(&b) && b.pack.stats().waiting == 0);
    b.work();
    assert!(nothing(&b) && segments(&folder).is_empty());
}

/// The files go a moment later: whoever tells the user that all is removed waits for
/// that.
#[test]
fn a_flush_waits_until_what_was_cleared_has_left_the_disk() {
    let folder = Folder::new("cleared-and-flushed");
    let pack = Pack::start(inner(folder.path(), &options(), KEY)).unwrap();
    assert!(pack.wait(LONG));
    for n in 0..3 {
        assert!(Texture::new(n, 1, &[100, 5000]).put(&pack.inner) && pack.flush(LONG));
        assert!(!segments(&folder).is_empty());
        pack.clear();
        assert!(pack.flush(LONG) && segments(&folder).is_empty());
    }
}

/// Two threads made the same texture: the second record is taken while nobody
/// can tell. Its memory goes once the writer has seen it, and whoever waits for
/// all to be written does not wait for ever.
#[test]
fn what_is_not_needed_goes_by_itself() {
    let folder = Folder::new("twice");
    let pack = Pack::start(inner(folder.path(), &options(), KEY)).unwrap();
    assert!(pack.wait(LONG));
    let t = Texture::new(1, 1, &[100]);
    assert!(t.put(&pack.inner) && pack.flush(LONG));
    let bytes = Arc::<[u8]>::from(t.bytes());
    for _ in 0..50 {
        let table = pack.inner.table_mut();
        let put = || queue::put(&pack.inner, &t.as_new(), Box::new(bytes.clone()), None);
        assert!(std::thread::scope(|scope| scope.spawn(put).join().unwrap()));
        drop(table);
        assert!(pack.flush(LONG));
        assert_eq!(pack.stats().waiting, 0);
        let begin = Instant::now();
        while Arc::strong_count(&bytes) > 1 {
            assert!(begin.elapsed() < LONG);
            std::hint::spin_loop();
        }
    }
    assert_eq!(pack.stats().written, 1);
}

/// The writer sleeps as long as there is nothing to do: the first record wakes
/// it, or a texture to forget.
#[test]
fn a_record_wakes_the_writer() {
    let folder = Folder::new("wakes");
    let pack = Pack::start(inner(folder.path(), &options(), KEY)).unwrap();
    assert!(pack.wait(LONG));
    // (what is missing is looked for when it wakes, and not before)
    let wakes = |act: &dyn Fn()| {
        let missed = |within: Duration| {
            let begin = Instant::now();
            while pack.inner.missed.load(Relaxed) && begin.elapsed() < within {
                std::thread::sleep(Duration::from_millis(1));
            }
            pack.inner.missed.load(Relaxed)
        };
        // it may be a while before it has nothing left to do
        let begin = Instant::now();
        while begin.elapsed() < LONG {
            pack.inner.queue().looked = None;
            pack.inner.missed.store(true, Relaxed);
            if missed(Duration::from_millis(100)) {
                act();
                return !missed(LONG);
            }
        }
        panic!("it does not sleep");
    };
    let t = Texture::new(1, 1, &[100]);
    let acts: [&dyn Fn(); 2] = [&|| assert!(t.put(&pack.inner)), &|| pack.forget(&t.id)];
    for act in acts {
        assert!(wakes(act));
        assert!(pack.flush(LONG));
        pack.inner.kept.store(false, Relaxed);
    }
}

/// Between the hands of its maker and the disk there is no moment when a texture
/// is not there.
#[test]
fn what_is_being_written_is_always_there() {
    let folder = Folder::new("always");
    let pack = Pack::start(inner(folder.path(), &options(), KEY)).unwrap();
    assert!(pack.wait(LONG));
    pack.inner.queue().hurry = 1;
    let (begin, over) = (Instant::now(), AtomicBool::new(false));
    let give = |mut n: u64| {
        let last = n + 100;
        while pack.stats().written < 300 || n < last {
            assert!(begin.elapsed() < LONG, "{:?}", pack.stats());
            let t = Texture::new(n, 1, &[100, 60_000]);
            if !t.put(&pack.inner) {
                // too much waits: the disk has other things to do
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            n += 1;
            for _ in 0..20 {
                assert!(!matches!(pack.ask(&t.id), Answer::Absent), "texture {n}");
            }
            assert!(t.check(pack.find(&t.id)));
        }
    };
    std::thread::scope(|scope| {
        // a thread that is often stopped with the queue in hand
        scope.spawn(|| {
            while !over.load(Relaxed) {
                let queue = pack.inner.queue();
                std::thread::sleep(Duration::from_millis(1));
                drop(queue);
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        let givers = [0, 1_000_000, 2_000_000].map(|n| scope.spawn(move || give(n)));
        let done = givers.map(|giver| giver.join().is_ok());
        over.store(true, Relaxed);
        assert_eq!(done, [true; 3]);
    });
}

/// The viewer is told once of the thread that writes, by that thread, once it has
/// read the index: the viewer makes it a slow one there, and waits for the index.
/// The pack's threads have the name that they were given.
#[test]
fn the_writer_says_that_it_starts() {
    static TOLD: Mutex<Vec<(&str, Option<String>)>> = Mutex::new(Vec::new());

    fn told(what: &'static str) {
        let name = std::thread::current().name().map(Into::into);
        TOLD.lock().unwrap().push((what, name));
    }

    /// Notes the keys that are asked for, which is how an index gets read: that of
    /// two segments, by two threads.
    struct Noting;

    impl Seal for Noting {
        fn salt(&self) -> Option<[u8; 16]> {
            Toy(KEY).salt()
        }

        fn key(&self, salt: &[u8; 16]) -> Option<Box<dyn Key>> {
            told("reads");
            let begin = Instant::now();
            while TOLD.lock().unwrap().len() < 2 && begin.elapsed() < LONG {
                std::thread::sleep(Duration::from_millis(1));
            }
            Toy(KEY).key(salt)
        }
    }

    let folder = Folder::new("started");
    let all = [1, 2].map(|n| Texture::new(n, 1, &[100]));
    let mut viewers = [(); 2].map(|_| Bench::open(folder.path(), &options()));
    for (viewer, t) in viewers.iter_mut().zip(&all) {
        t.put(&viewer.pack);
        viewer.work();
    }
    let options = Options {
        name: "of-this-pack",
        started: Some(|| told("starts")),
        ..options()
    };
    let pack = Pack::open(folder.path(), Arc::new(Noting), &options).unwrap();
    assert!(pack.wait(LONG) && all.iter().all(|t| t.check(pack.find(&t.id))));
    pack.close(LONG);
    let told = ["reads", "reads", "starts"].map(|what| (what, Some("of-this-pack".to_owned())));
    assert_eq!(*TOLD.lock().unwrap(), told);
}

/// Memory for the next blocks and the next reads is given back when nothing has
/// been written for a while.
#[test]
fn memory_kept_for_later_is_given_back() {
    let folder = Folder::new("memory");
    let mut b = Bench::open(folder.path(), &options());
    let t = Texture::new(1, 1, &[100, 70_000]);
    t.put(&b.pack);
    b.work();
    assert!(b.has(&t));
    let step = |b: &Bench, ms: u64| b.step(at(ms));
    assert_eq!((b.writer.kept(), b.pack.kept_for_reads()), (true, 1));
    assert!(wait(step(&b, 0)).is_some_and(|t| t <= Duration::from_secs(5)));
    let trim = step(&b, 6000);
    assert!(matches!(trim, Step::Trim));
    b.writer.act(&b.pack, trim);
    assert_eq!((b.writer.kept(), b.pack.kept_for_reads()), (false, 0));
    assert!(wait(step(&b, 7000)).is_none());
    // a read alone is enough to have some to give back
    assert!(b.has(&t));
    assert!(wait(step(&b, 1000)).is_some());
    assert!(matches!(step(&b, 20_000), Step::Trim));
    // and it is never more than 32 MB, with what that read left
    for _ in 0..40 {
        b.pack.give_back(pages::Pages::new(1 << 20));
    }
    assert_eq!(b.pack.kept_for_reads(), 1 + 31);
}

/// Two threads wait for the writer: the one that gives up first does not take the
/// hurry away from the other.
#[test]
fn two_threads_wait_for_the_writer() {
    let folder = Folder::new("two-wait");
    let mut b = Bench::open(folder.path(), &options());
    assert!(Texture::new(1, 1, &[1000]).put(&b.pack));
    let pack = b.shared();
    std::thread::scope(|scope| {
        let one = scope.spawn(|| pack.flush(LONG));
        while !b.pack.queue().is_hurried() {
            std::thread::yield_now();
        }
        assert!(!pack.flush(Duration::ZERO));
        let is_hurried = b.pack.queue().is_hurried();
        b.work();
        assert!(one.join().unwrap() && is_hurried);
    });
}

/// Whoever forgets a texture, or all of them, waits for the threads that look in the
/// table: nobody else waits for them meanwhile.
#[test]
fn a_flush_keeps_its_time_while_textures_are_forgotten() {
    let folder = Folder::new("keeps-time");
    for all in [false, true] {
        let b = Bench::open(folder.path(), &options());
        let [one, two] = [(); 2].map(|_| b.shared());
        let table = b.pack.table();
        std::thread::scope(|scope| {
            scope.spawn(move || if all { one.clear() } else { one.forget(&[0; 16]) });
            std::thread::sleep(Duration::from_millis(50));
            let (done, told) = mpsc::channel();
            scope.spawn(move || done.send(two.flush(Duration::ZERO)));
            let is_back = told.recv_timeout(LONG).is_ok();
            drop(table);
            assert!(is_back, "{all}");
        });
    }
}

/// The system ends the thread of a pack only once the reads that it gave up are over,
/// which may take as long as the disk wants: the exit does not wait for that.
#[test]
fn the_exit_does_not_wait_for_the_end_of_the_thread() {
    /// Whether the thread may end.
    static MAY: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

    /// What a thread has to wait for once it has done all that it was made for.
    struct Under;

    impl Drop for Under {
        fn drop(&mut self) {
            drop(MAY.1.wait_timeout_while(MAY.0.lock().unwrap(), LONG, |may| !*may).unwrap());
        }
    }

    thread_local!(static WAY: Under = const { Under });
    let folder = Folder::new("ends");
    let options = Options {
        started: Some(|| WAY.with(|_| {})),
        ..options()
    };
    let pack = Pack::start(inner(folder.path(), &options, KEY)).unwrap();
    assert!(pack.wait(LONG));
    let begin = Instant::now();
    pack.close(LONG);
    assert!(begin.elapsed() < LONG);
    *MAY.0.lock().unwrap() = true;
    MAY.1.notify_all();
}

/// Each thing asked for is done once `flush` is back: written, a smaller
/// budget, nothing left; and the pack goes on, for another viewer too.
#[test]
fn settings_and_exit() {
    let folder = Folder::new("settings");
    let options = Options {
        budget: 12 << 20,
        ..options()
    };
    let open = || {
        let pack = Pack::start(inner(folder.path(), &options, KEY)).unwrap();
        assert!(pack.wait(LONG));
        pack
    };
    let all: Vec<Texture> = (0..40).map(|n| Texture::new(n, 1, &[100, 62_000])).collect();
    let ids: Vec<Id> = all.iter().map(|t| t.id).collect();
    let has = |pack: &Pack, i: usize| all[i].check(pack.find(&ids[i]));
    let count = |pack: &Pack| {
        let answers = loop {
            let answers = pack.ask_all(&ids);
            if !answers.iter().any(|a| matches!(a, Answer::Unknown)) {
                break answers;
            }
            // the writer had the table at that moment
            std::thread::yield_now();
        };
        let here = answers.into_iter().zip(&all).filter_map(|(answer, t)| match answer {
            Answer::Here(found) => Some(t.check(Some(found))),
            _ => None,
        });
        here.filter(|&right| right).count()
    };
    // (it is told when this is done, and does not find out at the end of its time)
    let flush = |pack: &Pack| {
        let begin = Instant::now();
        pack.flush(LONG) && begin.elapsed() < LONG
    };
    let pack = open();
    for t in &all {
        assert!(t.put(&pack.inner));
    }
    assert!(flush(&pack));
    let stats = pack.stats();
    assert_eq!((stats.written, stats.waiting, count(&pack)), (40, 0, 40));
    let other = open();
    assert_eq!(count(&other), 40);
    // of three segments the newest one stays
    pack.set_budget(5 << 18);
    assert!(flush(&pack) && (1..=5 << 18).contains(&pack.bytes()));
    assert_eq!(pack.bytes(), pack.stats().bytes);
    assert!((1..20).contains(&count(&pack)) && has(&pack, 39) && !has(&pack, 0));
    pack.clear();
    assert!(flush(&pack) && segments(&folder).is_empty() && count(&pack) == 0);
    // what was removed under another viewer is still right, or gone
    count(&other);
    // what waits at the exit is written
    assert!(all[0].put(&pack.inner));
    pack.close(LONG);
    let pack = open();
    assert!(count(&pack) == 1 && has(&pack, 0));
}
