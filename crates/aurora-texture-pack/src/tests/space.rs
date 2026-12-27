//! The budget, and what becomes of textures when old segments leave.

use super::*;
use crate::disk::full;
use crate::pack::clock;

const MB: u64 = 1 << 20;

fn budget(bytes: u64) -> Options {
    Options {
        budget: bytes,
        ..options()
    }
}

#[test]
fn the_budget_is_kept_and_what_is_used_stays() {
    let folder = Folder::new("budget");
    let options = budget(4 * MB);
    let mut b = Bench::open(folder.path(), &options);
    let [used, forgotten] = [1000, 1001].map(|n| Texture::new(n, 1, &[100, 25_000]));
    for t in [&used, &forgotten] {
        t.put(&b.pack);
    }
    b.work();
    b.forget(&forgotten);
    let all: Vec<Texture> = (0..300).map(|n| Texture::new(2000 + n, 1, &[100, 62_000])).collect();
    for (i, t) in all.iter().enumerate() {
        t.put(&b.pack);
        b.work();
        // read again and again, it stays: the writer copies it to the front
        // when it is among the old ones and the disk rests
        assert!(b.has(&used), "lost after {i}");
        b.pack.rest();
        b.work();
        let stats = b.pack.stats();
        assert!(stats.bytes <= 4 * MB, "{stats:?}");
    }
    let stats = b.pack.stats();
    assert!((40..=64).contains(&stats.textures) && (5..20).contains(&stats.copied), "{stats:?}");
    for t in &all[all.len() - 40..] {
        assert!(b.has(t));
    }
    assert!(b.find(&all[0]).is_none() && b.find(&forgotten).is_none());
    drop(b);
    let mut b = Bench::open(folder.path(), &options);
    assert_eq!(b.pack.stats().textures, stats.textures);
    assert!(b.has(&used) && b.find(&forgotten).is_none());
    // a smaller budget is kept at once, and what is in hand stays readable
    let held = b.find(&used);
    b.pack.budget.store(5 * MB / 4, Relaxed);
    b.pack.queue().tidy();
    b.work();
    assert!(b.pack.stats().bytes <= 5 * MB / 4);
    assert!(used.check(held));
    // and nothing is left of it all
    b.shared().clear();
    b.work();
    let stats = b.pack.stats();
    assert_eq!((segments(&folder).len(), stats.textures, stats.bytes), (0, 0, 0));
    assert!(used.put(&b.pack));
    b.work();
    assert!(b.has(&used));
}

/// Old textures that are read again are copied to the front as far as new ones
/// pay for it: a viewer that only reads writes a sixteenth of the budget, once.
#[test]
fn copies_are_paid_by_new_records() {
    let folder = Folder::new("copies");
    let options = budget(8 * MB);
    let make = |n: u64| Texture::new(n, 1, &[62_000]);
    let all: Vec<Texture> = (0..90).map(make).collect();
    let mut b = Bench::open(folder.path(), &options);
    for t in &all {
        t.put(&b.pack);
    }
    b.work();
    drop(b);
    let mut b = Bench::open(folder.path(), &options);
    let copied = |b: &mut Bench| {
        for found in all.iter().filter_map(|t| b.find(t)) {
            b.pack.queue().renew(&found.sheet, found.at);
        }
        b.work();
        b.pack.stats().copied
    };
    assert_eq!(copied(&mut b), 8 * MB / 16 / 62_000);
    assert_eq!(copied(&mut b), 8);
    let bring = |b: &mut Bench, new: std::ops::Range<u64>| {
        new.for_each(|n| assert!(make(n).put(&b.pack)));
        b.work();
    };
    bring(&mut b, 100..103);
    assert_eq!(copied(&mut b), 11);
    // nothing is lost with one that the disk refuses
    bring(&mut b, 103..105);
    full::after(Some(0));
    assert_eq!(copied(&mut b), 11);
    full::after(None);
    assert!(!b.pack.left_alone().is_zero() && b.pack.stats().lost == 0);
}

