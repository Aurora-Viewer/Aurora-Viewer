//! The mesh assets in the store's pack for them (`cache_pack.rs`).
//!
//! A mesh comes in pieces: the start of the asset, then the blocks that are
//! drawn, others when one comes closer. Each time, what the pack does not have
//! yet becomes a record of its own. Its index says from memory which bytes it
//! has, so nothing is read again to add to a mesh. With a file for each mesh, the
//! file was read, opened with its key, completed, sealed and written again as a
//! whole: 3.3 million cycles of the thread and 9 ms of the antivirus and the
//! system, 0.14 million and next to nothing for a record (78 KB a mesh, measured
//! on 2026-12-24).
//!
//! A return to a known place reads thousands of meshes at once, and to open a
//! file is what takes long: a millisecond one at a time, six with every worker
//! at it (`cache_names.rs`), whatever there is to read in it. The pack has its
//! files open.
//!
//! The files that earlier versions left are read as long as the pack does not
//! have the whole mesh. What they hold goes into it like what comes from the
//! network, and it removes each one once that is on the disk
//! (`Pack::put_instead_of`): at any moment one of the two has it. Without a pack,
//! in a folder that it could not open, the meshes stay in files.
//!
//! What the viewer makes for a mesh is there too. The levels of detail
//! (`level_cache.rs`), each under the name that its file would have: a new one
//! takes the place of the one before it. The tangents (`tangent_cache.rs`), under a
//! name of what they were made from: any other of the same name would be the same.
//!
//! The pack has the meshes of every grid. An id names one asset on one grid only
//! (`cache::grid_store`), so those of another grid than Second Life have other
//! keys, which the folder of their file says ([`in_pack`]).

use super::mesh_bytes::{MeshBytes, Piece, one_writer};
use aurora_texture_pack::{Found, Id, Lent, New, Pack};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::ops::RangeInclusive;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use uuid::Uuid;

/// The bytes of an asset. (Up to 4: for the textures.)
const ASSET: u32 = 5;
/// A level of detail.
const MADE: u32 = 6;
/// What is named after what it was made from.
const NAMED: u32 = 7;

/// Where the records of a mesh go, each under a key of its own: all of the asset
/// in one...
const WHOLE: usize = 0;
/// ... and from here on what came in pieces. An asset has its start and seven
/// blocks (four levels, a skin, two for the collisions) and each time brings one
/// of them at least; a file of before is one more.
const PIECES: usize = 1;
const PLACES: usize = PIECES + 9;

/// How long a thread that only writes meshes waits for room in the pack before it
/// writes a file instead: longer than the pack waits for the files of a new segment
/// with every processor taken by others, five seconds, once ten (December 2026).
/// (The tests run many at a time: they wait longer.)
const PATIENCE: Duration = Duration::from_secs(if cfg!(test) { 60 } else { 10 });
/// Bytes of that room that it leaves to the levels and the tangents, which do not
/// wait.
const LEFT: usize = 8 << 20;

/// The key of what the store keeps of an asset: `what` tells the records of one
/// apart.
pub(super) fn key(id: &Uuid, what: u32) -> Id {
    // (odd, so that no two of them fall together)
    const SPREAD: u128 = 0x9e37_79b9_7f4a_7c15_f39c_c060_5ced_c835;
    (id.as_u128() ^ SPREAD.wrapping_mul(what.into())).to_be_bytes()
}

/// The id under which the pack has the mesh `id`, whose file would be `file`: its
/// own for Second Life's, another for each other grid's.
fn in_pack(file: &Path, id: &Uuid) -> Uuid {
    id_on(crate::cache::other_grid_of(file), id)
}

/// The id under which a pack has the asset `id` of a grid (`cache::other_grid`).
pub(super) fn id_on(grid: Option<&std::ffi::OsStr>, id: &Uuid) -> Uuid {
    let Some(grid) = grid else {
        return *id;
    };
    let name = Sha256::new().chain_update(grid.as_encoded_bytes()).chain_update(id.as_bytes());
    let name: [u8; 32] = name.finalize().into();
    Uuid::from_bytes(std::array::from_fn(|i| name[i]))
}

/// `id`: [`in_pack`].
fn key_of(id: &Uuid, place: usize) -> Id {
    key(id, ASSET << 8 | place as u32)
}

/// What the store has of a mesh, whose file would be `file`. None: nothing that
/// can be read, the mesh is downloaded. On a worker: it reads the disk.
pub(super) fn read(pack: Option<&Pack>, file: &Path, id: &Uuid) -> Option<MeshBytes> {
    let Some(pack) = pack else {
        return crate::cache::read_touch(file).ok().and_then(MeshBytes::decode);
    };
    let id = &in_pack(file, id);
    let mut read = Vec::new();
    for (place, record) in records(pack, id).into_iter().enumerate() {
        let Some(record) = record else { continue };
        let Some(ranges) = ranges(&record) else {
            // nobody can use it, and it keeps another from its place
            pack.forget(&key_of(id, place));
            continue;
        };
        // (the pack sees by itself to what the disk gives back damaged)
        let Ok(bytes) = record.read(..) else { continue };
        crate::disk_io::read(crate::disk_io::Origin::Meshes, bytes.len());
        if place == WHOLE {
            return Some(MeshBytes::whole(Arc::new(bytes.to_vec())));
        }
        read.push((ranges, bytes));
    }
    // (to look for one that is not there costs nothing)
    let before = crate::cache::read_dated(file)
        .ok()
        .and_then(|(bytes, date)| Some((MeshBytes::decode(bytes)?, date)));
    if let Some((before, date)) = &before {
        // a file that stays is marked as used. Not one that the pack takes: with a new
        // date somebody seems to have written in it, and the pack would leave it there
        if !add(pack, file, id, before, Some(*date))
            && let Ok(reader) = crate::cache::reader(file)
        {
            crate::cache::touch_reader(reader);
        }
        if before.is_whole() {
            return Some(before.clone());
        }
    }
    let mut pieces: Vec<_> = before.iter().flat_map(|(before, _)| before.parts()).collect();
    for (ranges, bytes) in &read {
        let mut rest = &bytes[..];
        for &(start, len) in ranges {
            let (piece, after) = rest.split_at(len);
            pieces.push((start, piece));
            rest = after;
        }
    }
    Some(MeshBytes::joined(pieces)).filter(|bytes| !bytes.is_empty())
}

