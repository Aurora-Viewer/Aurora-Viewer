//! The pack driven step by step on a disk that can be cut or filled at any
//! byte, then by threads and by several viewers at once.
//!
//! The quick tests go through some hundred cases each; those that are ignored go
//! through all of them, or work at the real sizes (`cargo test --workspace
//! files_cut_anywhere -- --ignored`).

mod content;
mod damage;
#[cfg(windows)]
mod priorities;
mod refusals;
mod replaced;
#[cfg(windows)]
mod silence;
mod space;
mod viewers;
mod writing;

use crate::found::answers;
use crate::pack::{Inner, Sizes};
use crate::queue::Step;
use crate::writer::Writer;
use crate::*;
use std::collections::BTreeSet;
use std::hash::{BuildHasher, DefaultHasher, Hasher, RandomState};
use std::path::PathBuf;
use std::sync::Mutex;

/// A folder of its own for each test, gone at the end, a failure included.
pub struct Folder(PathBuf);

impl Folder {
    pub fn new(name: &str) -> Folder {
        let name = format!("aurora-texture-pack-{}-{name}", std::process::id());
        let path = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // (a process that was just killed may hold its files for a moment, and a
        // writer that was left to itself until its next step)
        let begin = Instant::now();
        while begin.elapsed() < LONG {
            if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if !std::thread::panicking() {
            panic!("{} could not be removed", self.0.display());
        }
    }
}

/// Closes with what `std` has: enough to tell any change, nothing kept secret.
/// It wants every place to be sealed once under a key, whatever fails, stops or
/// starts again: the real one cannot do without.
pub struct Toy(pub u64);

struct ToyKey(u64);

static SEALED: Mutex<BTreeSet<(u64, [u8; 12])>> = Mutex::new(BTreeSet::new());

impl Seal for Toy {
    fn salt(&self) -> Option<[u8; 16]> {
        let random = || RandomState::new().build_hasher().finish().to_le_bytes();
        [random(), random()].as_flattened().try_into().ok()
    }

    fn key(&self, salt: &[u8; 16]) -> Option<Box<dyn Key>> {
        Some(Box::new(ToyKey(hash(self.0, &[salt]))))
    }
}

fn hash(key: u64, parts: &[&[u8]]) -> u64 {
    let mut hasher = DefaultHasher::new();
    hasher.write_u64(key);
    for part in parts {
        hasher.write_usize(part.len());
        hasher.write(part);
    }
    hasher.finish()
}

impl ToyKey {
    fn mask(&self, nonce: [u8; 12], data: &mut [u8]) {
        let mut stream = Rng(hash(self.0, &[&nonce]) | 1);
        for word in data.chunks_mut(8) {
            for (byte, mask) in word.iter_mut().zip(stream.next().to_le_bytes()) {
                *byte ^= mask;
            }
        }
    }

    fn tag(&self, nonce: [u8; 12], bound: &[u8], data: &[u8]) -> [u8; 16] {
        let hash = hash(self.0, &[&nonce, bound, data]);
        (u128::from(hash) * 0x9e37_79b9_7f4a_7c15).to_le_bytes()
    }
}

impl Key for ToyKey {
    fn seal(&self, nonce: [u8; 12], bound: &[u8], data: &mut [u8]) -> Option<[u8; 16]> {
        let first = SEALED.lock().unwrap().insert((self.0, nonce));
        assert!(first, "a place sealed twice under one key");
        self.mask(nonce, data);
        Some(self.tag(nonce, bound, data))
    }

