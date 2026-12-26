//! What is written comes back, and nothing else does.

use super::*;
use crate::index::CHUNK;
use crate::pages::PAGE;
use crate::seal::Place;
use crate::segment::Source;
use std::ops::Range;

/// Sizes that fall on, before and after every border there is.
fn shapes() -> Vec<Vec<u32>> {
    let (page, chunk, block) = (PAGE as u32, CHUNK as u32, BLOCK as u32);
    vec![
        vec![],
        vec![0],
        vec![0, 0, 1],
        vec![1],
        vec![1; 32],
        vec![page - 1],
        vec![page],
        vec![page + 1],
        vec![chunk - 1],
        vec![chunk],
        vec![chunk + 1],
        vec![100, chunk],
        vec![100, 0, chunk - 100, 0, 5],
        // of one colour: its file, in the place of the first resolution
        vec![150, 0, 0, 0, 0, 0],
        vec![page - 1, chunk, 2, page, 3 * chunk + 1, 1],
        // the sizes of a square of 1024 texels, and its click mask
        vec![2344, 3630, 10_497, 29_070, 69_829, 115_784, 32_768],
        // longer than what is written at once
        vec![block, 77],
        vec![2 << 20, 1],
    ]
}

#[test]
fn everything_comes_back() {
    let folder = Folder::new("content");
    let numbered = shapes().into_iter().zip(1..);
    let textures: Vec<Texture> = numbered.map(|(sizes, n)| Texture::new(n, 1, &sizes)).collect();
    for direct in [false, true] {
        let options = Options {
            direct: Some(direct),
            ..Options::default()
        };
        let sub = folder.path().join(direct.to_string());
        let mut b = Bench::open(&sub, &options);
        for t in &textures {
            assert!(t.put(&b.pack));
        }
        // from memory, from the disk, and by another viewer
        assert!(textures.iter().all(|t| b.has(t)));
        b.work();
        assert_eq!(b.pack.stats().waiting, 0);
        assert!(textures.iter().all(|t| b.has(t)));
        drop(b);
        let b = Bench::open(&sub, &options);
        assert!(textures.iter().all(|t| b.has(t)));
    }
}

#[test]
fn the_best_version_is_kept_and_forgotten_ones_stay_away() {
    let folder = Folder::new("versions");
    let version = |grade: u32| Texture::new(90, grade, &[200, 3000 * grade]);
    let mut b = Bench::open(folder.path(), &options());
    // two versions wait: the better one answers, and is written alone
    for grade in [1, 3] {
        assert!(version(grade).put(&b.pack) && b.has(&version(grade)));
        b.step(Instant::now());
        assert!(b.has(&version(grade)));
        assert_eq!(b.pack.stats().waiting, version(grade).bytes().len());
    }
    assert!(!version(2).put(&b.pack) && !version(3).put(&b.pack));
    b.work();
    assert!(b.has(&version(3)));
    assert_eq!(b.pack.stats().written, 1);
    assert!(!version(3).put(&b.pack), "it is on the disk already");
    assert!(version(4).put(&b.pack));
    b.work();
    drop(b);
    let mut b = Bench::open(folder.path(), &options());
    assert!(b.has(&version(4)));
    // forgotten: on the disk, and waiting
    let t = version(5);
    assert!(t.put(&b.pack));
    b.step(Instant::now());
    b.forget(&t);
    assert_eq!((b.find(&t).is_none(), b.pack.stats().waiting), (true, 0));
    b.work();
    assert!(b.find(&t).is_none());
    drop(b);
    let mut b = Bench::open(folder.path(), &options());
    assert!(b.find(&t).is_none(), "neither the last version nor an older one comes back");
    assert!(version(1).put(&b.pack), "what is written after counts again");
    b.work();
    drop(b);
    let mut b = Bench::open(folder.path(), &options());
    assert!(b.has(&version(1)));
    // the same version as the one just forgotten, which still waited
    assert!(t.put(&b.pack));
    b.forget(&t);
    assert!(t.put(&b.pack) && b.has(&t));
    b.work();
    assert!(b.has(&t));
    drop(b);
    assert!(Bench::open(folder.path(), &options()).has(&t));
}

/// What is in hand stays readable when it is written, replaced, forgotten or
/// removed.
#[test]
fn what_is_in_hand_stays_readable() {
    let folder = Folder::new("in-hand");
    let version = |n: u64, grade: u32| Texture::new(n, grade, &[200, 3000 * grade]);
    let mut b = Bench::open(folder.path(), &options());
    let all: Vec<Texture> = (0..4).map(|n| version(n, 1)).collect();
    assert!(all.iter().all(|t| t.put(&b.pack)));
    let waiting: Vec<Found> = all.iter().map(|t| b.find(t).unwrap()).collect();
    let read: Vec<Lent> = waiting.iter().map(|found| found.read(..).unwrap()).collect();
    version(1, 2).put(&b.pack);
    b.forget(&all[2]);
    b.work();
    let written = b.find(&all[0]).unwrap();
    let there = written.read(1..).unwrap();
    b.shared().clear();
    b.work();
    assert!(b.find(&all[0]).is_none() && segments(&folder).is_empty());
    for ((t, found), read) in all.iter().zip(waiting).zip(read) {
        assert!(t.check(Some(found)) && *read == t.bytes());
    }
    // in the shape in which a decoder takes any bytes
    let there: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(there);
    assert!(all[0].check(Some(written)) && (*there).as_ref() == &all[0].bytes()[200..]);
}

