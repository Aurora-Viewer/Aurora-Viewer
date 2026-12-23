//! Rolling disk cache: textures, meshes, materials, animations, sounds and
//! environment settings (shared by every region of a grid, keyed by asset id),
//! per-region object caches, the inventory cache and copied pictures. Another
//! grid has a store of its own for its assets ([`grid_store`]): the same id
//! can be another asset there. A background thread
//! keeps the total under the size limit by evicting the least recently used
//! files. The directories are only walked at startup, when the bytes written
//! since push the estimate over the limit, and every 30 minutes (cheap even
//! for a 20 GB cache).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

/// Sub-directories managed by the cache. Every folder written through
/// [`write`] belongs here, or the walks never see it: never trimmed, never
/// counted.
pub const DIRS: [&str; 10] = [
    "tex",
    "mesh",
    "mat",
    "anim",
    "objects",
    "inventory",
    "sound",
    "settings",
    "terrain",
    CLIPBOARD_IMAGES,
];

/// The pictures copied from the chat, as PNG files for a paste in the file
/// explorer (`ui/chat/previews/clipboard.rs`): plain files, in the store
/// like the rest so that its size limit and Clear Cache take them too.
pub const CLIPBOARD_IMAGES: &str = "clipboard-images";

/// The folders of [`DIRS`] whose files are named by an asset id alone: each
/// grid has its own ([`grid_store`]). The others say themselves whose they
/// are (a region, an agent) or come from no grid.
const PER_GRID: [&str; 6] = ["tex", "mesh", "mat", "anim", "sound", "settings"];

/// Where the stores of the other grids are, inside the store: one folder per
/// grid, with the folders of [`PER_GRID`].
const GRIDS: &str = "grids";

/// The folder of [`GRIDS`] that [`set_aside_mixed_sounds`] leaves (a grid's
/// is 32 hexadecimal digits).
const BEFORE: &str = "before";
/// The same folder until the sounds are in it.
const FILLING: &str = "before-filling";

/// The store of a grid's assets: `root` itself for Second Life, a folder of
/// its own inside it for any other.
///
/// An asset id names one asset on one grid only. OpenSim ships its own
/// recordings under the ids of Second Life's interface sounds
/// (bin/assets/SoundsAssetSet), so with one store for all, the grid that
/// downloaded a sound first was heard on every other one for good (#7068).
/// The Second Life viewer, Firestorm and Alchemy name their cache files by
/// the id alone (LLDiskCache::metaDataToFilepath). Firestorm's OpenSim build
/// has a cache folder apart from its Second Life one
/// (LLDir::buildSLOSCacheDir), but the grids used in one build share theirs.
/// This is a deliberate difference, nothing here follows their code.
///
/// Second Life keeps the folder it always had, nothing is fetched again. Its
/// two grids share it: Aditi's assets are copies of the main grid's. The
/// address itself is neither in the path nor logged.
pub fn grid_store(root: &Path, choice: &crate::settings::GridChoice, login_uri: &str) -> PathBuf {
    use sha2::{Digest, Sha256};
    if crate::login_accounts::second_life(choice, login_uri) {
        return root.to_path_buf();
    }
    let address = aurora_net::login::login_target(login_uri);
    let name: String = Sha256::digest(address.as_bytes())[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    root.join(GRIDS).join(name)
}

/// Once per store: the sounds kept before each grid had its own store can be
/// any grid's, under the same ids (#7068), so none is read again. They are
/// moved with one rename, at once, and stay counted in the size limit until
/// the eviction takes them; Second Life's are fetched again as they are
/// played. The textures and the rest stay: they are most of the store, and
/// only the few built-in ones share their ids between grids.
pub fn set_aside_mixed_sounds(root: &Path) {
    let aside = root.join(GRIDS).join(BEFORE);
    if aside.is_dir() {
        return;
    }
    // (`aside` says it is done: it only gets its name once the sounds are in)
    let filling = root.join(GRIDS).join(FILLING);
    if let Err(e) = std::fs::create_dir_all(&filling) {
        log::warn!("cache: cannot make the folder of the earlier sounds: {e}");
        return;
    }
    let (sounds, moved) = (root.join("sound"), filling.join("sound"));
    let result = if sounds.is_dir() && !moved.is_dir() {
        std::fs::rename(&sounds, &moved)
    } else {
        Ok(())
    };
    match result.and_then(|()| std::fs::rename(&filling, &aside)) {
        Ok(()) => log::info!("cache: the sounds kept before each grid had its own store are set aside"),
        // (a file of it open: another viewer runs) again at the next start
        Err(e) => log::warn!("cache: the earlier sounds stay for now: {e}"),
    }
}

/// Bytes written to the cache since the last walk.
static WRITTEN: AtomicU64 = AtomicU64::new(0);

/// The key the cache files are sealed with (cache_key.rs). Read once, on
/// the first use: the app asks for it at startup, before any streamer.
pub fn key() -> &'static aurora_assets::sealed::Key {
    static KEY: std::sync::OnceLock<aurora_assets::sealed::Key> = std::sync::OnceLock::new();
    KEY.get_or_init(crate::cache_key::load)
}

/// Write a cache file, sealed (counted towards the size limit).
pub fn write(path: impl AsRef<Path>, data: &[u8]) -> std::io::Result<()> {
    publish(path.as_ref(), &key().seal(data)?)
}

/// Each seal has a fresh random salt. Even two identical small records
/// therefore have distinct publication IDs without changing their format.
pub(crate) fn write_versioned(path: &Path, data: &[u8]) -> std::io::Result<[u8; 32]> {
    use sha2::{Digest, Sha256};
    let file = key().seal(data)?;
    publish(path, &file)?;
    Ok(Sha256::digest(&file).into())
}

pub(crate) fn read_versioned(path: &Path) -> std::io::Result<(Vec<u8>, [u8; 32])> {
    use sha2::{Digest, Sha256};
    let file = std::fs::read(path)?;
    crate::disk_io::read(origin_of(path), file.len());
    let version = Sha256::digest(&file).into();
    Ok((key().open(file)?, version))
}

/// Avoid a second allocation as large as a high-resolution texture on
/// each worker. Keep small writes in a single system call.
pub(crate) fn write_queued(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if data.len() >= 1 << 20 {
        write_streamed(path, data)
    } else {
        write(path, data)
    }
}

