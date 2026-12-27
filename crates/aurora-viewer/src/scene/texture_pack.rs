//! What the store's texture pack (`cache_pack.rs`) keeps of a texture, each
//! under a key of its own: its record, and its file.
//!
//! The record is what the decoder read in the file, in a form that it reads
//! back several times faster (`aurora_j2k::record`). A texture back in view
//! is made from it, at any size up to the one that was made before, without
//! its file. The levels themselves would be read faster still, but they take
//! five to six times the room of the file they come from; this takes a tenth
//! more than the file, and less than the part of it that a texture seen from
//! afar has brought.
//!
//! A record is cut in parts, one for each size, the smallest first: a texture
//! seen from afar reads the first ones. What comes back is sealed, and the
//! decoder checks it like any file.
//!
//! The file, as much of it as has come, is there for the sizes that the record
//! does not have yet: the rest is asked for from where it ends. It is not
//! written any more once the record has the full size, and leaves with time;
//! whoever wants the original asks the network for it again.
//!
//! One pack has the textures of every grid. The same id may be another texture on
//! another grid: Second Life's are under keys made of their own ids, those of each
//! other grid under keys of its own ([`Pack`]).

use super::mesh_pack::{id_on, key};
use super::texture_level::discard_size;
use crate::ui::texture_library::texture_view::{Metadata, metadata};
use aurora_assets::J2kInfo;
use aurora_assets::j2k::{MAX_DISCARD_LEVEL, Shown};
use aurora_j2k::workshop;
use aurora_render::TexelFormat;
use aurora_texture_pack::{Answer, Found, Id, New};
use sha2::{Digest, Sha256};
use std::ffi::{OsStr, OsString};
use std::sync::{Arc, RwLock, RwLockReadGuard};
use uuid::Uuid;

/// Bumped when the layout changes, and when a picture that is made from a
/// record is no longer the one that its file gives. It is part of the key: two
/// versions of the viewer on one folder have a record each, and those of the
/// older one leave with time.
const VERSION: u8 = 6;
/// Of 1 and 2, the levels themselves, nothing is left.
const KIND: u32 = 3;
/// The bytes of a file as they were received.
const FILE: u32 = 4;
/// Of the grade of a file: that is all of it. Then come its bytes, so that
/// more of them take the place of fewer.
const WHOLE: u32 = 1 << 31;

/// What a record says of itself: its head, the digest of the bytes that it
/// comes from and how many they are, then who uploaded the texture and when.
const META: usize = BY + 16 + 14;
const SOURCE: usize = 16;
const LENGTH: usize = SOURCE + 32;
const BY: usize = LENGTH + 4;
const MAX_SIDE: u32 = 16_384;
/// Flags of the head.
const HARMED: u8 = 1;

/// The pack as the store of one grid sees it. What is read for a grid keeps it: a
/// decode or a write that ends once another grid has taken its place still goes
/// under the keys of its own.
pub struct Pack {
    shared: Arc<aurora_texture_pack::Pack>,
    /// `cache::other_grid` of the store.
    grid: Option<OsString>,
}

impl Pack {
    pub fn new(shared: Arc<aurora_texture_pack::Pack>, grid: Option<&OsStr>) -> Pack {
        Pack {
            shared,
            grid: grid.map(OsStr::to_owned),
        }
    }

    /// The same pack for the store of another grid.
    pub fn on(&self, grid: Option<&OsStr>) -> Pack {
        Pack::new(self.shared.clone(), grid)
    }

    fn record_key(&self, id: &Uuid) -> Id {
        key(&id_on(self.grid.as_deref(), id), KIND << 8 | u32::from(VERSION))
    }

    fn file_key(&self, id: &Uuid) -> Id {
        key(&id_on(self.grid.as_deref(), id), FILE << 8)
    }
}

impl std::ops::Deref for Pack {
    type Target = aurora_texture_pack::Pack;

    fn deref(&self) -> &Self::Target {
        &self.shared
    }
}

/// What is known of a record without reading it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Head {
    /// The JPEG 2000 image that it comes from.
    pub info: J2kInfo,
    /// Discard level of the finest size that it gives.
    pub finest: u8,
    /// BC7 would harm this texture. (A small level alone does not say so of
    /// the larger ones: they are tried.)
    pub harmed: bool,
}

/// A record that pictures can be made from. It stays readable whatever
/// leaves the pack meanwhile.
#[derive(Clone)]
pub struct Kept {
    pub head: Head,
    id: Uuid,
    found: Found,
    pack: Arc<Pack>,
}

/// Why the bytes of a record are not to be had.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missed {
    /// It was damaged, and is there no more.
    Damaged,
    /// The disk does not answer: the record is there still.
    Silence,
}

/// The pack still reads its index, for some milliseconds at the start, or
/// changes it this very moment: to be asked again at the next frame.
#[derive(Debug)]
pub struct NotYet;

/// The record of a texture, from memory alone. `rejected` are the digests of
/// JPEG 2000 bytes that turned out bad: what came of them is not used.
pub fn ask(pack: &Arc<Pack>, id: &Uuid, rejected: &[[u8; 32]]) -> Result<Option<Kept>, NotYet> {
    match pack.ask(&pack.record_key(id)) {
        Answer::Here(found) => Ok(Kept::of(pack, id, found, rejected)),
        Answer::Absent => Ok(None),
        Answer::Unknown => Err(NotYet),
    }
}