/// Keeps what is held of a mesh, beside what the store has of it already. An
/// arrival may bring them faster than a busy PC writes them: this waits until the
/// pack has room, on the threads that are there for it (`RawWriter`, jobs.rs). What
/// the pack does not take even then goes to the file, and from there into the pack
/// the next time that the mesh is read, if it has a place left there. False: neither
/// of them has it.
pub(super) fn save(pack: Option<&Pack>, file: &Path, id: &Uuid, bytes: &MeshBytes) -> bool {
    match pack {
        // (it waits without the lock of `add`, which those who read this mesh take too)
        Some(pack) if pack.wait_for_room(bytes.held() + LEFT, PATIENCE) && add(pack, file, &in_pack(file, id), bytes, None) => true,
        _ => bytes.save(file).is_ok(),
    }
}

/// Gives the pack what it does not have of these bytes. `moved`: they are what was in
/// `file` when it had this date; it goes once all of them are on the disk, unless
/// somebody has written there since. False: the pack has not taken them, as too much
/// waits for it or this mesh has no place left there. `id`: [`in_pack`].
fn add(pack: &Pack, file: &Path, id: &Uuid, bytes: &MeshBytes, moved: Option<SystemTime>) -> bool {
    // (two threads would choose the same place)
    let _one = one_writer(file);
    let records = records(pack, id);
    let (place, mut pieces) = if bytes.is_whole() && records[WHOLE].is_none() {
        (Some(WHOLE), bytes.beyond([]))
    } else {
        let free = (PIECES..PLACES).find(|&place| records[place].is_none());
        let known = records.iter().flatten().filter_map(ranges).flatten();
        (free, bytes.beyond(known))
    };
    // (no asset is that long: a reply that says so is not believed)
    pieces.retain(|piece| u32::try_from(piece.start).is_ok());
    if pieces.is_empty() {
        if let Some(date) = moved
            && records.iter().flatten().all(Found::is_written)
        {
            let _ = crate::cache::remove_dated(file, date);
        }
        return true;
    }
    // (in more pieces than any asset has: its file has them)
    let Some(place) = place else { return false };
    let starts: Vec<u8> = pieces.iter().flat_map(|piece| (piece.start as u32).to_le_bytes()).collect();
    let sizes: Vec<u32> = pieces.iter().map(|piece| piece.as_ref().len() as u32).collect();
    let bytes = Piece::together(&pieces);
    let new = New {
        id: key_of(id, place),
        kind: ASSET,
        // (whatever has come is as good as another)
        grade: 0,
        meta: &starts,
        sizes: &sizes,
    };
    let len = bytes.as_ref().len();
    let is_taken = match moved {
        Some(date) => pack.put_instead_of(file.into(), date, &new, bytes),
        None => pack.put(&new, bytes),
    };
    crate::disk_io::given(crate::disk_io::Origin::Meshes, len, is_taken)
}

/// What the pack has of a mesh, by place: from memory alone. `id`: [`in_pack`].
fn records(pack: &Pack, id: &Uuid) -> Vec<Option<Found>> {
    pack.find_all(&std::array::from_fn::<Id, PLACES, _>(|place| key_of(id, place)))
}

/// What a record has of its asset: `(start, length)` of each of its parts. None:
/// it does not say.
fn ranges(record: &Found) -> Option<Vec<(usize, usize)>> {
    let (starts, rest) = record.meta().as_chunks();
    let good = record.kind() == ASSET && !starts.is_empty() && starts.len() == record.parts() && rest.is_empty();
    let range = |(part, start): (usize, &[u8; 4])| (u32::from_le_bytes(*start) as usize, record.size(part));
    good.then(|| starts.iter().enumerate().map(range).collect())
}

/// The key of what the viewer made: the name of its file says of which mesh, and
/// what it is.
fn made_key(file: &Path) -> Option<Id> {
    let name: [u8; 32] = Sha256::digest(file.file_name()?.as_encoded_bytes()).into();
    Some(key(&in_pack(file, &Uuid::from_bytes(*name.first_chunk()?)), MADE << 8))
}

/// What the viewer made for a mesh, whose file would be `file`, as `usable` takes
/// it out of its bytes. None: there is none of these sizes, or none that is of
/// use. On a worker: it reads the disk.
pub(super) fn made<T>(file: &Path, sizes: RangeInclusive<usize>, usable: impl FnOnce(Vec<u8>) -> Option<T>) -> Option<T> {
    made_in(crate::cache::mesh_pack().as_deref(), file, sizes, usable)
}

fn made_in<T>(pack: Option<&Pack>, file: &Path, sizes: RangeInclusive<usize>, usable: impl FnOnce(Vec<u8>) -> Option<T>) -> Option<T> {
    let id = made_key(file)?;
    if let Some(found) = pack.and_then(|pack| pack.find(&id)) {
        let bytes = found.read(..).ok()?;
        crate::disk_io::read(crate::disk_io::Origin::Meshes, bytes.len());
        return sizes.contains(&bytes.len()).then(|| usable(bytes.to_vec())).flatten();
    }
    let mut reader = crate::cache::reader(file).ok()?;
    // (a file that has no date stays)
    let date = reader.get_ref().metadata().and_then(|about| about.modified());
    let date = date.unwrap_or(SystemTime::UNIX_EPOCH);
    let len = usize::try_from(reader.len()).ok().filter(|len| sizes.contains(len))?;
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes).ok()?;
    crate::disk_io::read(crate::disk_io::Origin::Meshes, len);
    let Some(pack) = pack else {
        let made = usable(bytes)?;
        crate::cache::touch_reader(reader);
        return Some(made);
    };
    let made = usable(bytes.clone())?;
    if !put_made(pack, id, 0, bytes, file, date) && pack.find(&id).is_none() {
        // (a file that stays is marked as used, as in `read`)
        crate::cache::touch_reader(reader);
    }
    Some(made)
}

