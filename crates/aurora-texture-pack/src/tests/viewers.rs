//! Several threads, several viewers on one folder, and the index that is still
//! being read.

use super::*;
use std::collections::HashSet;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};
use std::time::Instant;

/// Two viewers write two versions of a texture without knowing of each other:
/// the better one is kept, whichever is seen last.
#[test]
fn the_better_version_is_kept_whoever_wrote_it() {
    let folder = Folder::new("better");
    let version = |grade: u32| Texture::new(5, grade, &[100, 3000 * grade]);
    let mut two = [(); 2].map(|_| Bench::open(folder.path(), &options()));
    for (b, grade) in two.iter_mut().zip([1, 2]).rev() {
        version(grade).put(&b.pack);
        b.work();
        assert_eq!(b.pack.stats().written, 1);
    }
    for _ in 0..2 {
        for b in &mut two {
            b.look();
            assert!(b.has(&version(2)));
        }
        assert!(Bench::open(folder.path(), &options()).has(&version(2)));
    }
}

/// What another viewer wrote is found after a look at the folder. A texture that
/// is missing asks for one, four times a second at most.
#[test]
fn what_another_viewer_wrote_is_found() {
    let folder = Folder::new("elsewhere");
    let [mut a, mut b] = [(); 2].map(|_| Bench::open(folder.path(), &options()));
    let t = Texture::new(1, 1, &[100, 5000]);
    t.put(&b.pack);
    b.work();
    a.work();
    assert!(!a.has(&t), "nothing was missing yet");
    a.work();
    assert!(a.has(&t));
    // (how long it took decides when the next one is)
    assert!(a.pack.queue().looked.is_some_and(|(_, took)| !took.is_zero()));
    let looks = |now: Instant| {
        a.find_id(&[9; 16]);
        matches!(a.step(now), Step::Look)
    };
    let now = Instant::now() + LONG;
    let after = [0, 200, 250, 300, 500].map(|ms| looks(now + Duration::from_millis(ms)));
    assert_eq!(after, [true, false, true, false, true]);
}

/// Two viewers find the same segment with room left: one of them writes there,
/// the other elsewhere.
#[test]
fn two_viewers_never_write_in_one_segment() {
    let folder = Folder::new("alone");
    let all: Vec<Texture> = (0..7).map(|n| Texture::new(n, 1, &[100, 5000])).collect();
    let mut before = Bench::open(folder.path(), &options());
    all[0].put(&before.pack);
    before.work();
    drop(before);
    let mut two = [(); 2].map(|_| Bench::open(folder.path(), &options()));
    for (n, t) in all.iter().enumerate().skip(1) {
        t.put(&two[n % 2].pack);
        two[n % 2].work();
    }
    assert_eq!(segments(&folder).len(), 2);
    let b = Bench::open(folder.path(), &options());
    assert!(all.iter().all(|t| b.has(t)));
}

/// Another viewer has just forgotten a texture: neither the copy of an old
/// record that is still read is written, nor a new one that was begun before.
#[test]
fn what_another_viewer_forgot_is_not_written() {
    let folder = Folder::new("forgotten-elsewhere");
    let [mut a, mut b] = [(); 2].map(|_| Bench::open(folder.path(), &options()));
    let [t, kept] = [1, 2].map(|n| Texture::new(n, 1, &[100, 5000]));
    for t in [&t, &kept] {
        t.put(&a.pack);
    }
    a.work();
    b.look();
    a.forget(&t);
    a.work();
    for t in [&t, &kept] {
        let found = b.find(t).expect("it has not looked since");
        b.pack.queue().renew(&found.sheet, found.at);
    }
    b.work();
    let stats = b.pack.stats();
    assert_eq!((stats.copied, stats.written), (1, 1));
    assert!(b.find(&t).is_none() && b.has(&kept));
    // and one that was made before is over, whether this is learnt before it is
    // written or after
    for written in [1, 2] {
        t.put(&b.pack);
        a.forget(&t);
        a.work();
        if written == 1 {
            b.pack.missed.store(true, Relaxed);
            b.pack.queue().looked = None;
            b.writer.work(&b.pack, false);
        }
        b.work();
        assert_eq!(b.pack.stats().written, written);
        b.look();
        assert!(b.find(&t).is_none());
    }
}

