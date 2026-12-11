//! Aurora's own pipeline cache on disk (wgpu `PipelineCache`, a Vulkan
//! `VkPipelineCache`): the GPU code the driver compiled for the renderer's
//! pipelines, read back at the next start so the driver does not compile
//! it again.
//!
//! The drivers keep a cache of their own, but it is shared by every program
//! and bounded: NVIDIA's (`%LOCALAPPDATA%\NVIDIA\GLCache`, 1 GB by default)
//! evicts the viewer's entries once other programs fill it, and each start
//! then compiled every pipeline again (17–21 s with nothing on screen,
//! against 0.6 s warm). This one belongs to the viewer and stays.
//!
//! - **One file per GPU** (`<cache>/pipelines/<wgpu key>.bin`, the key of
//!   `wgpu::util::pipeline_cache_key`: the backend, vendor and device ids).
//!   Its header names the driver and the Aurora build that wrote it, plus a
//!   checksum of the data: another driver starts an empty cache (and
//!   overwrites the file), a damaged file is ignored. wgpu checks its own
//!   header again and the driver the `VkPipelineCache` one.
//! - **It outlives the build**: an update, or a switch between two builds,
//!   compiles only the pipelines whose shaders changed. A file grown past
//!   [`GROWN`] starts empty with the next build.
//! - **Every pipeline** goes through [`CachedPipelines`] (a test refuses a
//!   direct `create_render_pipeline` / `create_compute_pipeline` in this
//!   crate), those of the render thread's worker (`PipelineBuild`) and the
//!   ones made later included. egui-wgpu's single pipeline has no cache
//!   field.
//! - **Written off the frame path**: a thread of its own saves once no
//!   pipeline was made for [`QUIET`] once the renderer is ready, and the
//!   viewer calls [`flush`] at exit. Unchanged data is not written again. Atomic: a temporary file
//!   renamed over the old one.
//! - **Which sets it holds** ([`set_known`], [`set_made`]): the sets of
//!   pipelines a change of the settings compiles (`PipelineBuild`, the ray
//!   tracer's) are named in a file beside the cache's (`<wgpu key>.sets`),
//!   so that the interface says "Loading shader" for one the cache has and
//!   "Compiling shader" for one the driver compiles. The list goes with the
//!   cache's data, by its checksum: another cache, or none, knows no set.
//! - **Where the backend has no such cache** (Metal), or the driver lacks
//!   the feature, or crashes handing its data back ([`driver_saves`]:
//!   Intel's on Windows), or `AURORA_PIPELINE_CACHE=0`, nothing changes:
//!   the pipelines are made without one, as before.

use parking_lot::{Condvar, Mutex};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The file's first bytes.
const MAGIC: &[u8; 8] = b"AURPLC\0\x01";
/// Past it the file is not read (a cache is a few MB).
const MAX_FILE: u64 = 512 << 20;
/// Past it another build starts an empty cache: what an earlier build's
/// shaders compiled to is never taken out of a `VkPipelineCache`, so each
/// build that changes them adds its own (20 to 30 MB for all of them). The
/// whole file is read at every start and held by the driver.
const GROWN: usize = 96 << 20;
/// No pipeline made for that long: the set is complete, it is saved.
const QUIET: Duration = Duration::from_secs(2);
/// Sets named at most, and the size past which their file is not read.
const MAX_SETS: usize = 1024;
const MAX_SETS_FILE: usize = 64 << 10;

/// What the viewer gives before the renderer starts.
struct Config {
    dir: PathBuf,
    build: String,
}

/// The cache of the device in use.
struct Active {
    device: wgpu::Device,
    cache: wgpu::PipelineCache,
    path: PathBuf,
    key: String,
    /// Checksum of the data on disk (0: none).
    saved: u64,
    /// The sets of pipelines the cache holds ([`set_made`]), and whether
    /// the file beside the cache's names them all.
    sets: std::collections::BTreeSet<u64>,
    sets_saved: bool,
}

static CONFIG: Mutex<Option<Config>> = Mutex::new(None);
static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);
/// One save at a time (the thread's, or the exit's).
static SAVING: Mutex<()> = Mutex::new(());
/// When the last pipeline was made since the last save (None: saved).
static DIRTY: Mutex<Option<Instant>> = Mutex::new(None);
static WAKE: Condvar = Condvar::new();
/// A lost device's cache is not saved.
static LOST: AtomicBool = AtomicBool::new(false);