/// Gives the pack what the viewer made for a mesh, in place of what it had under
/// the name of `file`. Without a pack, or when too much waits for the disk, the
/// bytes come back: they are for that file. (When another thread takes the room
/// at that very moment nobody keeps them: they are made again.)
pub(super) fn keep_made(file: &Path, bytes: Vec<u8>) -> Option<Vec<u8>> {
    keep_made_in(crate::cache::mesh_pack().as_deref(), file, bytes)
}

fn keep_made_in(pack: Option<&Pack>, file: &Path, bytes: Vec<u8>) -> Option<Vec<u8>> {
    let Some((pack, id)) = pack.zip(made_key(file)) else {
        return Some(bytes);
    };
    let last = pack.find(&id);
    if !pack.wait_for_room(bytes.len(), Duration::ZERO) {
        if last.is_some() {
            // (it would answer before the file)
            pack.forget(&id);
        }
        return Some(bytes);
    }
    // (no order among them: the last one made is the one that is wanted)
    let grade = last.map_or(0, |last| last.grade().saturating_add(1));
    // (nor is what the file has of any use now)
    put_made(pack, id, grade, bytes, file, SystemTime::now());
    None
}

/// The pack takes this, unless too much waits for the disk (false), and `file` goes,
/// which has the same or something older, unless somebody has written there since
/// `date`.
fn put_made(pack: &Pack, id: Id, grade: u32, mut bytes: Vec<u8>, file: &Path, date: SystemTime) -> bool {
    // (it stays in memory for some seconds, room for the worst case included)
    bytes.shrink_to_fit();
    let Ok(size) = u32::try_from(bytes.len()) else { return false };
    let new = New {
        id,
        kind: MADE,
        grade,
        meta: &[],
        sizes: &[size],
    };
    let is_taken = pack.put_instead_of(file.into(), date, &new, bytes);
    crate::disk_io::given(crate::disk_io::Origin::Meshes, size as usize, is_taken)
}

/// What was kept under a name that says all that it was made from, if it is
/// `usable`. On a worker: it reads the disk.
pub(super) fn named(pack: &Pack, name: u128, usable: impl FnOnce(&[u8]) -> bool) -> Option<Lent> {
    let found = pack.find(&name.to_le_bytes())?;
    let bytes = found.read(..).ok()?;
    crate::disk_io::read(crate::disk_io::Origin::Meshes, bytes.len());
    if found.kind() == NAMED && usable(&bytes) {
        return Some(bytes);
    }
    // it would keep the next one from its place
    forget_named(pack, name);
    None
}

/// Keeps this under its name, unless the pack has it already or too much waits for
/// the disk. (Nothing else is to keep these bytes: they are in memory until they are
/// written.)
pub(super) fn keep_named(pack: &Pack, name: u128, bytes: Vec<u8>) {
    let Ok(size) = u32::try_from(bytes.len()) else { return };
    let new = New {
        id: name.to_le_bytes(),
        kind: NAMED,
        grade: 0,
        meta: &[],
        sizes: &[size],
    };
    let is_taken = pack.put(&new, bytes);
    crate::disk_io::given(crate::disk_io::Origin::Meshes, size as usize, is_taken);
}

pub(super) fn forget_named(pack: &Pack, name: u128) {
    pack.forget(&name.to_le_bytes());
}

/// A pack for a test, in a folder of its own that goes with it.
#[cfg(test)]
pub struct Bench {
    pack: Option<Arc<Pack>>,
    folder: std::path::PathBuf,
}

#[cfg(test)]
impl Bench {
    /// (the files of the pack may take ten seconds with every processor taken)
    pub(super) const PATIENCE: std::time::Duration = std::time::Duration::from_secs(60);

    pub fn new() -> Bench {
        Bench::with(aurora_texture_pack::Options::default())
    }

    /// One that takes nothing, as if too much waited for the disk.
    pub fn stuck() -> Bench {
        Bench::with_room(0)
    }

    /// One in which no more than this may wait for the disk.
    pub fn with_room(waiting: usize) -> Bench {
        Bench::with(aurora_texture_pack::Options {
            waiting,
            ..Default::default()
        })
    }

    fn with(options: aurora_texture_pack::Options) -> Bench {
        /// (the pack's own tests see to the sealing)
        struct Plain;
        impl aurora_texture_pack::Seal for Plain {
            fn salt(&self) -> Option<[u8; 16]> {
                Some(*Uuid::new_v4().as_bytes())
            }
            fn key(&self, _: &[u8; 16]) -> Option<Box<dyn aurora_texture_pack::Key>> {
                Some(Box::new(Plain))
            }
        }
        impl aurora_texture_pack::Key for Plain {
            fn seal(&self, _: [u8; 12], _: &[u8], _: &mut [u8]) -> Option<[u8; 16]> {
                Some([7; 16])
            }
            fn open(&self, _: [u8; 12], _: &[u8], _: &mut [u8], tag: &[u8; 16]) -> bool {
                *tag == [7; 16]
            }
        }
        let folder = std::env::temp_dir().join(format!("aurora-pack-{}", Uuid::new_v4()));
        // (through the system's cache: what was just written comes back without the
        // disk, which the pack gives up after a second, and the drive is not measured
        // for each test, 8 MB written and read three times)
        let options = aurora_texture_pack::Options {
            direct: Some(false),
            ..options
        };
        let pack = Pack::open(&folder, Arc::new(Plain), &options).unwrap();
        assert!(pack.wait(Self::PATIENCE));
        Bench {
            pack: Some(Arc::new(pack)),
            folder,
        }
    }