/// A texture in view is read many times while its copy waits to be written.
#[test]
fn a_record_read_often_is_copied_once() {
    let folder = Folder::new("often");
    let options = budget(4 * MB);
    let mut b = Bench::open(folder.path(), &options);
    let all: Vec<Texture> = (0..50).map(|n| Texture::new(n, 1, &[62_000])).collect();
    for t in &all {
        t.put(&b.pack);
    }
    b.work();
    drop(b);
    let mut b = Bench::open(folder.path(), &options);
    let read = |b: &mut Bench, turns: usize| {
        for _ in 0..turns {
            assert!(b.has(&all[0]) && b.has(&all[1]));
            b.pack.rest();
            // (the copies are made, and not written yet)
            b.writer.work(&b.pack, false);
        }
        b.pack.stats().waiting
    };
    assert_eq!(read(&mut b, 5), 2 * 62_000);
    b.work();
    // and then they are among the new ones
    assert_eq!((read(&mut b, 5), b.pack.stats().copied), (0, 2));
    // what is forgotten in between is not even read
    let found = b.find(&all[2]).unwrap();
    b.pack.queue().renew(&found.sheet, found.at);
    b.forget(&all[2]);
    b.writer.work(&b.pack, false);
    assert_eq!(b.pack.stats().waiting, 0);
    // nor is a copy that waits written, and its memory goes at once
    let found = b.find(&all[3]).unwrap();
    b.pack.queue().renew(&found.sheet, found.at);
    b.pack.rest();
    b.writer.work(&b.pack, false);
    assert_eq!(b.pack.stats().waiting, 62_000);
    b.forget(&all[3]);
    assert_eq!(b.pack.stats().waiting, 0);
    b.work();
    assert_eq!(b.pack.stats().copied, 2);
    // (made again, it may be copied like any other)
    assert!(all[3].put(&b.pack));
    b.work();
    let found = b.find(&all[3]).unwrap();
    b.pack.queue().renew(&found.sheet, found.at);
    b.pack.rest();
    b.work();
    assert_eq!(b.pack.stats().copied, 3);
}

/// Whoever waits for what was given to be written does not wait for the copies too:
/// in a full pack there may be thousands of them.
#[test]
fn nobody_waits_for_copies() {
    let folder = Folder::new("nobody-waits");
    let mut b = Bench::open(folder.path(), &options());
    let t = Texture::new(1, 1, &[62_000]);
    assert!(t.put(&b.pack));
    b.work();
    let found = b.find(&t).unwrap();
    assert!(b.pack.queue().renew(&found.sheet, found.at));
    b.pack.rest();
    assert!(matches!(b.step(Instant::now()), Step::Renew(..)));
    assert!(b.shared().flush(Duration::ZERO));
}

/// Very small textures, or textures forgotten, fill the index of a segment long
/// before its data.
#[test]
fn no_index_grows_without_end() {
    let folder = Folder::new("index");
    let mut b = Bench::open(folder.path(), &budget(8 * MB));
    let all: Vec<Texture> = (0..1000).map(|n| Texture::new(n, 1, &[50])).collect();
    for some in all.chunks(50) {
        assert!(some.iter().all(|t| t.put(&b.pack)));
        b.work();
    }
    let names = segments(&folder);
    let index = |name| segment::file(folder.path(), name, "index");
    let sizes: Vec<u64> = names.iter().map(|&n| std::fs::metadata(index(n)).unwrap().len()).collect();
    // (one block more: it was begun when there was room)
    let most = SEGMENT / 32 + 50 * 136;
    assert!(sizes.len() >= 3 && sizes.iter().all(|&size| size < most), "{sizes:?}");
    assert!(all.iter().all(|t| b.has(t)));
}