/// Another viewer forgets textures while this one starts. What was made before is
/// over, whether the index says so or a later look, and what was made after stays:
/// both go by the same clock.
#[test]
fn what_another_viewer_forgets_while_the_index_is_read_stays_forgotten() {
    let folder = Folder::new("forgotten-meanwhile");
    let [before, later, after] = [1, 2, 3].map(|n| Texture::new(n, 1, &[100, 5000]));
    let mut b = Bench::open(folder.path(), &options());
    let mut a = Bench {
        pack: Arc::new(inner(folder.path(), &options(), KEY)),
        writer: Writer::default(),
    };
    assert!(before.put(&a.pack) && later.put(&a.pack));
    b.forget(&before);
    b.forget(&after);
    b.work();
    assert!(after.put(&a.pack));
    // this one is not written yet when the index is read
    b.forget(&later);
    a.writer.load(&a.pack);
    a.work();
    let here = |a: &Bench| [&before, &later, &after].map(|t| a.find(t).is_some());
    assert_eq!(here(&a), [false, true, true]);
    b.work();
    a.look();
    assert_eq!(here(&a), [false, false, true]);
    assert_eq!(here(&Bench::open(folder.path(), &options())), [false, false, true]);
}

/// A viewer gives a thousand records at once, and another one, which has not looked
/// since, forgets the last of them: that comes after.
#[test]
fn many_records_at_once_are_not_ahead_of_the_clock() {
    let folder = Folder::new("at-once");
    let [mut a, mut b] = [(); 2].map(|_| Bench::open(folder.path(), &options()));
    let all: Vec<Texture> = (0..1000).map(|n| Texture::new(n, 1, &[100])).collect();
    assert!(all.iter().all(|t| t.put(&b.pack)));
    a.forget(&all[999]);
    a.work();
    b.work();
    b.look();
    a.look();
    for b in [&a, &b, &Bench::open(folder.path(), &options())] {
        assert!(b.find(&all[999]).is_none() && b.has(&all[998]));
    }
}

/// Another viewer has removed everything since this one looked: what is forgotten then
/// is not said in a file that is gone.
#[test]
fn what_is_forgotten_after_all_was_removed_is_said() {
    let folder = Folder::new("gone-since");
    let [mine, t] = [1, 2].map(|n| Texture::new(n, 1, &[100, 5000]));
    let mut b = Bench::open(folder.path(), &options());
    assert!(mine.put(&b.pack));
    b.work();
    let mut a = Bench::open(folder.path(), &options());
    a.shared().clear();
    a.work();
    assert!(t.put(&a.pack));
    a.work();
    b.forget(&t);
    b.work();
    a.look();
    assert!(a.find(&t).is_none());
    drop((a, b));
    assert!(Bench::open(folder.path(), &options()).find(&t).is_none());
}

/// What a pack takes on the disk is known as soon as its index is.
#[test]
fn the_index_says_how_much_there_is() {
    let folder = Folder::new("known");
    let options = Options {
        budget: 64 * SEGMENT,
        ..options()
    };
    let mut b = Bench::open(folder.path(), &options);
    for n in 0..30 {
        Texture::new(n, 1, &[100, 62_000]).put(&b.pack);
    }
    b.work();
    let pack = Arc::new(inner(folder.path(), &options, KEY));
    let known = pack.read_index();
    let stats = pack.stats();
    assert_eq!((known.len(), stats.segments, stats.textures), (2, 2, 30));
    assert_eq!((stats.bytes, pack.wait(Duration::ZERO)), (b.pack.stats().bytes, true));
}

/// A frame asks thousands of times while another thread has the table: it never
/// waits, does not try for long each time, and knows again as soon as it is free.
#[test]
fn a_frame_does_not_wait_for_the_table() {
    let folder = Folder::new("table");
    let mut b = Bench::open(folder.path(), &options());
    let t = Texture::new(1, 1, &[100]);
    t.put(&b.pack);
    b.work();
    std::thread::scope(|scope| {
        let table = b.pack.table_mut();
        #[cfg(windows)]
        assert_eq!(priority::tests::mine(), 1, "a thread that has lost its processor has the table");
        let asked = scope.spawn(|| (0..5000).all(|_| b.pack.table_now().is_none()));
        assert!(asked.join().unwrap());
        drop(table);
    });
    assert!(b.has(&t));
}