    pub fn pack(&self) -> Arc<Pack> {
        self.pack.clone().unwrap()
    }
}

#[cfg(test)]
impl Drop for Bench {
    fn drop(&mut self) {
        // (closed here unless a streamer still has it)
        drop(self.pack.take());
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::Instant;

    /// A pack, and a folder for the files beside it.
    struct Store {
        bench: Bench,
        dir: PathBuf,
    }

    impl Store {
        fn new(bench: Bench) -> Store {
            let dir = std::env::temp_dir().join(format!("aurora-mesh-pack-{}", Uuid::new_v4()));
            std::fs::create_dir_all(dir.join("mesh")).unwrap();
            Store { bench, dir }
        }

        fn file(&self, id: &Uuid) -> PathBuf {
            crate::cache::path(&self.dir, "mesh", id, "mesh")
        }

        fn read(&self, id: &Uuid) -> Option<MeshBytes> {
            read(Some(&self.bench.pack()), &self.file(id), id)
        }

        fn save(&self, id: &Uuid, bytes: &MeshBytes) {
            save(Some(&self.bench.pack()), &self.file(id), id, bytes);
        }

        /// What each record of a mesh has, by place.
        fn has(&self, id: &Uuid) -> Vec<Vec<(usize, usize)>> {
            records(&self.bench.pack(), id).iter().flatten().filter_map(ranges).collect()
        }

        fn files(&self) -> usize {
            std::fs::read_dir(self.dir.join("mesh")).unwrap().count()
        }

        /// Waits until all that was saved is on the disk, and the files whose place
        /// it took are gone: a second after the last read.
        fn written(&self) -> bool {
            const LONG: Duration = Duration::from_secs(60);
            let (pack, begin) = (self.bench.pack(), Instant::now());
            let is_written = pack.flush(LONG);
            while pack.stats().replaced > 0 && begin.elapsed() < LONG {
                std::thread::sleep(Duration::from_millis(10));
            }
            is_written && pack.stats().replaced == 0
        }

        /// The file of this mesh is there, or all that the pack has of it is on the
        /// disk already, on a PC that has other things to do than this test.
        fn stays(&self, id: &Uuid) -> bool {
            self.file(id).exists() || records(&self.bench.pack(), id).iter().flatten().all(Found::is_written)
        }
    }

    impl Drop for Store {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn asset_of(len: usize) -> Arc<Vec<u8>> {
        Arc::new((0..len).map(|i| (i * 7 + i / 251) as u8).collect())
    }

    /// Some blocks of an asset: (start, length).
    fn blocks(asset: &[u8], ranges: &[(usize, usize)]) -> MeshBytes {
        let mut bytes = MeshBytes::default();
        for &(start, len) in ranges {
            bytes.add(start, Arc::new(asset[start..start + len].to_vec()));
        }
        bytes
    }

    /// These blocks are held, as they are in the asset.
    fn holds(bytes: &MeshBytes, asset: &[u8], ranges: &[(usize, usize)]) -> bool {
        ranges
            .iter()
            .all(|&(start, len)| bytes.section((start, len)) == Some(&asset[start..start + len]))
    }

    /// As a mesh comes: each time what is new, and nothing else, becomes a record,
    /// and the blocks come back whole though they came in pieces.
    #[test]
    fn each_piece_of_a_mesh_is_written_once_and_all_of_them_come_back() {
        let store = Store::new(Bench::new());
        let (asset, id) = (asset_of(60_000), Uuid::from_u128(1));
        type Ranges = &'static [(usize, usize)];
        // (what a reply brings, what the pack did not have)
        let replies: [(Ranges, Ranges); 5] = [
            (&[(0, 8192)], &[(0, 8192)]),
            // the rest of a block that began in the first one, joined to it
            (&[(0, 20_000)], &[(8192, 11_808)]),
            (&[(30_000, 500), (40_000, 500)], &[(30_000, 500), (40_000, 500)]),
            (&[(30_100, 100)], &[]),
            (&[(29_000, 12_000)], &[(29_000, 1000), (30_500, 9500), (40_500, 500)]),
        ];
        let (mut held, mut records) = (MeshBytes::default(), Vec::new());
        for (n, (came, new)) in replies.into_iter().enumerate() {
            held.merge(blocks(&asset, came));
            // (twice: the second time brings nothing)
            store.save(&id, &held);
            store.save(&id, &held);
            records.extend((!new.is_empty()).then(|| new.to_vec()));
            assert_eq!(store.has(&id), records, "{n}");
            // from memory, or from the disk
            assert!(n % 2 == 0 || store.written());
            let back = store.read(&id).unwrap();
            assert!(!back.is_whole() && holds(&back, &asset, came), "{n}");
            assert!(n == 0 || holds(&back, &asset, &[(2048, 17_000)]), "{n}");
        }
        assert_eq!(store.read(&id).unwrap().parts().count(), 2);
        // all of it, which nothing replaces any more
        store.save(&id, &MeshBytes::whole(asset.clone()));
        store.save(&id, &blocks(&asset, &[(20_000, 300)]));
        for _ in 0..2 {
            let back = store.read(&id).unwrap();
            assert!(back.is_whole() && back.first() == Some(&asset[..]));
            assert!(store.written());
        }
        assert_eq!((store.has(&id).len(), store.files()), (5, 0));
        assert!(store.read(&Uuid::from_u128(2)).is_none(), "nobody saved that one");
    }

    /// The same id can be another mesh on another grid: what the pack has of one,
    /// the asset and the levels made for it, is not read on the others.
    #[test]
    fn each_grid_has_its_own_meshes_in_the_pack() {
        let store = Store::new(Bench::new());
        let (pack, id) = (store.bench.pack(), Uuid::from_u128(9));
        let grids = ["ab", "cd"].map(|grid| store.dir.join("grids").join(grid));
        let stores = [&store.dir, &grids[0], &grids[1]];
        let files = stores.map(|dir| crate::cache::path(dir, "mesh", &id, "mesh"));
        let levels = stores.map(|dir| crate::cache::path(dir, "mesh", &id, "l1"));
        let made = |file: &Path| made_in(Some(&pack), file, 1..=9, Some);
        for n in 0..files.len() {
            for (later, (file, level)) in files.iter().zip(&levels).enumerate().skip(n) {
                assert!(read(Some(&pack), file, &id).is_none() && made(level).is_none(), "{n} {later}");
            }
            assert!(save(Some(&pack), &files[n], &id, &MeshBytes::whole(asset_of(1000 + n))));
            assert!(keep_made_in(Some(&pack), &levels[n], vec![n as u8; 3]).is_none());
        }
        for n in 0..files.len() {
            let back = read(Some(&pack), &files[n], &id).unwrap();
            assert_eq!(back.first(), Some(&asset_of(1000 + n)[..]), "{n}");
            assert_eq!(made(&levels[n]), Some(vec![n as u8; 3]), "{n}");
        }
    }

    #[test]
    fn blocks_saved_at_the_same_time_are_all_there() {
        let store = Store::new(Bench::new());
        let (asset, id) = (asset_of(8 * 500), Uuid::from_u128(8));
        let barrier = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for i in 0..8 {
                let (store, asset, barrier) = (&store, &asset, &barrier);
                scope.spawn(move || {
                    barrier.wait();
                    store.save(&id, &blocks(asset, &[(i * 500, 64)]));
                });
            }
        });
        let back = store.read(&id).unwrap();
        assert!((0..8).all(|i| holds(&back, &asset, &[(i * 500, 64)])));
    }

