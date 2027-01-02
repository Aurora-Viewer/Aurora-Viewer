//! Rolling disk cache: textures, meshes, materials, animations, sounds,
//! gestures and environment settings (shared by every region of a grid, keyed
//! by asset id), per-region object caches, the inventory cache and copied
//! pictures. Another grid has a store of its own for its assets
//! ([`grid_store`]): the same id can be another asset there. A background thread
//! keeps the total under the size limit by evicting the least recently used
//! files. The directories are only walked at startup, when that limit changes or
//! the bytes written since push the estimate over it, and every 30 minutes (cheap
//! even for a 20 GB cache). Beside another viewer, which writes there without a
//! word, they are also listed every ten seconds at most, while many files are
//! looked for (cache_names.rs).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

#[path = "cache_names.rs"]
mod names;
#[path = "cache_pack.rs"]
mod packs;
use names::NAMES;
pub use packs::{flush as flush_packs, forget_texture, meshes as mesh_pack, textures as texture_pack};

/// Sub-directories managed by the cache. Every folder written through
/// [`write`] belongs here, or the walks never see it: never trimmed, never
/// counted.
pub const DIRS: [&str; 11] = [
    "tex",
    "mesh",
    "mat",
    "anim",
    "objects",
    "inventory",
    "sound",
    "settings",
    "terrain",
    "gesture",
    CLIPBOARD_IMAGES,
];

/// The pictures copied from the chat, as PNG files for a paste in the file
/// explorer (`ui/chat/previews/clipboard.rs`): plain files, in the store
/// like the rest so that its size limit and Clear Cache take them too.
pub const CLIPBOARD_IMAGES: &str = "clipboard-images";

/// The folders of [`DIRS`] whose files are named by an asset id alone: each
/// grid has its own ([`grid_store`]). The others say themselves whose they
/// are (a region, an agent) or come from no grid.
const PER_GRID: [&str; 7] = ["tex", "mesh", "mat", "anim", "sound", "settings", "gesture"];

/// Where the stores of the other grids are, inside the store: one folder per
/// grid, with the folders of [`PER_GRID`].
const GRIDS: &str = "grids";

/// The folder of [`GRIDS`] for Second Life's sounds (a grid's is 32
/// hexadecimal digits).
const SECOND_LIFE: &str = "second-life";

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
/// Second Life keeps the folder it always had, and only its sounds are
/// fetched again ([`sound_store`]). Its two grids share it: Aditi's assets
/// are copies of the main grid's. The address itself is neither in the path
/// nor logged.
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

/// Where the sounds of a grid's store ([`grid_store`]) are: the store itself,
/// but a folder apart for Second Life's.
///
/// The `sound` folder of the root holds what the versions before #7068 kept,
/// any grid's under the same ids, and one of them started again still adds to
/// it. So it is never read: it stays counted in the size limit until the
/// eviction takes its files, and Second Life's sounds are fetched again as
/// they are played. The textures and the rest stay where they were: they are
/// most of the store, and only the few built-in ones share their ids between
/// grids.
pub fn sound_store(store: &Path) -> PathBuf {
    if other_grid(store).is_some() {
        store.to_path_buf()
    } else {
        store.join(GRIDS).join(SECOND_LIFE)
    }
}

/// The folder in [`GRIDS`] of a store of another grid than Second Life
/// ([`grid_store`]): what tells the grids apart in a pack, which has the assets
/// of all of them. None: Second Life's.
pub fn other_grid(store: &Path) -> Option<&std::ffi::OsStr> {
    store
        .file_name()
        .filter(|_| store.parent().and_then(Path::file_name).is_some_and(|folder| folder == GRIDS))
}

/// The store itself, from a grid's ([`grid_store`]): where the folders of
/// [`DIRS`] that no grid has of its own ([`PER_GRID`]) are.
pub fn shared_store(store: &Path) -> &Path {
    let shared = other_grid(store).and_then(|_| store.parent()?.parent());
    shared.unwrap_or(store)
}

/// The same for the store that `file` is in.
pub fn other_grid_of(file: &Path) -> Option<&std::ffi::OsStr> {
    other_grid(file.parent()?.parent()?)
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

/// Write a cache file as it is: for what leaves the viewer as a file (the
/// pictures copied from the chat, pasted as files elsewhere), and for the
/// demo's own.
pub fn write_plain(path: impl AsRef<Path>, data: &[u8]) -> std::io::Result<()> {
    let path = path.as_ref();
    crate::atomic_file::publish(path, data)?;
    written(path, data.len());
    Ok(())
}

/// [`write`] for a large file: sealed as it is written, one chunk at a
/// time, without the sealed copy in memory (the inventory cache).
pub fn write_streamed(path: impl AsRef<Path>, data: &[u8]) -> std::io::Result<()> {
    let path = path.as_ref();
    crate::atomic_file::publish_from(path, |file| key().seal_to(data, file))?;
    written(path, aurora_assets::sealed::sealed_len(data.len() as u64) as usize);
    Ok(())
}

fn publish(path: &Path, sealed: &[u8]) -> std::io::Result<()> {
    crate::atomic_file::publish_sealed(path, sealed)?;
    written(path, sealed.len());
    Ok(())
}

fn written(path: &Path, len: usize) {
    NAMES.add(path);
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
    let d = match look(path.as_ref(), || std::fs::read(path.as_ref())) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && RENAMES.now(path.as_ref()) => std::fs::read(path.as_ref())?,
        d => d?,
    };
    crate::disk_io::read(origin_of(path.as_ref()), d.len());
    open(d, plain_files_read())
}