/// A separate thread for each queue of derived files. Producers never
/// wait for disk space or I/O. If the queue is full the next visit will
/// regenerate the file. The byte limit includes the file being written.
#[derive(Clone)]
pub(crate) struct Writer {
    tx: crossbeam_channel::Sender<Publication>,
    queued: Arc<AtomicU64>,
    limit: u64,
}

enum Publication {
    Save(PathBuf, Vec<u8>, Reservation),
    Remove(PathBuf, crossbeam_channel::Sender<std::io::Result<()>>),
    Fence(crossbeam_channel::Sender<()>),
}

/// A producer may reserve space before building a large file. The charge
/// follows the file until the worker has finished with it, including on
/// errors or when the producer abandons an incomplete result.
pub(crate) struct Reservation {
    queued: Arc<AtomicU64>,
    pub size: usize,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.queued.fetch_sub(self.size as u64, Ordering::Relaxed);
    }
}

impl Reservation {
    /// Reserve in the same operation that checks the limit. The producer
    /// and worker can then release their last references independently.
    pub(crate) fn claim(queued: &Arc<AtomicU64>, size: usize, limit: u64) -> Option<Self> {
        let reserved = queued.try_update(Ordering::Relaxed, Ordering::Relaxed, |bytes| {
            bytes.checked_add(size as u64).filter(|&total| total <= limit)
        });
        reserved.ok().map(|_| Self {
            queued: queued.clone(),
            size,
        })
    }
}

impl Writer {
    pub fn start(name: &'static str, limit: u64) -> Option<Self> {
        // Bound path and channel storage even for tiny texture markers.
        let (tx, rx) = crossbeam_channel::bounded::<Publication>(4096);
        let queued = Arc::new(AtomicU64::new(0));
        let spawned = std::thread::Builder::new().name(name.into()).spawn(move || {
            crate::scene::jobs::background_pool_thread();
            for command in rx {
                match command {
                    Publication::Save(path, file, _charge) => {
                        let _ = write_queued(&path, &file);
                    }
                    Publication::Remove(path, result) => {
                        let _ = result.send(remove(path));
                    }
                    Publication::Fence(done) => {
                        let _ = done.send(());
                    }
                }
            }
        });
        match spawned {
            Ok(_) => Some(Self { tx, queued, limit }),
            Err(e) => {
                log::warn!("{name}: cache writer thread: {e}");
                None
            }
        }
    }

    pub fn reserve(&self, size: usize) -> Option<Reservation> {
        Reservation::claim(&self.queued, size, self.limit)
    }

    pub fn write_reserved(&self, path: PathBuf, file: Vec<u8>, charge: Reservation) {
        debug_assert!(Arc::ptr_eq(&charge.queued, &self.queued));
        if file.capacity() <= charge.size {
            let _ = self.tx.try_send(Publication::Save(path, file, charge));
        }
    }

    /// Only a cache worker may wait. A guarded texture cannot queue
    /// another derived file until the worker has checked the old one.
    pub fn wait_for_writes(&self) -> std::io::Result<()> {
        let (done, reply) = crossbeam_channel::bounded(1);
        if self.tx.send(Publication::Fence(done)).is_ok() {
            reply.recv().map_err(std::io::Error::other)?;
        }
        Ok(())
    }

    /// Only on a background worker during a refresh. A decode may have
    /// finished while its publication is still sitting in this FIFO.
    pub fn remove_after_writes(&self, path: &Path) -> std::io::Result<()> {
        let (done, reply) = crossbeam_channel::bounded(1);
        if self.tx.send(Publication::Remove(path.to_owned(), done)).is_ok()
            && let Ok(result) = reply.recv()
        {
            return result;
        }
        // The writer is gone, so there is no publication left to race.
        remove(path)
    }

    pub fn write(&self, path: PathBuf, file: Vec<u8>) {
        if let Some(charge) = self.reserve(file.capacity()) {
            self.write_reserved(path, file, charge);
        }
    }
}

/// Write a cache file as it is: for what leaves the viewer as a file (the
/// pictures copied from the chat, pasted as files elsewhere).
pub fn write_plain(path: impl AsRef<Path>, data: &[u8]) -> std::io::Result<()> {
    publish(path.as_ref(), data)
}

/// [`write`] for a large file: sealed as it is written, one chunk at a
/// time, without the sealed copy in memory (the inventory cache).
pub fn write_streamed(path: impl AsRef<Path>, data: &[u8]) -> std::io::Result<()> {
    let path = path.as_ref();
    crate::atomic_file::publish_from(path, |file| key().seal_to(data, file))?;
    written(path, aurora_assets::sealed::sealed_len(data.len() as u64) as usize);
    Ok(())
}

fn publish(path: &Path, file: &[u8]) -> std::io::Result<()> {
    crate::atomic_file::publish(path, file)?;
    written(path, file.len());
    Ok(())
}

fn written(path: &Path, len: usize) {
    WRITTEN.fetch_add(len as u64, Ordering::Relaxed);
    crate::disk_io::written(origin_of(path), len);
}

/// Whether a file not in the store format reads as it is. Only in the
/// unit tests, which write their files by hand, and in the demo: its
/// sources are plain files (`AURORA_DEMO_STREAM`'s `j2k=` folder, what its
/// local asset server serves, the maps its scenarios write), and it never
/// meets a grid. Anywhere else such a file is a cache miss: the asset is
/// fetched again.
fn plain_files_read() -> bool {
    cfg!(test) || demo()
}

fn demo() -> bool {
    static DEMO: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("AURORA_DEMO").is_some());
    *DEMO
}

/// The stem of the store file of `id`, derived from the installation key
/// ([`aurora_assets::sealed::Names`]): the folders list no asset id. The
/// demo keeps the ids as names: its folder is shared by the demo runs of
/// every build, and the scripts that measure it find its files by id.
pub fn file_name(id: &uuid::Uuid) -> String {
    if demo() { id.to_string() } else { keyed_name(id) }
}

/// [`file_name`] outside the demo, for a read of this installation's store
/// from the demo.
pub fn keyed_name(id: &uuid::Uuid) -> String {
    static NAMES: std::sync::OnceLock<aurora_assets::sealed::Names> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| key().names()).name(id)
}