    /// The oldest records of the pack leave, whatever they are of.
    #[test]
    fn what_the_pack_has_lost_of_a_mesh_comes_again_and_the_rest_is_used() {
        let store = Store::new(Bench::new());
        let (asset, id) = (asset_of(9000), Uuid::from_u128(3));
        let all = [(0, 1000), (3000, 1000), (6000, 1000)];
        for n in 1..=3 {
            store.save(&id, &blocks(&asset, &all[..n]));
        }
        store.bench.pack().forget(&key_of(&id, PIECES));
        let back = store.read(&id).unwrap();
        assert!(back.first().is_none() && holds(&back, &asset, &all[1..]));
        store.save(&id, &blocks(&asset, &all));
        assert_eq!(store.has(&id), all.map(|range| vec![range]));
    }

    /// Replies that each bring a little more of a block: the pack has no place for all
    /// of them.
    #[test]
    fn more_pieces_than_a_mesh_can_have_go_to_its_file() {
        let store = Store::new(Bench::new());
        let (asset, id) = (asset_of(60_000), Uuid::from_u128(4));
        let pieces: Vec<_> = (0..PLACES + 5).map(|i| (i * 1000, 10)).collect();
        for piece in &pieces {
            store.save(&id, &blocks(&asset, std::slice::from_ref(piece)));
        }
        assert_eq!((store.has(&id).len(), store.files()), (PLACES - PIECES, 1));
        for _ in 0..2 {
            assert!(holds(&store.read(&id).unwrap(), &asset, &pieces));
            assert!(store.written() && store.files() == 1);
        }
        store.save(&id, &MeshBytes::whole(asset));
        assert!(store.read(&id).unwrap().is_whole());
    }

    /// Whatever the file has, and whatever has come since.
    #[test]
    fn what_a_file_of_before_the_pack_has_is_never_lost() {
        let store = Store::new(Bench::new());
        let asset = asset_of(3000);
        let whole = || MeshBytes::whole(asset.clone());
        let some = || blocks(&asset, &[(0, 500), (900, 20)]);
        let other = || blocks(&asset, &[(400, 200)]);
        let none = MeshBytes::default;
        let cases = [(some(), none()), (whole(), none()), (some(), other()), (whole(), other())];
        let id = |n: usize| Uuid::from_u128(10 + n as u128);
        // (all of them first: the pack looks once at which files there are)
        for (n, (in_file, came)) in cases.iter().enumerate() {
            in_file.save(&store.file(&id(n))).unwrap();
            store.save(&id(n), came);
        }
        let good = |n: usize| {
            let ((in_file, came), back) = (&cases[n], store.read(&id(n)).unwrap());
            back.is_whole() == in_file.is_whole()
                && holds(&back, &asset, &[(0, 500), (900, 20)])
                && (came.is_empty() || holds(&back, &asset, &[(0, 600)]))
        };
        for n in 0..cases.len() {
            // (read again while the pack has it in memory alone)
            assert!(good(n) && store.stays(&id(n)) && good(n) && store.stays(&id(n)), "{n}");
        }
        assert!(store.written() && store.files() == 0);
        assert!((0..cases.len()).all(good));
    }

    /// An earlier version of the viewer has been on the same store since.
    #[test]
    fn a_file_with_nothing_that_the_pack_lacks_goes() {
        let store = Store::new(Bench::new());
        let (asset, id) = (asset_of(3000), Uuid::from_u128(15));
        store.save(&id, &blocks(&asset, &[(0, 500), (900, 20)]));
        blocks(&asset, &[(100, 300)]).save(&store.file(&id)).unwrap();
        assert!(store.read(&id).is_some() && store.stays(&id), "the disk has it there alone");
        assert!(store.written() && store.read(&id).is_some() && store.files() == 0);
    }