    fn open(&self, nonce: [u8; 12], bound: &[u8], data: &mut [u8], tag: &[u8; 16]) -> bool {
        let right = self.tag(nonce, bound, data) == *tag;
        self.mask(nonce, data);
        right
    }
}

/// Numbers that are the same at each run.
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// A made-up texture: everything about it follows from its number and its
/// grade.
#[derive(Clone, Debug)]
struct Texture {
    id: Id,
    grade: u32,
    sizes: Vec<u32>,
    meta: Vec<u8>,
}

impl Texture {
    fn new(number: u64, grade: u32, sizes: &[u32]) -> Texture {
        let mut rng = Rng(number.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let mut id = [0; 16];
        id[..8].copy_from_slice(&rng.next().to_le_bytes());
        id[8..].copy_from_slice(&rng.next().to_le_bytes());
        Texture {
            id,
            grade,
            sizes: sizes.to_vec(),
            meta: vec![number as u8; number as usize % 60],
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let seed = hash(self.grade.into(), &[&self.id]);
        let mut rng = Rng(seed | 1);
        let len = self.start(self.sizes.len());
        let mut all: Vec<u8> = (0..len.div_ceil(8)).flat_map(|_| rng.next().to_le_bytes()).collect();
        all.truncate(len);
        all
    }

    /// Where a part starts.
    fn start(&self, part: usize) -> usize {
        self.sizes[..part].iter().map(|&size| size as usize).sum()
    }

    fn as_new(&self) -> New<'_> {
        New {
            id: self.id,
            kind: 7,
            grade: self.grade,
            meta: &self.meta,
            sizes: &self.sizes,
        }
    }

    fn put(&self, pack: &Inner) -> bool {
        queue::put(pack, &self.as_new(), Box::new(self.bytes()), None)
    }

    /// Whether `found` is there and whole. What it gives must be this texture,
    /// byte for byte, or nothing.
    fn check(&self, found: Option<Found>) -> bool {
        let Some(f) = found else { return false };
        let all = self.bytes();
        let parts = self.sizes.len();
        assert_eq!((f.kind(), f.grade(), f.meta(), f.parts()), (7, self.grade, &self.meta[..], parts));
        for (part, &size) in self.sizes.iter().enumerate() {
            assert_eq!(f.size(part), size as usize);
        }
        // the first parts, however many, some others, and more than there are
        let mut ranges: Vec<_> = (0..=parts).map(|end| 0..end).collect();
        ranges.extend([parts / 2..parts, parts.saturating_sub(1)..usize::MAX]);
        ranges.into_iter().all(|range| {
            let want = &all[self.start(range.start)..self.start(range.end.min(parts))];
            let read = f.read(range);
            let right = read.as_deref().is_ok_and(|bytes| bytes == want);
            assert!(right || read.is_err(), "what is read is wrong");
            right
        })
    }
}

/// A sixteenth of the real sizes, to go through many segments in a moment.
const BLOCK: usize = 512 << 10;
const SEGMENT: u64 = 1 << 20;
const SMALL: Sizes = Sizes {
    block: BLOCK,
    segment: (SEGMENT, 512 << 20),
};
/// The key of the installation, for all but one test.
pub const KEY: u64 = 5;
/// Longer than any one step takes, on a PC that has other things to do. (All the
/// steps of a test together may take longer: below programs that want every
/// processor, a test gets one for a moment every few seconds.)
pub const LONG: Duration = Duration::from_secs(120);

pub fn options() -> Options {
    Options {
        direct: Some(false),
        ..Options::default()
    }
}

fn inner(folder: &Path, options: &Options, key: u64) -> Inner {
    let mut inner = Inner::new(folder, Arc::new(Toy(key)), options);
    inner.sizes = SMALL;
    inner.silence.patience = LONG;
    inner
}

/// Whether it is so in the end.
#[cfg(windows)]
fn until(so: &dyn Fn() -> bool) -> bool {
    let begin = Instant::now();
    while !so() {
        if begin.elapsed() > LONG {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    true
}

/// A pack whose writer works in the test's own thread.
pub struct Bench {
    pack: Arc<Inner>,
    writer: Writer,
}

impl Bench {
    pub fn open(folder: &Path, options: &Options) -> Bench {
        Bench::with_key(folder, options, KEY)
    }

    fn with_key(folder: &Path, options: &Options, key: u64) -> Bench {
        std::fs::create_dir_all(folder).unwrap();
        let mut bench = Bench {
            pack: Arc::new(inner(folder, options, key)),
            writer: Writer::default(),
        };
        bench.writer.load(&bench.pack);
        bench
    }

    /// The same, as other threads have it.
    fn shared(&self) -> Pack {
        Pack {
            inner: self.pack.clone(),
            writer: None,
        }
    }

    /// Writes what waits, and does all there is to do.
    fn work(&mut self) {
        self.pack.queue().hurry = true;
        self.writer.work(&self.pack, false);
        self.pack.queue().hurry = false;
    }

    /// What the writer would do next at this time.
    fn step(&self, now: Instant) -> Step {
        let mut queue = self.pack.queue();
        queue.take_in(&self.pack, &mut Vec::new());
        queue.step(&self.pack, now)
    }

    /// Takes in what other viewers did.
    fn look(&mut self) {
        self.pack.missed.store(true, Relaxed);
        self.pack.queue().looked = None;
        self.work();
    }

    fn find(&self, t: &Texture) -> Option<Found> {
        self.find_id(&t.id)
    }

    fn find_id(&self, id: &Id) -> Option<Found> {
        match answers(&self.pack, self.pack.table_now(), &[*id]).next() {
            Some(Answer::Here(found)) => Some(found),
            Some(Answer::Absent) => None,
            _ => panic!("the index was read"),
        }
    }

    fn has(&self, t: &Texture) -> bool {
        t.check(self.find(t))
    }

    fn forget(&self, t: &Texture) {
        queue::forget(&self.pack, t.id, self.pack.stamp());
    }
}

/// The names of the segments of a folder.
fn segments(folder: &Folder) -> Vec<u64> {
    segment::names(folder.path()).unwrap()
}