/// Before the index is read nothing is said to be absent, and what is found can
/// be used.
#[test]
fn nothing_is_absent_before_the_index_is_read() {
    let folder = Folder::new("unknown");
    let t = Texture::new(3, 1, &[100, 5000]);
    let mut b = Bench::open(folder.path(), &options());
    t.put(&b.pack);
    b.work();
    drop(b);
    // (this thread may be stopped for longer than an index may take)
    let mut pack = inner(folder.path(), &options(), KEY);
    pack.opened_later(LONG);
    let pack = Arc::new(pack);
    let ask = || {
        let letter = |answer: Answer| match answer {
            Answer::Unknown => 'u',
            Answer::Absent => 'a',
            Answer::Here(_) => 'h',
        };
        answers(&pack, pack.table_now(), &[t.id, [0; 16]]).map(letter).collect::<String>()
    };
    assert_eq!(ask(), "uu");
    assert!(!pack.wait(Duration::from_millis(5)));
    // made before the index is read: it counts all the same
    let better = Texture::new(3, 2, &[100, 6000]);
    let same = Texture::new(4, 1, &[10]);
    assert!(better.put(&pack) && same.put(&pack));
    assert_eq!(ask(), "hu");
    let mut b = Bench {
        pack: pack.clone(),
        writer: Writer::default(),
    };
    b.writer.load(&pack);
    assert_eq!((ask().as_str(), pack.wait(Duration::ZERO)), ("ha", true));
    b.work();
    assert!(b.has(&better) && b.has(&same));
    // an index that takes too long is not waited for: what is not found counts
    // as absent
    let mut slow = inner(folder.path(), &options(), KEY);
    slow.opened_long_ago();
    let slow = Arc::new(slow);
    let answer = answers(&slow, slow.table_now(), &[t.id]).next();
    assert!(matches!(answer, Some(Answer::Absent)));
    // not even by who may wait, a texture after the other: that would be twenty
    // times as long
    let slow = Pack { inner: slow, writer: None };
    let asked = Instant::now();
    assert!((0..20).all(|_| slow.find(&t.id).is_none()));
    assert!(asked.elapsed() < 10 * crate::pack::PATIENCE);
    // nor is the table then: who reads the index has it for a whole segment
    let table = slow.inner.table_mut();
    let (told, answer) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| told.send(slow.find(&t.id).is_none()));
        let answer = answer.recv_timeout(LONG);
        drop(table);
        assert_eq!(answer, Ok(true));
    });
    // nor is a table that somebody else has
    let table = pack.table_mut();
    let elsewhere = std::thread::scope(|scope| scope.spawn(|| pack.table_now().is_none()).join());
    assert!(elsewhere.unwrap());
    drop(table);
}

/// The PC's clock was a year ahead when the pack was written, and is right again.
/// What is given or forgotten while the index is being read comes after all that it
/// tells of, whatever the stamps say.
#[test]
fn a_clock_set_back_does_not_undo_what_comes_before_the_index() {
    let folder = Folder::new("set-back");
    let t = |n: u64, grade: u32| Texture::new(n, grade, &[100, 5000]);
    let mut b = Bench::open(folder.path(), &options());
    b.pack.set_ahead(Duration::from_secs(365 * 86_400));
    assert!((1..=5).all(|n| t(n, 3).put(&b.pack)));
    b.work();
    b.forget(&t(1, 3));
    b.work();
    drop(b);
    let mut b = Bench {
        pack: Arc::new(inner(folder.path(), &options(), KEY)),
        writer: Writer::default(),
    };
    // made again after it was forgotten in that year
    assert!(t(1, 1).put(&b.pack));
    // forgotten; forgotten, then made again; made, then forgotten
    b.forget(&t(2, 3));
    b.forget(&t(3, 3));
    assert!(t(3, 1).put(&b.pack) && t(4, 4).put(&b.pack));
    b.forget(&t(4, 4));
    // made, and forgotten as soon as the index is read
    assert!(t(5, 4).put(&b.pack));
    b.writer.load(&b.pack);
    b.forget(&t(5, 4));
    let left = |b: &Bench| (1..=5).map(|n| b.find(&t(n, 0)).map(|found| found.grade())).collect::<Vec<_>>();
    let right = [Some(1), None, Some(1), None, None];
    // (at once: nothing was taken in since)
    assert_eq!(left(&b), right);
    b.work();
    assert_eq!(left(&b), right);
    assert!(b.has(&t(1, 1)) && b.has(&t(3, 1)) && b.pack.stats().waiting == 0);
    drop(b);
    assert_eq!(left(&Bench::open(folder.path(), &options())), right);
}

