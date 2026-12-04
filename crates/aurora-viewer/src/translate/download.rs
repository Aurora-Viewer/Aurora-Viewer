//! The download of a translation model of the catalogue (`catalog.rs`),
//! off the frame: HTTP on the network's runtime, the file written and
//! hashed as it comes. Only one download at a time.
//!
//! - The file comes into `<file>.part`, in the model's own folder; a part
//!   left by a stopped download is resumed with a Range request, or
//!   started again when the server sends the whole file.
//! - It takes its final name only once its size and SHA-256 are the
//!   catalogue's: a wrong file is deleted. A cancelled or broken download
//!   keeps its part for the next try.
//! - `<file>.lock` is held while it runs: another viewer of this PC that
//!   downloads the same model says so instead of writing the same part. The
//!   lock file is never deleted (`aurora_updater::media_pack` does the same).
//! - `AURORA_TRANSLATE_DOWNLOAD_BASE` takes the files from a server of this
//!   PC for a launch (loopback only), the licence text included, the
//!   catalogue's sizes and hashes still applying.

use super::catalog::{self, Model};
use aurora_updater::Cancel;
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Why a download stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// No connection, or it broke: the part is kept.
    Network,
    /// The server answered with this status.
    Http(u16),
    /// Not enough room on the disk for what is left.
    DiskFull { needed: u64 },
    /// The file could not be written.
    Disk,
    /// What came is not the catalogue's file: deleted.
    Integrity,
    /// Another viewer of this PC is downloading the same model.
    Busy,
    /// Stopped by the user: the part is kept.
    Cancelled,
}

impl Failure {
    /// What the status line says, in plain words.
    pub fn text(self) -> String {
        use aurora_i18n::tr;
        match self {
            Failure::Network => tr!("ui-options-translate-download-failed-network").to_owned(),
            Failure::Http(code) => tr!("ui-options-translate-download-failed-http", code = code.to_string()),
            Failure::DiskFull { needed } => tr!("ui-options-translate-download-failed-disk-full", size = megabytes(needed)),
            Failure::Disk => tr!("ui-options-translate-download-failed-disk").to_owned(),
            Failure::Integrity => tr!("ui-options-translate-download-failed-integrity").to_owned(),
            Failure::Busy => tr!("ui-options-translate-download-failed-busy").to_owned(),
            Failure::Cancelled => tr!("ui-options-translate-download-stopped").to_owned(),
        }
    }
}

/// A size in whole megabytes (MiB), as the media plugins' card says one.
pub fn megabytes(bytes: u64) -> String {
    aurora_i18n::integer(((bytes + (1 << 19)) >> 20) as i64)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub received: u64,
    pub total: u64,
    /// The part kept from before is being read again (its hash).
    pub checking: bool,
}

/// What a download must end with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expected {
    pub file: String,
    pub size: u64,
    pub sha256: [u8; 32],
}

impl Expected {
    pub fn of(model: &Model) -> Option<Self> {
        Some(Expected {
            file: model.file.to_owned(),
            size: model.size,
            sha256: model.sha256_bytes()?,
        })
    }
}

/// The variable that takes the files from a server of this PC.
pub const BASE_VARIABLE: &str = "AURORA_TRANSLATE_DOWNLOAD_BASE";

/// `AURORA_TRANSLATE_DOWNLOAD_BASE`'s value, kept when it names a server of
/// this PC (http or https on 127.0.0.1, `localhost` or [::1]), without its
/// last `/`.
pub fn test_base(value: &str) -> Option<String> {
    let value = value.trim().trim_end_matches('/');
    let url = reqwest::Url::parse(value).ok()?;
    (matches!(url.scheme(), "http" | "https") && loopback(&url) && url.query().is_none() && url.fragment().is_none())
        .then(|| value.to_owned())
}

fn loopback(url: &reqwest::Url) -> bool {
    url.host_str().is_some_and(aurora_proxy::is_loopback_host)
}

/// Where the model comes from: its pinned address, or `<base>/<file>` with
/// a test server's base (`test_base`).
pub fn url(model: &Model, base: Option<&str>) -> String {
    match base {
        Some(base) => format!("{base}/{}", model.file),
        None => model.url.to_owned(),
    }
}

