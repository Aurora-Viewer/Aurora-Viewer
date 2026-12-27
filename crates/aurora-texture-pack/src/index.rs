//! The index file of a segment: what each record is, where it lies, and the tags
//! of its chunks.
//!
//! ```text
//! magic, 8 bytes
//! blocks one after the other, only ever added:
//!   kind u32 | len u32 | tag 16 | body, len bytes
//!     kind 1, a run: salt 16 | time u64 (µs since 1970). In clear: the tag
//!             closes nothing but is bound to them, so that it tells the
//!             installation's own segments from others
//!     kind 2, entries, sealed under the key of the run above
//! an entry, a multiple of 8 bytes, little endian:
//!   size u32 | what u8 (1 a record, 2 forgotten) | parts u8 | meta u8 | 0 |
//!   id 16 | stamp u64
//!   then, for a record:
//!   place u32 (in the data file, in steps of 16 bytes) | len u32 (its bytes) |
//!   grade u32 | kind u32 | the size of each part u32 | the tag of each chunk
//!   16 | meta
//! ```
//!
//! The chunks follow from the sizes of the parts ([`cuts`]).
//!
//! Reading stops at the first block that is not whole: what a crash left half
//! written ends there, and the next run is written over it. In memory an entry
//! stays as it is on the disk, opened: rebuilding the index is reading a file.

use crate::Id;
use crate::pages::PAGE;
use crate::seal::{Key, Place, Seal};
use std::ops::Range;

/// Bytes under one tag in the data file, at most.
pub const CHUNK: usize = 64 << 10;
/// Records start at a multiple of this in the data file. (At whole pages they
/// would take 4.5 % more: half of them are of 4 KB or less.)
pub const STEP: usize = 16;
pub const MAGIC: [u8; 8] = *b"AURPACK2";
/// Parts of a record, at most.
pub const PARTS: usize = 32;
/// Bytes of a record, at most.
pub const LONGEST: u32 = 1 << 29;

const RUN: u32 = 1;
const ENTRIES: u32 = 2;
/// Bytes of a block before its body.
const HEAD: usize = 24;
const RUN_BODY: usize = 24;
/// An index file that is shorter has no run, hence nothing in it.
pub const BEGUN: u64 = (MAGIC.len() + HEAD + RUN_BODY) as u64;

const RECORD: u8 = 1;
const FORGOTTEN: u8 = 2;
/// Bytes of an entry before the sizes of its parts, and of one that says
/// "forgotten".
const RECORD_HEAD: usize = 48;
const FORGOTTEN_SIZE: usize = 32;

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from(u32_at(b, at)) | u64::from(u32_at(b, at + 4)) << 32
}

fn bytes16(b: &[u8], at: usize) -> [u8; 16] {
    std::array::from_fn(|i| b[at + i])
}

/// What a chunk of a record is bound to, beside its place: the texture, the
/// chunk, the length of the whole.
pub fn bound(id: &Id, chunk: usize, len: u32) -> [u8; 24] {
    let mut b = [0; 24];
    b[..16].copy_from_slice(id);
    b[16..20].copy_from_slice(&(chunk as u32).to_le_bytes());
    b[20..].copy_from_slice(&len.to_le_bytes());
    b
}

/// The chunks of a record, from the sizes of its parts: what is sealed by
/// itself, hence read as a whole. They end where parts end, so that the first
/// parts are read without those that follow: a texture seen from afar needs 2 KB
/// of a record that may have 200. Short parts go together, in two pages at most,
/// since the disk is no quicker for less; one that is longer than [`CHUNK`] is
/// cut there.
pub fn cuts(sizes: impl Iterator<Item = u32>) -> impl Iterator<Item = Range<usize>> {
    let (mut sizes, mut start, mut end) = (sizes.map(|size| size as usize).peekable(), 0, 0);
    std::iter::from_fn(move || {
        // (else: the rest of a long part, which stays alone)
        if start == end {
            while end - start < PAGE
                && let Some(size) = sizes.next_if(|size| end == start || end + size <= start + 2 * PAGE)
            {
                end += size;
            }
        }
        let from = start;
        start = end.min(from + CHUNK);
        (start > from).then_some(from..start)
    })
}