/// Everything is asked at once while the index is being read, again and again:
/// nobody waits in a circle.
#[test]
fn figures_while_the_index_is_read() {
    const TURNS: usize = 60;
    let folder = Folder::new("figures");
    let mut b = Bench::open(folder.path(), &options());
    for n in 0..50 {
        Texture::new(n, 1, &[100, 5000]).put(&b.pack);
    }
    b.work();
    drop(b);
    let (done, turns) = std::sync::mpsc::channel();
    let path = folder.path().to_owned();
    let all = std::thread::spawn(move || {
        for _ in 0..TURNS {
            let pack = Pack::start(inner(&path, &options(), KEY)).unwrap();
            let ask = || {
                while !pack.ready() {
                    pack.stats();
                    pack.ask(&[0; 16]);
                    pack.forget(&[1; 16]);
                    Texture::new(100, 1, &[9]).put(&pack.inner);
                    pack.flush(Duration::ZERO);
                }
            };
            std::thread::scope(|scope| [(); 3].map(|_| scope.spawn(ask)).map(drop));
            pack.close(Duration::ZERO);
            done.send(()).unwrap();
        }
    });
    for turn in 0..TURNS {
        assert!(turns.recv_timeout(LONG).is_ok(), "stuck in turn {turn}");
    }
    all.join().unwrap();
}