/// The oldest segment has room for a small record, those after it have none. What is
/// written last does not go there: it would leave before them.
#[test]
fn what_is_written_last_does_not_leave_first() {
    let folder = Folder::new("last");
    let mut b = Bench::open(folder.path(), &budget(4 * MB));
    let sizes = [vec![62_000; 11], vec![900_000; 3], vec![200_000, 900_000]].concat();
    let all: Vec<Texture> = (0..).zip(sizes).map(|(n, size)| Texture::new(n, 1, &[size])).collect();
    for t in &all {
        assert!(t.put(&b.pack));
        b.work();
    }
    assert!(b.has(&all[14]) && b.has(&all[15]) && b.find(&all[0]).is_none());
}

/// A viewer that has not looked at the folder for a while counts a segment that
/// another one has removed since: it does not remove one more for it.
#[test]
fn room_made_by_another_viewer_counts() {
    let folder = Folder::new("room");
    let options = budget(4 * MB);
    let write = |b: &mut Bench, mut numbers: std::ops::Range<u64>| {
        assert!(numbers.all(|n| Texture::new(n, 1, &[65_536]).put(&b.pack)));
        b.work();
    };
    // sixteen of them fill a segment
    let mut a = Bench::open(folder.path(), &options);
    write(&mut a, 0..62);
    let mut b = Bench::open(folder.path(), &options);
    let before = segments(&folder);
    write(&mut b, 62..64);
    let after = segments(&folder);
    assert_eq!((before.len(), &before[1..]), (4, &after[..3]), "the oldest one left");
    write(&mut a, 64..66);
    assert_eq!(segments(&folder), after);
}

/// What another viewer writes counts in the budget too, as soon as this one begins a
/// segment.
#[test]
fn what_another_viewer_writes_counts() {
    let folder = Folder::new("counts");
    let options = budget(4 * MB);
    let mut two = [(); 2].map(|_| Bench::open(folder.path(), &options));
    let size = |name: u64| std::fs::metadata(segment::file(folder.path(), name, "data")).unwrap().len();
    for n in 0..200 {
        let b = &mut two[(n / 16 % 2) as usize];
        assert!(Texture::new(n, 1, &[65_536]).put(&b.pack));
        b.work();
        let all: u64 = segments(&folder).into_iter().map(size).sum();
        assert!(all <= 4 * MB + SEGMENT, "{all} after {n}");
    }
}

/// Two viewers make room at the same moment: what one removes, the other does not
/// make up for with newer segments.
#[test]
fn viewers_that_make_room_at_once_remove_no_more_than_one_would() {
    let folder = Folder::new("both");
    let mut two = [(); 2].map(|_| Bench::open(folder.path(), &budget(64 * MB)));
    // (each segment is four open files here, and macOS lets a program have 256)
    for n in 0..20 * 16 {
        assert!(Texture::new(n, 1, &[65_536]).put(&two[0].pack));
        two[0].work();
    }
    two[1].look();
    assert_eq!(segments(&folder).len(), 20);
    let both = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        for b in &mut two {
            scope.spawn(|| {
                both.wait();
                b.shared().set_budget(10 * MB);
                b.work();
            });
        }
    });
    // (one more at most, which the other was removing at that very moment)
    let left = segments(&folder).len();
    assert!((8..=10).contains(&left), "{left}");
}

/// The disk is full at the moment when an old segment has to leave, and what it says
/// is forgotten cannot be said elsewhere: what is written later can be read.
#[test]
fn nothing_goes_behind_what_was_refused() {
    let folder = Folder::new("behind");
    let options = budget(64 * MB);
    let make = |n: u64| Texture::new(n, 1, &[62_000]);
    let mut b = Bench::open(folder.path(), &options);
    assert!(make(1).put(&b.pack));
    b.work();
    b.forget(&make(1));
    b.work();
    for n in 2..100 {
        assert!(make(n).put(&b.pack));
        b.work();
    }
    full::after(Some(0));
    b.shared().set_budget(3 * MB);
    b.work();
    full::after(None);
    assert!((1000..1010).all(|n| make(n).put(&b.pack)));
    b.forget(&make(99));
    b.work();
    drop(b);
    let b = Bench::open(folder.path(), &options);
    assert!((1000..1010).all(|n| b.has(&make(n))), "lost");
    assert!(b.find(&make(99)).is_none(), "back");
}