/// Where the cache files go and the build that writes them: before
/// `Renderer::new`. Without it the renderer makes its pipelines without a
/// cache.
pub fn configure(dir: PathBuf, build: &str) {
    *CONFIG.lock() = Some(Config {
        dir,
        build: build.to_owned(),
    });
}

/// `AURORA_PIPELINE_CACHE=0` turns the cache off (comparisons).
fn wanted() -> bool {
    std::env::var("AURORA_PIPELINE_CACHE").map_or(true, |v| v.trim() != "0")
}

/// Whether the driver of `vendor` named `driver` (`AdapterInfo::driver`)
/// can hand its cache's data back to be saved. Intel's Windows Vulkan
/// driver (`igvk64`) crashes in `vkGetPipelineCacheData` (#4502: drivers
/// 101.6556, 101.8860 and 101.9175, Arc and integrated GPUs, at the save
/// after the start's pipelines or after ray tracing is turned on; never
/// with `AURORA_PIPELINE_CACHE=0`), so it gets no cache of ours: its own
/// cache still serves the next start. An Intel driver with no name is taken
/// for that one: wgpu names a driver without `VK_KHR_driver_properties`
/// "?" (`wgpu-hal` `vulkan/adapter.rs`, `expose_adapter`), and Intel's Mesa
/// driver (Linux), which keeps the cache, has named itself since 2018.
pub(crate) fn driver_saves(vendor: u32, driver: &str) -> bool {
    const INTEL: u32 = 0x8086;
    !(vendor == INTEL && matches!(driver.trim(), "Intel Corporation" | "?" | ""))
}

/// The device feature to ask for, when the adapter has it.
pub(crate) fn feature(adapter: wgpu::Features) -> wgpu::Features {
    if wanted() && adapter.contains(wgpu::Features::PIPELINE_CACHE) {
        wgpu::Features::PIPELINE_CACHE
    } else {
        wgpu::Features::empty()
    }
}

/// What must match for a file's data to be used: the GPU and its driver.
fn machine(wgpu_key: &str, info: &wgpu::AdapterInfo) -> String {
    machine_of(wgpu_key, &info.name, &info.driver, &info.driver_info)
}

fn machine_of(wgpu_key: &str, name: &str, driver: &str, driver_info: &str) -> String {
    format!("{wgpu_key}|{name}|{driver}|{driver_info}")
}

/// The header's identity: the machine, then the build that wrote the file,
/// which another build's data is used in spite of ([`decode`]).
fn identity_of(machine: &str, build: &str) -> String {
    format!("{machine}|{build}")
}

/// Why a file's data is not used.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Reject {
    /// Not one of our files, or too short for its header.
    Format,
    /// Written for another GPU or driver.
    Identity,
    /// Another build's, grown past [`GROWN`].
    Grown,
    /// Shorter or longer than its header says.
    Length,
    /// The checksum does not match (damaged on the disk).
    Checksum,
}

/// A file's content, once checked.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Stored<'a> {
    /// Pipelines the start that wrote it made.
    pub pipelines: u32,
    /// The Aurora build that wrote it.
    pub build: &'a str,
    pub data: &'a [u8],
}

/// FNV-1a, 64 bits: a checksum, nothing to defend against.
pub(crate) fn checksum(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in data {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// `MAGIC`, identity length (u16) and identity, pipelines (u32), data
/// length (u64), checksum (u64), data; little-endian.
pub(crate) fn encode(identity: &str, pipelines: u32, data: &[u8]) -> Vec<u8> {
    let id = &identity.as_bytes()[..identity.len().min(u16::MAX as usize)];
    let mut out = Vec::with_capacity(MAGIC.len() + 2 + id.len() + 4 + 16 + data.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(id.len() as u16).to_le_bytes());
    out.extend_from_slice(id);
    out.extend_from_slice(&pipelines.to_le_bytes());
    out.extend_from_slice(&(data.len() as u64).to_le_bytes());
    out.extend_from_slice(&checksum(data).to_le_bytes());
    out.extend_from_slice(data);
    out
}

/// The data of a file for `machine` ([`machine_of`]), whichever build wrote
/// it, read by `build`.
pub(crate) fn decode<'a>(bytes: &'a [u8], machine: &str, build: &str) -> Result<Stored<'a>, Reject> {
    fn take<'b>(rest: &mut &'b [u8], n: usize) -> Result<&'b [u8], Reject> {
        if rest.len() < n {
            return Err(Reject::Format);
        }
        let (head, tail) = rest.split_at(n);
        *rest = tail;
        Ok(head)
    }
    let mut rest = bytes;
    if take(&mut rest, MAGIC.len())? != MAGIC {
        return Err(Reject::Format);
    }
    let id_len = u16::from_le_bytes(take(&mut rest, 2)?.try_into().map_err(|_| Reject::Format)?) as usize;
    // (the machine whole, up to its separator: "596.1" is not "596.10")
    let writer = std::str::from_utf8(take(&mut rest, id_len)?)
        .ok()
        .and_then(|id| id.strip_prefix(machine)?.strip_prefix('|'))
        .filter(|build| !build.contains('|'))
        .ok_or(Reject::Identity)?;
    let pipelines = u32::from_le_bytes(take(&mut rest, 4)?.try_into().map_err(|_| Reject::Format)?);
    let len = u64::from_le_bytes(take(&mut rest, 8)?.try_into().map_err(|_| Reject::Format)?);
    let sum = u64::from_le_bytes(take(&mut rest, 8)?.try_into().map_err(|_| Reject::Format)?);
    if rest.len() as u64 != len {
        return Err(Reject::Length);
    }
    if writer != build && rest.len() > GROWN {
        return Err(Reject::Grown);
    }
    if checksum(rest) != sum {
        return Err(Reject::Checksum);
    }
    Ok(Stored {
        pipelines,
        build: writer,
        data: rest,
    })
}