#[test]
fn many_threads() {
    let folder = Folder::new("threads");
    let options = Options {
        budget: 3 << 20,
        waiting: 3 << 19,
        ..Options::default()
    };
    let pack = Pack::start(inner(folder.path(), &options, KEY)).unwrap();
    let texture = |n: usize| {
        let last = [600, 6000, 75_000][n % 3];
        Texture::new(50_000 + n as u64, 1 + n as u32 % 3, &[100, 3000, last])
    };
    let (over, reads, forgotten) = (AtomicBool::new(false), AtomicUsize::new(0), AtomicU64::new(0));
    // one for two that are written: a writer that hardly gets a processor would
    // otherwise find nothing left of what it has to write
    let may_forget = || forgotten.load(Relaxed) < pack.stats().written / 2;
    let live = |me: u64| {
        let mut rng = Rng(me * 31 + 5);
        while !over.load(Relaxed) {
            let t = texture(rng.below(400));
            match rng.below(if me < 2 { 3 } else { 1 }) {
                1 => {
                    if pack.wants(&t.id, t.grade) {
                        t.put(&pack.inner);
                    }
                }
                2 if rng.below(10) == 0 && may_forget() => {
                    forgotten.fetch_add(1, Relaxed);
                    pack.forget(&t.id);
                }
                _ => {
                    let right = t.check(pack.find(&t.id));
                    reads.fetch_add(usize::from(right), Relaxed);
                }
            }
        }
    };
    let begin = Instant::now();
    // until enough was done, however long this PC takes for it: what is slow
    // moves, what is stuck does not
    let done = || (reads.load(Relaxed), pack.stats().written);
    let enough = || begin.elapsed() > Duration::from_secs(1) && done().0 > 200 && done().1 > 100;
    std::thread::scope(|scope| {
        for me in 0..8 {
            scope.spawn(move || live(me));
        }
        let (mut last, mut since) = (done(), begin);
        while !enough() && since.elapsed() < LONG {
            std::thread::sleep(Duration::from_millis(20));
            if done() != last {
                (last, since) = (done(), Instant::now());
            }
        }
        over.store(true, Relaxed);
    });
    let stats = pack.stats();
    assert!(enough() && stats.damaged == 0, "{} reads, {stats:?}", reads.load(Relaxed));
    // it stops in time, with what waits written (all the others may have been
    // forgotten by now, when the disk is slow)
    let last = [1, 2, 3, 4].map(|n| Texture::new(n, 1, &[100, 3000, 6000]));
    let begin = Instant::now();
    for t in &last {
        while !t.put(&pack.inner) && begin.elapsed() < LONG {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    pack.close(LONG);
    assert!(begin.elapsed() < LONG);
    let pack = Pack::start(inner(folder.path(), &options, KEY)).unwrap();
    assert!(pack.wait(LONG));
    let here = |t: &Texture| t.check(pack.find(&t.id));
    let count = (0..400).filter(|&n| here(&texture(n))).count();
    let stats = pack.stats();
    assert_eq!((stats.textures, stats.damaged), (count + last.len(), 0));
    assert!(last.iter().all(here));
}

/// How much the viewers of [`several_viewers`] do.
struct Life {
    sizes: Sizes,
    budget: u64,
    waiting: usize,
    /// The last part of their textures.
    last: [u32; 3],
    /// They stop after this, once all of them have seen what others wrote.
    least: Duration,
}

/// The viewers that live to the end.
const STAY: [u64; 3] = [1, 2, 3];
/// Whose textures all of them write.
const EVERYBODY: u64 = 9;
/// Textures of the others that a viewer has to see.
const MET: usize = 5;

impl Life {
    fn new(real: bool) -> Life {
        if real {
            Life {
                sizes: Sizes::default(),
                budget: 96 << 20,
                waiting: 32 << 20,
                last: [20_000, 200_000, 900_000],
                least: Duration::from_secs(5),
            }
        } else {
            Life {
                sizes: SMALL,
                budget: 6 << 20,
                waiting: 2 << 20,
                last: [1200, 12_000, 56_000],
                least: Duration::from_secs(1),
            }
        }
    }

    fn inner(&self, folder: &Path) -> Inner {
        let options = Options {
            budget: self.budget,
            waiting: self.waiting,
            ..Options::default()
        };
        let mut inner = inner(folder, &options, KEY);
        inner.sizes = self.sizes;
        inner
    }

    /// Four viewers write at the same time: beyond the budget there are the
    /// segments they are writing in, which cannot leave.
    fn most(&self) -> u64 {
        self.budget + 5 * self.sizes.segment.0
    }

    /// Texture `n` of a viewer: its number comes back with it.
    fn texture(&self, who: u64, n: u64) -> Texture {
        let number = who << 32 | n;
        Texture {
            meta: number.to_le_bytes().into(),
            ..Texture::new(number, 1, &[100, 5000, self.last[n as usize % 3]])
        }
    }

    /// Writes textures, some of which others write too, and reads whatever is
    /// there. Every byte read is checked.
    fn live(&self, folder: &Path, me: u64) {
        let pack = Pack::start(self.inner(&folder.join("pack"))).unwrap();
        let mut rng = Rng(me * 7919 + 1);
        let (begin, mut own, mut others) = (Instant::now(), 0, HashSet::new());
        let met = |who: u64| folder.join(format!("met-{who}"));
        let (mut steps, mut since) = (0, begin);
        // nobody leaves before all have met: the PC may stop one of them for
        // seconds, while the others write all they have to
        loop {
            let all = STAY.iter().filter(|&&who| met(who).exists()).count();
            if all == STAY.len() && begin.elapsed() >= self.least {
                break;
            }
            // towards that, each step may take long
            if all + others.len().min(MET) > steps {
                (steps, since) = (all + others.len().min(MET), Instant::now());
            }
            let stats = pack.stats();
            assert!(since.elapsed() < LONG, "viewer {me} saw {} of the others: {stats:?}", others.len());
            assert!(stats.bytes <= self.most(), "viewer {me}: {stats:?}");
            // its own, and one in four that is everybody's; never twice the
            // same number for its own: two textures with one id would be the
            // caller's mistake
            let t = if rng.below(4) == 0 {
                self.texture(EVERYBODY, rng.below(40) as u64)
            } else {
                own += 1;
                self.texture(me, own)
            };
            t.put(&pack.inner);
            // some that are there, and some that may be
            let there = pack.inner.table().ids();
            let any = [1, 2, 3, 4, EVERYBODY].map(|who| self.texture(who, rng.below(40) as u64).id);
            let some: Vec<Id> = (0..4).filter_map(|_| there.get(rng.below(there.len())).copied()).collect();
            for id in some.into_iter().chain(any) {
                let Answer::Here(found) = pack.ask(&id) else { continue };
                let number = u64::from_le_bytes(found.meta().try_into().unwrap());
                let (who, n) = (number >> 32, number & 0xffff_ffff);
                let t = self.texture(who, n);
                assert_eq!(t.id, id);
                if t.check(Some(found)) && who != me && who != EVERYBODY && others.insert(number) && others.len() == MET {
                    std::fs::write(met(me), []).unwrap();
                }
            }
            if rng.below(30) == 0 {
                pack.forget(&self.texture(EVERYBODY, rng.below(40) as u64).id);
            }
        }
        assert_eq!(pack.stats().damaged, 0, "nothing was damaged");
        pack.close(LONG);
    }
}

/// Says to a process of this test which viewer it is, how it lives and where.
const VIEWER: &str = "AURORA_TEXTURE_PACK_TEST";

/// Another viewer, which is this same test in a process of its own; it does not
/// outlive this.
struct Other(Child);

impl Other {
    fn new(test: &str, me: u64, folder: &Path) -> Other {
        let test = format!("{}::{test}", module_path!().split_once("::").unwrap().1);
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args(["--exact", "--include-ignored", "--nocapture", &test]);
        command.env(VIEWER, format!("{me} {}", folder.display()));
        command.stdout(Stdio::null()).stderr(Stdio::piped());
        Other(command.spawn().unwrap())
    }
}

impl Drop for Other {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn viewers(test: &str, real: bool) {
    let life = Life::new(real);
    if let Ok(viewer) = std::env::var(VIEWER) {
        let (me, folder) = viewer.split_once(' ').unwrap();
        return life.live(Path::new(folder), me.parse().unwrap());
    }
    let folder = Folder::new(test);
    let path = folder.path();
    // two that live as this one does, and one that is killed while it writes,
    // three times
    let mut others = [STAY[1], STAY[2]].map(|me| Other::new(test, me, path));
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for _ in 0..3 {
                let _killed = Other::new(test, 4, path);
                std::thread::sleep(life.least / 3);
            }
        });
        life.live(path, STAY[0]);
    });
    for Other(child) in &mut others {
        let mut told = String::new();
        std::io::Read::read_to_string(child.stderr.as_mut().unwrap(), &mut told).unwrap();
        assert!(child.wait().unwrap().success(), "{told}");
    }
    // what is left is right, and one viewer alone brings it back within the
    // budget
    let path = &path.join("pack");
    let mut b = Bench {
        pack: Arc::new(life.inner(path)),
        writer: Writer::default(),
    };
    b.writer.load(&b.pack);
    let (stats, marks) = (b.pack.stats(), b.writer.marks());
    assert!(
        stats.textures >= 5 && stats.bytes <= life.most() && marks < 5000,
        "{marks} marks, {stats:?}"
    );
    let all = b.pack.table().ids();
    let read = all.iter().filter_map(|id| b.find_id(id)).filter(|f| f.read(..).is_ok());
    assert_eq!(
        read.count(),
        stats.textures,
        "a viewer that died left no record that cannot be read"
    );
    b.pack.queue().tidy();
    b.work();
    let stats = b.pack.stats();
    assert!(stats.bytes <= life.budget, "{stats:?}");
    // (and the note on the drive)
    let files = std::fs::read_dir(path).unwrap().count();
    assert!(files <= 2 * stats.segments + 1, "{files} files, {stats:?}");
}

#[test]
fn several_viewers() {
    viewers("several_viewers", false);
}

#[test]
#[ignore = "the real sizes: gigabytes written"]
fn several_viewers_at_the_real_sizes() {
    viewers("several_viewers_at_the_real_sizes", true);
}