/// The same, for what works on the pixels of a texture (windows, bakes, bump
/// maps). On a worker: it may wait for the pack's index.
pub fn find(pack: &Arc<Pack>, id: &Uuid, rejected: &[[u8; 32]]) -> Option<Kept> {
    Kept::of(pack, id, pack.find(&pack.record_key(id))?, rejected)
}

/// What the pack has of a texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Has {
    /// Discard level of the finest size of its record.
    pub finest: Option<u8>,
    /// Bytes of its file, and whether that is all of it.
    pub file: Option<(usize, bool)>,
}

impl Has {
    /// The disk needs no more than this of a texture whose `bytes` first bytes
    /// are held, or `whole` file. `gives`: the finest level that they finish.
    /// Those that give no finer one than the record are not worth their place:
    /// that was three fifths of what a busy region left there.
    pub fn stands_for(&self, bytes: usize, whole: bool, gives: impl FnOnce() -> Option<u8>) -> bool {
        self.file.is_some_and(|(held, all)| all || (!whole && held >= bytes))
            || match self.finest {
                None => false,
                Some(0) => true,
                Some(finest) => !whole && gives().is_none_or(|level| level >= finest),
            }
    }
}

/// For each of these textures, in order and from memory alone.
pub fn has(pack: &Pack, ids: &[Uuid]) -> Vec<Result<Has, NotYet>> {
    let keys: Vec<Id> = ids.iter().flat_map(|id| [pack.record_key(id), pack.file_key(id)]).collect();
    let found = |answer: &Answer| match answer {
        Answer::Here(found) => Ok(Some(found.clone())),
        Answer::Absent => Ok(None),
        Answer::Unknown => Err(NotYet),
    };
    let answers = pack.ask_all(&keys);
    let of_each = answers.as_chunks::<2>().0.iter().map(|[record, file]| {
        Ok(Has {
            finest: found(record)?.and_then(|record| known(&record, &[])).map(|head| head.finest),
            file: found(file)?.as_ref().and_then(bytes_of),
        })
    });
    of_each.collect()
}

/// Whether bytes of the file of a texture may be there, from memory alone.
pub fn may_have_file(pack: &Pack, id: &Uuid) -> bool {
    !matches!(pack.ask(&pack.file_key(id)), Answer::Absent)
}

/// What a file says: its bytes, and whether they are all of them.
fn bytes_of(file: &Found) -> Option<(usize, bool)> {
    (file.kind() == FILE && file.parts() == 1).then(|| (file.size(0), file.grade() & WHOLE != 0))
}

/// The file of a texture, or its first bytes, and whether they are all of
/// them. On a worker: it reads the disk.
pub fn file(pack: &Pack, id: &Uuid) -> Option<(Vec<u8>, bool)> {
    let found = pack.find(&pack.file_key(id))?;
    let (_, whole) = bytes_of(&found)?;
    let bytes = found.read(..).ok()?;
    crate::disk_io::read(crate::disk_io::Origin::Textures, bytes.len());
    Some((bytes.to_vec(), whole))
}

/// Whether bytes of the file of a texture are there that nobody rejected
/// (`rejected` as in [`ask`]). Those that were go, and they alone: another
/// viewer may put good ones there meanwhile. On a worker.
pub fn has_good_file(pack: &Pack, id: &Uuid, rejected: &[[u8; 32]]) -> bool {
    let Some(found) = pack.find(&pack.file_key(id)).filter(|found| bytes_of(found).is_some()) else {
        return false;
    };
    let Ok(bytes) = found.read(..) else { return false };
    crate::disk_io::read(crate::disk_io::Origin::Textures, bytes.len());
    let good = !rejected.contains(&Sha256::digest(&bytes[..]).into());
    if !good {
        found.forget();
    }
    good
}

/// Keeps the file of a texture, or its first bytes (`whole`: that is all of
/// it), in place of fewer. `rejected` as in [`ask`]: such bytes are not kept,
/// and those that are there give their place. On a worker. False: as many are
/// there, or too much waits to be written.
pub fn keep_file(pack: &Pack, id: &Uuid, bytes: &Arc<Vec<u8>>, whole: bool, rejected: &[[u8; 32]]) -> bool {
    struct Shared(Arc<Vec<u8>>);
    impl AsRef<[u8]> for Shared {
        fn as_ref(&self) -> &[u8] {
            &self.0
        }
    }
    if !rejected.is_empty() {
        if rejected.contains(&Sha256::digest(&bytes[..]).into()) {
            return false;
        }
        has_good_file(pack, id, rejected);
    }
    let size = bytes.len() as u32;
    let new = New {
        id: pack.file_key(id),
        kind: FILE,
        grade: size.min(WHOLE - 1) | if whole { WHOLE } else { 0 },
        meta: &[],
        sizes: &[size],
    };
    let is_taken = pack.put(&new, Shared(bytes.clone()));
    crate::disk_io::given(crate::disk_io::Origin::Textures, bytes.len(), is_taken)
}

pub fn forget_file(pack: &Pack, id: &Uuid) {
    pack.forget(&pack.file_key(id));
}

pub fn forget_record(pack: &Pack, id: &Uuid) {
    pack.forget(&pack.record_key(id));
}

/// Held by a decode from before the frame can have its result until its record
/// is in the pack.
static KEEPING: RwLock<()> = RwLock::new(());

pub fn keeping() -> RwLockReadGuard<'static, ()> {
    KEEPING.read().unwrap_or_else(|e| e.into_inner())
}