/// A record of the index. [`Entry::first`] has checked it: everything it says
/// of itself lies within it.
#[derive(Clone, Copy)]
pub struct Entry<'a>(&'a [u8]);

pub enum Item<'a> {
    Record(Entry<'a>),
    /// Every record of this texture with this stamp or an older one is over.
    Forgotten {
        id: Id,
        stamp: u64,
    },
}

impl<'a> Entry<'a> {
    /// The entry at the start of `bytes`, and its size.
    pub fn first(bytes: &'a [u8]) -> Option<(Item<'a>, usize)> {
        if bytes.len() < FORGOTTEN_SIZE {
            return None;
        }
        let size = u32_at(bytes, 0) as usize;
        if size < FORGOTTEN_SIZE || !size.is_multiple_of(8) {
            return None;
        }
        let b = bytes.get(..size)?;
        match b[4] {
            RECORD => {
                let e = Entry(b);
                if e.parts() > PARTS || RECORD_HEAD + 4 * e.parts() > size || e.len() > LONGEST {
                    return None;
                }
                if e.sizes().map(u64::from).sum::<u64>() != u64::from(e.len()) {
                    return None;
                }
                (e.meta_at() + e.meta_len() <= size).then_some((Item::Record(e), size))
            }
            FORGOTTEN => {
                let (id, stamp) = (bytes16(b, 8), u64_at(b, 24));
                Some((Item::Forgotten { id, stamp }, size))
            }
            _ => None,
        }
    }

    /// The record at `at` in bytes that went through [`items`].
    pub fn at(bytes: &'a [u8], at: u32) -> Entry<'a> {
        let b = &bytes[at as usize..];
        Entry(&b[..u32_at(b, 0) as usize])
    }

    pub fn id(&self) -> Id {
        bytes16(self.0, 8)
    }

    pub fn stamp(&self) -> u64 {
        u64_at(self.0, 24)
    }

    /// Where it starts in the data file.
    pub fn place(&self) -> u64 {
        u64::from(u32_at(self.0, 32)) * STEP as u64
    }

    pub fn len(&self) -> u32 {
        u32_at(self.0, 36)
    }

    pub fn grade(&self) -> u32 {
        u32_at(self.0, 40)
    }

    pub fn kind(&self) -> u32 {
        u32_at(self.0, 44)
    }

    pub fn parts(&self) -> usize {
        usize::from(self.0[5])
    }

    pub fn size_of(&self, part: usize) -> u32 {
        u32_at(self.0, RECORD_HEAD + 4 * part)
    }

    pub fn sizes(&self) -> impl Iterator<Item = u32> + use<'a> {
        let e = *self;
        (0..e.parts()).map(move |i| e.size_of(i))
    }

    /// Where a part starts in the record; `parts()` gives the end of the last.
    pub fn start_of(&self, part: usize) -> usize {
        self.sizes().take(part).map(|s| s as usize).sum()
    }

    pub fn chunks(&self) -> impl Iterator<Item = Range<usize>> + use<'a> {
        cuts(self.sizes())
    }

    fn tags_at(&self) -> usize {
        RECORD_HEAD + 4 * self.parts()
    }

    pub fn tag(&self, chunk: usize) -> [u8; 16] {
        bytes16(self.0, self.tags_at() + 16 * chunk)
    }

    fn meta_at(&self) -> usize {
        self.tags_at() + 16 * self.chunks().count()
    }

    fn meta_len(&self) -> usize {
        usize::from(self.0[6])
    }

    pub fn meta(&self) -> &'a [u8] {
        &self.0[self.meta_at()..][..self.meta_len()]
    }
}

/// The entries of `bytes` in order, each with its place; nothing after one that
/// is not right.
pub fn items(bytes: &[u8]) -> impl Iterator<Item = (u32, Item<'_>)> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let (item, size) = Entry::first(&bytes[at..])?;
        at += size;
        Some(((at - size) as u32, item))
    })
}