/// Where the model's licence text comes from: its pinned address, or
/// `<base>/<its file name>` (`LICENSE.txt`) with a test server's base, so
/// that a run against a server of this PC never asks Hugging Face.
pub fn license_url(model: &Model, base: Option<&str>) -> String {
    match base {
        Some(base) => {
            let name = model.license_url.rsplit('/').next().unwrap_or_default();
            format!("{base}/{name}")
        }
        None => model.license_url.to_owned(),
    }
}

/// The host a download comes from, for the log.
fn host(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_default()
}

/// Redirections followed (Hugging Face sends its files from a CDN).
const MAX_REDIRECTS: usize = 5;
/// A download whose server says nothing for this long has broken.
const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// Room kept free on the disk past the model.
const SPARE: u64 = 64 << 20;
/// The progress is told every so many bytes (or every percent of a smaller
/// file).
const PROGRESS_STEP: u64 = 1 << 20;
/// What comes is gathered up to this many bytes, then written and hashed
/// in one go on a blocking thread (`Part::write`).
const WRITE_BATCH: usize = 4 << 20;

/// The client of the downloads: the proxy rule, no overall timeout (a model
/// takes minutes), HTTPS redirections only (plain HTTP from a server of
/// this PC to itself, for the tests).
pub fn client() -> Option<reqwest::Client> {
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        let url = attempt.url();
        let from_loopback = attempt.previous().last().is_some_and(loopback);
        let allowed = url.scheme() == "https" || (url.scheme() == "http" && loopback(url) && from_loopback);
        if attempt.previous().len() > MAX_REDIRECTS || !allowed {
            attempt.stop()
        } else {
            attempt.follow()
        }
    });
    aurora_proxy::http_client(|b| {
        b.user_agent(format!("{} (translation model)", aurora_version::user_agent()))
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(READ_TIMEOUT)
            .retry(reqwest::retry::never())
            .redirect(policy)
    })
    .map_err(|e| log::warn!("translation: no HTTP client for the model download: {e}"))
    .ok()
}

/// How an attempt ended without the file.
enum Step {
    /// The part cannot be resumed: start again from nothing.
    Restart,
    Failed(Failure),
}

impl From<Failure> for Step {
    fn from(f: Failure) -> Self {
        Step::Failed(f)
    }
}

fn disk(what: &str, e: &std::io::Error) -> Failure {
    log::warn!("translation: model download: cannot {what}: {e}");
    Failure::Disk
}

fn network(e: reqwest::Error) -> Failure {
    log::warn!("translation: model download: {}", e.without_url());
    Failure::Network
}