/// Takes a texture out of the pack, with the record of any decode that the
/// frame has the result of: a refresh waits for nothing else to be under way.
/// On a worker.
pub fn forget(pack: &Pack, id: &Uuid) {
    let _kept = KEEPING.write().unwrap_or_else(|e| e.into_inner());
    forget_record(pack, id);
    forget_file(pack, id);
}

/// Takes out the record of a texture when it came of rejected bytes. On a
/// worker.
pub fn forget_rejected(pack: &Pack, id: &Uuid, rejected: &[[u8; 32]]) {
    if let Some(record) = pack.find(&pack.record_key(id)).filter(|record| known(record, rejected).is_none()) {
        record.forget();
    }
}

/// How good a record is: the finest first.
fn grade(finest: u8) -> u32 {
    (u8::MAX - finest).into()
}

/// Whether a decode of the level `discard` is to give a record: none as good
/// is there, and the disk keeps up.
pub fn wants(pack: &Pack, id: &Uuid, discard: u8) -> bool {
    if let Answer::Here(found) = pack.ask(&pack.record_key(id))
        && known(&found, &[]).is_none()
    {
        // (whatever its grade, it would have this texture decoded at each
        // visit)
        found.forget();
    }
    pack.wants(&pack.record_key(id), grade(discard))
}

/// Gives the pack what a decode read in the file `source`. False: it has as
/// good a record, or too much waits to be written.
pub fn write(pack: &Pack, id: &Uuid, head: &Head, source: &[u8], record: workshop::Record) -> bool {
    let mut sizes = Vec::with_capacity(head.parts());
    let mut done = 0;
    for discard in (head.finest..=head.coarsest()).rev() {
        // (two sizes may end at the same byte)
        let size = aurora_j2k::record::useful(&record, discard.into()).and_then(|end| end.checked_sub(done));
        let Some(size) = size else { return false };
        done += size;
        sizes.push(size as u32);
    }
    let new = New {
        id: pack.record_key(id),
        kind: KIND,
        grade: grade(head.finest),
        meta: &head.written(source),
        sizes: &sizes,
    };
    crate::disk_io::given(crate::disk_io::Origin::Textures, done, pack.put(&new, record))
}

/// What a record says, if it can be used. `rejected` as in [`ask`].
pub fn known(found: &Found, rejected: &[[u8; 32]]) -> Option<Head> {
    let meta: &[u8; META] = found.meta().try_into().ok()?;
    if found.kind() != KIND || meta[0] != VERSION || rejected.iter().any(|bad| bad == &meta[SOURCE..LENGTH]) {
        return None;
    }
    let side = |at: usize| u32::from_le_bytes([meta[at], meta[at + 1], meta[at + 2], meta[at + 3]]);
    let head = Head {
        info: J2kInfo {
            width: side(8),
            height: side(12),
            components: meta[3],
            levels: meta[4],
        },
        finest: meta[1],
        harmed: meta[2] & HARMED != 0,
    };
    let sides = [head.info.width, head.info.height];
    let good = head.finest <= MAX_DISCARD_LEVEL && sides.iter().all(|side| (1..=MAX_SIDE).contains(side)) && found.parts() == head.parts();
    good.then_some(head)
}

impl Head {
    fn written(&self, source: &[u8]) -> [u8; META] {
        let mut out = [0; META];
        out[0] = VERSION;
        out[1] = self.finest;
        out[2] = if self.harmed { HARMED } else { 0 };
        out[3] = self.info.components;
        out[4] = self.info.levels;
        out[8..12].copy_from_slice(&self.info.width.to_le_bytes());
        out[12..16].copy_from_slice(&self.info.height.to_le_bytes());
        out[SOURCE..LENGTH].copy_from_slice(&Sha256::digest(source));
        out[LENGTH..BY].copy_from_slice(&(source.len() as u32).to_le_bytes());
        // (in the codestream that is decoded, where an export reads it too: a
        // box of a JP2 file may hold another one, that names somebody else)
        let by = aurora_assets::j2k::locate_codestream(source).map(metadata);
        let Metadata { uploader, date } = by.unwrap_or_default();
        let (id, digits) = out[BY..].split_at_mut(16);
        id.copy_from_slice(uploader.unwrap_or_default().as_bytes());
        // (its 14 digits)
        let date = date.unwrap_or_default().into_bytes();
        for (out, digit) in digits.iter_mut().zip(date.into_iter().filter(u8::is_ascii_digit)) {
            *out = digit;
        }
        out
    }

    /// Discard level of the smallest size that has a part of its own.
    fn coarsest(&self) -> u8 {
        self.info.levels.min(MAX_DISCARD_LEVEL).max(self.finest)
    }

    fn parts(&self) -> usize {
        usize::from(self.coarsest() - self.finest) + 1
    }

    /// The level that it gives for `want`: that one, or the closest.
    pub fn level(&self, want: u8) -> u8 {
        want.clamp(self.finest, self.coarsest())
    }

    /// What a decode of `level` gives, most likely: texel format, size and
    /// number of levels, which decide its page.
    pub fn chain(&self, level: u8, bc7: bool) -> (TexelFormat, u32, u32, u32) {
        let (w, h) = discard_size(self.info.width, self.info.height, level);
        let blocks = bc7 && !self.harmed && TexelFormat::Bc7.fits(w, h);
        let format = if blocks { TexelFormat::Bc7 } else { TexelFormat::Rgba8 };
        (format, w, h, u32::BITS - w.max(h).leading_zeros())
    }

    fn last_part(&self, level: u8) -> usize {
        usize::from(self.coarsest() - self.level(level))
    }
}