/// A pack that is closed while the copy of an old record waits gives its memory
/// back.
#[test]
fn a_copy_that_waits_does_not_keep_the_pack() {
    let folder = Folder::new("copy-waits");
    let mut b = Bench::open(folder.path(), &options());
    let t = Texture::new(1, 1, &[62_000]);
    assert!(t.put(&b.pack));
    b.work();
    let found = b.find(&t).unwrap();
    b.writer.act(&b.pack, queue::Step::Renew(found.sheet.clone(), found.at));
    drop(found);
    assert_eq!(b.pack.stats().waiting, 62_000);
    let pack = Arc::downgrade(&b.pack);
    drop(b);
    assert_eq!(pack.strong_count(), 0);
}

/// The record is in a segment that another viewer wrote, younger than the one
/// that says it is forgotten.
#[test]
fn a_forgotten_texture_stays_so_when_its_segment_leaves() {
    let folder = Folder::new("forgotten");
    let options = budget(4 * MB);
    let t = Texture::new(5, 1, &[100, 5000]);
    let filler = |n: u64| Texture::new(10_000 + n, 1, &[62_000]);
    let mut a = Bench::open(folder.path(), &options);
    filler(0).put(&a.pack);
    a.work();
    let mut b = Bench::open(folder.path(), &options);
    t.put(&b.pack);
    b.work();
    let [first, second] = segments(&folder)[..] else {
        panic!("two viewers, two segments")
    };
    a.look();
    assert!(a.has(&t), "one viewer reads what the other wrote");
    a.forget(&t);
    a.work();
    b.look();
    assert!(b.find(&t).is_none(), "and learns what it forgot");
    drop(b);
    // the older segment, which says so, fills up and leaves
    let mut n = 1;
    while segments(&folder).contains(&first) {
        filler(n).put(&a.pack);
        a.work();
        n += 1;
        assert!(n < 200);
    }
    assert!(segments(&folder).contains(&second), "the one with the record is still there");
    drop(a);
    assert!(Bench::open(folder.path(), &options).find(&t).is_none());
}

/// Two viewers forget the same textures again and again while old segments
/// leave: what says so must not take the place of the textures.
#[test]
fn what_says_forgotten_does_not_pile_up() {
    let folder = Folder::new("marks");
    let options = budget(3 * MB);
    let mut two = [(); 2].map(|_| Bench::open(folder.path(), &options));
    let mut most = 0;
    for turn in 0..40 {
        for (me, b) in two.iter_mut().enumerate() {
            for _ in 0..5 {
                for n in 0..40 {
                    b.forget(&Texture::new(70_000 + n, 1, &[100, 2000]));
                }
            }
            for n in 0..4 {
                let number = 80_000 + turn * 8 + me as u64 * 4 + n;
                Texture::new(number, 1, &[62_000]).put(&b.pack);
            }
            b.work();
            let (marks, stats) = (b.writer.marks(), b.pack.stats());
            most = marks.max(most);
            // (the segment that the other one writes in cannot leave)
            let kept = marks <= 1500 && stats.bytes <= 3 * MB + SEGMENT;
            assert!(kept, "turn {turn}: {marks} marks, {stats:?}");
        }
    }
    assert!(most > 40, "{most}: nothing was put to the test");
}