/// What the writer knows of a record.
pub struct Record<'a> {
    pub id: &'a Id,
    pub stamp: u64,
    /// A multiple of [`STEP`]; 0 as long as it is not known.
    pub place: u64,
    pub grade: u32,
    pub kind: u32,
    pub sizes: &'a [u32],
    /// None: not sealed yet.
    pub tags: Option<&'a [[u8; 16]]>,
    pub meta: &'a [u8],
}

pub fn add_record(out: &mut Vec<u8>, r: &Record) {
    let start = out.len();
    out.extend([0, 0, 0, 0, RECORD, r.sizes.len() as u8, r.meta.len() as u8, 0]);
    out.extend(r.id);
    out.extend(r.stamp.to_le_bytes());
    let (place, len) = ((r.place / STEP as u64) as u32, r.sizes.iter().sum());
    for v in [place, len, r.grade, r.kind].iter().chain(r.sizes) {
        out.extend(v.to_le_bytes());
    }
    match r.tags {
        Some(tags) => out.extend(tags.as_flattened()),
        None => out.resize(out.len() + 16 * cuts(r.sizes.iter().copied()).count(), 0),
    }
    out.extend(r.meta);
    finish(out, start);
}

pub fn add_forgotten(out: &mut Vec<u8>, id: &Id, stamp: u64) {
    let start = out.len();
    out.extend([0, 0, 0, 0, FORGOTTEN, 0, 0, 0]);
    out.extend(id);
    out.extend(stamp.to_le_bytes());
    finish(out, start);
}

/// Gives another stamp to a record that is alone in `entries`.
pub fn set_stamp(entries: &mut [u8], stamp: u64) {
    entries[24..32].copy_from_slice(&stamp.to_le_bytes());
}

/// Fills the entry that starts at `start` up to 8 bytes, and writes its size.
fn finish(out: &mut Vec<u8>, start: usize) {
    out.resize(start + (out.len() - start).next_multiple_of(8), 0);
    let size = (out.len() - start) as u32;
    out[start..start + 4].copy_from_slice(&size.to_le_bytes());
}

/// The first 8 bytes of a block, which its tag is bound to.
fn head(kind: u32, len: usize) -> [u8; 8] {
    (u64::from(kind) | (len as u64) << 32).to_le_bytes()
}

/// The block that starts a run at the place `at` of an index file, and the key
/// of that run.
pub fn run(seal: &dyn Seal, at: u64, time: u64) -> Option<(Vec<u8>, Box<dyn Key>)> {
    let salt = seal.salt()?;
    let key = seal.key(&salt)?;
    let mut bound = head(RUN, RUN_BODY).to_vec();
    bound.extend(salt);
    bound.extend(time.to_le_bytes());
    let tag = key.seal(Place::Index(at).nonce(), &bound, &mut [])?;
    Some(([&bound[..8], &tag, &bound[8..]].concat(), key))
}

/// The block of some entries, sealed for the place `at`.
pub fn entries(key: &dyn Key, at: u64, body: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(HEAD + body.len());
    out.extend(head(ENTRIES, body.len()));
    out.extend([0; 16]);
    out.extend(body);
    let (front, data) = out.split_at_mut(HEAD);
    let tag = key.seal(Place::Index(at).nonce(), &front[..8], data)?;
    front[8..].copy_from_slice(&tag);
    Some(out)
}

/// One whole block of an index file.
pub enum Block {
    Run(Box<dyn Key>),
    /// Where its opened entries lie in the bytes given.
    Entries(Range<usize>),
}