    #[test]
    fn a_file_stays_when_it_cannot_be_read_or_the_pack_takes_nothing() {
        let (asset, id) = (asset_of(3000), Uuid::from_u128(16));
        let store = Store::new(Bench::new());
        std::fs::write(store.file(&id), b"AMSH and nothing that follows").unwrap();
        store.save(&id, &blocks(&asset, &[(0, 500)]));
        assert!(holds(&store.read(&id).unwrap(), &asset, &[(0, 500)]));
        assert!(store.written() && store.files() == 1);
        let store = Store::new(Bench::stuck());
        MeshBytes::whole(asset.clone()).save(&store.file(&id)).unwrap();
        for _ in 0..2 {
            assert!(store.read(&id).is_some_and(|whole| whole.is_whole()));
            assert!(store.written() && store.files() == 1);
        }
        let other = Uuid::from_u128(17);
        store.save(&other, &MeshBytes::whole(asset));
        assert!(store.read(&other).is_some_and(|whole| whole.is_whole()) && store.files() == 2);
    }

    /// More comes than the disk takes: the thread that saves it waits.
    #[test]
    fn a_mesh_waits_until_the_pack_has_room() {
        let store = Store::new(Bench::with_room(LEFT + 3000));
        let whole = MeshBytes::whole(asset_of(2500));
        let [first, second] = [21, 22].map(Uuid::from_u128);
        store.save(&first, &whole);
        std::thread::scope(|scope| {
            let saved = scope.spawn(|| store.save(&second, &whole));
            std::thread::sleep(Duration::from_millis(50));
            let is_saved = saved.is_finished();
            // (or this PC was so slow that the first one is written already)
            let is_written = records(&store.bench.pack(), &first)[WHOLE].as_ref().is_some_and(Found::is_written);
            assert!(!is_saved || is_written);
            // (the exit asks for the same)
            assert!(store.written());
            saved.join().unwrap();
        });
        assert_eq!(store.files(), 0);
        assert!([first, second].iter().all(|id| store.read(id).is_some_and(|back| back.is_whole())));
    }

    #[test]
    fn a_mesh_goes_to_its_file_when_the_pack_has_no_room() {
        let store = Store::new(Bench::with_room(LEFT + 1000));
        let (asset, id) = (asset_of(3000), Uuid::from_u128(23));
        store.save(&id, &blocks(&asset, &[(0, 500)]));
        // (there never is room for so much and for what the levels may need)
        store.save(&id, &blocks(&asset, &[(0, 500), (900, 1500)]));
        assert_eq!((store.has(&id), store.files()), (vec![vec![(0, 500)]], 1));
        for _ in 0..2 {
            assert!(holds(&store.read(&id).unwrap(), &asset, &[(0, 500), (900, 1500)]));
            assert!(store.written() && store.files() == 0);
        }
        assert_eq!(store.has(&id), [[(0, 500)], [(900, 1500)]]);
        // somebody else took the room meanwhile
        let (pack, whole) = (Bench::stuck().pack(), MeshBytes::whole(asset));
        let taken = [None, Some(SystemTime::now())].map(|moved| add(&pack, &store.file(&id), &id, &whole, moved));
        assert_eq!(taken, [false; 2]);
    }

    /// The pack has what is in a file, which is to be removed at a quiet moment. Before
    /// that it has no more room, and what comes next goes to the same file.
    #[test]
    fn what_goes_to_a_file_that_was_to_be_removed_is_not_lost() {
        let store = Store::new(Bench::with_room(LEFT + 1000));
        let (asset, id) = (asset_of(3000), Uuid::from_u128(24));
        let (some, more) = (blocks(&asset, &[(0, 500)]), blocks(&asset, &[(0, 500), (900, 1500)]));
        let (pack, level) = (store.bench.pack(), store.dir.join("mesh").join("d.lv31"));
        some.save(&store.file(&id)).unwrap();
        crate::cache::write(&level, &[1; 5]).unwrap();
        // they go into the pack, and their files are to go when nothing presses
        pack.busy(true);
        assert!(store.read(&id).is_some() && there(Some(&pack), &level) == Some(vec![1; 5]));
        assert!(pack.flush(Duration::from_secs(60)));
        assert_eq!((pack.stats().replaced, store.files()), (2, 2));
        // (the time that a write leaves on its file may be some milliseconds late)
        std::thread::sleep(Duration::from_millis(50));
        // no room: what comes now goes to those files
        store.save(&id, &more);
        pack.forget(&made_key(&level).unwrap());
        crate::cache::write(&level, &[2; 9]).unwrap();
        pack.busy(false);
        assert!(store.written() && store.files() == 2, "they have what the pack had no room for");
        for files in [2, 0] {
            assert_eq!(store.files(), files);
            assert!(holds(&store.read(&id).unwrap(), &asset, &[(0, 500), (900, 1500)]));
            assert_eq!(there(Some(&pack), &level), Some(vec![2; 9]));
            assert!(store.written());
        }
    }

    /// This viewer has read the file, another one adds to it what it received, and
    /// only then the pack has what was read.
    #[test]
    fn what_a_file_was_given_since_it_was_read_is_not_lost() {
        let store = Store::new(Bench::new());
        let (asset, id) = (asset_of(3000), Uuid::from_u128(25));
        let ranges = [(0, 500), (900, 1500)];
        blocks(&asset, &ranges).save(&store.file(&id)).unwrap();
        let now = SystemTime::now();
        let [read, written] = [100, 50].map(|ago| now - Duration::from_secs(ago));
        let file = std::fs::File::options().append(true).open(store.file(&id)).unwrap();
        file.set_modified(written).unwrap();
        drop(file);
        // (twice: the pack takes it, then it has it already)
        for _ in 0..2 {
            assert!(add(
                &store.bench.pack(),
                &store.file(&id),
                &id,
                &blocks(&asset, &ranges[..1]),
                Some(read)
            ));
            assert!(store.written() && store.files() == 1);
        }
        for _ in 0..2 {
            assert!(holds(&store.read(&id).unwrap(), &asset, &ranges));
            assert!(store.written() && store.files() == 0);
        }
    }