/// Fetches a small UTF-8 licence text file (capped at 256 KiB) for the
/// pre-download licence modal.
pub async fn fetch_text(client: &reqwest::Client, url: &str) -> Result<String, Failure> {
    const MAX_BYTES: usize = 256 * 1024;
    let mut response = client.get(url).send().await.map_err(network)?;
    let status = response.status().as_u16();
    if status != 200 {
        log::warn!("translation: licence fetch: HTTP {status} from {}", host(url));
        return Err(Failure::Http(status));
    }
    if response.content_length().is_some_and(|n| n > MAX_BYTES as u64) {
        return Err(Failure::Integrity);
    }
    let mut buf = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network)? {
        if buf.len().saturating_add(chunk.len()) > MAX_BYTES {
            return Err(Failure::Integrity);
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn size_of(path: &Path) -> Option<u64> {
    std::fs::metadata(path).ok().filter(|m| m.is_file()).map(|m| m.len())
}

/// Runs a file operation on a blocking thread: the network's runtime, which
/// the other requests of the viewer share, never waits on the disk (a slow
/// share, a sleeping drive, a flush of gigabytes).
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, Failure> {
    tokio::task::spawn_blocking(work).await.map_err(|_| Failure::Disk)
}

/// The part being written, with the hash of what it holds and the bytes
/// gathered since the last write.
struct Part {
    file: File,
    hash: Sha256,
    batch: Vec<u8>,
}

impl Part {
    /// Writes and hashes the gathered bytes on a blocking thread, then,
    /// with `sync`, flushes the file to the disk. `needed`: what a full disk
    /// says is missing.
    async fn write(self, sync: bool, needed: u64) -> Result<Part, Failure> {
        blocking(move || {
            let Part {
                mut file,
                mut hash,
                mut batch,
            } = self;
            if let Err(e) = file.write_all(&batch) {
                return Err(if e.kind() == ErrorKind::StorageFull {
                    Failure::DiskFull { needed }
                } else {
                    disk("write the model", &e)
                });
            }
            hash.update(&batch);
            batch.clear();
            if sync {
                file.sync_all().map_err(|e| disk("write the model", &e))?;
            }
            Ok(Part { file, hash, batch })
        })
        .await?
    }

    /// The download stopped early: what came stays in the part for the next
    /// try (a failure to write it only makes that try longer).
    async fn keep(self, needed: u64) {
        let _ = self.write(false, needed).await;
    }
}

/// Downloads `expected` from `url` into `dir`, and returns its path. A file
/// already there with the right size is taken as it is: only a checked file
/// ever gets that name.
pub async fn fetch<P: Fn(Progress) + Send + Sync>(
    client: &reqwest::Client,
    url: &str,
    expected: &Expected,
    dir: &Path,
    cancel: &Cancel,
    progress: P,
) -> Result<PathBuf, Failure> {
    let target = dir.join(&expected.file);
    let (folder, file, size, there) = (dir.to_path_buf(), expected.file.clone(), expected.size, target.clone());
    // the folder, a model already there, the lock: off the runtime
    let held = blocking(move || {
        std::fs::create_dir_all(&folder).map_err(|e| disk("create the model's folder", &e))?;
        if size_of(&there) == Some(size) {
            return Ok(None);
        }
        lock(&folder, &file).map(Some)
    })
    .await??;
    let Some(_lock) = held else {
        return Ok(target);
    };
    let part = dir.join(format!("{}.part", expected.file));
    let mut resume = true;
    for _ in 0..2 {
        match attempt(client, url, expected, dir, &part, resume, cancel, &progress).await {
            Ok(()) => {
                let (from, to) = (part.clone(), target.clone());
                return blocking(move || std::fs::rename(&from, &to))
                    .await?
                    .map(|()| target)
                    .map_err(|e| disk("rename the downloaded model", &e));
            }
            Err(Step::Restart) => {
                log::info!("translation: model download: the part kept cannot be resumed, starting again");
                let gone = part.clone();
                let _ = blocking(move || std::fs::remove_file(&gone)).await;
                resume = false;
            }
            Err(Step::Failed(failure)) => return Err(failure),
        }
    }
    Err(Failure::Network)
}

/// `<file>.lock`, held while the model downloads.
fn lock(dir: &Path, file: &str) -> Result<File, Failure> {
    let lock = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(dir.join(format!("{file}.lock")))
        .map_err(|e| disk("open the download's lock", &e))?;
    match lock.try_lock() {
        Ok(()) => Ok(lock),
        Err(std::fs::TryLockError::WouldBlock) => Err(Failure::Busy),
        Err(std::fs::TryLockError::Error(e)) => Err(disk("lock the download", &e)),
    }
}

#[allow(clippy::too_many_arguments)]
async fn attempt<P: Fn(Progress) + Send + Sync>(
    client: &reqwest::Client,
    url: &str,
    expected: &Expected,
    dir: &Path,
    part: &Path,
    resume: bool,
    cancel: &Cancel,
    progress: &P,
) -> Result<(), Step> {
    let total = expected.size;
    let mut have = if resume {
        let kept = part.to_path_buf();
        blocking(move || size_of(&kept)).await?.unwrap_or(0)
    } else {
        0
    };
    if have > total {
        return Err(Step::Restart);
    }
    let mut hash = Sha256::new();
    if have > 0 {
        progress(Progress {
            received: have,
            total,
            checking: true,
        });
        let (path, stop) = (part.to_path_buf(), cancel.clone());
        hash = tokio::task::spawn_blocking(move || hash_file(&path, have, &stop))
            .await
            .map_err(|_| Failure::Disk)??;
        if have == total {
            // the whole file came before: checked without the network
            return if hash.finalize().as_slice() == expected.sha256 {
                Ok(())
            } else {
                Err(Step::Restart)
            };
        }
    }
    let folder = dir.to_path_buf();
    if let Some(free) = blocking(move || free_space(&folder)).await?
        && free < total - have + SPARE
    {
        return Err(Failure::DiskFull { needed: total - have }.into());
    }
    let mut request = client.get(url);
    if have > 0 {
        request = request.header(reqwest::header::RANGE, format!("bytes={have}-"));
    }
    let mut response = tokio::select! {
        response = request.send() => response.map_err(network)?,
        () = cancel.cancelled() => return Err(Failure::Cancelled.into()),
    };
    match response.status().as_u16() {
        206 if have > 0 => {
            let range = response.headers().get(reqwest::header::CONTENT_RANGE).and_then(|v| v.to_str().ok());
            if range.and_then(content_range) != Some((have, total)) {
                return Err(Step::Restart);
            }
        }
        200 => {
            if have > 0 {
                log::info!("translation: model download: the server sends the whole file again");
                have = 0;
                hash = Sha256::new();
            }
        }
        416 if have > 0 => return Err(Step::Restart),
        status => {
            log::warn!("translation: model download: HTTP {status} from {}", host(url));
            return Err(Failure::Http(status).into());
        }
    }
    if let Some(length) = response.content_length()
        && have + length != total
    {
        log::warn!("translation: model download: {} bytes announced, {} expected", have + length, total);
        return Err(Failure::Integrity.into());
    }
    let path = part.to_path_buf();
    let opened = blocking(move || {
        if have > 0 {
            OpenOptions::new().append(true).open(&path)
        } else {
            File::create(&path)
        }
    })
    .await?;
    let file = opened.map_err(|e| disk("write the model", &e))?;
    let needed = total - have;
    let mut written = Part {
        file,
        hash,
        batch: Vec::with_capacity(WRITE_BATCH),
    };
    let mut received = have;
    let mut told = received;
    let step = PROGRESS_STEP.min(total / 100).max(1);
    progress(Progress {
        received,
        total,
        checking: false,
    });
    loop {
        let chunk = tokio::select! {
            chunk = response.chunk() => chunk,
            () = cancel.cancelled() => {
                written.keep(needed).await;
                return Err(Failure::Cancelled.into());
            }
        };
        let chunk = match chunk {
            Ok(chunk) => chunk,
            Err(e) => {
                written.keep(needed).await;
                return Err(network(e).into());
            }
        };
        let Some(chunk) = chunk else { break };
        received += chunk.len() as u64;
        if received > total {
            drop(written);
            let gone = part.to_path_buf();
            let _ = blocking(move || std::fs::remove_file(&gone)).await;
            return Err(Failure::Integrity.into());
        }
        written.batch.extend_from_slice(&chunk);
        if written.batch.len() >= WRITE_BATCH {
            written = written.write(false, needed).await?;
        }
        if received - told >= step || received == total {
            told = received;
            progress(Progress {
                received,
                total,
                checking: false,
            });
        }
    }
    if received < total {
        // the connection ended early: the part stays for the next try
        log::warn!("translation: model download: the connection ended at {received} of {total} bytes");
        written.keep(needed).await;
        return Err(Failure::Network.into());
    }
    let Part { file, hash, .. } = written.write(true, needed).await?;
    drop(file);
    if hash.finalize().as_slice() != expected.sha256 {
        let gone = part.to_path_buf();
        let _ = blocking(move || std::fs::remove_file(&gone)).await;
        log::warn!("translation: model download: the file's SHA-256 is not the catalogue's, deleted");
        return Err(Failure::Integrity.into());
    }
    Ok(())
}

/// The first and total of a `Content-Range: bytes <first>-<last>/<total>`.
fn content_range(value: &str) -> Option<(u64, u64)> {
    let (range, total) = value.strip_prefix("bytes ")?.split_once('/')?;
    let (first, _) = range.split_once('-')?;
    Some((first.trim().parse().ok()?, total.trim().parse().ok()?))
}

/// The hash of the first `length` bytes of a part, read again to resume it.
fn hash_file(path: &Path, length: u64, cancel: &Cancel) -> Result<Sha256, Failure> {
    let mut file = File::open(path).map_err(|e| disk("read the part kept", &e))?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    let mut left = length;
    while left > 0 {
        if cancel.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        let want = buffer.len().min(usize::try_from(left).unwrap_or(usize::MAX));
        let n = file.read(&mut buffer[..want]).map_err(|e| disk("read the part kept", &e))?;
        if n == 0 {
            return Err(Failure::Disk);
        }
        hash.update(&buffer[..n]);
        left -= n as u64;
    }
    Ok(hash)
}

/// The bytes free for this user on the disk of `dir`, when the system says.
#[cfg(windows)]
fn free_space(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free = 0u64;
    // SAFETY: `wide` ends with a NUL; `free` is a valid u64 to write; the
    // two other outputs are not asked (null).
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(free)
}

/// Elsewhere a full disk shows as the write's error.
#[cfg(not(windows))]
fn free_space(_: &Path) -> Option<u64> {
    None
}

/// Where a download stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Idle,
    Running {
        model: &'static Model,
        progress: Progress,
    },
    Failed {
        model: &'static Model,
        failure: Failure,
    },
}

enum Event {
    Progress(Progress),
    Done(Result<PathBuf, Failure>),
}

/// The download of the app: one at a time, its events read each frame.
pub struct Downloader {
    state: State,
    /// Each download's number: the events of one cancelled are dropped.
    generation: u64,
    tx: crossbeam_channel::Sender<(u64, Event)>,
    rx: crossbeam_channel::Receiver<(u64, Event)>,
    task: Option<(tokio::task::JoinHandle<()>, Cancel)>,
    client: Option<reqwest::Client>,
    started: Option<Instant>,
    /// Which catalogue models are in the folder, read at most once a second.
    present: Option<(PathBuf, Instant, Vec<bool>)>,
}

impl Default for Downloader {
    fn default() -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        Downloader {
            state: State::Idle,
            generation: 0,
            tx,
            rx,
            task: None,
            client: None,
            started: None,
            present: None,
        }
    }
}