/// The block at `from` in `bytes`, which start at the place `base` of the file,
/// opened in place, and where the next one starts. None: no whole block of ours
/// is there.
pub fn block(bytes: &mut [u8], base: u64, from: usize, key: Option<&dyn Key>, seal: &dyn Seal) -> Option<(Block, usize)> {
    let b = bytes.get_mut(from..)?;
    if b.len() < HEAD {
        return None;
    }
    let (kind, len) = (u32_at(b, 0), u32_at(b, 4) as usize);
    let (front, body) = b.split_at_mut(HEAD);
    let body = body.get_mut(..len)?;
    let (tag, nonce) = (bytes16(front, 8), Place::Index(base + from as u64).nonce());
    let next = from + HEAD + len;
    match kind {
        RUN if len == RUN_BODY => {
            let key = seal.key(&bytes16(body, 0))?;
            let bound = [&front[..8], body].concat();
            key.open(nonce, &bound, &mut [], &tag).then(|| (Block::Run(key), next))
        }
        ENTRIES => {
            let opened = key?.open(nonce, &front[..8], body, &tag);
            opened.then_some((Block::Entries(from + HEAD..next), next))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Rng;

    fn entry(sizes: &[u32], tags: usize) -> Vec<u8> {
        let mut out = Vec::new();
        let record = Record {
            id: &[1; 16],
            stamp: 5,
            place: 3 * STEP as u64,
            grade: 1,
            kind: 2,
            sizes,
            tags: Some(&vec![[9; 16]; tags]),
            meta: &[7; 3],
        };
        add_record(&mut out, &record);
        out
    }

    /// The parts of a record are read without those that follow: a chunk ends
    /// where a part ends, and none is so short that the disk would give more.
    #[test]
    fn chunks_follow_the_parts() {
        let of = |sizes: &[u32]| cuts(sizes.iter().copied()).map(|c| c.len()).collect::<Vec<_>>();
        assert_eq!(of(&[]), [0; 0]);
        assert_eq!(of(&[0, 0]), [0; 0]);
        assert_eq!(of(&[0, 1, 0]), [1]);
        assert_eq!(of(&[2344, 3630, 10_497, 29_070, 69_829]), [5974, 10_497, 29_070, 65_536, 4293]);
        assert_eq!(of(&[65_536]), [65_536]);
        assert_eq!(of(&[65_537, 10]), [65_536, 1, 10]);
        // a short part does not wait for a long one
        assert_eq!(of(&[10, 8182, 1]), [8192, 1]);
        assert_eq!(of(&[10, 8183, 1]), [10, 8183, 1]);
        let mut rng = Rng(3);
        for _ in 0..20_000 {
            let mut size = || rng.next() as u32 >> (12 + rng.below(20));
            let sizes: Vec<u32> = (0..size() % 33).map(|_| size()).collect();
            let chunks: Vec<Range<usize>> = cuts(sizes.iter().copied()).collect();
            let mut end = 0;
            for chunk in &chunks {
                assert!(chunk.start == end && !chunk.is_empty() && chunk.len() <= CHUNK);
                end = chunk.end;
            }
            let mut start = 0;
            for &size in &sizes {
                let part = start..start + size as usize;
                start = part.end;
                let holds: Vec<_> = chunks.iter().filter(|c| c.start < part.end && part.start < c.end).collect();
                assert!(part.len() > CHUNK || holds.len() <= 1, "{sizes:?}");
                // nothing of what follows is read with it, but in two pages
                let last = holds.last().map_or(part.clone(), |c| c.start..c.end);
                assert!(last.end == part.end || last.len() <= 2 * PAGE, "{sizes:?}");
            }
            assert_eq!(start, end);
        }
    }

    /// Seals nothing, and shows in the tag the place it was given, the length of
    /// what is bound and its first bytes.
    struct Bare;

    impl Seal for Bare {
        fn salt(&self) -> Option<[u8; 16]> {
            Some([0xa5; 16])
        }

        fn key(&self, _: &[u8; 16]) -> Option<Box<dyn Key>> {
            Some(Box::new(Bare))
        }
    }

    impl Key for Bare {
        fn seal(&self, nonce: [u8; 12], bound: &[u8], _: &mut [u8]) -> Option<[u8; 16]> {
            let mut tag = [0; 16];
            tag[..12].copy_from_slice(&nonce);
            tag[12] = bound.len() as u8;
            tag[13..].copy_from_slice(&bound[..3]);
            Some(tag)
        }

        fn open(&self, _: [u8; 12], _: &[u8], _: &mut [u8], _: &[u8; 16]) -> bool {
            true
        }
    }

    /// These bytes are on the disks of the users: another format needs another
    /// magic, or their packs are read wrong instead of not at all.
    #[test]
    fn the_format_does_not_change() {
        assert_eq!(MAGIC, *b"AURPACK2");
        let (run, key) = run(&Bare, 8, 0x0304).expect("nothing is refused");
        let tag = [1, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 32, 1, 0, 0];
        let body = [[0xa5; 16].as_slice(), &[4, 3, 0, 0, 0, 0, 0, 0]].concat();
        assert_eq!(run, [&[1, 0, 0, 0, 24, 0, 0, 0][..], &tag, &body].concat());

        let mut all = entry(&[10, 20, 70_000], 3);
        let mut right = vec![112, 0, 0, 0, 1, 3, 3, 0];
        right.extend([1; 16]);
        right.extend([5, 0, 0, 0, 0, 0, 0, 0]);
        right.extend([3, 0, 0, 0, 0x8e, 0x11, 1, 0, 1, 0, 0, 0, 2, 0, 0, 0]);
        right.extend([10, 0, 0, 0, 20, 0, 0, 0, 0x70, 0x11, 1, 0]);
        right.extend([9; 48]);
        right.extend([7; 3]);
        right.resize(112, 0);
        assert_eq!(all, right);
        add_forgotten(&mut all, &[6; 16], 0x0708);
        right.extend([32, 0, 0, 0, 2, 0, 0, 0]);
        right.extend([6; 16]);
        right.extend([8, 7, 0, 0, 0, 0, 0, 0]);
        assert_eq!(all, right);

        let block = entries(&*key, 0x0506, &all).expect("nothing is refused");
        let tag = [1, 0, 0, 0, 6, 5, 0, 0, 0, 0, 0, 0, 8, 2, 0, 0];
        assert_eq!(block, [&[2, 0, 0, 0, 144, 0, 0, 0][..], &tag, &all].concat());

        assert_eq!(bound(&[1; 16], 2, 3), *[[1; 16].as_slice(), &[2, 0, 0, 0, 3, 0, 0, 0]].concat());
        assert_eq!(Place::Data(4).nonce(), [0, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!((PAGE, CHUNK, STEP, BEGUN), (4096, 65_536, 16, 56));
    }

    /// Only a faulty viewer that has the key could write such entries: what
    /// they say of themselves must hold together.
    #[test]
    fn entries_that_lie_are_refused() {
        let good = entry(&[10, 20, 70_000], 3);
        assert_eq!(items(&good).count(), 1);
        for (at, value) in [(5, 2), (5, 4), (5, 33), (6, 11), (36, 0x8f), (36, 0x8d), (48, 11)] {
            let mut lies = good.clone();
            lies[at] = value;
            assert_eq!(items(&lies).count(), 0, "{value} at {at}");
        }
        // too few tags, sums that go round, and records that are too long
        assert_eq!(items(&entry(&[10, 20, 70_000], 2)).count(), 0);
        let mut round = good.clone();
        round[48..52].copy_from_slice(&u32::MAX.to_le_bytes());
        round[52] = 31;
        assert_eq!(items(&round).count(), 0);
        round[36..40].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(items(&round).count(), 0);
        assert_eq!(items(&entry(&[LONGEST + 1], 8193)).count(), 0);
        assert_eq!(items(&entry(&[LONGEST], 8192)).count(), 1);
        assert_eq!(items(&entry(&[1; 33], 1)).count(), 0);
    }

    /// Whatever the bytes, nothing is read outside of them.
    #[test]
    fn entries_changed_anywhere_are_read_within_their_bytes() {
        let good = entry(&[10, 20, 70_000], 3);
        let mut rng = Rng(77);
        let mut read = 0;
        for _ in 0..20_000 {
            let mut b = [&good[..], &good].concat();
            for _ in 0..1 + rng.below(3) {
                let at = rng.below(b.len());
                b[at] = rng.next() as u8;
            }
            b.truncate(b.len() - rng.below(4) * rng.below(good.len()) / 3);
            for (at, item) in items(&b) {
                let Item::Record(_) = item else { continue };
                let e = Entry::at(&b, at);
                std::hint::black_box((
                    e.sizes().map(u64::from).sum::<u64>(),
                    (e.id(), e.meta().len(), e.start_of(e.parts())),
                    (0..e.chunks().count()).map(|c| e.tag(c)[0]).max(),
                ));
                read += 1;
            }
        }
        assert!(read > 15_000, "{read}: too few went that far");
    }
}