/// The store file of `id` in `folder` (one of [`DIRS`]) of the store `dir`.
pub fn path(dir: &Path, folder: &str, id: &uuid::Uuid, ext: &str) -> PathBuf {
    dir.join(folder).join(format!("{}.{ext}", file_name(id)))
}

fn open(file: Vec<u8>, plain: bool) -> std::io::Result<Vec<u8>> {
    if plain { key().open_or_plain(file) } else { key().open(file) }
}

/// Read a cache file whole. A file sealed under another key, damaged, or
/// not in the store format is an error, like a missing one: a cache miss.
pub fn read(path: impl AsRef<Path>) -> std::io::Result<Vec<u8>> {
    let d = match std::fs::read(path.as_ref()) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && RENAMES.now(path.as_ref()) => std::fs::read(path.as_ref())?,
        d => d?,
    };
    crate::disk_io::read(origin_of(path.as_ref()), d.len());
    open(d, plain_files_read())
}

/// A cache file's size on disk, without reading it.
pub fn size(path: impl AsRef<Path>) -> Option<u64> {
    let path = path.as_ref();
    let len = |p: &Path| std::fs::metadata(p).ok().filter(|m| m.is_file()).map(|m| m.len());
    len(path).or_else(|| RENAMES.now(path).then(|| len(path)).flatten())
}

/// The files of `folder` (one of [`DIRS`]) of the store `dir` that end in
/// `.ext`, with their sizes, without reading them (the far terrain's saved
/// regions window).
pub fn files(dir: &Path, folder: &str, ext: &str) -> Vec<(PathBuf, u64)> {
    let Ok(entries) = std::fs::read_dir(dir.join(folder)) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == ext))
        .filter_map(|e| Some((e.path(), e.metadata().ok().filter(|m| m.is_file())?.len())))
        .collect()
}

/// Pending cache operations need a complete listing. A directory error
/// must not look like a successful scan with nothing left to recover.
pub fn pending_files(dir: &Path, folder: &str) -> std::io::Result<Vec<(PathBuf, u64)>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir.join(folder))? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "tmp") {
            match entry.metadata() {
                Ok(m) if m.is_file() => files.push((path, m.len())),
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            }
        }
    }
    Ok(files)
}

/// Delete one cache file (the far terrain's Forget): a missing one is not an
/// error. The size limit counts it out at its next walk.
pub fn remove(path: impl AsRef<Path>) -> std::io::Result<()> {
    let path = path.as_ref();
    match std::fs::remove_file(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && RENAMES.now(path) => match std::fs::remove_file(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            r => r,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

/// Open once for both the read and, after validation, the LRU timestamp.
/// A concurrent replacement must not mark the new file as used.
fn open_recent(path: &Path) -> std::io::Result<std::fs::File> {
    let open = || {
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{FILE_GENERIC_READ, FILE_WRITE_ATTRIBUTES};
            // Only metadata access in addition to the usual read rights.
            // A read-only cache must still be usable. Avoid a second open
            // on a miss, the common case during the first visit.
            match std::fs::File::options()
                .read(true)
                .access_mode(FILE_GENERIC_READ | FILE_WRITE_ATTRIBUTES)
                .open(path)
            {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => std::fs::File::open(path),
                result => result,
            }
        }
        #[cfg(not(windows))]
        std::fs::File::open(path)
    };
    match open() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && RENAMES.now(path) => open(),
        result => result,
    }
}

/// Read a cache file and mark it as used.
pub fn read_touch(path: impl AsRef<Path>) -> std::io::Result<Vec<u8>> {
    read_touch_if(path.as_ref(), |_| true)
}

/// Validate before giving LRU credit. Keep the handle open throughout so
/// a concurrent replacement cannot receive the old file's timestamp.
pub fn read_touch_if(path: &Path, accept: impl FnOnce(&[u8]) -> bool) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut file = open_recent(path)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    crate::disk_io::read(origin_of(path), bytes.len());
    let data = open(bytes, plain_files_read())?;
    if !accept(&data) {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let _ = file.set_modified(SystemTime::now());
    Ok(data)
}

/// A cache file for reads at given places (only those chunks are decrypted).
pub fn reader(path: impl AsRef<Path>) -> std::io::Result<aurora_assets::sealed::Reader<std::fs::File>> {
    let file = open_recent(path.as_ref())?;
    if plain_files_read() {
        aurora_assets::sealed::Reader::new_or_plain(file, key())
    } else {
        aurora_assets::sealed::Reader::new(file, key())
    }
}

/// Invalidate the verified file through the same handle. An empty store
/// file is a cache miss. Never unlink by name after the check: another
/// viewer could already have published a good replacement at that path.
pub(crate) fn reclaim_if(
    path: &Path,
    rejected: impl FnOnce(&mut aurora_assets::sealed::Reader<std::fs::File>) -> std::io::Result<bool>,
) -> std::io::Result<bool> {
    let metadata = match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && RENAMES.now(path) => std::fs::symlink_metadata(path)?,
        result => result?,
    };
    if !metadata.is_file() {
        return Err(std::io::Error::other("expected a regular cache file"));
    }
    let file = std::fs::File::options().read(true).write(true).open(path)?;
    let mut reader = if plain_files_read() {
        aurora_assets::sealed::Reader::new_or_plain(file, key())?
    } else {
        aurora_assets::sealed::Reader::new(file, key())?
    };
    if !rejected(&mut reader)? {
        return Ok(false);
    }
    reader.into_inner().set_len(0)?;
    Ok(true)
}

/// Delete the cache folders of the earlier format, which the versions
/// before the store left in `old_root` (the cache folder, the store inside it),
/// in the background. They come back if such a version runs again, and go
/// again at the next start.
pub fn remove_unsealed(old_root: PathBuf) {
    let found: Vec<PathBuf> = DIRS.iter().map(|d| old_root.join(d)).filter(|d| d.is_dir()).collect();
    if found.is_empty() {
        return;
    }
    let _ = std::thread::Builder::new().name("aurora-cache-unsealed".into()).spawn(move || {
        let started = Instant::now();
        let mut files = Vec::new();
        for d in &found {
            walk(d, &mut files);
        }
        let mut freed = 0u64;
        for (path, len, _) in &files {
            if std::fs::remove_file(path).is_ok() {
                freed += len;
            }
        }
        for d in &found {
            let _ = std::fs::remove_dir_all(d);
        }
        log::info!(
            "cache: {} MB of the earlier format removed in {:.1} s",
            freed / (1024 * 1024),
            started.elapsed().as_secs_f32()
        );
    });
}