impl Kept {
    fn of(pack: &Arc<Pack>, id: &Uuid, found: Found, rejected: &[[u8; 32]]) -> Option<Kept> {
        Some(Kept {
            head: known(&found, rejected)?,
            id: *id,
            found,
            pack: pack.clone(),
        })
    }

    /// Who uploaded the texture and when, as its file said it. This may be
    /// shown, and may refuse a right that only the uploader has. It never gives
    /// one: what an export writes has its uploader read in the file itself.
    pub(crate) fn by(&self) -> Metadata {
        let of = |found: &Found| {
            let (id, digits) = found.meta().get(BY..)?.split_at_checked(16)?;
            Some(Metadata::of(Uuid::from_slice(id).ok()?, std::str::from_utf8(digits).ok()?))
        };
        of(&self.found).unwrap_or_default()
    }

    /// It is not on the disk yet: it is read from memory.
    pub fn in_memory(&self) -> bool {
        !self.found.is_written()
    }

    /// How many bytes it was made from, when `file` begins with them: what it
    /// holds need not be read there again.
    pub fn begins(&self, file: &[u8]) -> Option<usize> {
        let (digest, length) = self.found.meta().get(SOURCE..BY)?.split_at_checked(LENGTH - SOURCE)?;
        let length = u32::from_le_bytes(length.try_into().ok()?) as usize;
        (Sha256::digest(file.get(..length)?)[..] == *digest).then_some(length)
    }

    /// The start of the record that gives `level` ([`Head::level`]): a record
    /// too, for that size and the smaller ones. On a worker: it reads the
    /// disk.
    pub fn read(&self, level: u8) -> Result<workshop::Bytes, Missed> {
        let Ok(lent) = self.found.read(0..=self.head.last_part(level)) else {
            // (the pack itself forgets what is damaged)
            if self.pack.find(&self.pack.record_key(&self.id)).is_some() {
                return Err(Missed::Silence);
            }
            self.warn();
            return Err(Missed::Damaged);
        };
        crate::disk_io::read(crate::disk_io::Origin::Textures, lent.len());
        Ok(Arc::new(lent))
    }

    /// Its picture at `discard`, or the finest that it has. None: it cannot be
    /// read.
    pub fn shown(&self, discard: u8) -> Option<Shown> {
        let level = self.head.level(discard);
        let record = self.read(level).ok()?;
        let shown = aurora_assets::j2k::decode_kept(record, level);
        shown.inspect_err(|_| self.lose()).ok()
    }

    /// No picture comes of what was read: the texture is made from its file
    /// again.
    pub fn lose(&self) {
        self.warn();
        forget_record(&self.pack, &self.id);
    }

    fn warn(&self) {
        log::warn!(
            "texture {}: its record in the disk cache is damaged, it is made from its file again",
            self.id
        );
    }
}

#[cfg(test)]
impl Kept {
    /// Bytes to read for a level.
    fn bytes(&self, level: u8) -> usize {
        (0..=self.head.last_part(level)).map(|part| self.found.size(part)).sum()
    }
}

#[cfg(test)]
pub use super::mesh_pack::Bench;

/// What the tests do with the textures of a pack.
#[cfg(test)]
impl Bench {
    /// The pack as Second Life's store sees it.
    pub fn textures(&self) -> Arc<Pack> {
        Arc::new(Pack::new(self.pack(), None))
    }

    /// Puts a record of the level `discard` of `file` in the pack in place of
    /// the one that it had.
    pub fn keep(&self, id: Uuid, file: &[u8], discard: u8, harmed: bool) {
        self.keep_of(id, file, (discard, harmed), file);
    }

    /// The same, of a file that the test only names: `source`.
    pub fn keep_of(&self, id: Uuid, file: &[u8], what: (u8, bool), source: &[u8]) {
        self.gives(id, file, what, source);
        self.written();
    }

    /// The same, which the pack's thread has still to write.
    pub fn gives(&self, id: Uuid, file: &[u8], (discard, harmed): (u8, bool), source: &[u8]) {
        let pack = self.textures();
        self.settle();
        forget_record(&pack, &id);
        let (record, head) = record(file, discard, harmed);
        assert!(write(&pack, &id, &head, source, record));
    }

    /// Puts the first bytes of a file there, or all of them, in place of what
    /// it had.
    pub fn keep_file(&self, id: Uuid, bytes: &[u8], whole: bool) {
        let pack = self.textures();
        forget_file(&pack, &id);
        assert!(keep_file(&pack, &id, &Arc::new(bytes.to_vec()), whole, &[]));
        self.written();
    }

    /// Its file, as the disk has it.
    pub fn file(&self, id: Uuid) -> Option<(Vec<u8>, bool)> {
        file(&self.textures(), &id)
    }

    /// Puts a record there whose bytes are not a texture.
    pub fn damage(&self, id: Uuid, file: &[u8], discard: u8) {
        let pack = self.textures();
        let head = Head {
            info: aurora_assets::j2k_info(file).expect("headers"),
            finest: discard,
            harmed: false,
        };
        {
            // (as in [`forget`]: a decode that ends meanwhile gives its own
            // after this one, never between the two)
            let _kept = KEEPING.write().unwrap_or_else(|e| e.into_inner());
            forget_record(&pack, &id);
            put(&pack, id, (KIND, grade(discard)), &head.written(file), &vec![40; head.parts()]);
        }
        self.written();
    }

    /// Waits for the records of the decodes that the frame has the result of.
    pub fn settle(&self) {
        drop(KEEPING.write().unwrap_or_else(|e| e.into_inner()));
    }