/// [`read`], with the date that the file had at that moment ([`remove_dated`]).
pub fn read_dated(path: &Path) -> std::io::Result<(Vec<u8>, SystemTime)> {
    use std::io::Read;
    let mut file = open_recent(path)?;
    let date = file.metadata()?.modified()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    crate::disk_io::read(origin_of(path), bytes.len());
    Ok((open(bytes, plain_files_read())?, date))
}

/// `search` of a file of the store, without the disk for one that is known
/// not to be there.
fn look<T>(path: &Path, search: impl FnOnce() -> std::io::Result<T>) -> std::io::Result<T> {
    if NAMES.absent(path) {
        return Err(std::io::ErrorKind::NotFound.into());
    }
    search()
}

/// The store `dir` is known to hold none of the files of `id` in `folder`
/// that end in one of `exts`. From memory: the frame may ask.
pub fn lacks(dir: &Path, folder: &str, id: &uuid::Uuid, exts: &[&str]) -> bool {
    #[cfg(test)]
    if KNOWN_EMPTY.get() {
        return true;
    }
    NAMES.lacks(dir, folder, &file_name(id), exts) && RENAMES.0.lock().is_none()
}

#[cfg(test)]
thread_local! {
    /// Said by a test: its store was listed, and nothing is there. ([`NAMES`]
    /// follows one store, and each test has its own.)
    pub static KNOWN_EMPTY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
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

/// [`remove`], unless somebody has written in the file since it had this `date`.
pub fn remove_dated(path: &Path, date: SystemTime) -> std::io::Result<()> {
    if std::fs::metadata(path)?.modified()? == date {
        remove(path)?;
    }
    Ok(())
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
    match look(path, open) {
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

/// Delete the region objects (`*.objc`) that earlier versions filed under the
/// region id alone: nothing reads them now (aurora_net::objcache). The number
/// deleted; they come back if such a version runs again, and go again at the
/// next start.
fn remove_old_region_objects(root: &Path) -> usize {
    let removed = files(root, "objects", "objc")
        .into_iter()
        .filter(|(path, _)| std::fs::remove_file(path).is_ok())
        .count();
    if removed > 0 {
        log::info!("cache: {removed} region object files of an earlier version removed");
    }
    removed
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
        let renamed = std::fs::rename(&earlier, keyed).is_ok();
        if renamed {
            NAMES.add(keyed);
        }
        renamed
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
                NAMES.add(&keyed);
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
/// 50,000 files); a file read before its turn is renamed on the spot. The
/// region objects of the earlier versions go first. Not in the demo, which
/// keeps the ids as names.
pub fn rename_to_keyed_names(root: PathBuf) {
    let _ = std::thread::Builder::new().name("aurora-cache-names".into()).spawn(move || {
        remove_old_region_objects(&root);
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
    /// Only what the store holds (cache_names.rs).
    List,
    /// The size allowed has changed.
    Limit,
}

/// The size the store is kept to: the one asked for, once nobody has changed
/// it for some seconds. A size being typed goes through smaller ones ("2" of
/// "20480"), for each of which the files would have been removed.
struct Kept {
    limit: u64,
    changed: Option<Instant>,
    /// When the next round is.
    round: Instant,
}

impl Kept {
    const SETTLED: Duration = Duration::from_millis(if cfg!(test) { 400 } else { 5000 });
    /// From one round to the next.
    const ROUND: Duration = Duration::from_secs(30);

    fn new(limit: u64, now: Instant) -> Kept {
        Kept {
            limit,
            changed: None,
            round: now + Self::ROUND,
        }
    }

    /// How long the thread may sleep: until the size has settled, or else until
    /// the next round. That one has its hour, whatever is asked for before: beside
    /// another viewer the store is listed again every ten seconds or so
    /// (cache_names.rs), and a wait that began again each time would have no end.
    fn wait(&self, now: Instant) -> Duration {
        let until = self.changed.map_or(self.round, |at| at + Self::SETTLED);
        until.saturating_duration_since(now)
    }

    /// A round was done.
    fn done(&mut self, now: Instant) {
        self.round = now + Self::ROUND;
    }

    /// Takes `asked` once it has settled: true then.
    fn settles(&mut self, asked: u64, now: Instant) -> bool {
        let settled = self.changed.is_some() && self.wait(now).is_zero();
        if settled {
            self.changed = None;
            self.limit = asked;
        }
        settled
    }
}

pub struct DiskCache {
    root: PathBuf,
    limit: Arc<AtomicU64>,
    usage: Arc<AtomicU64>,
    /// Bytes of each folder of [`DIRS`] at the last walk.
    by_dir: Arc<[AtomicU64; DIRS.len()]>,
    /// The last eviction: when, files removed, bytes freed.
    last_trim: Arc<parking_lot::Mutex<Option<(SystemTime, usize, u64)>>>,
    clearing: Arc<AtomicBool>,
    tx: crossbeam_channel::Sender<Cmd>,
}

/// How long after its last write a temporary file is taken for one its
/// viewer never finished (a crash, a kill): no write lasts that long.
const TEMPORARY_FOR: Duration = Duration::from_secs(60 * 60);

/// Delete the temporary files (`atomic_file`) left in `dir` by viewers that
/// ended while they wrote them: each write takes a new name, so nothing
/// replaces them, and neither the cache's size nor its limit counts them.
/// The bytes freed.
fn sweep_temporary(dir: &Path, now: SystemTime) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    let mut freed = 0;
    for entry in entries.flatten() {
        // (of the entry itself: a link is never followed)
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() {
            freed += sweep_temporary(&entry.path(), now);
        } else if crate::atomic_file::is_temporary(&entry.file_name())
            && !crate::atomic_file::is_own_temporary(&entry.file_name())
            && meta
                .modified()
                .is_ok_and(|written| now.duration_since(written).is_ok_and(|age| age > TEMPORARY_FOR))
            && std::fs::remove_file(entry.path()).is_ok()
        {
            freed += meta.len();
        }
    }
    freed
}

/// The same over the whole cache, the other grids' folders included.
fn sweep_store(root: &Path, now: SystemTime) -> u64 {
    let folders = DIRS.into_iter().chain([GRIDS]);
    folders.map(|d| sweep_temporary(&root.join(d), now)).sum()
}

/// The files of `dir` and of its folders. False: some of it could not be read, and
/// there may be more. (What is not there has no file.)
fn walk(dir: &Path, out: &mut Vec<(PathBuf, u64, SystemTime)>) -> bool {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) => return e.kind() == std::io::ErrorKind::NotFound,
    };
    let mut whole = true;
    for e in rd {
        // (the next one may be the same error, for ever)
        let Ok(e) = e else { return false };
        match e.metadata() {
            Ok(md) if md.is_dir() => whole &= walk(&e.path(), out),
            Ok(md) => {
                if !e.file_name().to_string_lossy().ends_with(".tmp") {
                    out.push((e.path(), md.len(), md.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
                }
            }
            // (one that was removed meanwhile)
            Err(e) => whole &= e.kind() == std::io::ErrorKind::NotFound,
        }
    }
    whole
}

/// What a walk of the cache found.
struct Scan {
    files: Vec<(PathBuf, u64, SystemTime)>,
    /// The bytes of each folder of [`DIRS`], over all the grids.
    sizes: [u64; DIRS.len()],
    /// The folders that could not be read whole, on one grid at least.
    unread: Vec<&'static str>,
}

/// Every file of the cache, the other grids' included.
fn scan(root: &Path) -> Scan {
    let mut found = Scan {
        files: Vec::new(),
        sizes: [0; DIRS.len()],
        unread: Vec::new(),
    };
    let grids: Vec<PathBuf> = std::fs::read_dir(root.join(GRIDS))
        .map(|dir| dir.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    for (i, d) in DIRS.into_iter().enumerate() {
        let start = found.files.len();
        let mut whole = walk(&root.join(d), &mut found.files);
        if PER_GRID.contains(&d) {
            for grid in &grids {
                whole &= walk(&grid.join(d), &mut found.files);
            }
        }
        if !whole {
            found.unread.push(d);
        }
        found.sizes[i] = found.files[start..].iter().map(|f| f.1).sum();
    }
    found
}

/// The same, and searches know from then on which files there are
/// (cache_names.rs).
fn listed(root: &Path) -> Scan {
    listed_in(&NAMES, root)
}

fn listed_in(names: &names::Names, root: &Path) -> Scan {
    names.follow(root);
    let found = scan(root);
    names.list(root, found.files.iter().map(|f| f.0.as_path()), &found.unread);
    found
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

/// Bytes of the folders kept apart, out of those of each folder of [`DIRS`].
fn apart_bytes(sizes: impl Iterator<Item = u64>) -> u64 {
    sizes.enumerate().filter(|(i, _)| apart(*i).is_some()).map(|(_, size)| size).sum()
}

/// The folder of the meshes, in [`DIRS`].
const MESHES: usize = 1;
const _: () = assert!(matches!(DIRS[MESHES].as_bytes(), b"mesh"));

/// The bytes in files, all of them and those of each folder of [`DIRS`], once
/// `written` more came and `moved` of the meshes went to their pack. (What was
/// written is in no folder before the next walk.)
fn since(total: u64, mut sizes: [u64; DIRS.len()], written: u64, moved: u64) -> (u64, [u64; DIRS.len()]) {
    sizes[MESHES] = sizes[MESHES].saturating_sub(moved);
    ((total + written).saturating_sub(moved), sizes)
}

/// Those that the packs share with, out of what [`since`] says.
fn shared(total: u64, sizes: &[u64; DIRS.len()]) -> packs::Files {
    let meshes = sizes[MESHES];
    let others = total.saturating_sub(apart_bytes(sizes.iter().copied()) + meshes);
    packs::Files { meshes, others }
}

/// Which of `files` (sorted least recently used first) a trim removes: the
/// shared folders' down to 85 % of the room of all once they are over it, and
/// each folder kept apart down to 85 % of its own limit (to avoid churn). Of the
/// shared ones, neither the meshes nor the others give what they have within
/// their own room.
fn evictions(root: &Path, files: &[(PathBuf, u64, SystemTime)], room: packs::Room) -> Vec<usize> {
    // the folders kept apart, the meshes, and after them all the others together
    const OTHERS: usize = DIRS.len();
    let group = |path: &Path| {
        dir_index(root, path)
            .filter(|&i| i == MESHES || apart(i).is_some())
            .unwrap_or(OTHERS)
    };
    let mut held = [0u64; OTHERS + 1];
    for (path, len, _) in files {
        held[group(path)] += len;
    }
    let after = |held: u64, most: u64| if held > most { most / 100 * 85 } else { held };
    let least: [u64; OTHERS + 1] = std::array::from_fn(|g| match g {
        MESHES => after(held[g], room.meshes),
        OTHERS => after(held[g], room.others),
        _ => after(held[g], apart(g).unwrap_or(0)),
    });
    let shared = held[MESHES] + held[OTHERS];
    let mut to_free = shared - after(shared, room.all);
    let mut out = Vec::new();
    for (i, (path, len, _)) in files.iter().enumerate() {
        let g = group(path);
        let is_shared = g == MESHES || g == OTHERS;
        if held[g] <= least[g] || is_shared && to_free == 0 {
            continue;
        }
        held[g] = held[g].saturating_sub(*len);
        if is_shared {
            to_free = to_free.saturating_sub(*len);
        }
        out.push(i);
    }
    out
}

/// Files (sorted like those of [`evictions`]) that held the textures ready to
/// show, one each, before their pack (`cache_pack.rs`). An older Aurora may
/// still be in use here: those that it read in the last two weeks stay. A walk
/// takes some of them, for a Clear not to wait.
fn outdated(files: &[(PathBuf, u64, SystemTime)], now: SystemTime) -> impl Iterator<Item = usize> {
    const UNUSED: Duration = Duration::from_secs(14 * 24 * 3600);
    const A_WALK: usize = 10_000;
    let old = move |used: SystemTime| now.duration_since(used).is_ok_and(|since| since > UNUSED);
    files
        .iter()
        .enumerate()
        .take_while(move |(_, file)| old(file.2))
        .filter(|(_, file)| file.0.extension().is_some_and(|ext| ext == "bc7"))
        .map(|(i, _)| i)
        .take(A_WALK)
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
            let mut kept = Kept::new(limit.load(Ordering::Relaxed), Instant::now());
            let _ = std::thread::Builder::new().name("aurora-cache".into()).spawn(move || {
                loop {
                    let cmd = match rx.recv_timeout(kept.wait(Instant::now())) {
                        Ok(Cmd::Limit) => {
                            kept.changed = Some(Instant::now());
                            continue;
                        }
                        Ok(c) => c,
                        Err(_) if kept.settles(limit.load(Ordering::Relaxed), Instant::now()) => Cmd::Trim,
                        Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                            kept.done(Instant::now());
                            // estimate from the bytes written, and moved to a pack; walk only when needed
                            let sizes = std::array::from_fn(|i| by_dir[i].load(Ordering::Relaxed));
                            let (written, moved) = (WRITTEN.swap(0, Ordering::Relaxed), packs::moved());
                            let (estimate, sizes) = since(usage.load(Ordering::Relaxed), sizes, written, moved);
                            usage.store(estimate, Ordering::Relaxed);
                            store_sizes(&by_dir, &sizes);
                            let files = shared(estimate, &sizes);
                            packs::share_out(kept.limit, files);
                            // (the folders kept apart count apart)
                            let room = packs::room(kept.limit, files).all + apart_bytes(sizes.iter().copied());
                            let settling = kept.changed.is_some();
                            if settling || estimate <= room && last_walk.elapsed() < Duration::from_secs(1800) {
                                continue;
                            }
                            Cmd::Trim
                        }
                        Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return,
                    };
                    let left = sweep_store(&root, SystemTime::now());
                    if left > 0 {
                        log::info!("cache: {} KB of unfinished files removed", left / 1024);
                    }
                    match cmd {
                        // (seen to above)
                        Cmd::Limit => {}
                        Cmd::List => {
                            listed(&root);
                        }
                        Cmd::Clear => {
                            // (a region's file being written is let finish,
                            // so that it goes with the others)
                            crate::far_terrain::kept_settled();
                            packs::clear();
                            let mut freed = 0u64;
                            for (path, len, _) in scan(&root).files {
                                if std::fs::remove_file(&path).is_ok() {
                                    freed += len;
                                }
                            }
                            log::info!("cache cleared ({} MB)", freed / (1024 * 1024));
                            WRITTEN.store(0, Ordering::Relaxed);
                            let Scan { files, sizes, .. } = listed(&root);
                            packs::moved();
                            usage.store(files.iter().map(|f| f.1).sum(), Ordering::Relaxed);
                            store_sizes(&by_dir, &sizes);
                            clearing.store(false, Ordering::Release);
                        }
                        Cmd::Trim => {
                            last_walk = Instant::now();
                            WRITTEN.store(0, Ordering::Relaxed);
                            let Scan { mut files, mut sizes, .. } = listed(&root);
                            // (after the walk: a file that went during it counts, rather
                            // than one too many being taken off)
                            packs::moved();
                            let mut total: u64 = files.iter().map(|f| f.1).sum();
                            // least recently used first
                            files.sort_by_key(|f| f.2);
                            let mut gone = evictions(&root, &files, packs::room(kept.limit, shared(total, &sizes)));
                            gone.extend(outdated(&files, SystemTime::now()));
                            gone.sort_unstable();
                            gone.dedup();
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
                            packs::share_out(kept.limit, shared(total, &sizes));
                            usage.store(total, Ordering::Relaxed);
                            store_sizes(&by_dir, &sizes);
                            kept.done(Instant::now());
                        }
                    }
                }
            });
        }
        let cache = DiskCache {
            root,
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
            let _ = self.tx.send(Cmd::Limit);
        }
    }

    /// Opens the packs of the store, of its textures and of its meshes
    /// (cache_pack.rs).
    pub fn open_packs(&self, root: &Path) {
        packs::open(root, self.limit());
    }

    /// Re-measure and evict if over the limit (runs in the background).
    pub fn trim(&self) {
        let _ = self.tx.send(Cmd::Trim);
    }

    /// Whether another viewer is running, which writes in the same store
    /// (`AURORA_DEMO_PEER=1`: the demo does as if there were one).
    pub fn set_alone(&self, alone: bool) {
        static PEER: std::sync::LazyLock<bool> =
            std::sync::LazyLock::new(|| demo() && std::env::var("AURORA_DEMO_PEER").as_deref() == Ok("1"));
        if NAMES.set_alone(alone && !*PEER) {
            let _ = self.tx.send(Cmd::List);
        }
    }

    /// Delete every cached file (in the background). What the far terrain
    /// and the maps' pictures had queued for writing is not written after
    /// it; what they hold is let go by `App::far_cache_cleared`, until
    /// `is_clearing` is over.
    pub fn clear(&self) {
        crate::far_terrain::kept_cleared(&self.root);
        self.clearing.store(true, Ordering::Release);
        if self.tx.send(Cmd::Clear).is_err() {
            // (no thread to clear it: nothing would ever end it)
            self.clearing.store(false, Ordering::Release);
        }
    }

    pub fn is_clearing(&self) -> bool {
        self.clearing.load(Ordering::Acquire)
    }

    /// Last measured size in bytes.
    pub fn usage(&self) -> u64 {
        self.usage.load(Ordering::Relaxed) + packs::bytes()
    }

    /// The size limit (bytes).
    pub fn limit(&self) -> u64 {
        self.limit.load(Ordering::Relaxed)
    }

    /// Bytes of each folder of [`DIRS`] at the last walk (the files
    /// written since are only in [`DiskCache::usage`]). Those of the textures
    /// and of the meshes have their pack too.
    pub fn usage_by_dir(&self) -> [u64; DIRS.len()] {
        std::array::from_fn(|i| self.by_dir[i].load(Ordering::Relaxed) + packs::bytes_of(DIRS[i]))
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

    /// A viewer that crashed in a write leaves its temporary file; the one
    /// of a write under way, and the cache's own files, stay.
    #[test]
    fn unfinished_files_of_an_ended_viewer_are_swept() {
        let root = std::env::temp_dir().join(format!("aurora-sweep-{}", uuid::Uuid::new_v4()));
        let sub = root.join("a");
        std::fs::create_dir_all(&sub).unwrap();
        // (an earlier launch may have had this one's process id)
        let left = sub.join(format!(".aurora-{}-{}.tmp", std::process::id(), uuid::Uuid::new_v4()));
        let own = sub.join(crate::atomic_file::own_temporary());
        for path in [&left, &own, &sub.join("texture"), &sub.join("other.tmp")] {
            std::fs::write(path, [1; 10]).unwrap();
        }
        let now = SystemTime::now();
        assert_eq!(sweep_temporary(&root, now), 0, "written a moment ago");
        assert_eq!(sweep_temporary(&root, now + TEMPORARY_FOR * 2), 10);
        assert!(own.exists(), "a write of this viewer");
        assert!(!left.exists() && sub.join("texture").exists() && sub.join("other.tmp").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Those of another grid's store go too.
    #[test]
    fn unfinished_files_are_swept_on_every_grid() {
        let root = std::env::temp_dir().join(format!("aurora-sweep-{}", uuid::Uuid::new_v4()));
        let grids = root.join(GRIDS);
        let left = [
            root.join("tex"),
            grids.join("ab").join("tex"),
            grids.join("ab").join("mesh"),
            grids.join(SECOND_LIFE).join("sound"),
        ]
        .map(|folder| {
            std::fs::create_dir_all(&folder).unwrap();
            let file = folder.join(format!(".aurora-{}-{}.tmp", std::process::id(), uuid::Uuid::new_v4()));
            std::fs::write(&file, [1; 10]).unwrap();
            file
        });
        let kept = grids.join("ab").join("tex").join("texture");
        std::fs::write(&kept, [1; 10]).unwrap();
        assert_eq!(sweep_store(&root, SystemTime::now() + TEMPORARY_FOR * 2), 40);
        assert!(left.iter().all(|file| !file.exists()) && kept.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The region objects of the versions that filed them by the region id
    /// alone go, whatever their name; the present ones and the avatars' looks
    /// in the same folder stay.
    #[test]
    fn region_objects_of_earlier_versions_are_deleted() {
        let root = std::env::temp_dir().join(format!("aurora_cache_shared_{}", uuid::Uuid::new_v4()));
        let dir = root.join("objects");
        std::fs::create_dir_all(&dir).unwrap();
        let id = uuid::Uuid::new_v4();
        let name = keyed_name(&id);
        for file in [
            format!("{name}.objc"),
            format!("{id}.objc"),
            format!("{name}.objects"),
            format!("{name}.look"),
        ] {
            std::fs::write(dir.join(file), b"x").unwrap();
        }
        assert_eq!(remove_old_region_objects(&root), 2);
        assert_eq!(remove_old_region_objects(&root), 0, "once");
        let mut left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        left.sort();
        assert_eq!(left, [format!("{name}.look"), format!("{name}.objects")]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reservations_share_one_byte_limit_and_give_their_bytes_back() {
        let held = Arc::new(AtomicU64::new(0));
        let claim = |size| Reservation::claim(&held, size, 10);
        assert!(claim(11).is_none());
        let charge = claim(9).unwrap();
        assert!(claim(2).is_none() && claim(usize::MAX).is_none());
        drop(charge);
        let kept = std::thread::scope(|scope| {
            let claims: Vec<_> = (0..8).map(|_| scope.spawn(|| claim(3))).collect();
            claims.into_iter().filter_map(|c| c.join().unwrap()).collect::<Vec<_>>()
        });
        assert_eq!((kept.len(), held.load(Ordering::Relaxed)), (3, 9));
        assert!(kept.iter().all(|charge| charge.size == 3));
        drop(kept);
        assert_eq!(held.load(Ordering::Relaxed), 0);
    }

    /// What a walk could not read may be there all the same.
    #[test]
    fn a_walk_says_which_folders_it_could_not_read_whole() {
        let root = std::env::temp_dir().join(format!("aurora-cache-walk-{}", uuid::Uuid::new_v4()));
        let folder = root.join("tex").join("ab");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("x.j2c"), b"abc").unwrap();
        std::fs::write(folder.join("x.j2c.tmp"), b"being written").unwrap();
        // (no list of files can be read there; the other folders do not exist)
        std::fs::write(root.join("mesh"), b"a file in the place of the folder").unwrap();
        let names = names::Names::new();
        names.set_alone(true);
        let found = listed_in(&names, &root);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!((found.files.len(), found.sizes.iter().sum::<u64>()), (1, 3));
        assert_eq!(found.unread, ["mesh"]);
        let is_absent = |folder: &str| names.absent(&root.join(folder).join("y.part"));
        assert!(is_absent("tex") && is_absent("sound") && !is_absent("mesh"));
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
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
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

    /// A cache with three files of 400 KB, "a" the oldest, and their folder. (Not
    /// one whose names are kept in memory, cache_names.rs: that list is of one
    /// store, and the tests have several.)
    fn three_files(limit_mb: u32) -> (DiskCache, PathBuf) {
        let root = std::env::temp_dir().join(format!("aurora-cache-test-{}", uuid::Uuid::new_v4()));
        let cache = DiskCache::new(root.clone(), limit_mb);
        for (i, name) in ["a", "b", "c"].iter().enumerate() {
            let p = root.join("objects").join(name);
            std::fs::write(&p, vec![0u8; 400 * 1024]).unwrap();
            let t = SystemTime::now() - Duration::from_secs(100 - i as u64 * 10);
            std::fs::File::options().append(true).open(&p).unwrap().set_modified(t).unwrap();
        }
        (cache, root)
    }

    fn is_removed(path: &Path) -> bool {
        let deadline = Instant::now() + Duration::from_secs(60);
        while path.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        !path.exists()
    }

    #[test]
    fn evicts_least_recently_used() {
        // (the first walk comes at any moment: it has nothing to remove)
        let (cache, root) = three_files(100);
        // "a" is the oldest but was just used
        read_touch(root.join("objects").join("a")).unwrap();
        cache.set_limit_mb(1);
        assert!(is_removed(&root.join("objects").join("b")), "least recently used evicted");
        assert!(root.join("objects").join("a").exists(), "touched file kept");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_smaller_cache_is_made_so_by_itself() {
        let (cache, root) = three_files(100);
        cache.set_limit_mb(1);
        assert!(is_removed(&root.join("objects").join("a")), "the oldest makes room");
        assert!(root.join("objects").join("c").exists(), "the others stay");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// "20480" typed over "8192" goes through "2": nothing is removed for it.
    #[test]
    fn a_size_is_taken_once_it_has_settled() {
        const MB: u64 = 1 << 20;
        let start = Instant::now();
        let at = |waits: f32| start + Kept::SETTLED.mul_f32(waits);
        let mut kept = Kept::new(8192 * MB, start);
        assert!(!kept.settles(512 * MB, at(0.0)), "nobody has changed it");
        assert_eq!(kept.wait(at(0.0)), Kept::ROUND);
        kept.changed = Some(at(0.0));
        assert_eq!(kept.wait(at(0.5)), Kept::SETTLED / 2);
        assert!(!kept.settles(512 * MB, at(0.75)));
        // the rest of the number: the wait begins again
        kept.changed = Some(at(0.75));
        assert!(!kept.settles(20480 * MB, at(1.5)));
        assert_eq!(kept.limit, 8192 * MB);
        assert!(kept.settles(20480 * MB, at(1.75)));
        assert_eq!(kept.limit, 20480 * MB);
        assert!(!kept.settles(512 * MB, at(9.0)), "taken once");
    }

    /// Beside another viewer, an arrival has the store listed again every ten
    /// seconds: its packs and its files are kept to their sizes all the same.
    #[test]
    fn a_round_comes_at_its_hour_whatever_is_asked_for_before() {
        let start = Instant::now();
        let mut kept = Kept::new(0, start);
        let (mut now, mut rounds) = (start, Vec::new());
        for asked in 1..=10 {
            let asked = start + Duration::from_secs(10 * asked);
            // the thread sleeps until then, or until its round
            while now + kept.wait(now) < asked {
                now += kept.wait(now);
                rounds.push((now - start).as_secs());
                kept.done(now);
            }
            now = asked;
        }
        assert_eq!(rounds, [30, 60, 90]);
    }

    #[test]
    fn files_that_no_aurora_has_read_for_two_weeks_make_room_for_the_pack() {
        let day = Duration::from_secs(24 * 3600);
        let now = SystemTime::UNIX_EPOCH + day * 1000;
        let file = |name: &str, days: u32| (PathBuf::from("/cache/tex").join(name), 10, now - day * days);
        let files = [
            file("a.bc7", 40),
            file("a.j2c", 40),
            file("b.bc7", 15),
            file("c.bc7", 13),
            file("d.bc7", 0),
        ];
        assert_eq!(outdated(&files, now).collect::<Vec<_>>(), [0, 2]);
    }

    /// Files as a walk finds them, all of the same age: the first one is the first
    /// to go.
    fn found(files: &[(&str, u64)]) -> Vec<(PathBuf, u64, SystemTime)> {
        let file = |&(path, len): &(&str, u64)| (Path::new("/cache").join(path), len, SystemTime::UNIX_EPOCH);
        files.iter().map(file).collect()
    }

    #[test]
    fn neither_the_meshes_nor_the_others_give_what_is_within_their_room() {
        let files = found(&[("mesh/a", 300), ("tex/b", 300), ("mesh/c", 300), ("sound/d", 300), ("tex/e", 300)]);
        let gone = |all: u64, meshes: u64, others: u64| evictions(Path::new("/cache"), &files, packs::Room { all, meshes, others });
        // 600 bytes of meshes and 900 of others
        assert!(gone(1500, 0, 0).is_empty(), "there is room for all");
        assert_eq!(gone(1200, 0, 0), [0, 1], "the oldest ones, whatever they are");
        assert_eq!(gone(1200, 600, 600), [1, 3], "no mesh");
        assert_eq!(
            gone(1300, 400, 900),
            [0],
            "none of the others, and the meshes down to their own room"
        );
        assert_eq!(gone(500, 200, 300), [0, 1, 2, 3], "both, each down to its own");
    }

    #[test]
    fn the_folders_that_a_pack_shares_with_are_the_meshes_and_the_others() {
        let mut sizes = [10; DIRS.len()];
        sizes[MESHES] = 500;
        let files = |total: u64, sizes| {
            let files = shared(total, &sizes);
            (files.meshes, files.others)
        };
        // (the far terrain's regions apart)
        assert_eq!(files(590, sizes), (500, 80));
        // what was written since the walk is no mesh, and what moved is one no more
        let (total, sizes) = since(590, sizes, 70, 200);
        assert_eq!((total, files(total, sizes)), (460, (300, 150)));
        // (a file that came and went since)
        let (total, sizes) = since(20, sizes, 0, 400);
        assert_eq!((total, files(total, sizes)), (0, (0, 0)));
    }

    #[test]
    fn the_far_terrain_s_regions_are_kept_apart_from_the_limit() {
        let root = PathBuf::from("/cache");
        let at = SystemTime::UNIX_EPOCH;
        let file = |dir: &str, name: &str, len: u64| (root.join(dir).join(name), len, at);
        let evictions = |files: &[_], all: u64| {
            let room = packs::Room { all, meshes: 0, others: 0 };
            evictions(&root, files, room)
        };
        let gb = 1024 * 1024 * 1024;
        // least recently used first: two old regions, then textures over a 1 MB limit
        let files = [
            file("terrain", "a.far", 9 * 1024),
            file("terrain", "b.far", 9 * 1024),
            file("tex", "old", 600 * 1024),
            file("tex", "new", 600 * 1024),
        ];
        assert_eq!(evictions(&files, 1024 * 1024), vec![2], "the oldest texture, never a region");
        // the regions over their own limit: the oldest of them, and no texture
        let files = [
            file("terrain", "a.far", gb / 2),
            file("tex", "t", 10),
            file("terrain", "b.far", gb / 2),
            file("terrain", "c.far", gb / 4),
        ];
        assert_eq!(evictions(&files, 1024 * 1024), vec![0]);
        assert!(evictions(&files[1..], 1024 * 1024).is_empty(), "within both limits");
        // both over: each makes its own room
        let files = [
            file("terrain", "a.far", gb),
            file("tex", "old", 600 * 1024),
            file("terrain", "b.far", gb / 4),
            file("tex", "new", 600 * 1024),
        ];
        assert_eq!(evictions(&files, 1024 * 1024), vec![0, 1]);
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
        assert_ne!(osgrid, root.join(GRIDS).join(SECOND_LIFE));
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

    /// #3683: named by an asset id alone, they are in the store of their grid,
    /// where the walks must look for them.
    #[test]
    fn the_gestures_of_another_grid_are_counted() {
        use crate::settings::GridChoice::{Custom, SecondLife};
        let root = std::env::temp_dir().join(format!("aurora-cache-test-{}", uuid::Uuid::new_v4()));
        let id = uuid::Uuid::from_u128(7);
        let stores = [
            grid_store(&root, &SecondLife, aurora_net::login::SL_MAIN_GRID),
            grid_store(&root, &Custom, "http://login.example.org/"),
        ];
        let files = stores.map(|store| path(&store, "gesture", &id, "gesture"));
        assert_ne!(files[0], files[1]);
        for file in &files {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, b"1234").unwrap();
        }
        let Scan { files: found, sizes, .. } = scan(&root);
        assert_eq!(found.len(), 2);
        assert_eq!(sizes[DIRS.iter().position(|d| *d == "gesture").unwrap()], 8);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The sounds the versions before #7068 kept, or keep, can be any grid's.
    #[test]
    fn the_sounds_an_older_version_keeps_are_never_read_but_stay_counted() {
        use crate::settings::GridChoice::{Custom, SecondLife};
        let root = std::env::temp_dir().join(format!("aurora-cache-test-{}", uuid::Uuid::new_v4()));
        let id = uuid::Uuid::from_u128(7);
        let sound = |store: &Path| path(&sound_store(store), "sound", &id, "ogg");
        let second_life = grid_store(&root, &SecondLife, aurora_net::login::SL_MAIN_GRID);
        let other = grid_store(&root, &Custom, "http://login.example.org/");
        // where such a version writes every grid's
        let mixed = path(&root, "sound", &id, "ogg");
        let files = [&mixed, &sound(&second_life), &sound(&other)];
        assert!(files[1] != files[0] && files[2] != files[0] && files[1] != files[2]);
        assert_eq!(files[2], &path(&other, "sound", &id, "ogg"), "in the store of its grid");
        for file in files {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, b"1234").unwrap();
        }
        let Scan { files: found, sizes, .. } = scan(&root);
        assert_eq!(found.len(), 3);
        assert_eq!(sizes[DIRS.iter().position(|d| *d == "sound").unwrap()], 12);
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
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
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