/// When a segment leaves, what it says is forgotten is said again only as long
/// as it changes something.
#[test]
fn what_is_said_again_when_a_segment_leaves() {
    let folder = Folder::new("again");
    let [mut a, mut b] = [(); 2].map(|_| Bench::open(folder.path(), &options()));
    let [here, elsewhere, nowhere] = [1, 2, 3].map(|n| Texture::new(n, 1, &[100, 5000]));
    here.put(&a.pack);
    a.work();
    // (else both names may be of the same millisecond, in any order)
    b.look();
    elsewhere.put(&b.pack);
    b.work();
    a.look();
    for t in [&here, &elsewhere, &nowhere] {
        a.forget(t);
        a.forget(t);
    }
    a.work();
    let [first, second] = segments(&folder)[..] else {
        panic!("two viewers, two segments")
    };
    assert_eq!(a.writer.marks(), 3, "one mark a texture");
    let again = |b: &Bench, name: u64, recent: u64| b.writer.still_needed(name, recent).into_keys().collect::<Vec<Id>>();
    // only one has an older record in the other segment
    assert_eq!(again(&a, first, u64::MAX), [elsewhere.id]);
    // but another viewer may be about to write one of what was just forgotten
    assert_eq!(again(&a, first, 0).len(), 3);
    // once the other segment says the same, there is nothing to say again
    b.look();
    b.forget(&elsewhere);
    b.work();
    a.look();
    assert!(again(&a, first, u64::MAX).is_empty() && again(&a, second, u64::MAX).is_empty());
}

/// Two viewers forgot a texture in the same millisecond, each in its own segment:
/// when both segments leave at once, only the older one counts on the other.
#[test]
fn what_two_segments_say_alike_is_said_again_once() {
    let folder = Folder::new("alike");
    let mut two = [(); 2].map(|_| Bench::open(folder.path(), &options()));
    let (t, stamp) = (Texture::new(1, 1, &[100]), clock());
    for b in &mut two {
        b.look();
        queue::forget(&b.pack, t.id, Some(stamp));
        b.work();
    }
    let [first, second] = segments(&folder)[..] else {
        panic!("two viewers, two segments")
    };
    let again = |b: &Bench, name: u64| b.writer.still_needed(name, 0).len();
    let other = Bench::open(folder.path(), &options());
    assert_eq!((again(&other, first), again(&other, second)), (0, 1));
    // nor does a viewer count on the older one because it writes there: it may leave
    // it, and another one may remove it
    let [a, _] = &mut two;
    a.look();
    assert_eq!(again(a, second), 1);
}

/// Three viewers, each in its segment, and the last one has the record of a texture
/// that the second one forgets. The first one removes that second segment, and says
/// the same again: not in its own, which is older. The third one, which has not
/// looked since, removes that one next, and believes that the second still says it.
#[test]
fn what_is_said_again_goes_to_a_newer_segment() {
    let folder = Folder::new("newer");
    let t = Texture::new(3, 1, &[100, 5000]);
    let start = |t: &Texture| {
        let mut b = Bench::open(folder.path(), &options());
        assert!(t.put(&b.pack));
        b.work();
        b
    };
    let [mut first, mut second] = [1, 2].map(|n| start(&Texture::new(n, 1, &[100, 5000])));
    let mut third = start(&t);
    let [oldest, middle, _] = segments(&folder)[..] else {
        panic!("three viewers, three segments")
    };
    second.look();
    second.forget(&t);
    second.work();
    drop(second);
    third.look();
    first.look();
    first.writer.remove(&first.pack, middle).unwrap();
    drop(first);
    third.writer.remove(&third.pack, oldest).unwrap();
    drop(third);
    assert!(Bench::open(folder.path(), &options()).find(&t).is_none());
}

/// What a segment says is forgotten is written elsewhere before it leaves, and takes
/// room there.
#[test]
fn what_is_said_again_counts_in_the_budget() {
    let folder = Folder::new("said-again");
    let mut b = Bench::open(folder.path(), &budget(64 * MB));
    for n in 0..10_000 {
        b.forget(&Texture::new(n, 1, &[1]));
    }
    b.work();
    let first = segments(&folder)[0];
    assert!((0..64).all(|n| Texture::new(20_000 + n, 1, &[62_000]).put(&b.pack)));
    b.work();
    let before = b.pack.stats().bytes;
    b.shared().set_budget(before - 200_000);
    b.work();
    assert!(!segments(&folder).contains(&first) && b.writer.marks() == 10_000);
    let after = b.pack.stats().bytes;
    assert!(after <= before - 200_000, "{after} of {before}");
    drop(b);
    assert_eq!(Bench::open(folder.path(), &budget(64 * MB)).pack.stats().bytes, after);
}

