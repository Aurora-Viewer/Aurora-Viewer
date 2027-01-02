//! The priorities at which the threads of the pack work, seen from the keys that
//! they make: one for each run that is read, and for each that is begun.

use super::*;
use crate::priority::tests::{become_, mine, priority_of};
use std::sync::atomic::AtomicUsize;
use std::thread::ThreadId;

/// Notes who makes the keys, at which priority, and keeps each of them until
/// `enough` says so of all that was noted.
struct Noting {
    seen: Arc<Mutex<Vec<(ThreadId, i32)>>>,
    enough: fn(&[(ThreadId, i32)]) -> bool,
}

impl Seal for Noting {
    fn salt(&self) -> Option<[u8; 16]> {
        Toy(KEY).salt()
    }

    fn key(&self, salt: &[u8; 16]) -> Option<Box<dyn Key>> {
        let me = std::thread::current().id();
        let note = || {
            let mut seen = self.seen.lock().unwrap();
            if seen.iter().rfind(|s| s.0 == me) != Some(&(me, mine())) {
                seen.push((me, mine()));
            }
            (self.enough)(&seen)
        };
        let begin = Instant::now();
        while !note() && begin.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(1));
        }
        Toy(KEY).key(salt)
    }
}

/// The index of a large pack is some dozens of files, and whoever arrives waits
/// for it. Each may take the system seconds to open on a busy PC: several
/// threads read them, and quick ones.
#[test]
fn the_index_is_read_by_several_quick_threads() {
    let folder = Folder::new("readers");
    // (each viewer writes in a segment of its own while the others are there)
    let mut viewers: Vec<_> = (0..8).map(|_| Bench::open(folder.path(), &options())).collect();
    for (n, viewer) in viewers.iter_mut().enumerate() {
        Texture::new(n as u64, 1, &[100]).put(&viewer.pack);
        viewer.work();
    }
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seal = Noting {
        seen: seen.clone(),
        enough: |seen| seen.iter().filter(|s| s.1 == 1).count() >= 4,
    };
    let pack = Pack::open(folder.path(), Arc::new(seal), &options()).unwrap();
    assert!(pack.wait(LONG));
    assert_eq!(pack.stats().textures, 8);
    let seen = seen.lock().unwrap();
    assert!(seen.iter().filter(|s| s.1 == 1).count() >= 4, "{seen:?}");
}

/// The folder of the next test, for what it does when the pack's thread starts.
static QUICK: Mutex<PathBuf> = Mutex::new(PathBuf::new());

/// A new viewer begins a run there.
fn write(n: u64) {
    let mut other = Bench::open(&QUICK.lock().unwrap(), &options());
    assert!(Texture::new(n, 1, &[100]).put(&other.pack));
    other.work();
}

/// The viewer makes the pack's thread one of its slow ones. It works like most
/// threads all the same, and goes above them while others wait for it, whatever
/// it was doing: from its first look at the folder on.
#[test]
fn the_writer_is_quick_when_it_is_waited_for() {
    let folder = Folder::new("quick");
    *QUICK.lock().unwrap() = folder.path().into();
    write(1);
    let settings = Options {
        started: Some(|| {
            write(2);
            become_(-1);
        }),
        ..options()
    };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seal = Noting {
        seen: seen.clone(),
        // the second key goes on once somebody waits for it
        enough: |seen| seen.len() != 2,
    };
    let pack = Pack::open(folder.path(), Arc::new(seal), &settings).unwrap();
    // it is told that a texture is missing: true once it begins to look for it
    let look = || {
        pack.inner.queue().looked = None;
        pack.inner.missed.store(true, Relaxed);
        pack.inner.wake();
    };
    let looks = || {
        look();
        until(&|| !pack.inner.missed.load(Relaxed))
    };
    assert!(pack.wait(LONG));
    // (it may have begun to look for the other run already)
    assert_eq!(seen.lock().unwrap()[0].1, 1, "the index is read");
    let mut known = 1;
    // the priorities it had since the last time
    let mut next = |again: &dyn Fn()| {
        let new = || {
            again();
            seen.lock().unwrap().len() > known
        };
        until(&new);
        let new: Vec<i32> = seen.lock().unwrap()[known..].iter().map(|s| s.1).collect();
        known += new.len();
        new
    };
    assert_eq!(next(&look), [0], "nobody waits");
    assert!(Texture::new(3, 1, &[100]).put(&pack.inner) && pack.flush(LONG));
    assert_eq!(next(&|| ()), [1], "somebody waits, in the middle of it");
    // (what it began before that is no longer under way when there is a run to find;
    // it looks as often as it takes: another program may hold a new file)
    assert!(looks());
    write(4);
    assert_eq!(next(&look), [0], "nobody waits any more");
    pack.inner.queue().hurry = 1;
    assert!(looks());
    write(5);
    assert_eq!(next(&look), [1], "it sees by itself that somebody waits");
}

/// Somebody waits for the writer from its first moment on: once nobody does, it
/// is as quick as it was made, and no more.
#[test]
fn whoever_waits_at_the_start_does_not_make_the_writer_quick_for_good() {
    /// How many times somebody waited.
    static WAITED: AtomicUsize = AtomicUsize::new(0);
    let folder = Folder::new("given");
    let settings = Options {
        started: Some(|| {
            let before = WAITED.load(Relaxed);
            assert!(until(&|| WAITED.load(Relaxed) > before + 1));
        }),
        ..options()
    };
    let pack = Pack::open(folder.path(), Arc::new(Toy(KEY)), &settings).unwrap();
    let wait = || {
        pack.flush(Duration::ZERO);
        WAITED.fetch_add(1, Relaxed);
    };
    assert!(until(&|| {
        wait();
        pack.inner.queue().settled
    }));
    (0..100).for_each(|_| {
        wait();
        std::thread::sleep(Duration::from_millis(1));
    });
    let writer = pack.writer.as_ref().unwrap();
    assert!(until(&|| priority_of(writer) == 0));
}