impl Downloader {
    pub fn state(&self) -> State {
        self.state
    }

    pub fn running(&self) -> bool {
        matches!(self.state, State::Running { .. })
    }

    /// A state shown without the network (the demo's captures).
    pub fn show(&mut self, state: State) {
        self.cancel_task();
        self.state = state;
    }

    /// Back to no download, its failure forgotten.
    pub fn clear(&mut self) {
        if !self.running() {
            self.state = State::Idle;
        }
    }

    /// Starts the download of `model` into `models`, from `base` when a test
    /// server is named; false while another one runs.
    pub fn start(&mut self, model: &'static Model, models: &Path, base: Option<&str>, runtime: &tokio::runtime::Handle) -> bool {
        if self.running() {
            return false;
        }
        let Some(expected) = Expected::of(model) else {
            self.state = State::Failed {
                model,
                failure: Failure::Integrity,
            };
            return false;
        };
        let mut extras = Vec::with_capacity(model.extra_files.len());
        for extra in model.extra_files {
            let Some(sha256) = extra.sha256_bytes() else {
                self.state = State::Failed {
                    model,
                    failure: Failure::Integrity,
                };
                return false;
            };
            let extra_url = match base {
                Some(base) => format!("{base}/{}", extra.file),
                None => extra.url.to_owned(),
            };
            extras.push((
                extra_url,
                Expected {
                    file: extra.file.to_owned(),
                    size: extra.size,
                    sha256,
                },
            ));
        }
        if self.client.is_none() {
            self.client = client();
        }
        let Some(client) = self.client.clone() else {
            self.state = State::Failed {
                model,
                failure: Failure::Network,
            };
            return false;
        };
        let url = url(model, base);
        let total_size = model.total_size();
        log::info!(
            "translation: downloading the model {} ({}, {} MB) from {}{}",
            model.file,
            model.architecture.gguf_name(),
            total_size >> 20,
            host(&url),
            if base.is_some() {
                format!(" ({BASE_VARIABLE})")
            } else {
                String::new()
            }
        );
        self.generation += 1;
        let generation = self.generation;
        let cancel = Cancel::default();
        let dir = model.path_in(models).parent().map(Path::to_path_buf).unwrap_or_default();
        let (tx, stop) = (self.tx.clone(), cancel.clone());
        let task = runtime.spawn(async move {
            let mut prior = 0u64;
            for (extra_url, extra_expected) in &extras {
                let progress = tx.clone();
                let done_before = prior;
                if let Err(err) = fetch(&client, extra_url, extra_expected, &dir, &stop, move |p| {
                    let _ = progress.send((
                        generation,
                        Event::Progress(Progress {
                            received: done_before + p.received,
                            total: total_size,
                            checking: p.checking,
                        }),
                    ));
                })
                .await
                {
                    let _ = tx.send((generation, Event::Done(Err(err))));
                    return;
                }
                prior += extra_expected.size;
            }
            let progress = tx.clone();
            let result = fetch(&client, &url, &expected, &dir, &stop, move |p| {
                let _ = progress.send((
                    generation,
                    Event::Progress(Progress {
                        received: prior + p.received,
                        total: total_size,
                        checking: p.checking,
                    }),
                ));
            })
            .await;
            let _ = tx.send((generation, Event::Done(result)));
        });
        self.task = Some((task, cancel));
        self.started = Some(Instant::now());
        self.state = State::Running {
            model,
            progress: Progress {
                received: 0,
                total: total_size,
                checking: false,
            },
        };
        true
    }