/// The files of a store named by their asset id (the earlier names), waiting
/// to take their name of [`file_name`]: keyed name -> earlier name.
struct Renames(parking_lot::Mutex<Option<std::collections::HashMap<PathBuf, PathBuf>>>);

static RENAMES: Renames = Renames(parking_lot::Mutex::new(None));

/// The folders of [`DIRS`] in renaming order: what a login reads first
/// (the inventory, the region objects), the textures last.
const RENAME_ORDER: [&str; 8] = ["inventory", "objects", "settings", "anim", "sound", "mat", "mesh", "tex"];

impl Renames {
    /// The files of `root` named by an asset id, with their keyed name.
    fn scan(&self, root: &Path) -> Vec<(PathBuf, PathBuf)> {
        let mut found = Vec::new();
        for folder in RENAME_ORDER {
            let dir = root.join(folder);
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some((stem, ext)) = name.to_str().and_then(|n| n.split_once('.')) else {
                    continue;
                };
                // (an id is 36 characters long; a write in progress ends in .tmp)
                if stem.len() != 36 || ext.ends_with("tmp") {
                    continue;
                }
                if let Ok(id) = uuid::Uuid::try_parse(stem) {
                    found.push((dir.join(format!("{}.{ext}", keyed_name(&id))), entry.path()));
                }
            }
        }
        *self.0.lock() = (!found.is_empty()).then(|| found.iter().cloned().collect());
        found
    }

    /// Give the file waiting to be called `keyed` that name now (a read
    /// that comes before its turn). Whether there was one.
    fn now(&self, keyed: &Path) -> bool {
        let Some(earlier) = self.0.lock().as_mut().and_then(|m| m.remove(keyed)) else {
            return false;
        };
        std::fs::rename(&earlier, keyed).is_ok()
    }

    /// Rename every file found by [`Renames::scan`] not renamed yet. A file
    /// already written under its keyed name (fetched again meanwhile) is the
    /// newer one: the earlier file goes. The number renamed.
    fn run(&self, found: Vec<(PathBuf, PathBuf)>) -> usize {
        let mut renamed = 0;
        for (keyed, earlier) in found {
            if self.0.lock().as_mut().and_then(|m| m.remove(&keyed)).is_none() {
                continue;
            }
            if keyed.exists() {
                let _ = std::fs::remove_file(&earlier);
            } else if std::fs::rename(&earlier, &keyed).is_ok() {
                renamed += 1;
            }
        }
        *self.0.lock() = None;
        renamed
    }
}

/// Give the files of the store `root` named by their asset id (written
/// before the names came from the installation key, or by an earlier
/// version since) their keyed names, in the background: no file is fetched
/// again. A rename takes about half a millisecond on Windows (25 s for
/// 50,000 files); a file read before its turn is renamed on the spot. Not
/// in the demo, which keeps the ids as names.
pub fn rename_to_keyed_names(root: PathBuf) {
    let _ = std::thread::Builder::new().name("aurora-cache-names".into()).spawn(move || {
        let started = Instant::now();
        let found = RENAMES.scan(&root);
        if found.is_empty() {
            return;
        }
        let total = found.len();
        let renamed = RENAMES.run(found);
        log::info!(
            "cache: {renamed} of {total} files renamed in {:.1} s",
            started.elapsed().as_secs_f32()
        );
    });
}

/// What a cache file holds, by the folder it is in (the disk statistics).
pub fn origin_of(path: &Path) -> crate::disk_io::Origin {
    use crate::disk_io::Origin;
    for part in path.components().rev().skip(1) {
        match part.as_os_str().to_str() {
            Some("tex" | "mat") => return Origin::Textures,
            Some("mesh") => return Origin::Meshes,
            Some("objects") => return Origin::Objects,
            Some("inventory") => return Origin::Inventory,
            _ => {}
        }
    }
    Origin::Other
}

/// Mark a validated partial read as recently used (LRU eviction uses mtime).
pub fn touch_reader(file: aurora_assets::sealed::Reader<std::fs::File>) {
    let _ = file.into_inner().set_modified(SystemTime::now());
}

enum Cmd {
    Trim,
    Clear,
}

pub struct DiskCache {
    limit: Arc<AtomicU64>,
    usage: Arc<AtomicU64>,
    /// Bytes of each folder of [`DIRS`] at the last walk.
    by_dir: Arc<[AtomicU64; DIRS.len()]>,
    /// The last eviction: when, files removed, bytes freed.
    last_trim: Arc<parking_lot::Mutex<Option<(SystemTime, usize, u64)>>>,
    clearing: Arc<AtomicBool>,
    tx: crossbeam_channel::Sender<Cmd>,
}