    /// Waits until all that was put there is on the disk. While its thread is
    /// at work the pack may say that it does not know: the frames ask again,
    /// a test that plays a single one waits here first.
    pub fn written(&self) {
        self.settle();
        assert!(self.textures().flush(std::time::Duration::from_secs(60)));
    }

    /// The record of a texture, if it has one that can be used.
    pub fn kept(&self, id: Uuid) -> Option<Kept> {
        self.usable(id, &[])
    }

    /// `rejected` as in [`ask`].
    pub fn usable(&self, id: Uuid, rejected: &[[u8; 32]]) -> Option<Kept> {
        self.settle();
        let until = std::time::Instant::now() + Self::PATIENCE;
        loop {
            // (it does not wait for the thread that writes: it says that it
            // does not know)
            match ask(&self.textures(), &id, rejected) {
                Ok(kept) => return kept,
                Err(NotYet) => assert!(std::time::Instant::now() < until, "the pack never answers"),
            }
            std::thread::yield_now();
        }
    }
}

/// What a decode of the level `discard` of `file` gives the pack.
#[cfg(test)]
fn record(file: &[u8], discard: u8, harmed: bool) -> (workshop::Record, Head) {
    let mut order = workshop::Order::new(Arc::new(file.to_vec()), discard.into());
    order.want.bc7 = false;
    order.want.record = true;
    let mut made = workshop::Workshop::new().one(order, &workshop::Nobody).expect("a picture");
    let head = Head {
        info: aurora_assets::j2k_info(file).expect("headers"),
        finest: made.picture().discard as u8,
        harmed,
    };
    (made.record().expect("a record"), head)
}