/// A texture seen from afar is read from a few kilobytes of its record, whatever
/// becomes of the others.
#[test]
fn the_first_parts_are_read_without_the_rest() {
    let folder = Folder::new("first");
    let t = Texture::new(1, 1, &[2344, 3630, 10_497, 29_070, 69_829, 115_784]);
    let mut b = Bench::open(folder.path(), &options());
    t.put(&b.pack);
    b.work();
    let data = segment::file(folder.path(), segments(&folder)[0], "data");
    let whole = std::fs::read(&data).unwrap();
    for parts in 2..=t.sizes.len() {
        let end = t.start(parts);
        let mut cut = whole.clone();
        cut[end..].fill(0);
        std::fs::write(&data, &cut).unwrap();
        let found = b.find(&t).unwrap();
        assert!(*found.read(..parts).unwrap() == t.bytes()[..end]);
        assert!(*found.read(1..=parts - 1).unwrap() == t.bytes()[2344..end]);
        // nor are they read with those that follow
        let mut cut = whole.clone();
        cut[..end].fill(0);
        std::fs::write(&data, &cut).unwrap();
        assert!(*found.read(parts..).unwrap() == t.bytes()[end..]);
    }
}

/// The clock was ahead by a day when a texture was forgotten, and is right
/// again: what is written now counts all the same.
#[test]
fn a_clock_set_back_loses_nothing() {
    let folder = Folder::new("clock");
    let t = Texture::new(1, 1, &[100, 5000]);
    let mut b = Bench::open(folder.path(), &options());
    queue::forget(&b.pack, t.id, Some(crate::pack::clock() + 86_400_000_000));
    b.work();
    drop(b);
    let mut b = Bench::open(folder.path(), &options());
    assert!(t.put(&b.pack));
    b.work();
    assert!(b.has(&t));
    drop(b);
    assert!(Bench::open(folder.path(), &options()).has(&t));
}

/// Records lie side by side. What is between them or after the last one says
/// nothing of what the memory of the writer held before, nor where they end.
#[test]
fn nothing_lies_between_the_records() {
    let folder = Folder::new("between");
    let mut b = Bench::open(folder.path(), &options());
    assert!(Texture::new(1, 1, &[300_000]).put(&b.pack));
    b.work();
    let first = 300_000usize.next_multiple_of(PAGE);
    let sizes = [100, 9, 16, 4097];
    for (size, n) in sizes.iter().zip(2..) {
        assert!(Texture::new(n, 1, &[*size]).put(&b.pack));
    }
    b.work();
    let mut data = std::fs::read(segment::file(folder.path(), segments(&folder)[0], "data")).unwrap();
    assert_eq!(data.len(), first + 2 * PAGE);
    assert!(data.windows(8).all(|bytes| *bytes != [0; 8]), "one sees where a record ends");
    let found = b.find(&Texture::new(2, 1, &[100])).unwrap();
    let Source::Disk(_, key) = &found.sheet.source else {
        panic!("it was written")
    };
    let mut only_zeros = |gap: Range<usize>| {
        let place = Place::Data(gap.start as u64);
        let gap = &mut data[gap];
        // (the toy opens also what it says is not right)
        let _ = key.open(place.nonce(), &[], gap, &[0; 16]);
        gap.iter().all(|&byte| byte == 0)
    };
    let mut at = first;
    for size in sizes {
        let end = at + size as usize;
        at = end.next_multiple_of(16);
        assert!(only_zeros(end..at));
    }
    assert!(only_zeros(at..first + 2 * PAGE));
}

/// What is asked in a wrong way is refused, not written.
#[test]
fn odd_requests_are_refused() {
    let folder = Folder::new("odd");
    let b = Bench::open(folder.path(), &options());
    let put = |meta: &[u8], sizes: &[u32], len: usize| {
        let new = New {
            id: [3; 16],
            kind: 0,
            grade: 0,
            meta,
            sizes,
        };
        queue::put(&b.pack, &new, Box::new(vec![1; len]), None)
    };
    assert!(!put(&[0; 256], &[], 0));
    assert!(!put(&[], &[1; 33], 33));
    assert!(!put(&[], &[1], 2) && !put(&[], &[3, 0, 5], 7));
    assert!(!put(&[], &[u32::MAX, 1], 0));
    assert_eq!((b.pack.stats().textures, b.pack.stats().waiting), (0, 0));
    assert!(put(&[0; 255], &[1; 32], 32));
}

/// The viewer hands these to its workers and keeps them where it likes.
#[test]
fn handles_go_to_any_thread() {
    fn shared<T: Send + Sync + 'static>() {}
    shared::<Pack>();
    shared::<Found>();
    shared::<Answer>();
    shared::<Lent>();
}