    fn cancel_task(&mut self) {
        if let Some((task, cancel)) = self.task.take() {
            cancel.cancel();
            task.abort();
        }
        self.generation += 1;
    }

    /// Stops the download, its part kept for the next one.
    pub fn cancel(&mut self) {
        let State::Running { model, progress } = self.state else {
            return;
        };
        self.cancel_task();
        log::info!(
            "translation: model download of {} stopped at {} of {} MB",
            model.file,
            progress.received >> 20,
            progress.total >> 20
        );
        self.state = State::Failed {
            model,
            failure: Failure::Cancelled,
        };
    }

    /// Once a frame: the download that ended, with its file or why not.
    pub fn poll(&mut self) -> Option<(&'static Model, Result<PathBuf, Failure>)> {
        // (asked before the events are read: a task that ended has sent
        // its last one by then)
        let finished = self.task.as_ref().is_some_and(|(task, _)| task.is_finished());
        let mut ended = None;
        while let Ok((generation, event)) = self.rx.try_recv() {
            let State::Running { model, .. } = self.state else {
                continue;
            };
            if generation != self.generation {
                continue;
            }
            match event {
                Event::Progress(progress) => self.state = State::Running { model, progress },
                Event::Done(result) => {
                    let seconds = self.started.take().map_or(0, |t| t.elapsed().as_secs());
                    self.task = None;
                    self.present = None;
                    match &result {
                        Ok(_) => {
                            log::info!("translation: model {} downloaded and checked in {seconds} s", model.file);
                            self.state = State::Idle;
                        }
                        Err(failure) => {
                            log::warn!(
                                "translation: model download of {} failed after {seconds} s: {failure:?}",
                                model.file
                            );
                            self.state = State::Failed { model, failure: *failure };
                        }
                    }
                    ended = Some((model, result));
                }
            }
        }
        // a task that ended without a word (a panic): the part stays
        if finished && let State::Running { model, .. } = self.state {
            log::warn!("translation: model download of {} ended without a result", model.file);
            self.task = None;
            self.state = State::Failed {
                model,
                failure: Failure::Network,
            };
            ended = Some((model, Err(Failure::Network)));
        }
        ended
    }

    /// Whether each catalogue model is in `models` (its final name, its
    /// size), read at most once a second: a sleeping disk must not hold the
    /// frame for long.
    pub fn present(&mut self, models: &Path) -> Vec<bool> {
        match &self.present {
            Some((dir, at, found)) if dir == models && at.elapsed() < Duration::from_secs(1) => found.clone(),
            _ => {
                let found: Vec<bool> = catalog::MODELS
                    .iter()
                    .map(|m| {
                        let main = m.path_in(models);
                        let dir = main.parent();
                        size_of(&main) == Some(m.size)
                            && m.extra_files
                                .iter()
                                .all(|e| dir.is_some_and(|d| size_of(&d.join(e.file)) == Some(e.size)))
                    })
                    .collect();
                self.present = Some((models.to_path_buf(), Instant::now(), found.clone()));
                found
            }
        }
    }
}

impl Drop for Downloader {
    fn drop(&mut self) {
        // the viewer closes: the part stays for the next session
        self.cancel_task();
    }
}

#[cfg(test)]
mod tests;