    /// The same for the file of a level, written again while this one is being read.
    #[test]
    fn a_level_written_again_while_it_is_read_is_not_lost() {
        let store = Store::new(Bench::new());
        let (level, now) = (store.dir.join("mesh").join("g.lv31"), SystemTime::now());
        crate::cache::write(&level, &[1; 5]).unwrap();
        let written = |ago: u64| {
            let file = std::fs::File::options().append(true).open(&level).unwrap();
            file.set_modified(now - Duration::from_secs(ago)).unwrap();
        };
        written(100);
        let made = made_in(Some(&store.bench.pack()), &level, 2..=9, |bytes| {
            written(50);
            Some(bytes)
        });
        assert_eq!(made, Some(vec![1; 5]));
        assert!(store.written() && store.files() == 1);
    }

    /// (the server says where the bytes of a reply go)
    #[test]
    fn a_reply_placed_beyond_any_asset_is_not_kept() {
        let store = Store::new(Bench::new());
        let (asset, id) = (asset_of(3000), Uuid::from_u128(20));
        let mut bytes = blocks(&asset, &[(0, 500)]);
        bytes.add(u32::MAX as usize + 101, Arc::new(vec![1; 50]));
        store.save(&id, &bytes);
        assert_eq!(store.has(&id), [[(0, 500)]]);
    }

    #[test]
    fn a_record_that_nobody_can_use_gives_its_place() {
        let store = Store::new(Bench::new());
        let (asset, id) = (asset_of(3000), Uuid::from_u128(18));
        let some = blocks(&asset, &[(0, 500)]);
        for (place, kind, meta, sizes) in [
            (WHOLE, ASSET + 1, &[0; 4][..], &[100][..]),
            (PIECES, ASSET, &[0; 3], &[100]),
            (PIECES, ASSET, &[0; 4], &[50, 50]),
            (PIECES, ASSET, &[], &[]),
        ] {
            let new = New {
                id: key_of(&id, place),
                kind,
                grade: u32::MAX,
                meta,
                sizes,
            };
            assert!(store.bench.pack().put(&new, vec![1; sizes.iter().sum::<u32>() as usize]));
            assert!(store.read(&id).is_none());
            store.save(&id, &some);
            assert!(store.read(&id).is_some_and(|back| holds(&back, &asset, &[(0, 500)])));
            assert_eq!(store.has(&id), [[(0, 500)]]);
            store.bench.pack().forget(&key_of(&id, PIECES));
        }
    }

    /// The bytes that one test keeps under the name of a file, whatever they are.
    fn there(pack: Option<&Pack>, file: &Path) -> Option<Vec<u8>> {
        made_in(pack, file, 2..=9, |bytes| (bytes[0] != 0).then_some(bytes))
    }

    #[test]
    fn what_was_made_last_is_what_comes_back() {
        let store = Store::new(Bench::new());
        let pack = store.bench.pack();
        let [level, other] = ["a.lv31", "a.lv32"].map(|name| store.dir.join("mesh").join(name));
        assert!(there(Some(&pack), &level).is_none());
        for made in [vec![1; 5], vec![2; 3], vec![2; 3], vec![3; 9]] {
            assert!(keep_made_in(Some(&pack), &level, made.clone()).is_none(), "the pack has it");
            assert_eq!(there(Some(&pack), &level), Some(made));
            assert!(there(Some(&pack), &other).is_none());
        }
        // of no use to this version, or of a size that none can have; then the
        // next one has the place
        for useless in [vec![0; 5], vec![1], vec![1; 10]] {
            keep_made_in(Some(&pack), &level, useless);
            assert!(there(Some(&pack), &level).is_none());
            keep_made_in(Some(&pack), &level, vec![4; 4]);
            assert_eq!(there(Some(&pack), &level), Some(vec![4; 4]));
        }
        assert_eq!(store.files(), 0);
    }

    /// Too much waits for the disk: a level goes to its file, and what the pack had
    /// before it does not hide it.
    #[test]
    fn what_was_made_goes_to_its_file_when_the_pack_has_no_room() {
        let store = Store::new(Bench::with_room(8));
        let (pack, level) = (store.bench.pack(), store.dir.join("mesh").join("c.lv31"));
        // (there from the start: the pack looks once at which files there are)
        crate::cache::write(&level, &[1; 5]).unwrap();
        assert!(keep_made_in(Some(&pack), &level, vec![1; 5]).is_none());
        assert!(store.written() && store.files() == 0);
        let made = keep_made_in(Some(&pack), &level, vec![2; 9]);
        assert_eq!(made, Some(vec![2; 9]), "for the file");
        assert!(there(Some(&pack), &level).is_none());
        crate::cache::write(&level, &[2; 9]).unwrap();
        for _ in 0..2 {
            assert_eq!(there(Some(&pack), &level), Some(vec![2; 9]));
        }
        // the next one has the place again
        assert!(store.written() && keep_made_in(Some(&pack), &level, vec![3; 4]).is_none());
        assert_eq!(there(Some(&pack), &level), Some(vec![3; 4]));
        assert!(store.written() && store.files() == 0);
    }

