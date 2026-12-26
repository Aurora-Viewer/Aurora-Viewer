//! A disk that does not answer. A pipe plays its part: what is read there comes
//! when somebody writes at its other end, and not before.

use super::*;
use crate::disk::{Adrift, Disk, Way};
use crate::pages::{PAGE, Pages};
use crate::segment::{Segment, Sheet, Source};
use crate::silence::Silence;
use std::fs::File;
use std::io::Write;
use std::os::windows::io::{FromRawHandle, RawHandle};
use std::ptr::null;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateNamedPipeW(name: *const u16, way: u32, kind: u32, most: u32, out: u32, into: u32, ms: u32, security: *const u8) -> RawHandle;
}

/// A disk that hangs, and its other end.
fn hanging(name: &str) -> (Disk, File) {
    const OUTBOUND: u32 = 2;
    let name = format!(r"\\.\pipe\aurora-texture-pack-{}-{name}", std::process::id());
    let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
    // SAFETY: a name that a zero ends, and no security descriptor to read.
    let end = unsafe { CreateNamedPipeW(wide.as_ptr(), OUTBOUND, 0, 1, 4 << 20, 0, 0, null()) };
    assert!(end.addr() != usize::MAX, "{}", std::io::Error::last_os_error());
    // SAFETY: made just above: it is nobody else's.
    let end = unsafe { File::from_raw_handle(end) };
    (Disk::open(Path::new(&name), Way::Read, false).unwrap(), end)
}

/// A record as it would be on that disk.
fn moved(found: &Found, disk: Disk) -> Found {
    let Source::Disk(segment, key) = &found.sheet.source else {
        panic!("it is written");
    };
    let segment = Arc::new(Segment {
        name: segment.name,
        data: disk,
        old: false.into(),
    });
    let sheet = Arc::new(Sheet {
        entries: found.sheet.entries.clone(),
        stamp: found.sheet.stamp,
        source: Source::Disk(segment, key.clone()),
    });
    Found { sheet, ..found.clone() }
}

/// A pack that has these on the disk, and waits for it no longer than that. No
/// read tries again by itself for as long as the test goes on.
fn bench(folder: &Folder, all: &[Texture], patience: Duration) -> Bench {
    let mut b = Bench::open(folder.path(), &options());
    let silence = &mut Arc::get_mut(&mut b.pack).unwrap().silence;
    (silence.patience, silence.pause) = (patience, 2 * LONG);
    assert!(all.iter().all(|t| t.put(&b.pack)));
    b.work();
    b
}

/// The worker has its thread back, the others do not even try, and nothing is
/// forgotten: once the disk answers, everything is there again.
#[test]
fn a_disk_that_does_not_answer_is_left_alone_until_it_does() {
    let folder = Folder::new("silence");
    let [first, second, waits] = [1, 2, 3].map(|n| Texture::new(n, 1, &[100, 5000]));
    // (as long as in the viewer)
    let b = bench(&folder, &[first.clone(), second.clone()], Silence::default().patience);
    assert!(waits.put(&b.pack));
    let (disk, mut end) = hanging("silence");
    let hangs = moved(&b.find(&first).unwrap(), disk);
    let begin = Instant::now();
    assert!(hangs.read(..).is_err() && begin.elapsed() > Duration::from_millis(900));
    for t in [&first, &second] {
        assert!(b.find(t).unwrap().read(..).is_err());
        // nor does the writer, for the copies
        assert!(b.find(t).unwrap().whole().is_err());
    }
    // but for what is still in memory
    assert!(b.has(&waits));
    assert_eq!(b.pack.stats().late, 3);
    assert!(!b.pack.silence.answers());
    end.write_all(&[0; 2 * PAGE]).unwrap();
    // nobody has to read to know that it does
    assert!(until(&|| b.pack.silence.answers()));
    // (the real one may take its time as well, on a busy PC)
    assert!(until(&|| b.has(&first) && b.has(&second)) && b.has(&waits));
    assert_eq!((b.pack.stats().damaged, b.pack.stats().textures), (0, 2));
}

/// Nobody has to ask whether the disk answers again: the next read finds out by
/// itself, once the one that was given up is over.
#[test]
fn a_read_finds_out_that_the_disk_answers_again() {
    let folder = Folder::new("finds-out");
    let t = Texture::new(1, 1, &[100, 5000]);
    let b = bench(&folder, std::slice::from_ref(&t), Duration::from_millis(20));
    let (disk, mut end) = hanging("finds-out");
    let hangs = moved(&b.find(&t).unwrap(), disk);
    assert!(hangs.read(..).is_err() && !b.has(&t));
    end.write_all(&[0; 2 * PAGE]).unwrap();
    assert!(until(&|| b.has(&t)));
}