/// Another viewer wrote in a segment just before it closed: who removes that segment
/// reads it once more, and leaves it there as long as it cannot.
#[test]
fn what_was_said_just_before_a_segment_leaves_is_said_again() {
    let folder = Folder::new("just-before");
    let mut two = [(); 2].map(|_| Bench::open(folder.path(), &options()));
    let all = [1, 2].map(|n| Texture::new(n, 1, &[100, 5000]));
    for (b, t) in two.iter_mut().zip(&all) {
        b.look();
        assert!(t.put(&b.pack));
        b.work();
    }
    let [mut a, mut b] = two;
    let first = segments(&folder)[0];
    b.look();
    a.forget(&all[1]);
    a.work();
    drop(a);
    assert!(b.has(&all[1]), "it has not looked since");
    // (some other program has the file for a moment)
    let held = std::fs::File::open(segment::file(folder.path(), first, "index")).unwrap();
    held.lock().unwrap();
    assert!(b.writer.remove(&b.pack, first).is_err() && segments(&folder).contains(&first));
    // (closing it is not enough: a process that is being started has a copy)
    held.unlock().unwrap();
    drop(held);
    b.writer.remove(&b.pack, first).unwrap();
    assert!(b.find(&all[1]).is_none() && !segments(&folder).contains(&first));
    drop(b);
    assert!(Bench::open(folder.path(), &options()).find(&all[1]).is_none());
}

/// Some program has a segment for itself while an older one leaves, which says that a
/// texture was forgotten long ago: the record may be in the one that nobody can read.
#[cfg(windows)]
#[test]
fn what_cannot_be_read_may_have_what_was_forgotten() {
    use std::os::windows::fs::OpenOptionsExt;
    let folder = Folder::new("not-read");
    let [other, t] = [1, 2].map(|n| Texture::new(n, 1, &[100, 5000]));
    let mut a = Bench::open(folder.path(), &options());
    assert!(other.put(&a.pack));
    a.work();
    let mut b = Bench::open(folder.path(), &options());
    let long_ago = clock() - 2 * crate::writer::SETTLED;
    assert!(t.put(&b.pack));
    let given = b.pack.inbox.take(0, &mut b.pack.table_mut()).pop().unwrap();
    assert!(b.pack.inbox.push(given.given_at(long_ago)));
    b.work();
    a.look();
    assert!(a.has(&t));
    queue::forget(&a.pack, t.id, Some(long_ago));
    a.work();
    drop((a, b));
    let [first, second] = segments(&folder)[..] else {
        panic!("two viewers, two segments")
    };
    let index = segment::file(folder.path(), second, "index");
    let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(index).unwrap();
    let mut b = Bench::open(folder.path(), &options());
    b.writer.remove(&b.pack, first).unwrap();
    drop((b, held));
    assert!(Bench::open(folder.path(), &options()).find(&t).is_none());
}

/// However small the budget, the segments that somebody writes in stay.
#[test]
fn segments_in_use_stay() {
    let folder = Folder::new("in-use");
    let mut a = Bench::open(folder.path(), &options());
    let mut b = Bench::open(folder.path(), &budget(0));
    let [first, own, more] = [1, 2, 3].map(|n| Texture::new(n, 1, &[100, 5000]));
    first.put(&a.pack);
    a.work();
    own.put(&b.pack);
    b.work();
    more.put(&a.pack);
    a.work();
    b.look();
    let tidy = |b: &mut Bench| {
        b.pack.queue().tidy();
        b.work();
        segments(&folder).len()
    };
    assert_eq!(tidy(&mut b), 2);
    assert!(b.has(&first) && b.has(&own) && b.has(&more));
    drop(a);
    assert_eq!(tidy(&mut b), 1);
    assert!(b.find(&first).is_none() && b.has(&own));
}