/// Puts a record of these bytes in the pack.
#[cfg(test)]
fn put(pack: &Pack, id: Uuid, (kind, grade): (u32, u32), meta: &[u8], sizes: &[u32]) {
    let bytes: usize = sizes.iter().map(|size| *size as usize).sum();
    let new = New {
        id: pack.record_key(&id),
        kind,
        grade,
        meta,
        sizes,
    };
    assert!(pack.put(&new, vec![0; bytes]));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn in_a_pack(test: impl FnOnce(&Bench, &Arc<Pack>)) {
        let bench = Bench::new();
        test(&bench, &bench.textures());
    }

    fn file(w: u32, h: u32, components: u8) -> Vec<u8> {
        let samples = w * h * u32::from(components);
        let pixels: Vec<u8> = (0..samples)
            .map(|i| (i / 5 % 180) as u8 + (i.wrapping_mul(2_654_435_761) >> 26) as u8)
            .collect();
        aurora_assets::j2k::encode_texture_j2k(w, h, components, &pixels, false).expect("a texture")
    }

    /// What the pack has of the last of these textures. While its thread changes
    /// the table a question has no answer: it is asked again.
    fn answer_of(pack: &Pack, ids: &[Uuid]) -> Has {
        let until = std::time::Instant::now() + Bench::PATIENCE;
        loop {
            match has(pack, ids).pop().unwrap() {
                Ok(has) => return has,
                Err(NotYet) => assert!(std::time::Instant::now() < until, "the pack never answers"),
            }
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_record_gives_every_size_of_its_file_to_the_bit() {
        in_a_pack(|bench, _| {
            for (n, (w, h, components)) in [(512, 256, 3), (256, 256, 4), (64, 8, 3), (16, 16, 4)].into_iter().enumerate() {
                let (id, file) = (Uuid::from_u128(n as u128), Arc::new(file(w, h, components)));
                bench.keep(id, &file, 0, n == 1);
                let kept = bench.kept(id).unwrap();
                let expected = Head {
                    info: aurora_assets::j2k_info(&file).unwrap(),
                    finest: 0,
                    harmed: n == 1,
                };
                assert_eq!(kept.head, expected);
                let whole = kept.bytes(0);
                let mut before = 0;
                for discard in (0..=7u8).rev() {
                    let expected = aurora_assets::j2k::decode_shown(&file, discard).unwrap();
                    let got = kept.shown(discard).unwrap();
                    let sizes = |s: &Shown| (s.width, s.height, s.discard, s.components);
                    assert_eq!(sizes(&got), sizes(&expected));
                    assert!(got.rgba() == expected.rgba(), "{w} x {h}, {discard}");
                    // (the smaller, the less there is to read)
                    let bytes = kept.bytes(discard);
                    assert!((before..=whole).contains(&bytes));
                    let read = kept.read(discard).unwrap();
                    assert_eq!((*read).as_ref().len(), bytes);
                    before = bytes;
                }
            }
        });
    }

    /// For the resource monitor: a file, then a record.
    #[test]
    fn what_the_pack_takes_counts_among_the_bytes_written() {
        in_a_pack(|_, pack| {
            let written = || crate::disk_io::totals()[crate::disk_io::Origin::Textures as usize].1;
            // (other tests write textures meanwhile, few of them so large)
            let (id, bytes, before) = (Uuid::from_u128(25), Arc::new(vec![1; 8 << 20]), written());
            assert!(keep_file(pack, &id, &bytes, true, &[]));
            assert!(written() - before >= bytes.len() as u64);
            let file = file(512, 512, 3);
            let (record, head) = record(&file, 0, false);
            let (size, before) = (record.len() as u64, written());
            assert!(write(pack, &id, &head, &file, record));
            assert!(written() - before >= size);
        });
    }

    #[test]
    fn a_record_of_a_small_size_says_which() {
        in_a_pack(|bench, pack| {
            let (id, file) = (Uuid::from_u128(4), file(512, 512, 3));
            bench.keep(id, &file, 2, false);
            let kept = bench.kept(id).unwrap();
            assert_eq!((kept.head.finest, kept.head.coarsest(), kept.head.parts()), (2, 5, 4));
            // (finer than what is held, held, and coarser than any)
            for (want, level) in [(0, 2), (2, 2), (4, 4), (15, 5)] {
                assert_eq!(kept.head.level(want), level, "{want}");
            }
            let got = kept.shown(0).unwrap();
            assert_eq!((got.width, got.height, got.discard), (128, 128, 2));
            // a finer one takes its place, and never the other way round
            assert!(wants(pack, &id, 0) && !wants(pack, &id, 2) && !wants(pack, &id, 3));
            let (finer, head) = record(&file, 0, false);
            assert!(write(pack, &id, &head, &file, finer));
            // (while its thread changes the table, the pack takes any record)
            bench.written();
            assert!(!wants(pack, &id, 0) && !wants(pack, &id, 2));
            let (coarser, head) = record(&file, 3, false);
            assert!(!write(pack, &id, &head, &file, coarser));
            assert_eq!(bench.kept(id).map(|kept| kept.head.finest), Some(0));
        });
    }

    #[test]
    fn the_page_of_a_record_is_known_before_it_is_read() {
        let info = |width, height| J2kInfo {
            width,
            height,
            components: 3,
            levels: 5,
        };
        let head = |width, height, harmed| Head {
            info: info(width, height),
            finest: 0,
            harmed,
        };
        assert_eq!(head(1024, 512, false).chain(1, true), (TexelFormat::Bc7, 512, 256, 10));
        assert_eq!(head(1024, 512, false).chain(1, false), (TexelFormat::Rgba8, 512, 256, 10));
        assert_eq!(head(1024, 512, true).chain(0, true), (TexelFormat::Rgba8, 1024, 512, 11));
        // (its sides are not whole blocks)
        assert_eq!(head(32, 16, false).chain(3, true), (TexelFormat::Rgba8, 4, 2, 3));
    }

    #[test]
    fn what_a_bad_source_gave_is_not_used() {
        in_a_pack(|bench, _| {
            let (damaged, good) = (file(64, 64, 3), file(64, 64, 4));
            let ids = [Uuid::from_u128(2), Uuid::from_u128(3)];
            bench.keep(ids[0], &damaged, 0, false);
            bench.keep(ids[1], &good, 0, true);
            let bad = [Sha256::digest(&damaged).into()];
            assert!(bench.usable(ids[0], &[[0; 32]]).is_some() && bench.usable(ids[0], &bad).is_none());
            assert!(bench.usable(ids[1], &bad).is_some_and(|kept| kept.head.harmed));
        });
    }

    #[test]
    fn a_record_knows_the_file_that_it_begins() {
        in_a_pack(|bench, _| {
            let (id, file, other) = (Uuid::from_u128(6), file(128, 128, 3), file(128, 128, 4));
            for part in [file.len(), file.len() / 2, 0] {
                bench.keep_of(id, &file, (1, false), &file[..part]);
                let kept = bench.kept(id).unwrap();
                assert_eq!(kept.begins(&file), Some(part));
                // (fewer bytes, and those of another one)
                assert_eq!(kept.begins(&file[..part.saturating_sub(1)]).is_some(), part == 0);
                assert_eq!(kept.begins(&other).is_some(), part == 0);
            }
        });
    }

    #[test]
    fn a_record_that_no_texture_can_have_is_a_miss() {
        in_a_pack(|bench, pack| {
            let good = Head {
                info: J2kInfo {
                    width: 256,
                    height: 64,
                    components: 3,
                    levels: 5,
                },
                finest: 2,
                harmed: false,
            };
            let mut n = 100;
            let mut known_of = |meta: &[u8], kind, sizes: &[u32]| {
                n += 1;
                let id = Uuid::from_u128(n);
                put(pack, id, (kind, 1), meta, sizes);
                bench.kept(id).map(|kept| kept.head)
            };
            let (meta, sizes) = (good.written(b"source"), [5, 0, 7, 9]);
            assert_eq!(known_of(&meta, KIND, &sizes), Some(good));
            assert_eq!(known_of(&meta, KIND - 1, &sizes), None, "levels, of an older version");
            assert_eq!(known_of(&meta, KIND, &sizes[1..]), None, "a part is missing");
            assert_eq!(known_of(&meta[1..], KIND, &sizes), None);
            // (version, finest level, width, height)
            for (at, value) in [(0, VERSION + 1), (1, 9), (1, 1), (9, 0xFF), (8, 0)] {
                let mut other = meta;
                other[at] = value;
                if at == 8 {
                    other[8..12].fill(0);
                }
                assert_eq!(known_of(&other, KIND, &sizes), None, "{at}: {value}");
            }
        });
    }

    #[test]
    fn a_record_that_nobody_can_use_gives_its_place() {
        in_a_pack(|bench, pack| {
            let (id, file) = (Uuid::from_u128(9), file(64, 64, 3));
            put(pack, id, (KIND, u32::MAX), &[0; META], &[10]);
            assert!(bench.kept(id).is_none());
            bench.written();
            assert!(wants(pack, &id, 3), "whatever its grade");
            let (record, head) = record(&file, 3, false);
            assert!(write(pack, &id, &head, &file, record));
            assert!(bench.kept(id).is_some());
        });
    }

    #[test]
    fn a_record_whose_bytes_are_not_a_texture_goes() {
        in_a_pack(|bench, _| {
            let id = Uuid::from_u128(11);
            bench.damage(id, &file(64, 64, 3), 4);
            assert!(bench.kept(id).expect("as far as it says").shown(0).is_none());
            assert!(bench.kept(id).is_none());
        });
    }

    #[test]
    fn a_refresh_leaves_nothing_of_the_decodes_that_the_frame_has_seen() {
        in_a_pack(|bench, pack| {
            let (id, file) = (Uuid::from_u128(12), file(64, 64, 3));
            let (record, head) = record(&file, 0, false);
            let decode = keeping();
            // (a refresh waits for it)
            std::thread::scope(|s| {
                let refresh = s.spawn(|| forget(pack, &id));
                std::thread::sleep(std::time::Duration::from_millis(20));
                assert!(write(pack, &id, &head, &file, record));
                drop(decode);
                refresh.join().unwrap();
            });
            assert!(bench.kept(id).is_none());
        });
    }

    #[test]
    fn the_disk_keeps_what_gives_a_finer_level_than_the_record() {
        let has = |finest, file| Has { finest, file };
        // nothing there, a record that gives as much, or less
        for (finest, kept) in [(None, false), (Some(0), true), (Some(2), true), (Some(3), true), (Some(4), false)] {
            assert_eq!(has(finest, None).stands_for(900, false, || Some(3)), kept, "{finest:?}");
        }
        // bytes that finish no level, and a whole file
        assert!(has(Some(5), None).stands_for(50, false, || None));
        assert!(!has(Some(1), None).stands_for(900, true, || Some(0)));
        // its first bytes are there already, as many or fewer
        for (held, whole, kept) in [(900, false, true), (899, false, false), (900, true, false)] {
            assert_eq!(has(None, Some((held, false))).stands_for(900, whole, || Some(3)), kept);
        }
        assert!(has(None, Some((900, true))).stands_for(900, true, || Some(0)));
    }

    #[test]
    fn a_file_is_kept_until_more_of_it_has_come() {
        in_a_pack(|bench, pack| {
            let id = Uuid::from_u128(13);
            let has = || answer_of(pack, &[Uuid::from_u128(14), id]).file;
            let bytes = |n: usize| Arc::new((0..n).map(|i| (i % 251) as u8).collect::<Vec<_>>());
            assert!(has().is_none() && !may_have_file(pack, &id) && bench.file(id).is_none());
            // (bytes, all of them?, taken?)
            let steps = [
                (900, false, true),
                (900, false, false),
                (300, false, false),
                (5_000, false, true),
                (4_000, true, true),
                (9_000, false, false),
            ];
            let mut there = (0, false);
            for (n, whole, taken) in steps {
                assert_eq!(keep_file(pack, &id, &bytes(n), whole, &[]), taken, "{n} {whole}");
                if taken {
                    there = (n, whole);
                }
                assert_eq!(has(), Some(there));
                assert_eq!(bench.file(id), Some((bytes(there.0).to_vec(), there.1)));
                bench.written();
            }
            assert!(may_have_file(pack, &id));
        });
    }

    #[test]
    fn bytes_that_turned_out_bad_give_their_place_to_good_ones_of_the_same_length() {
        in_a_pack(|bench, pack| {
            let id = Uuid::from_u128(15);
            let [bad, good] = [1u8, 2].map(|value| Arc::new(vec![value; 500]));
            let rejected: [[u8; 32]; 1] = [Sha256::digest(&*bad).into()];
            bench.keep_file(id, &bad, true);
            assert!(!keep_file(pack, &id, &good, true, &[]), "nobody has said that they are bad");
            assert!(!keep_file(pack, &id, &bad, true, &rejected));
            assert_eq!(bench.file(id), Some((bad.to_vec(), true)));
            assert!(keep_file(pack, &id, &good, true, &rejected));
            assert_eq!(bench.file(id), Some((good.to_vec(), true)));
            // (good ones stay)
            bench.written();
            assert!(!keep_file(pack, &id, &Arc::new(vec![3; 40]), false, &rejected));
            assert_eq!(bench.file(id), Some((good.to_vec(), true)));
        });
    }

    #[test]
    fn only_the_file_that_was_looked_at_goes() {
        in_a_pack(|bench, pack| {
            let id = Uuid::from_u128(20);
            let [bad, good] = [1u8, 2].map(|value| Arc::new(vec![value; 500]));
            bench.keep_file(id, &bad, true);
            let looked_at = pack.find(&pack.file_key(&id)).expect("it is there");
            // (another viewer puts good bytes there meanwhile)
            bench.keep_file(id, &good, true);
            looked_at.forget();
            assert_eq!(bench.file(id), Some((good.to_vec(), true)));
        });
    }

    #[test]
    fn the_record_of_rejected_bytes_goes_and_no_other() {
        in_a_pack(|bench, pack| {
            let (id, file) = (Uuid::from_u128(18), file(64, 64, 3));
            let [others, its_own] = [&b"others"[..], &file].map(|bytes| Sha256::digest(bytes).into());
            bench.keep(id, &file, 0, false);
            forget_rejected(pack, &id, &[others]);
            assert!(bench.kept(id).is_some());
            forget_rejected(pack, &id, &[others, its_own]);
            assert!(bench.kept(id).is_none());
        });
    }

    #[test]
    fn a_record_and_a_file_come_and_go_each_by_itself() {
        in_a_pack(|bench, pack| {
            let (id, file) = (Uuid::from_u128(16), file(64, 64, 3));
            let there = || {
                let has = answer_of(pack, &[id]);
                (has.finest, has.file)
            };
            let whole = Some((file.len(), true));
            assert_eq!(there(), (None, None));
            bench.keep_file(id, &file, true);
            assert_eq!(there(), (None, whole));
            bench.keep(id, &file, 1, false);
            assert_eq!(there(), (Some(1), whole));
            bench.kept(id).unwrap().lose();
            assert_eq!(there(), (None, whole));
            bench.keep(id, &file, 0, false);
            forget_file(pack, &id);
            assert_eq!(there(), (Some(0), None));
            bench.keep_file(id, &file[..100], false);
            assert_eq!(there(), (Some(0), Some((100, false))));
            forget(pack, &id);
            assert_eq!(there(), (None, None));
        });
    }

    /// The same id may be another texture on another grid (#7068).
    #[test]
    fn each_grid_has_its_own_textures_in_the_pack() {
        in_a_pack(|bench, pack| {
            let id = Uuid::from_u128(20);
            let grids = [None, Some("a"), Some("b")].map(|grid| Arc::new(pack.on(grid.map(OsStr::new))));
            let files = [16, 32, 64].map(|side| file(side, side, 3));
            for (n, (grid, file)) in grids.iter().zip(&files).enumerate() {
                assert!(!may_have_file(grid, &id) && find(grid, &id, &[]).is_none(), "{n}");
                let (record, head) = record(file, 0, false);
                assert!(write(grid, &id, &head, file, record), "{n}");
                assert!(keep_file(grid, &id, &Arc::new(file.clone()), true, &[]), "{n}");
                bench.written();
            }
            for (n, (grid, side)) in grids.iter().zip([16, 32, 64]).enumerate() {
                let kept = find(grid, &id, &[]).expect("a record");
                assert_eq!(kept.shown(0).map(|shown| (shown.width, shown.height)), Some((side, side)), "{n}");
                assert_eq!(super::file(grid, &id), Some((files[n].clone(), true)), "{n}");
                assert_eq!(answer_of(grid, &[id]).file, Some((files[n].len(), true)), "{n}");
            }
            // (what one forgets, or finds damaged, is there still for the others)
            forget(&grids[1], &id);
            find(&grids[2], &id, &[]).expect("a record").lose();
            bench.written();
            let there = |grid: &Arc<Pack>| (find(grid, &id, &[]).is_some(), super::file(grid, &id).is_some());
            assert_eq!(
                [0, 1, 2].map(|n: usize| there(&grids[n])),
                [(true, true), (false, false), (false, true)]
            );
        });
    }

    #[test]
    fn a_record_of_another_version_is_left_to_its_viewer() {
        in_a_pack(|bench, pack| {
            let (id, file) = (Uuid::from_u128(17), file(64, 64, 3));
            let other = key(&id, KIND << 8 | u32::from(VERSION + 1));
            let new = New {
                id: other,
                kind: KIND,
                grade: u32::MAX,
                meta: &[VERSION + 1; META],
                sizes: &[10],
            };
            assert!(pack.put(&new, vec![0; 10]));
            assert!(bench.kept(id).is_none() && wants(pack, &id, 5));
            bench.keep(id, &file, 0, false);
            assert!(bench.kept(id).is_some());
            assert!(matches!(pack.ask(&other), Answer::Here(_)));
        });
    }

    #[test]
    fn a_record_says_who_uploaded_its_texture() {
        in_a_pack(|bench, _| {
            let (id, bare) = (Uuid::from_u128(18), file(64, 64, 3));
            bench.keep(id, &bare, 0, false);
            assert_eq!(bench.kept(id).unwrap().by(), Metadata::default());
            let uploader = Uuid::from_u128(12);
            for (mark, expected) in [
                (
                    format!("a={uploader}&z=20260102030405"),
                    (Some(uploader), Some("2026-01-02 03:04:05 UTC")),
                ),
                (format!("a={uploader}"), (Some(uploader), None)),
                ("z=20260102030405".to_owned(), (None, Some("2026-01-02 03:04:05 UTC"))),
                // (nobody can be read there)
                ("a=somebody&z=yesterday".to_owned(), (None, None)),
                (format!("a={}", Uuid::nil()), (None, None)),
            ] {
                let file = crate::ui::texture_library::texture_view::marked(&bare, &mark);
                bench.keep(id, &file, 0, false);
                let by = bench.kept(id).unwrap().by();
                assert_eq!((by.uploader, by.date.as_deref()), expected);
                assert_eq!(by, metadata(&file));
            }
        });
    }

    #[test]
    fn a_record_names_the_uploader_of_the_codestream_that_is_decoded() {
        use crate::ui::texture_library::texture_view::marked;
        in_a_pack(|bench, _| {
            let (id, bare) = (Uuid::from_u128(19), file(64, 64, 3));
            let [passed, decoded] = [7, 8].map(|by| marked(&bare, &format!("a={}", Uuid::from_u128(by))));
            // a JP2 file: its signature, a box that is passed over, then the one
            // of the codestream, to the end
            let length = (passed.len() as u32 + 8).to_be_bytes();
            let mut boxed = b"\0\0\0\x0CjP  \r\n\x87\n".to_vec();
            for part in [&length[..], b"free", &passed, b"\0\0\0\0jp2c", &decoded] {
                boxed.extend_from_slice(part);
            }
            bench.keep(id, &boxed, 0, false);
            assert_eq!(bench.kept(id).unwrap().by().uploader, Some(Uuid::from_u128(8)));
        });
    }
}