/// Publishes `bytes` at `path` whole or not at all: a temporary file of this
/// process in the same folder, renamed over the old one. Windows refuses
/// the rename for a moment while another process reads the file: retried.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let temporary = parent.join(format!(".{name}.{}.tmp", std::process::id()));
    let result = (|| {
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(bytes)?;
        drop(file);
        let mut attempt = 0;
        loop {
            match std::fs::rename(&temporary, path) {
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && attempt < 5 => {
                    std::thread::sleep(Duration::from_millis(1 << attempt));
                    attempt += 1;
                }
                other => return other,
            }
        }
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

/// Makes the device's cache from the file of its GPU, when the device has
/// the feature and the viewer configured a folder; from `Renderer::new`,
/// before the first pipeline.
pub(crate) fn open(device: &wgpu::Device, info: &wgpu::AdapterInfo) {
    // the previous device's cache goes now, not when a new one replaces
    // it: a device that gets none (below) has the previous one's id after
    // a recovery and would match it in `cache_for`; before the lost flag
    // clears, so that no save after a loss wgpu reported takes the lost
    // device's cache
    drop(ACTIVE.lock().take());
    LOST.store(false, Ordering::Relaxed);
    // (before the variable: the log then shows the driver was kept out,
    // whether or not a retest still sets `AURORA_PIPELINE_CACHE=0`)
    if !driver_saves(info.vendor, &info.driver) {
        log::info!("pipeline cache: off on this driver, which crashes saving it (#4502): the driver's own cache only");
        return;
    }
    if !wanted() {
        log::info!("pipeline cache: off (AURORA_PIPELINE_CACHE=0)");
        return;
    }
    if !device.features().contains(wgpu::Features::PIPELINE_CACHE) {
        log::info!("pipeline cache: not available on this device, the driver's own cache only");
        return;
    }
    let Some(wgpu_key) = wgpu::util::pipeline_cache_key(info) else {
        log::info!("pipeline cache: not available on {:?}", info.backend);
        return;
    };
    let Some((dir, build)) = CONFIG.lock().as_ref().map(|c| (c.dir.clone(), c.build.clone())) else {
        return;
    };
    let path = dir.join(format!("{wgpu_key}.bin"));
    let machine = machine(&wgpu_key, info);
    let identity = identity_of(&machine, &build);
    let started = Instant::now();
    let bytes = match std::fs::metadata(&path) {
        Ok(m) if m.len() > MAX_FILE => {
            log::warn!("pipeline cache: {} is {} MB, not read", path.display(), m.len() >> 20);
            None
        }
        Ok(_) => match std::fs::read(&path) {
            Ok(b) => Some(b),
            Err(e) => {
                log::warn!("pipeline cache: {} not read: {e}", path.display());
                None
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            log::warn!("pipeline cache: {}: {e}", path.display());
            None
        }
    };
    let stored = bytes.as_deref().map(|b| decode(b, &machine, &build));
    let (data, saved) = match &stored {
        Some(Ok(s)) => {
            crate::start_progress::expect(s.pipelines);
            log::info!(
                "pipeline cache: {} KB read for {} pipelines in {:.1} ms{}",
                s.data.len() >> 10,
                s.pipelines,
                started.elapsed().as_secs_f64() * 1000.0,
                if s.build == build {
                    String::new()
                } else {
                    format!(", written by {}", s.build)
                }
            );
            (Some(s.data), checksum(s.data))
        }
        Some(Err(why)) => {
            log::info!("pipeline cache: {} not used ({why:?}): starting an empty one", path.display());
            (None, 0)
        }
        None => {
            log::info!("pipeline cache: none yet for this GPU: starting an empty one");
            (None, 0)
        }
    };
    // SAFETY: `data` is what `PipelineCache::get_data` gave an earlier run:
    // the file's identity (this GPU and driver) and its checksum were
    // checked above (another build's data is as good: the driver looks each
    // pipeline up by its shaders and state, and compiles those it lacks), and `fallback` makes wgpu start an empty cache
    // when its own header (adapter, driver key) does not match; the driver
    // checks the VkPipelineCache header (vendor, device, cache UUID) too.
    let cache = unsafe {
        device.create_pipeline_cache(&wgpu::PipelineCacheDescriptor {
            label: Some("aurora pipelines"),
            data,
            fallback: true,
        })
    };
    // (the sets of a cache that was read, and of that data alone)
    let sets = match (data, std::fs::read_to_string(sets_path(&path))) {
        (Some(_), Ok(text)) if text.len() <= MAX_SETS_FILE => decode_sets(&text, &identity, saved).unwrap_or_default(),
        _ => Default::default(),
    };
    *ACTIVE.lock() = Some(Active {
        device: device.clone(),
        cache,
        path,
        key: identity,
        saved,
        sets,
        sets_saved: true,
    });
    start_saver();
}

/// The file that names the sets the cache at `path` holds.
fn sets_path(path: &Path) -> PathBuf {
    path.with_extension("sets")
}

/// The sets' file: the cache's identity, the checksum of the data the sets
/// are in, then one set a line.
pub(crate) fn encode_sets(identity: &str, data_sum: u64, sets: &std::collections::BTreeSet<u64>) -> String {
    let mut out = format!("{identity}\n{data_sum:016x}\n");
    for set in sets {
        out.push_str(&format!("{set:016x}\n"));
    }
    out
}

/// The sets `text` names, when it was written for this identity and for
/// the data of checksum `data_sum`; a line that is no set gives none at all.
pub(crate) fn decode_sets(text: &str, identity: &str, data_sum: u64) -> Option<std::collections::BTreeSet<u64>> {
    let mut lines = text.lines();
    if lines.next()? != identity || u64::from_str_radix(lines.next()?, 16).ok()? != data_sum {
        return None;
    }
    lines.map(|line| u64::from_str_radix(line, 16).ok()).collect()
}

/// The name of a set of pipelines: what it was compiled for, as text.
pub(crate) fn set_key(what: &str) -> u64 {
    checksum(what.as_bytes())
}

/// The device's cache holds the set `key`: the driver loads its pipelines
/// instead of compiling them. False without a cache, and after a loss.
pub(crate) fn set_known(key: u64) -> bool {
    !LOST.load(Ordering::Relaxed) && ACTIVE.lock().as_ref().is_some_and(|a| a.sets.contains(&key))
}

/// The set `key` was made with the device's cache: the next save names it.
pub(crate) fn set_made(key: u64) {
    if LOST.load(Ordering::Relaxed) {
        return;
    }
    let new = ACTIVE.lock().as_mut().is_some_and(|a| {
        let new = a.sets.len() < MAX_SETS && a.sets.insert(key);
        a.sets_saved &= !new;
        new
    });
    if new {
        // (a set the cache already had changes no data: the save thread is
        // woken for the list alone)
        *DIRTY.lock() = Some(Instant::now());
        WAKE.notify_one();
    }
}

/// The device was lost: what its cache holds now is not trusted.
pub(crate) fn device_lost() {
    LOST.store(true, Ordering::Relaxed);
}

/// The cache to give a pipeline made on `device`: the one this thread's
/// work started with ([`enter`]), else the active device's.
fn cache_for(device: &wgpu::Device) -> Option<wgpu::PipelineCache> {
    SCOPE.with(|s| {
        let active = ACTIVE.lock();
        choose(s.borrow().as_ref(), active.as_ref().map(|a| (&a.device, &a.cache)), device)
    })
}

/// [`cache_for`]'s rule, apart from wgpu for the tests: the scope's cache
/// when the scope is that device's (none included: its renderer had no
/// cache), else the active one when it is that device's.
///
/// `wgpu::Device ==` compares the wgpu-core id alone, and each instance
/// numbers its ids from the start: after a GPU recovery the new device is
/// `DeviceId(0,1)` like the lost one. A worker of the lost renderer still
/// compiling then matched the new device, was given its cache, whose id
/// wgpu looked up in the lost instance and panicked (#5387). Its scope
/// gives it its own renderer's cache before the active one is looked at.
fn choose<D: PartialEq, C: Clone>(scope: Option<&(D, Option<C>)>, active: Option<(&D, &C)>, device: &D) -> Option<C> {
    match scope {
        Some((d, cache)) if d == device => cache.clone(),
        _ => active.filter(|(d, _)| *d == device).map(|(_, c)| c.clone()),
    }
}

thread_local! {
    /// The device and cache of the work running on this thread ([`enter`]).
    static SCOPE: std::cell::RefCell<Option<(wgpu::Device, Option<wgpu::PipelineCache>)>> =
        const { std::cell::RefCell::new(None) };
}

/// The cache a piece of pipeline work starts with, taken by the thread that
/// starts it ([`capture`]) and given to the threads that do it ([`enter`]):
/// a worker that outlives its renderer (a lost device's, `Backend::drop`)
/// keeps its own cache, and keeps it alive in its own wgpu instance.
#[derive(Clone)]
pub(crate) struct Captured(wgpu::Device, Option<wgpu::PipelineCache>);

/// On the thread that starts pipeline work for `device`: its cache now,
/// this thread's own scope's when it has one for that device.
pub(crate) fn capture(device: &wgpu::Device) -> Captured {
    Captured(device.clone(), cache_for(device))
}

/// Makes `captured` this thread's cache for its device until the guard
/// drops, the thread's own scope back then (a panic included).
pub(crate) fn enter(captured: &Captured) -> Entered {
    let outer = SCOPE.with(|s| s.replace(Some((captured.0.clone(), captured.1.clone()))));
    Entered(outer, std::marker::PhantomData)
}

/// [`enter`]'s scope on this thread; not `Send`, it ends on the thread it began.
#[must_use = "the scope ends when this is dropped"]
pub(crate) struct Entered(
    Option<(wgpu::Device, Option<wgpu::PipelineCache>)>,
    std::marker::PhantomData<*const ()>,
);

impl Drop for Entered {
    fn drop(&mut self) {
        let outer = self.0.take();
        SCOPE.with(|s| *s.borrow_mut() = outer);
    }
}

/// The start's pipelines: their time, and the slowest few, for the log.
struct StartTimes {
    total: Duration,
    slowest: Vec<(String, Duration)>,
}
static START: Mutex<StartTimes> = Mutex::new(StartTimes {
    total: Duration::ZERO,
    slowest: Vec::new(),
});

fn made(label: Option<&str>, took: Duration) {
    if crate::start_progress::made_at_ready().is_none() {
        let mut s = START.lock();
        s.total += took;
        s.slowest.push((label.unwrap_or("unnamed").to_owned(), took));
        s.slowest.sort_by_key(|a| std::cmp::Reverse(a.1));
        s.slowest.truncate(3);
    }
    crate::start_progress::pipeline_made();
    *DIRTY.lock() = Some(Instant::now());
    WAKE.notify_one();
}

/// The save thread: waits for a pipeline, then for [`QUIET`] without one.
fn start_saver() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    let spawned = std::thread::Builder::new().name("aurora-pipeline-cache".into()).spawn(|| {
        loop {
            {
                let mut dirty = DIRTY.lock();
                loop {
                    match *dirty {
                        None => WAKE.wait(&mut dirty),
                        // (and not before the renderer is ready: a slow
                        // driver leaves gaps between the start's pipelines)
                        Some(at) if at.elapsed() < QUIET || crate::start_progress::made_at_ready().is_none() => {
                            let left = QUIET.saturating_sub(at.elapsed()).max(Duration::from_millis(100));
                            WAKE.wait_for(&mut dirty, left);
                        }
                        Some(_) => break,
                    }
                }
                *dirty = None;
            }
            save();
        }
    });
    if let Err(e) = spawned {
        log::warn!("pipeline cache: no save thread ({e}), saved at exit only");
    }
}

/// The viewer's exit, once the renderer is dropped: saves when the data
/// changed (waiting at most `timeout` for a save already running), then
/// lets the cache and its device go.
pub fn flush(timeout: Duration) {
    if let Some(_saving) = SAVING.try_lock_for(timeout) {
        *DIRTY.lock() = None;
        save_locked();
    }
    drop(ACTIVE.lock().take());
}

fn save() {
    let _saving = SAVING.lock();
    save_locked();
}

/// With `SAVING` held.
fn save_locked() {
    if LOST.load(Ordering::Relaxed) {
        return;
    }
    // (the sets as they are before the data is taken: each is in it)
    let Some((cache, path, key, saved, sets, sets_saved)) = ACTIVE.lock().as_ref().map(|a| {
        (
            a.cache.clone(),
            a.path.clone(),
            a.key.clone(),
            a.saved,
            a.sets.clone(),
            a.sets_saved,
        )
    }) else {
        return;
    };
    let started = Instant::now();
    let Some(data) = cache.get_data() else {
        return;
    };
    let sum = checksum(&data);
    if data.is_empty() {
        return;
    }
    if sum == saved {
        if !sets_saved {
            save_sets(&path, &key, sum, &sets);
        }
        return;
    }
    let pipelines = crate::start_progress::made_at_ready().unwrap_or_else(|| crate::start_progress::snapshot().pipelines);
    match write_atomic(&path, &encode(&key, pipelines, &data)) {
        Ok(()) => {
            log::info!(
                "pipeline cache: {} KB saved in {:.1} ms",
                data.len() >> 10,
                started.elapsed().as_secs_f64() * 1000.0
            );
            if let Some(a) = ACTIVE.lock().as_mut().filter(|a| a.path == path) {
                a.saved = sum;
            }
            // (the list on disk named the data of before: written again
            // for this one, whether or not a set was added)
            save_sets(&path, &key, sum, &sets);
        }
        Err(e) => log::warn!("pipeline cache: {} not written: {e}", path.display()),
    }
}

/// Writes the list of `sets` beside the cache at `path`, for its data of
/// checksum `sum`; with `SAVING` held. A set made meanwhile waits for the
/// next save.
fn save_sets(path: &Path, key: &str, sum: u64, sets: &std::collections::BTreeSet<u64>) {
    match write_atomic(&sets_path(path), encode_sets(key, sum, sets).as_bytes()) {
        Ok(()) => {
            if let Some(a) = ACTIVE.lock().as_mut().filter(|a| a.path == path) {
                a.sets_saved = a.sets == *sets;
            }
        }
        Err(e) => log::warn!("pipeline cache: {} not written: {e}", sets_path(path).display()),
    }
}

/// One line on the start's pipelines, once the renderer is ready: how
/// many, how long the driver took (added up over the threads that compiled
/// them at once, `pipeline_batch.rs`), and the slowest.
pub(crate) fn log_start() {
    let s = START.lock();
    let slowest: Vec<String> = s
        .slowest
        .iter()
        .map(|(l, t)| format!("{l} {:.0} ms", t.as_secs_f64() * 1000.0))
        .collect();
    log::info!(
        "pipelines at start: {} made, {:.0} ms of compiling in all, threads added up (slowest: {})",
        crate::start_progress::made_at_ready().unwrap_or(0),
        s.total.as_secs_f64() * 1000.0,
        slowest.join(", ")
    );
}

/// Render and compute pipelines with the device's pipeline cache (when it
/// has one) and counted for the start's progress (`start_progress.rs`).
pub trait CachedPipelines {
    fn create_render_pipeline_cached(&self, desc: &wgpu::RenderPipelineDescriptor<'_>) -> wgpu::RenderPipeline;
    fn create_compute_pipeline_cached(&self, desc: &wgpu::ComputePipelineDescriptor<'_>) -> wgpu::ComputePipeline;
}

impl CachedPipelines for wgpu::Device {
    fn create_render_pipeline_cached(&self, desc: &wgpu::RenderPipelineDescriptor<'_>) -> wgpu::RenderPipeline {
        let started = Instant::now();
        let cache = desc.cache.is_none().then(|| cache_for(self)).flatten();
        let pipeline = match &cache {
            Some(cache) => {
                let mut d: wgpu::RenderPipelineDescriptor<'_> = desc.clone();
                d.cache = Some(cache);
                self.create_render_pipeline(&d)
            }
            None => self.create_render_pipeline(desc),
        };
        made(desc.label, started.elapsed());
        pipeline
    }

    fn create_compute_pipeline_cached(&self, desc: &wgpu::ComputePipelineDescriptor<'_>) -> wgpu::ComputePipeline {
        let started = Instant::now();
        let cache = desc.cache.is_none().then(|| cache_for(self)).flatten();
        let pipeline = match &cache {
            Some(cache) => {
                let mut d: wgpu::ComputePipelineDescriptor<'_> = desc.clone();
                d.cache = Some(cache);
                self.create_compute_pipeline(&d)
            }
            None => self.create_compute_pipeline(desc),
        };
        made(desc.label, started.elapsed());
        pipeline
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MACHINE: &str = "wgpu_pipeline_cache_vulkan_4318_11524|RTX|NVIDIA|596.10";
    const BUILD: &str = "0.8.4+3.gabc";
    const ID: &str = "wgpu_pipeline_cache_vulkan_4318_11524|RTX|NVIDIA|596.10|0.8.4+3.gabc";

    #[test]
    fn intels_windows_driver_gets_no_cache() {
        // the driver names Vulkan reports (VkPhysicalDeviceDriverProperties),
        // Intel's Windows one as in the crash reports of #4502
        assert!(!driver_saves(0x8086, "Intel Corporation"));
        // an Intel driver that gives no name (no VK_KHR_driver_properties):
        // wgpu's "?", or an empty name
        assert!(!driver_saves(0x8086, "?"));
        assert!(!driver_saves(0x8086, ""));
        assert!(driver_saves(0x8086, "Intel open-source Mesa driver"));
        assert!(driver_saves(0x10de, "NVIDIA"));
        assert!(driver_saves(0x1002, "AMD proprietary driver"));
        assert!(driver_saves(0x1002, "radv"));
        // another vendor's driver of that name is not Intel's
        assert!(driver_saves(0x10de, "Intel Corporation"));
    }

    #[test]
    fn a_scope_keeps_its_renderers_cache_after_a_recovery() {
        // ids as wgpu compares devices: the lost one and the recovered one
        // are both (0,1), each with a cache of its own
        let (device, lost_cache, new_cache) = ((0, 1), "lost", "new");
        let active = Some((&device, &new_cache));
        // the lost renderer's worker: its own cache, never the new one
        assert_eq!(choose(Some(&(device, Some(lost_cache))), active, &device), Some("lost"));
        // a renderer that had no cache makes its pipelines without one
        assert_eq!(choose(Some(&(device, None)), active, &device), None);
        // outside a scope, or a scope of another device: the active cache
        assert_eq!(choose(None, active, &device), Some("new"));
        assert_eq!(choose(Some(&((0, 2), Some(lost_cache))), active, &device), Some("new"));
        // and none for a device that is not the active one
        assert_eq!(choose::<_, &str>(None, active, &(0, 2)), None);
        assert_eq!(choose::<_, &str>(None, None, &device), None);
    }

    #[test]
    fn the_sets_read_back_for_their_cache_and_its_data_alone() {
        let sets: std::collections::BTreeSet<u64> = [set_key("scene|4|None|false|true"), set_key("rt|shadows"), 0, u64::MAX].into();
        let text = encode_sets(ID, 0x1234, &sets);
        assert_eq!(decode_sets(&text, ID, 0x1234), Some(sets.clone()));
        // another GPU, driver or build, or other data: no set is known
        assert_eq!(decode_sets(&text, &ID.replace("596.10", "596.36"), 0x1234), None);
        assert_eq!(decode_sets(&text, ID, 0x1235), None);
        // a damaged line gives none, not the others; an empty list is one
        assert_eq!(decode_sets(&format!("{text}zz\n"), ID, 0x1234), None);
        assert_eq!(decode_sets("", ID, 0), None);
        assert_eq!(
            decode_sets(&encode_sets(ID, 7, &Default::default()), ID, 7),
            Some(Default::default())
        );
        // two sets compiled for different settings have different names
        assert_ne!(set_key("scene|4|None|false|true"), set_key("scene|4|None|false|false"));
    }

    #[test]
    fn a_file_reads_back_what_was_written() {
        let data: Vec<u8> = (0..5000u32).map(|i| (i * 7) as u8).collect();
        let file = encode(ID, 117, &data);
        assert_eq!(
            decode(&file, MACHINE, BUILD),
            Ok(Stored {
                pipelines: 117,
                build: BUILD,
                data: &data
            })
        );
        assert_eq!(decode(&encode(ID, 0, &[]), MACHINE, BUILD).map(|s| s.data.len()), Ok(0));
        // the identity written is the machine's, then the build's
        let machine = machine_of("wgpu_pipeline_cache_vulkan_4318_11524", "RTX", "NVIDIA", "596.10");
        assert_eq!(machine, MACHINE);
        assert_eq!(identity_of(&machine, BUILD), ID);
    }

    #[test]
    fn another_build_reads_the_cache_of_the_one_before() {
        let file = encode(ID, 117, b"data");
        for build in ["0.8.5", "0.8.4+4.gdef", "0.8.3"] {
            let read = decode(&file, MACHINE, build).expect("read by another build");
            assert_eq!((read.data, read.build), (&b"data"[..], BUILD), "{build}");
        }
    }

    #[test]
    fn another_gpu_or_driver_starts_empty() {
        let file = encode(ID, 117, b"data");
        for other in [
            "wgpu_pipeline_cache_vulkan_4098_29772|RX|AMD|24.10",
            "wgpu_pipeline_cache_vulkan_4318_11524|RTX|NVIDIA|597.02",
            "wgpu_pipeline_cache_vulkan_4318_11524|RTX Ti|NVIDIA|596.10",
            // a version that only begins alike, and one field short
            "wgpu_pipeline_cache_vulkan_4318_11524|RTX|NVIDIA|596.1",
            "wgpu_pipeline_cache_vulkan_4318_11524|RTX|NVIDIA",
            "",
        ] {
            assert_eq!(decode(&file, other, BUILD), Err(Reject::Identity), "{other}");
        }
        // a file that names no build
        assert_eq!(decode(&encode(MACHINE, 1, b"data"), MACHINE, BUILD), Err(Reject::Identity));
    }

    #[test]
    fn a_grown_cache_is_dropped_by_the_next_build_alone() {
        let full = vec![0u8; GROWN];
        let file = encode(ID, 117, &full);
        assert!(decode(&file, MACHINE, "0.8.5").is_ok(), "up to the limit, kept");
        let past = encode(ID, 117, &vec![0u8; GROWN + 1]);
        assert_eq!(decode(&past, MACHINE, "0.8.5"), Err(Reject::Grown));
        // the build that wrote it still reads it: what it holds is its own
        assert!(decode(&past, MACHINE, BUILD).is_ok());
    }

    #[test]
    fn damaged_files_are_refused() {
        let data = vec![0x5a; 4096];
        let file = encode(ID, 117, &data);
        let decode = |bytes: &[u8]| super::decode(bytes, MACHINE, BUILD).map(|s| s.data.len());
        assert_eq!(decode(&[]), Err(Reject::Format));
        assert_eq!(decode(b"not a cache at all, just text"), Err(Reject::Format));
        for cut in [4, 12, 40, file.len() - 1] {
            assert!(decode(&file[..cut]).is_err(), "cut at {cut}");
        }
        assert_eq!(decode(&file[..file.len() - 1]), Err(Reject::Length));
        let mut longer = file.clone();
        longer.push(0);
        assert_eq!(decode(&longer), Err(Reject::Length));
        let mut flipped = file.clone();
        let last = flipped.len() - 100;
        flipped[last] ^= 1;
        assert_eq!(decode(&flipped), Err(Reject::Checksum));
        let mut magic = file;
        magic[0] = b'X';
        assert_eq!(decode(&magic), Err(Reject::Format));
    }

    #[test]
    fn the_write_replaces_the_file_whole() {
        let dir = std::env::temp_dir().join(format!("aurora-pipeline-cache-test-{}", std::process::id()));
        let path = dir.join("sub").join("cache.bin");
        write_atomic(&path, b"first version, longer than the second").expect("written");
        write_atomic(&path, b"second").expect("replaced");
        assert_eq!(std::fs::read(&path).expect("read"), b"second");
        let left: Vec<_> = std::fs::read_dir(path.parent().expect("folder"))
            .expect("listed")
            .filter_map(Result::ok)
            .map(|e| e.file_name())
            .collect();
        assert_eq!(left.len(), 1, "no temporary file left: {left:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// No pipeline of this crate skips the cache: every one goes through
    /// `CachedPipelines`.
    #[test]
    fn every_pipeline_goes_through_the_cache() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut stack = vec![src];
        let mut found = Vec::new();
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).expect("source folder").filter_map(Result::ok) {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") && path.file_name().is_some_and(|n| n != "pipeline_cache.rs") {
                    let text = std::fs::read_to_string(&path).expect("source file");
                    for (n, line) in text.lines().enumerate() {
                        if line.contains(".create_render_pipeline(") || line.contains(".create_compute_pipeline(") {
                            found.push(format!("{}:{}", path.display(), n + 1));
                        }
                    }
                }
            }
        }
        assert!(found.is_empty(), "use create_*_pipeline_cached (pipeline_cache.rs): {found:#?}");
    }
}