fn walk(dir: &Path, out: &mut Vec<(PathBuf, u64, SystemTime)>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let Ok(md) = e.metadata() else {
            continue;
        };
        if md.is_dir() {
            walk(&e.path(), out);
        } else if !e.file_name().to_string_lossy().ends_with(".tmp") {
            out.push((e.path(), md.len(), md.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
        }
    }
}

/// Every file of the cache, the other grids' included, and the bytes of each
/// folder of [`DIRS`] over all the grids.
fn scan(root: &Path) -> (Vec<(PathBuf, u64, SystemTime)>, [u64; DIRS.len()]) {
    let mut files = Vec::new();
    let mut by_dir = [0u64; DIRS.len()];
    let grids: Vec<PathBuf> = std::fs::read_dir(root.join(GRIDS))
        .map(|dir| dir.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    for (i, d) in DIRS.iter().enumerate() {
        let start = files.len();
        walk(&root.join(d), &mut files);
        if PER_GRID.contains(d) {
            for grid in &grids {
                walk(&grid.join(d), &mut files);
            }
        }
        by_dir[i] = files[start..].iter().map(|f| f.1).sum();
    }
    (files, by_dir)
}

/// Folders of [`DIRS`] kept out of the cache's limit, each with a limit of
/// its own (bytes): the far terrain's regions (far_terrain/heights.rs),
/// small (some KB each) and slow to gather (a visit each), which the
/// textures of one flight over the mainland would otherwise push out.
const APART: [(&str, u64); 1] = [("terrain", 1024 * 1024 * 1024)];

/// The limit of the folder of [`DIRS`] `i`, if it is kept apart.
fn apart(i: usize) -> Option<u64> {
    APART.iter().find(|(d, _)| DIRS[i] == *d).map(|(_, limit)| *limit)
}

/// Which of `files` (sorted least recently used first) a trim removes: the
/// shared folders' down to 85 % of `limit` once they are over it, and each
/// folder kept apart down to 85 % of its own limit (to avoid churn).
fn evictions(root: &Path, files: &[(PathBuf, u64, SystemTime)], limit: u64) -> Vec<usize> {
    let group = |path: &Path| dir_index(root, path).filter(|&i| apart(i).is_some());
    let mut totals: std::collections::HashMap<Option<usize>, u64> = Default::default();
    for (path, len, _) in files {
        *totals.entry(group(path)).or_default() += len;
    }
    let max = |g: Option<usize>| g.and_then(apart).unwrap_or(limit);
    let mut over: std::collections::HashMap<Option<usize>, u64> = totals
        .iter()
        .filter(|(g, total)| **total > max(**g))
        .map(|(g, total)| (*g, total - max(*g) / 100 * 85))
        .collect();
    let mut out = Vec::new();
    for (i, (path, len, _)) in files.iter().enumerate() {
        let Some(left) = over.get_mut(&group(path)) else { continue };
        if *left == 0 {
            continue;
        }
        *left = left.saturating_sub(*len);
        out.push(i);
    }
    out
}

/// The folder of [`DIRS`] a cache file is in, in the store or in another
/// grid's.
fn dir_index(root: &Path, path: &Path) -> Option<usize> {
    let mut parts = path.strip_prefix(root).ok()?.components();
    let mut first = parts.next()?;
    if first.as_os_str() == GRIDS {
        first = parts.nth(1)?;
    }
    DIRS.iter().position(|d| first.as_os_str() == *d)
}

fn store_sizes(by_dir: &[AtomicU64; DIRS.len()], sizes: &[u64; DIRS.len()]) {
    for (a, v) in by_dir.iter().zip(sizes) {
        a.store(*v, Ordering::Relaxed);
    }
}

impl DiskCache {
    pub fn new(root: PathBuf, limit_mb: u32) -> DiskCache {
        for d in DIRS {
            let _ = std::fs::create_dir_all(root.join(d));
        }
        let limit = Arc::new(AtomicU64::new(limit_mb as u64 * 1024 * 1024));
        let usage = Arc::new(AtomicU64::new(0));
        let by_dir: Arc<[AtomicU64; DIRS.len()]> = Arc::new(std::array::from_fn(|_| AtomicU64::new(0)));
        let last_trim = Arc::new(parking_lot::Mutex::new(None));
        let clearing = Arc::new(AtomicBool::new(false));
        let (tx, rx) = crossbeam_channel::unbounded::<Cmd>();
        {
            let (root, limit, usage, clearing) = (root.clone(), limit.clone(), usage.clone(), clearing.clone());
            let (by_dir, last_trim) = (by_dir.clone(), last_trim.clone());
            let mut last_walk = Instant::now();
            let _ = std::thread::Builder::new().name("aurora-cache".into()).spawn(move || {
                loop {
                    let cmd = match rx.recv_timeout(Duration::from_secs(30)) {
                        // coalesce queued trims (e.g. while the size slider moves)
                        Ok(Cmd::Trim) => {
                            std::thread::sleep(Duration::from_millis(300));
                            let mut clear = false;
                            while let Ok(c) = rx.try_recv() {
                                clear |= matches!(c, Cmd::Clear);
                            }
                            if clear { Cmd::Clear } else { Cmd::Trim }
                        }
                        Ok(c) => c,
                        Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                            // estimate from the bytes written; walk only when needed
                            let estimate = usage.load(Ordering::Relaxed) + WRITTEN.swap(0, Ordering::Relaxed);
                            usage.store(estimate, Ordering::Relaxed);
                            // (the folders kept apart count apart)
                            let apart_bytes: u64 = (0..DIRS.len())
                                .filter(|&i| apart(i).is_some())
                                .map(|i| by_dir[i].load(Ordering::Relaxed))
                                .sum();
                            if estimate <= limit.load(Ordering::Relaxed) + apart_bytes && last_walk.elapsed() < Duration::from_secs(1800) {
                                continue;
                            }
                            Cmd::Trim
                        }
                        Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return,
                    };
                    match cmd {
                        Cmd::Clear => {
                            let mut freed = 0u64;
                            for (path, len, _) in scan(&root).0 {
                                if std::fs::remove_file(&path).is_ok() {
                                    freed += len;
                                }
                            }
                            log::info!("cache cleared ({} MB)", freed / (1024 * 1024));
                            let (files, sizes) = scan(&root);
                            usage.store(files.iter().map(|f| f.1).sum(), Ordering::Relaxed);
                            store_sizes(&by_dir, &sizes);
                            clearing.store(false, Ordering::Release);
                        }
                        Cmd::Trim => {
                            last_walk = Instant::now();
                            WRITTEN.store(0, Ordering::Relaxed);
                            let (mut files, mut sizes) = scan(&root);
                            let mut total: u64 = files.iter().map(|f| f.1).sum();
                            // least recently used first
                            files.sort_by_key(|f| f.2);
                            let gone = evictions(&root, &files, limit.load(Ordering::Relaxed));
                            if !gone.is_empty() {
                                let before = total;
                                let mut removed = 0usize;
                                for i in gone {
                                    let (path, len, _) = &files[i];
                                    if std::fs::remove_file(path).is_ok() {
                                        total = total.saturating_sub(*len);
                                        removed += 1;
                                        if let Some(i) = dir_index(&root, path) {
                                            sizes[i] = sizes[i].saturating_sub(*len);
                                        }
                                    }
                                }
                                log::info!("cache trimmed: {removed} files evicted, {} MB used", total / (1024 * 1024));
                                *last_trim.lock() = Some((SystemTime::now(), removed, before - total));
                            }
                            usage.store(total, Ordering::Relaxed);
                            store_sizes(&by_dir, &sizes);
                        }
                    }
                }
            });
        }
        let cache = DiskCache {
            limit,
            usage,
            by_dir,
            last_trim,
            clearing,
            tx,
        };
        cache.trim();
        cache
    }

    pub fn set_limit_mb(&self, mb: u32) {
        let new = mb as u64 * 1024 * 1024;
        if self.limit.swap(new, Ordering::Relaxed) != new {
            self.trim();
        }
    }

    /// Re-measure and evict if over the limit (runs in the background).
    pub fn trim(&self) {
        let _ = self.tx.send(Cmd::Trim);
    }

    /// Delete every cached file (in the background).
    pub fn clear(&self) {
        self.clearing.store(true, Ordering::Release);
        let _ = self.tx.send(Cmd::Clear);
    }

    pub fn is_clearing(&self) -> bool {
        self.clearing.load(Ordering::Acquire)
    }

    /// Last measured size in bytes.
    pub fn usage(&self) -> u64 {
        self.usage.load(Ordering::Relaxed)
    }

    /// The size limit (bytes).
    pub fn limit(&self) -> u64 {
        self.limit.load(Ordering::Relaxed)
    }

    /// Bytes of each folder of [`DIRS`] at the last walk (the files
    /// written since are only in [`DiskCache::usage`]).
    pub fn usage_by_dir(&self) -> [u64; DIRS.len()] {
        std::array::from_fn(|i| self.by_dir[i].load(Ordering::Relaxed))
    }

    /// The last eviction of this session: when, files removed, bytes
    /// freed.
    pub fn last_trim(&self) -> Option<(SystemTime, usize, u64)> {
        *self.last_trim.lock()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refresh_removes_even_the_last_queued_publication() {
        let writer = Writer::start("test-cache-refresh", 2 << 20).unwrap();
        let path = std::env::temp_dir().join(format!("aurora-{}.bc7", uuid::Uuid::new_v4()));
        writer.write(path.clone(), vec![3; 1 << 20]);
        writer.write(path.clone(), vec![4; 4]);
        writer.remove_after_writes(&path).unwrap();
        assert!(!path.exists());
        assert_eq!(writer.queued.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn cache_writers_share_one_byte_limit_and_refund_failed_sends() {
        // Keep the receiver idle so no bytes can leave during the test.
        let (tx, rx) = crossbeam_channel::bounded(3);
        let writer = Writer {
            tx,
            queued: Arc::default(),
            limit: 10,
        };
        // Spare capacity counts too, including a file supplied directly
        // by another cache using this writer.
        writer.write(PathBuf::new(), Vec::with_capacity(11));
        assert!(rx.is_empty());
        let charge = writer.reserve(9).unwrap();
        assert!(writer.reserve(2).is_none());
        drop(charge);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                let sender = writer.clone();
                scope.spawn(move || sender.write(PathBuf::new(), vec![0; 3]));
            }
        });
        assert_eq!(rx.len(), 3);
        assert_eq!(writer.queued.load(Ordering::Relaxed), 9);
        writer.write(PathBuf::new(), vec![0]);
        assert_eq!(writer.queued.load(Ordering::Relaxed), 9);
        for file in rx.try_iter() {
            drop(file);
        }
        drop(rx);
        writer.write(PathBuf::new(), vec![0]);
        assert_eq!(writer.queued.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn files_count_under_their_folder() {
        use crate::disk_io::Origin;
        let root = Path::new("cache");
        assert_eq!(origin_of(&root.join("tex").join("ab").join("x.j2c")), Origin::Textures);
        assert_eq!(origin_of(&root.join("mesh").join("x")), Origin::Meshes);
        assert_eq!(origin_of(&root.join("inventory").join("x.inv")), Origin::Inventory);
        assert_eq!(origin_of(&root.join("anim").join("x")), Origin::Other);
        assert_eq!(origin_of(&root.join("sound").join("x.ogg")), Origin::Other);
        assert_eq!(origin_of(&root.join("settings").join("x.settings")), Origin::Other);
        // another grid's store
        assert_eq!(origin_of(&root.join(GRIDS).join("ab").join("tex").join("x.j2c")), Origin::Textures);
        // a file named like a folder is not one
        assert_eq!(origin_of(&root.join("tex")), Origin::Other);
    }

    #[test]
    fn a_store_read_takes_only_the_store_format() {
        let plain = [[0xff, 0x4f, 0xff, 0x51].as_slice(), b" a codestream written by hand"].concat();
        assert!(open(plain.clone(), false).is_err(), "a plain file is a miss");
        assert_eq!(open(plain.clone(), true).expect("demo source"), plain);
        let sealed = key().seal(&plain).expect("seal");
        assert_eq!(open(sealed.clone(), false).expect("sealed"), plain);
        assert_eq!(open(sealed, true).expect("sealed"), plain);
    }

    #[test]
    fn store_names_come_from_the_key() {
        let id = uuid::Uuid::from_u128(0xabcd);
        let name = file_name(&id);
        assert_eq!(name, keyed_name(&id));
        assert_eq!(name.len(), aurora_assets::sealed::NAME_LEN);
        assert!(!name.contains(&id.to_string()));
        assert_eq!(
            path(Path::new("store"), "tex", &id, "j2c"),
            Path::new("store").join("tex").join(format!("{name}.j2c"))
        );
    }

    #[test]
    fn files_named_by_id_take_their_keyed_name() {
        let root = std::env::temp_dir().join(format!("aurora-cache-test-{}", uuid::Uuid::new_v4()));
        let (a, b, c) = (uuid::Uuid::from_u128(1), uuid::Uuid::from_u128(2), uuid::Uuid::from_u128(3));
        let earlier = |folder: &str, id: &uuid::Uuid, ext: &str| root.join(folder).join(format!("{id}.{ext}"));
        for folder in DIRS {
            std::fs::create_dir_all(root.join(folder)).expect("folder");
        }
        for (folder, id, ext) in [("tex", a, "j2c"), ("tex", a, "bc7"), ("objects", b, "objc"), ("mesh", c, "mesh")] {
            write(earlier(folder, &id, ext), ext.as_bytes()).expect("earlier file");
        }
        // fetched again before the rename: the newer file stays
        write(path(&root, "mesh", &c, "mesh"), b"newer").expect("newer file");
        let picture = root.join(CLIPBOARD_IMAGES).join("Aurora-image-0123456789abcdef.png");
        write_plain(&picture, b"png").expect("picture");
        let tmp = root.join("tex").join(format!("{a}.tmp"));
        write_plain(&tmp, b"tmp").expect("tmp");

        let renames = Renames(parking_lot::Mutex::new(None));
        let found = renames.scan(&root);
        assert_eq!(found.len(), 4, "the files named by an id, nothing else");
        // a read before its turn
        assert!(renames.now(&path(&root, "objects", &b, "objc")));
        assert!(!renames.now(&path(&root, "objects", &b, "objc")), "once");
        assert_eq!(renames.run(found), 2, "the two textures; the object cache was renamed on read");
        for (folder, id, ext) in [("tex", a, "j2c"), ("tex", a, "bc7"), ("objects", b, "objc")] {
            assert!(!earlier(folder, &id, ext).exists());
            assert_eq!(read(path(&root, folder, &id, ext)).expect("renamed"), ext.as_bytes());
        }
        assert!(!earlier("mesh", &c, "mesh").exists());
        assert_eq!(read(path(&root, "mesh", &c, "mesh")).expect("kept"), b"newer");
        assert!(picture.exists() && tmp.exists(), "left as they are");
        assert!(renames.scan(&root).is_empty(), "nothing left");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn clear_takes_the_copied_pictures() {
        let root = std::env::temp_dir().join(format!("aurora-cache-test-{}", uuid::Uuid::new_v4()));
        let cache = DiskCache::new(root.clone(), 100);
        let picture = root.join(CLIPBOARD_IMAGES).join("Aurora-image-0123456789abcdef.png");
        write_plain(&picture, b"png").expect("picture");
        cache.clear();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while (picture.exists() || cache.is_clearing()) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!picture.exists(), "cleared with the cache");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_partial_read_marks_only_the_file_actually_read() {
        use std::io::Read;
        let root = std::env::temp_dir().join(format!("aurora-touch-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let (file, previous) = (root.join("level.tg"), root.join("old.tg"));
        let past = SystemTime::now() - Duration::from_secs(300);
        let put = |bytes: &[u8]| {
            write(&file, bytes).unwrap();
            std::fs::File::options()
                .append(true)
                .open(&file)
                .unwrap()
                .set_modified(past)
                .unwrap();
        };
        put(&[1, 2, 3]);
        let mut reading = reader(&file).unwrap();
        let mut head = [0; 2];
        reading.read_exact(&mut head).unwrap();
        assert_eq!(head, [1, 2]);
        std::fs::rename(&file, &previous).unwrap();
        put(&[4, 5, 6]);
        let modified = |p: &Path| std::fs::metadata(p).unwrap().modified().unwrap();
        let initial = modified(&file);
        touch_reader(reading);
        assert_eq!(modified(&file), initial);
        assert!(modified(&previous) > initial);
        assert_eq!(read_touch(&file).unwrap(), [4, 5, 6]);
        assert!(modified(&file) > initial);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn evicts_least_recently_used() {
        let root = std::env::temp_dir().join(format!("aurora-cache-test-{}", uuid::Uuid::new_v4()));
        let cache = DiskCache::new(root.clone(), 1);
        // 3 files of 400 KB: over the 1 MB limit
        for (i, name) in ["a", "b", "c"].iter().enumerate() {
            let p = root.join("tex").join(name);
            std::fs::write(&p, vec![0u8; 400 * 1024]).unwrap();
            let t = SystemTime::now() - Duration::from_secs(100 - i as u64 * 10);
            std::fs::File::options().append(true).open(&p).unwrap().set_modified(t).unwrap();
        }
        // "a" is the oldest but was just used
        read_touch(root.join("tex").join("a")).unwrap();
        cache.trim();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while root.join("tex").join("b").exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!root.join("tex").join("b").exists(), "least recently used evicted");
        assert!(root.join("tex").join("a").exists(), "touched file kept");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_far_terrain_s_regions_are_kept_apart_from_the_limit() {
        let root = PathBuf::from("/cache");
        let at = SystemTime::UNIX_EPOCH;
        let file = |dir: &str, name: &str, len: u64| (root.join(dir).join(name), len, at);
        let gb = 1024 * 1024 * 1024;
        // least recently used first: two old regions, then textures over a 1 MB limit
        let files = [
            file("terrain", "a.far", 9 * 1024),
            file("terrain", "b.far", 9 * 1024),
            file("tex", "old", 600 * 1024),
            file("tex", "new", 600 * 1024),
        ];
        assert_eq!(evictions(&root, &files, 1024 * 1024), vec![2], "the oldest texture, never a region");
        // the regions over their own limit: the oldest of them, and no texture
        let files = [
            file("terrain", "a.far", gb / 2),
            file("tex", "t", 10),
            file("terrain", "b.far", gb / 2),
            file("terrain", "c.far", gb / 4),
        ];
        assert_eq!(evictions(&root, &files, 1024 * 1024), vec![0]);
        assert!(evictions(&root, &files[1..], 1024 * 1024).is_empty(), "within both limits");
    }

    /// #7068: a sound of an OpenSim grid was heard on Second Life, whose id
    /// it has.
    #[test]
    fn each_grid_has_its_own_store_and_second_life_keeps_the_first() {
        use crate::settings::GridChoice::{Custom, SecondLife, SecondLifeBeta};
        let root = Path::new("store");
        let main = aurora_net::login::SL_MAIN_GRID;
        assert_eq!(grid_store(root, &SecondLife, main), root);
        assert_eq!(grid_store(root, &SecondLifeBeta, aurora_net::login::SL_BETA_GRID), root);
        assert_eq!(grid_store(root, &Custom, main), root, "Second Life's address typed by hand");

        let osgrid = grid_store(root, &Custom, "http://login.example.org/");
        let other = grid_store(root, &Custom, "http://login.example.net:8002/");
        assert!(osgrid.starts_with(root.join(GRIDS)) && other.starts_with(root.join(GRIDS)));
        assert_ne!(osgrid, other);
        assert_ne!(osgrid, root.join(GRIDS).join(BEFORE));
        assert!(!osgrid.to_string_lossy().contains("example"), "the address is not in the path");
        for same in ["http://login.example.org", " HTTP://Login.Example.org/ "] {
            assert_eq!(grid_store(root, &Custom, same), osgrid, "{same}");
        }
        let at = |address| grid_store(root, &Custom, address);
        assert_eq!(at("http://Example.org/Grid"), at("http://example.org:80/Grid"));
        // whatever the login request tells apart can be another grid
        for (one, other) in [
            ("http://example.org/Grid", "http://example.org/grid"),
            ("http://example.org/Grid", "http://example.org/Grid/"),
            ("http://example.org?grid=A", "http://example.org?grid=a"),
            ("http://example.org/?grid=A", "http://example.org/"),
            ("http://example.org:8002", "http://example.org:8003"),
        ] {
            assert_ne!(at(one), at(other), "{one} {other}");
        }

        let id = uuid::Uuid::from_u128(7);
        assert_ne!(path(root, "sound", &id, "ogg"), path(&osgrid, "sound", &id, "ogg"));
    }

    #[test]
    fn the_other_grids_share_the_limit_the_count_and_the_clearing() {
        let root = std::env::temp_dir().join(format!("aurora-cache-test-{}", uuid::Uuid::new_v4()));
        let grid = root.join(GRIDS).join("ab");
        let cache = DiskCache::new(root.clone(), 1);
        // 1200 KB against 1 MB over both stores: the oldest file goes
        let files = [
            (grid.join("tex").join("old"), 400),
            (root.join("tex").join("a"), 400),
            (grid.join("sound").join("b.ogg"), 400),
        ];
        for (i, (file, kb)) in files.iter().enumerate() {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, vec![0u8; kb * 1024]).unwrap();
            let t = SystemTime::now() - Duration::from_secs(100 - i as u64 * 10);
            std::fs::File::options().append(true).open(file).unwrap().set_modified(t).unwrap();
        }
        let until = |done: &dyn Fn() -> bool| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !done() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(done(), "in time");
        };
        cache.trim();
        let at = |d: &str| DIRS.iter().position(|x| *x == d).unwrap();
        until(&|| {
            let by_dir = cache.usage_by_dir();
            by_dir[at("tex")] == 400 * 1024 && by_dir[at("sound")] == 400 * 1024
        });
        assert_eq!(cache.usage(), 800 * 1024);
        assert!(!files[0].0.exists() && files[1].0.exists() && files[2].0.exists());
        cache.clear();
        until(&|| !cache.is_clearing());
        assert!(files.iter().all(|(file, _)| !file.exists()), "cleared on every grid");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_sounds_of_the_shared_store_are_set_aside_once() {
        let root = std::env::temp_dir().join(format!("aurora-cache-test-{}", uuid::Uuid::new_v4()));
        let (mixed, texture) = (root.join("sound").join("x.ogg"), root.join("tex").join("x.j2c"));
        for file in [&mixed, &texture] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, b"1234").unwrap();
        }
        set_aside_mixed_sounds(&root);
        assert!(!mixed.exists(), "never read again");
        assert!(texture.exists(), "the rest stays");
        let (files, by_dir) = scan(&root);
        assert_eq!(files.len(), 2, "still counted");
        assert_eq!(by_dir[DIRS.iter().position(|d| *d == "sound").unwrap()], 4);
        // the sounds fetched since stay at the next starts
        std::fs::create_dir_all(mixed.parent().unwrap()).unwrap();
        std::fs::write(&mixed, b"new").unwrap();
        set_aside_mixed_sounds(&root);
        assert_eq!(std::fs::read(&mixed).unwrap(), b"new");
        let _ = std::fs::remove_dir_all(&root);

        // stopped between the two renames: finished at the next start
        let half = root.join(GRIDS).join(FILLING).join("sound");
        std::fs::create_dir_all(&half).unwrap();
        std::fs::write(half.join("x.ogg"), b"1234").unwrap();
        set_aside_mixed_sounds(&root);
        assert!(root.join(GRIDS).join(BEFORE).join("sound").join("x.ogg").exists() && !half.exists());
        let _ = std::fs::remove_dir_all(&root);

        // a new installation has none, and never sets any aside later
        set_aside_mixed_sounds(&root);
        std::fs::create_dir_all(mixed.parent().unwrap()).unwrap();
        std::fs::write(&mixed, b"new").unwrap();
        set_aside_mixed_sounds(&root);
        assert!(mixed.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sounds_and_settings_are_trimmed_and_counted() {
        let root = std::env::temp_dir().join(format!("aurora-cache-test-{}", uuid::Uuid::new_v4()));
        let cache = DiskCache::new(root.clone(), 1);
        // 1210 KB against the 1 MB limit: the oldest file, a sound, goes
        let files = [
            ("sound", "old.ogg", 400),
            ("tex", "a", 400),
            ("tex", "b", 400),
            ("settings", "x.settings", 10),
        ];
        for (i, (dir, name, kb)) in files.iter().enumerate() {
            let p = root.join(dir).join(name);
            std::fs::write(&p, vec![0u8; kb * 1024]).unwrap();
            let t = SystemTime::now() - Duration::from_secs(100 - i as u64 * 10);
            std::fs::File::options().append(true).open(&p).unwrap().set_modified(t).unwrap();
        }
        cache.trim();
        let at = |d: &str| DIRS.iter().position(|x| *x == d).unwrap();
        let want =
            |by_dir: [u64; DIRS.len()]| by_dir[at("sound")] == 0 && by_dir[at("tex")] == 800 * 1024 && by_dir[at("settings")] == 10 * 1024;
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !want(cache.usage_by_dir()) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!root.join("sound").join("old.ogg").exists(), "least recently used sound evicted");
        assert!(root.join("tex").join("a").exists() && root.join("tex").join("b").exists());
        assert!(root.join("settings").join("x.settings").exists());
        assert!(want(cache.usage_by_dir()), "counted by folder: {:?}", cache.usage_by_dir());
        assert_eq!(cache.usage(), 810 * 1024);
        let _ = std::fs::remove_dir_all(&root);
    }
}