/// One place of the disk is bad, and what was asked there never comes back: from
/// time to time one more read sees whether the disk answers.
#[test]
fn one_read_at_a_time_tries_again() {
    let folder = Folder::new("read-again");
    let all = [1, 2, 3].map(|n| Texture::new(n, 1, &[100, 5000]));
    let b = bench(&folder, &all, LONG);
    let (disk, end) = hanging("again");
    let bad = moved(&b.find(&all[0]).unwrap(), disk);
    let good = b.find(&all[1]).unwrap();
    b.pack.silence.long_ago();
    std::thread::scope(|scope| {
        let tries = scope.spawn(|| bad.read(..).is_err());
        // it meets a bad place too: the others do without
        assert!(until(&|| !b.pack.silence.is_long_ago()));
        assert!(good.read(..).is_err());
        drop(end);
        assert!(tries.join().unwrap());
    });
    // what comes back is an error: that says nothing good
    assert!(good.read(..).is_err());
    b.pack.silence.long_ago();
    assert!(b.has(&all[1]) && b.has(&all[2]));
    assert_eq!((b.pack.stats().late, b.pack.stats().damaged), (2, 1));
}

/// Nobody reads any more: the writer sees to that memory, once the disk is done
/// with it.
#[test]
fn the_writer_gives_back_the_memory_of_a_read_given_up() {
    let folder = Folder::new("adrift");
    let t = Texture::new(1, 1, &[100, 5000]);
    let mut b = bench(&folder, std::slice::from_ref(&t), Duration::from_millis(20));
    b.writer.act(&b.pack, Step::Trim);
    let (disk, mut end) = hanging("adrift");
    let hangs = moved(&b.find(&t).unwrap(), disk);
    let holders = || match &hangs.sheet.source {
        Source::Disk(segment, _) => segment.data.holders(),
        Source::Memory(_) => 0,
    };
    assert!(hangs.read(..).is_err() && holders() == 2);
    let mut now = Instant::now();
    // whether it sees to it this time, after some seconds without anything to do
    let mut sees = |b: &mut Bench| {
        let waits = matches!(b.step(now), Step::Wait(Some(_)));
        now += Duration::from_secs(6);
        let step = b.step(now);
        let trims = matches!(step, Step::Trim);
        b.writer.act(&b.pack, step);
        waits && trims
    };
    assert!(sees(&mut b) && holders() == 2);
    end.write_all(&[0; 2 * PAGE]).unwrap();
    assert!((0..1000).any(|_| {
        std::thread::sleep(Duration::from_millis(1));
        assert!(sees(&mut b));
        holders() == 1
    }));
    // from then on it has nothing to wake for, and the disk answers
    assert!(matches!(b.step(now), Step::Wait(None)));
    assert!(until(&|| b.has(&t)));
}

/// The system writes where it was told to, whatever became of whoever asked: that
/// memory is given back once this is over, and never before.
#[test]
fn the_memory_of_a_read_given_up_is_kept_until_it_is_over() {
    let (disk, mut end) = hanging("memory");
    let disk = &disk;
    let give_up = |len: usize| -> Adrift {
        let read = disk.read_within(0, Pages::new(len), len, 4, Duration::from_millis(20));
        read.err().flatten().expect("nobody has written yet")
    };
    assert_eq!(disk.holders(), 1);
    // four calls, one, and one of a thread that ends: its system takes it back
    let (four, one) = (give_up(1 << 20), give_up(PAGE));
    let gone = std::thread::scope(|scope| scope.spawn(|| give_up(PAGE)).join().unwrap());
    assert!(until(&|| gone.is_over()));
    drop(gone);
    assert_eq!(disk.holders(), 3);
    end.write_all(&vec![1; 768 << 10]).unwrap();
    assert!(!four.is_over(), "three calls of four");
    end.write_all(&vec![1; 256 << 10]).unwrap();
    assert!(until(&|| four.is_over()) && !one.is_over());
    drop(four);
    assert_eq!(disk.holders(), 2);
    // dropped too early, as when the pack goes: the memory stays the system's
    drop(one);
    assert_eq!(disk.holders(), 2);
    let others: Vec<Pages> = (0..100).map(|_| Pages::new(PAGE)).collect();
    end.write_all(&[1; PAGE]).unwrap();
    // (the next read comes after it) the thread goes on as before
    end.write_all(&[2; PAGE]).unwrap();
    let read = disk.read_within(0, Pages::new(PAGE), PAGE, 1, LONG);
    assert!(read.is_ok_and(|pages| *pages == [2; PAGE]));
    assert!(others.iter().all(|pages| **pages == [0; PAGE]));
}