    #[test]
    fn a_file_made_before_the_pack_goes_into_it() {
        let store = Store::new(Bench::new());
        let pack = store.bench.pack();
        let [good, useless, long] = ["b.lv31", "b.lv32", "b.lv33"].map(|name| store.dir.join("mesh").join(name));
        assert_eq!(keep_made_in(None, &good, vec![5; 6]), Some(vec![5; 6]), "for the file");
        crate::cache::write(&good, &[5; 6]).unwrap();
        crate::cache::write(&useless, &[0; 6]).unwrap();
        crate::cache::write(&long, &[5; 10]).unwrap();
        assert_eq!(there(None, &good), Some(vec![5; 6]));
        for _ in 0..2 {
            assert_eq!(there(Some(&pack), &good), Some(vec![5; 6]));
            for refused in [&useless, &long] {
                assert!(there(Some(&pack), refused).is_none() && there(None, refused).is_none());
            }
            assert!(store.written());
            assert_eq!(store.files(), 2);
        }
        // the one that is made in its place
        assert!(keep_made_in(Some(&pack), &useless, vec![6; 7]).is_none());
        assert!(store.written());
        assert_eq!((there(Some(&pack), &useless), store.files()), (Some(vec![6; 7]), 1));
    }

    /// The store removes the files that were not used for the longest.
    #[test]
    fn the_file_of_a_level_is_marked_as_used_when_it_stays() {
        let old = SystemTime::now() - Duration::from_secs(300);
        let file = |store: &Store| {
            let level = store.dir.join("mesh").join("f.lv31");
            crate::cache::write(&level, &[1; 5]).unwrap();
            std::fs::File::options()
                .append(true)
                .open(&level)
                .unwrap()
                .set_modified(old)
                .unwrap();
            level
        };
        let store = Store::new(Bench::stuck());
        let level = file(&store);
        assert_eq!(there(Some(&store.bench.pack()), &level), Some(vec![1; 5]));
        let used = level.metadata().unwrap().modified().unwrap();
        assert!(used > old + Duration::from_secs(200));
        // two threads want it at once, and the pack has it from the other one: marked,
        // it would stay
        let store = Store::new(Bench::new());
        let (pack, level) = (store.bench.pack(), file(&store));
        let both = made_in(Some(&pack), &level, 2..=9, |bytes| {
            there(Some(&pack), &level).filter(|other| *other == bytes)
        });
        assert!(both.is_some() && store.written() && store.files() == 0);
    }

    #[test]
    fn what_has_a_name_is_kept_once_and_what_is_useless_gives_its_place() {
        let store = Store::new(Bench::new());
        let pack = store.bench.pack();
        let there = |name| named(&pack, name, |bytes| bytes[0] != 0).map(|bytes| bytes.to_vec());
        assert!(there(1).is_none());
        // the first that comes, from memory and from the disk
        for made in [vec![1; 5], vec![2; 3]] {
            keep_named(&pack, 1, made);
            assert_eq!(there(1), Some(vec![1; 5]));
            assert!(there(1 << 64).is_none() && there(1 << 127 | 1).is_none());
            assert!(store.written());
        }
        for name in 2..4 {
            keep_named(&pack, name, vec![0; 4]);
            if name == 3 {
                // (once the first is on the disk: while its thread takes one in, the
                // pack takes another that is as good, for some milliseconds)
                assert!(store.written());
                keep_named(&pack, name, vec![3; 4]);
            }
            assert!(there(name).is_none(), "the useless one");
            keep_named(&pack, name, vec![4; 4]);
            assert_eq!(there(name), Some(vec![4; 4]));
            forget_named(&pack, name);
            assert!(there(name).is_none());
        }
        // some other thing under the same key
        let new = New {
            id: 5u128.to_le_bytes(),
            kind: MADE,
            grade: 3,
            meta: &[],
            sizes: &[2],
        };
        assert!(pack.put(&new, vec![5; 2]));
        assert!(there(5).is_none());
        keep_named(&pack, 5, vec![6; 2]);
        assert_eq!((there(5), there(1)), (Some(vec![6; 2]), Some(vec![1; 5])));
        // too much waits for the disk
        let pack = Bench::stuck().pack();
        keep_named(&pack, 1, vec![1; 5]);
        assert!(named(&pack, 1, |_| true).is_none());
    }

    /// For the resource monitor: a mesh, what a file of before had, a level and
    /// the tangents of one.
    #[test]
    fn what_the_pack_takes_counts_among_the_bytes_written() {
        const SIZE: usize = 8 << 20;
        let store = Store::new(Bench::new());
        let (pack, level) = (store.bench.pack(), store.dir.join("mesh").join("e.lv31"));
        let whole = MeshBytes::whole(Arc::new(vec![7; SIZE]));
        let [new, old] = [25, 26].map(Uuid::from_u128);
        whole.save(&store.file(&old)).unwrap();
        let gifts: [&dyn Fn(); 4] = [
            &|| store.save(&new, &whole),
            &|| assert!(store.read(&old).is_some()),
            &|| assert!(keep_made_in(Some(&pack), &level, vec![1; SIZE]).is_none()),
            &|| keep_named(&pack, 27, vec![1; SIZE]),
        ];
        let written = || crate::disk_io::totals()[crate::disk_io::Origin::Meshes as usize].1;
        for (n, give) in gifts.into_iter().enumerate() {
            let before = written();
            give();
            // (other tests write meshes meanwhile, none of them so much)
            assert!(written() - before >= SIZE as u64, "{n}");
        }
    }

    #[test]
    fn without_a_pack_the_files_do_as_before() {
        let store = Store::new(Bench::new());
        let (asset, id) = (asset_of(3000), Uuid::from_u128(19));
        let file = store.file(&id);
        save(None, &file, &id, &blocks(&asset, &[(0, 500)]));
        save(None, &file, &id, &blocks(&asset, &[(700, 50)]));
        assert_eq!(store.files(), 1);
        assert!(read(None, &file, &id).is_some_and(|back| holds(&back, &asset, &[(0, 500), (700, 50)])));
    }
}
