//! Durable, locally sealed snapshots of confirmed script saves.

use aurora_assets::sealed::Key;
use aurora_net::scripts::{CompileTarget, MAX_SOURCE, ScriptTarget};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime};
use uuid::Uuid;

const MAX_REVISIONS: usize = super::MAX_HISTORY_REVISIONS;
const BUDGET: u64 = 128 * 1024 * 1024;
// JSON escaping can grow a source byte into six bytes.
const MAX_FILE: u64 = 6 * MAX_SOURCE as u64 + 4096;
const EXTENSION: &str = "rev";
const GENERATION: &str = "generation";
const CLEARED: &str = "cleared";
const CLEAR_INCOMPLETE: &str = "clear-incomplete";

static DISABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Refuse new writes and key creation (in-app uninstall removes the key
/// while the viewer is still running).
pub(crate) fn disable_writes() {
    DISABLED.store(true, std::sync::atomic::Ordering::SeqCst);
}

pub(crate) fn enable_writes() {
    DISABLED.store(false, std::sync::atomic::Ordering::SeqCst);
}

pub(crate) fn writes_disabled() -> bool {
    DISABLED.load(std::sync::atomic::Ordering::SeqCst)
}

/// The vault lock that also guards key creation/deletion.
pub(crate) fn vault_lock() -> io::Result<std::fs::File> {
    let dir = crate::settings::config_dir();
    fs::create_dir_all(&dir)?;
    lock_file(&dir.join("script-history-vault.lock"))
}
const VERSION: u32 = 1;
pub(crate) const STORE_ENTRY: (&str, &str) = ("Aurora Viewer script history", "local revisions v1");

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Scope {
    account: PathBuf,
    agent: Uuid,
    grid: String,
    demo: bool,
}

impl Scope {
    pub(crate) fn new(agent: Uuid, grid: String, demo: bool) -> Self {
        static DEMO: OnceLock<PathBuf> = OnceLock::new();
        let base = if demo {
            DEMO.get_or_init(|| std::env::temp_dir().join(format!("aurora-script-history-{}", Uuid::new_v4())))
                .join(agent.to_string())
        } else {
            crate::settings::account_dir(&agent)
        };
        Self {
            account: base.join("script-history"),
            agent,
            grid,
            demo,
        }
    }

    fn folder(&self) -> PathBuf {
        self.account.join(&self.grid)
    }

    fn identity(&self, target: ScriptTarget) -> Uuid {
        // Bind the envelope to its account, grid and script item. The
        // containing prim is deliberately left out: taking an attachment
        // off and wearing it again rezzes it under a new prim id, and the
        // history should follow the script, not the prim.
        let mut digest = Sha256::new();
        digest.update(b"aurora-script-history-v1");
        digest.update(self.agent.as_bytes());
        digest.update(self.grid.as_bytes());
        digest.update(target.item.as_bytes());
        Uuid::from_bytes(digest.finalize()[..16].try_into().expect("SHA-256 outputs 32 bytes"))
    }

    fn lock(&self) -> io::Result<File> {
        fs::create_dir_all(&self.account)?;
        lock_file(&self.account.join("history.lock"))
    }
}

fn lock_file(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path)?;
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::WouldBlock) if start.elapsed() < Duration::from_secs(2) => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(error) => return Err(error.into()),
        }
    }
}

fn vault_key(scope: &Scope, create: bool) -> io::Result<Key> {
    Ok(vault_key_inner(scope, create)?.0)
}

/// The vault key, and whether it was just created. A created key means
/// no entry was in the wallet (a first run, an uninstall that removed
/// it, or another desktop's wallet): any sealed files an older key
/// left behind stay on disk — they are named from their key, so they
/// can never be mistaken for the new key's, the account budget pruning
/// clears them in time, and they read again if the old key returns.
fn vault_key_inner(scope: &Scope, create: bool) -> io::Result<(Key, bool)> {
    if scope.demo {
        static DEMO: OnceLock<Option<Key>> = OnceLock::new();
        return DEMO
            .get_or_init(Key::random)
            .clone()
            .map(|key| (key, false))
            .ok_or_else(|| io::Error::other("script history unavailable"));
    }
    // Different accounts may start their first write at the same time.
    // Serialise creation of the installation-wide vault entry.
    let dir = crate::settings::config_dir();
    fs::create_dir_all(&dir)?;
    let _guard = lock_file(&dir.join("script-history-vault.lock"))?;
    let failed = || io::Error::other("script history vault unavailable");
    let entry = keyring::Entry::new(STORE_ENTRY.0, STORE_ENTRY.1).map_err(|_| failed())?;
    match entry.get_secret() {
        Ok(bytes) => bytes.try_into().map(Key::from_bytes).map(|key| (key, false)).map_err(|_| failed()),
        Err(keyring::Error::NoEntry) if create => {
            if DISABLED.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(failed());
            }
            let key = Key::random().ok_or_else(failed)?;
            entry.set_secret(key.as_bytes()).map_err(|_| failed())?;
            Ok((key, true))
        }
        Err(_) => Err(failed()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Outcome {
    Opened,
    Compiled,
    CompileFailed,
    Saved,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Revision {
    pub id: Uuid,
    pub time: i64,
    pub compile: String,
    pub outcome: Outcome,
    pub source: String,
}

impl Revision {
    pub fn new(id: Uuid, source: String, compile: CompileTarget, outcome: Outcome) -> Self {
        Self {
            id,
            time: chrono::Utc::now().timestamp_millis(),
            source,
            compile: compile.name().into(),
            outcome,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Record {
    version: u32,
    identity: Uuid,
    revision: Revision,
}

struct Snapshot {
    path: PathBuf,
    order: i64,
    modified: SystemTime,
    bytes: u64,
}

fn snapshots(dir: &Path, prefix: Option<&str>) -> io::Result<Vec<Snapshot>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut saves = Vec::new();
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some(EXTENSION) || !entry.file_type()?.is_file() {
            continue;
        }
        let Some((stem, order)) = path
            .file_stem()
            .and_then(|name| name.to_str())
            .and_then(|name| name.split_once('-'))
        else {
            continue;
        };
        if stem.len() != aurora_assets::sealed::NAME_LEN || prefix.is_some_and(|p| p != stem) {
            continue;
        }
        let Ok(order) = order.parse::<i64>() else { continue };
        let info = entry.metadata()?;
        saves.push(Snapshot {
            path,
            order,
            modified: info.modified()?,
            bytes: info.len(),
        });
    }
    saves.sort_unstable_by(|a, b| b.order.cmp(&a.order).then_with(|| a.path.cmp(&b.path)));
    Ok(saves)
}

fn account_files(scope: &Scope) -> io::Result<Vec<Snapshot>> {
    let mut files = Vec::new();
    for grid in fs::read_dir(&scope.account)? {
        let grid = grid?;
        if grid.file_type()?.is_dir() {
            files.extend(snapshots(&grid.path(), None)?);
        }
    }
    Ok(files)
}

fn decode(key: &Key, identity: Uuid, file: &Snapshot) -> io::Result<Revision> {
    let bad = || io::Error::other("invalid script history record");
    if file.bytes > MAX_FILE {
        return Err(bad());
    }
    let mut bytes = Vec::new();
    File::open(&file.path)?.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(bad());
    }
    let record: Record = serde_json::from_slice(&key.open(bytes)?)?;
    if record.version != VERSION || record.identity != identity || record.revision.source.len() > MAX_SOURCE {
        return Err(bad());
    }
    Ok(record.revision)
}

fn write(key: &Key, identity: Uuid, path: &Path, revision: Revision) -> io::Result<()> {
    let record = Record {
        version: VERSION,
        identity,
        revision,
    };
    let bytes = key.seal(&serde_json::to_vec(&record)?)?;
    crate::atomic_file::write(path, &bytes)
}

pub(super) struct List {
    pub revisions: Vec<Revision>,
    pub unreadable: bool,
    /// The grid's change marker when this list was read: another viewer's
    /// save or clear moves it on, which is how an open window here notices.
    pub generation: u64,
}

/// The grid's change marker: bumped by every recorded save and clear, so
/// other viewers can tell their cached list is stale. Absent files read 0.
pub(super) fn generation(scope: &Scope) -> io::Result<u64> {
    generation_in(&scope.folder())
}

fn generation_in(folder: &Path) -> io::Result<u64> {
    match fs::read_to_string(folder.join(GENERATION)) {
        Ok(text) => text
            .trim()
            .parse::<u64>()
            .map_err(|_| io::Error::other("invalid script history generation")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error),
    }
}

fn bump_generation(scope: &Scope) -> io::Result<()> {
    bump_generation_in(&scope.folder())
}

fn bump_generation_in(folder: &Path) -> io::Result<()> {
    // A failed read propagates: resetting a live counter to 0 would
    // reuse the previous generation/epoch (the readers return 0 only
    // for a missing file).
    fs::create_dir_all(folder)?;
    let next = generation_in(folder)?.saturating_add(1);
    crate::atomic_file::write(&folder.join(GENERATION), next.to_string().as_bytes())
}

/// The grid's clear epoch: bumped only by a clear, never by a save, so an
/// editor baseline can tell "history was cleared since I loaded" apart
/// from "another script was saved" (which must not cost this script its
/// opened revision).
pub(super) fn clear_epoch(scope: &Scope) -> io::Result<u64> {
    marker_in(&scope.folder(), CLEARED)
}

fn marker_in(folder: &Path, name: &str) -> io::Result<u64> {
    match fs::read_to_string(folder.join(name)) {
        Ok(text) => text
            .trim()
            .parse::<u64>()
            .map_err(|_| io::Error::other("invalid script history marker")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error),
    }
}

fn bump_marker_in(folder: &Path, name: &str) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    // As in bump_generation_in: propagate a failed read instead of
    // resetting a live epoch to 0 and reissuing it.
    let next = marker_in(folder, name)?.saturating_add(1);
    crate::atomic_file::write(&folder.join(name), next.to_string().as_bytes())
}

pub(super) fn list(scope: &Scope, target: ScriptTarget) -> io::Result<List> {
    // An unused account need not initialise its vault or touch the disk.
    if !scope.folder().is_dir() {
        return Ok(List {
            revisions: Vec::new(),
            unreadable: false,
            generation: 0,
        });
    }
    let _lock = scope.lock()?;
    let (generation, unreadable) = match generation(scope) {
        Ok(generation) => (generation, false),
        Err(_) => (0, true),
    };
    if snapshots(&scope.folder(), None)?.is_empty() {
        return Ok(List {
            revisions: Vec::new(),
            unreadable,
            generation,
        });
    }
    let key = vault_key(scope, false)?;
    let identity = scope.identity(target);
    let prefix = key.names().name(&identity);
    let mut list = List {
        revisions: Vec::new(),
        unreadable,
        generation,
    };
    for file in snapshots(&scope.folder(), Some(&prefix))?.iter().take(MAX_REVISIONS) {
        match decode(&key, identity, file) {
            Ok(saved) => list.revisions.push(saved),
            Err(_) => list.unreadable = true,
        }
    }
    Ok(list)
}

/// Whether the vault key can be read right now (a wallet answers and
/// holds an entry, or this is a demo scope): distinguishes "no system
/// wallet" failures from ordinary write failures.
pub(super) fn key_readable(scope: &Scope) -> bool {
    vault_key(scope, false).is_ok()
}

pub(super) fn append(
    scope: &Scope,
    target: ScriptTarget,
    opened: Option<Revision>,
    seed_epoch: Option<u64>,
    saved: Revision,
    limit: usize,
) -> io::Result<()> {
    if DISABLED.load(std::sync::atomic::Ordering::SeqCst) {
        return Err(io::Error::other("script history disabled"));
    }
    let _lock = scope.lock()?;
    // A just-created key (first run, or the wallet that held the old
    // key is gone): keep whatever an older key sealed. Its files are
    // named from that key, recording under the new one starts empty,
    // the account budget clears the orphans in time, and if the old
    // key returns its revisions are readable again.
    let (key, _created) = vault_key_inner(scope, true)?;
    append_with_key(scope, target, opened, seed_epoch, saved, limit, &key)
}

fn append_with_key(
    scope: &Scope,
    target: ScriptTarget,
    opened: Option<Revision>,
    seed_epoch: Option<u64>,
    saved: Revision,
    limit: usize,
    key: &Key,
) -> io::Result<()> {
    let folder = scope.folder();
    let identity = scope.identity(target);
    let prefix = key.names().name(&identity);
    let files = snapshots(&folder, Some(&prefix))?;
    let newest = files.first().and_then(|file| decode(key, identity, file).ok());
    let duplicate = newest.as_ref().is_some_and(|last| {
        last.id == saved.id || (last.source == saved.source && last.compile == saved.compile && last.outcome == saved.outcome)
    });
    // Other viewers must learn of the change before it happens: if a
    // write or a prune below fails part-way, their cached lists are
    // already stale-marked instead of silently out of date.
    bump_generation(scope)?;
    if !duplicate {
        if saved.source.len() > MAX_SOURCE || opened.as_ref().is_some_and(|opened| opened.source.len() > MAX_SOURCE) {
            return Err(io::Error::other("script history source too large"));
        }
        fs::create_dir_all(&folder)?;
        let mut order = files
            .first()
            .map_or(saved.time, |file| saved.time.max(file.order.saturating_add(1)));
        let path = |order| folder.join(format!("{prefix}-{order}.{EXTENSION}"));
        // The text the editor opened with, kept whenever it differs
        // from the newest stored revision (it may be newer than that
        // revision: changed elsewhere, or while recording was off);
        // absent when it belongs to another scope, or when a clear
        // elsewhere moved the clear epoch on after the baseline was
        // set (rechecked here, under the account lock, so a clear
        // racing this append still wins).
        let cleared_now = clear_epoch(scope).unwrap_or(u64::MAX);
        let seed = if limit > 1 {
            opened.filter(|opened| {
                opened.source != saved.source
                    && newest.as_ref().is_none_or(|last| last.source != opened.source)
                    && seed_epoch == Some(cleared_now)
            })
        } else {
            None
        };
        if let Some(opened) = seed {
            // The seed sits between the newest stored revision and
            // this save: move the save up one slot when it would land
            // right after the newest file, so the seed has its own.
            if files.first().is_some_and(|file| file.order + 1 >= order) {
                order += 1;
            }
            write(key, identity, &path(order.saturating_sub(1)), opened)?;
        }
        write(key, identity, &path(order), saved)?;
    }
    for file in snapshots(&folder, Some(&prefix))?.into_iter().skip(limit.clamp(1, MAX_REVISIONS)) {
        fs::remove_file(file.path)?;
    }
    let mut account = account_files(scope)?;
    account.sort_unstable_by(|a, b| (a.modified, a.order, &a.path).cmp(&(b.modified, b.order, &b.path)));
    let mut total: u64 = account.iter().map(|file| file.bytes).sum();
    let mut bumped = std::collections::HashSet::new();
    for file in account {
        if total <= BUDGET {
            break;
        }
        // Budget pruning can reach other grids: invalidate each affected
        // grid's cached lists before deleting any of its files.
        if let Some(grid_folder) = file.path.parent()
            && bumped.insert(grid_folder.to_path_buf())
        {
            bump_generation_in(grid_folder)?;
        }
        fs::remove_file(file.path)?;
        total -= file.bytes;
    }
    Ok(())
}

/// Whether an earlier exit left a confirmed clear unfinished (failed or
/// still queued when the drain timed out): the next launch shows the
/// clear-failed notice until a clear succeeds.
pub(super) fn clear_incomplete(scope: &Scope) -> bool {
    scope.folder().join(CLEAR_INCOMPLETE).exists()
}

/// The marker lock: held only across one small marker write or the
/// token check-and-remove of one clear, so publication never waits on
/// an ordinary append holding the account lock — an append can hold
/// that lock past the lock wait, and a confirmed clear's marker must
/// still land. Take it after the account lock where both are held
/// (`clear_grid`), never the other way round.
fn marker_lock(scope: &Scope) -> io::Result<File> {
    fs::create_dir_all(&scope.account)?;
    lock_file(&scope.account.join("clear-marker.lock"))
}

pub(super) fn note_clear_incomplete(scope: &Scope, token: &str) -> io::Result<()> {
    // Take the marker lock so publication is atomic against a clear
    // removing its own marker: without it, a clear could read its
    // token, this publication could overwrite the marker, and the
    // clear would then delete the newer clear's marker.
    let _lock = marker_lock(scope)?;
    note_clear_incomplete_locked(scope, token)
}

/// `note_clear_incomplete` for callers already holding the marker lock.
fn note_clear_incomplete_locked(scope: &Scope, token: &str) -> io::Result<()> {
    let folder = scope.folder();
    fs::create_dir_all(&folder)?;
    crate::atomic_file::write(&folder.join(CLEAR_INCOMPLETE), token.as_bytes())
}

/// Publish the clear-incomplete marker on a one-shot thread, off every
/// lane that can stall (the writer queue included): the marker is the
/// record that a confirmed clear is owed, and it must land even when an
/// earlier write is blocked. The caller learns the outcome from the
/// receiver; a thread that cannot start reports through it.
pub(super) fn spawn_clear_marker(scope: Scope, token: &str) -> crossbeam_channel::Receiver<io::Result<()>> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    let job_tx = tx.clone();
    let fallback_tx = tx.clone();
    let fallback_token = token.to_owned();
    let marker_scope = scope.clone();
    let marker_token = token.to_owned();
    match std::thread::Builder::new()
        .name("aurora-script-history-marker".into())
        .spawn(move || {
            let _ = job_tx.send(note_clear_incomplete(&marker_scope, &marker_token));
        }) {
        Ok(_) => {}
        Err(_) => {
            // The marker thread could not start: publish on the already-
            // running writer thread instead of this caller (the frame
            // thread), so a confirmed clear's intent is preserved off-
            // frame and the caller learns the outcome as usual. With no
            // writer thread either, report the failure: the caller queues
            // the clear anyway, and its worker-side note is then the last
            // chance to publish.
            match write_worker() {
                Some(worker) => {
                    let sent = worker.send(Box::new(move || {
                        let _ = fallback_tx.send(note_clear_incomplete(&scope, &fallback_token));
                    }));
                    if sent.is_err() {
                        let _ = tx.send(Err(io::Error::other("script history marker thread unavailable")));
                    }
                }
                None => {
                    let _ = tx.send(Err(io::Error::other("script history marker thread unavailable")));
                }
            }
        }
    }
    rx
}

/// Remove the incomplete marker only when it is this clear's own: a
/// newer clear may already have published its marker, and that one must
/// survive this clear's success.
fn remove_clear_marker(scope: &Scope, token: &str) -> io::Result<()> {
    // The token check and the removal are one marker-lock critical
    // section, atomic against a newer clear's publication.
    let _lock = marker_lock(scope)?;
    let path = scope.folder().join(CLEAR_INCOMPLETE);
    match fs::read_to_string(&path) {
        Ok(content) if content.trim() == token => match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        },
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Record this clear's failure only when no other clear's marker is
/// published: overwriting a newer clear's token would leave this
/// clear's marker behind after that clear succeeds (its token-checked
/// removal would find ours, not its own). The check and the write are
/// one marker-lock critical section.
fn note_clear_failed(scope: &Scope, token: &str) {
    let Ok(_lock) = marker_lock(scope) else { return };
    let path = scope.folder().join(CLEAR_INCOMPLETE);
    match fs::read_to_string(&path) {
        Ok(content) if content.trim() != token => {}
        _ => {
            let _ = note_clear_incomplete_locked(scope, token);
        }
    }
}

pub(super) fn clear_grid(scope: &Scope, token: &str) -> io::Result<()> {
    let _lock = scope.lock()?;
    match clear_grid_locked(scope) {
        Ok(()) => {
            // Retirement is part of the operation: if this clear's own
            // marker cannot be removed, the clear reports failure (and
            // notes itself incomplete below) instead of leaving a
            // stale marker behind.
            match remove_clear_marker(scope, token) {
                Ok(()) => Ok(()),
                Err(error) => {
                    note_clear_failed(scope, token);
                    Err(error)
                }
            }
        }
        Err(error) => {
            // Published here, on the writer thread and under the account
            // lock, in queue order: a partial failure stays visible on
            // the next launch, and a later successful clear retires it.
            note_clear_failed(scope, token);
            Err(error)
        }
    }
}

fn clear_grid_locked(scope: &Scope) -> io::Result<()> {
    // Invalidate other viewers before deleting anything: if a removal
    // fails part-way, their cached lists are already stale-marked. The
    // clear epoch additionally retires every editor baseline loaded
    // before this clear, so pre-clear text cannot seed the emptied store.
    bump_generation(scope)?;
    bump_marker_in(&scope.folder(), CLEARED)?;
    for file in snapshots(&scope.folder(), None)? {
        fs::remove_file(file.path)?;
    }
    Ok(())
}

type Job = Box<dyn FnOnce() + Send>;
static WORKER: OnceLock<Option<crossbeam_channel::Sender<Job>>> = OnceLock::new();
static WRITE_WORKER: OnceLock<Option<crossbeam_channel::Sender<Job>>> = OnceLock::new();

fn write_worker() -> Option<&'static crossbeam_channel::Sender<Job>> {
    WRITE_WORKER
        .get_or_init(|| {
            let (tx, rx) = crossbeam_channel::unbounded::<Job>();
            std::thread::Builder::new()
                .name("aurora-script-history-writes".into())
                .spawn(move || {
                    for job in rx {
                        job();
                    }
                })
                .ok()?;
            Some(tx)
        })
        .as_ref()
}

/// Record a mutation on the dedicated writer thread, in order. The queue
/// is unbounded, so an acknowledged save is never turned away because
/// preview and list work filled the shared reader queue.
pub(super) fn write_background(
    ctx: &egui::Context,
    task: impl FnOnce() -> io::Result<()> + Send + 'static,
) -> crossbeam_channel::Receiver<io::Result<()>> {
    let ctx = ctx.clone();
    let (tx, rx) = crossbeam_channel::bounded(1);
    let job_tx = tx.clone();
    let job: Job = Box::new(move || {
        let _ = job_tx.send(task());
        ctx.request_repaint();
    });
    match write_worker() {
        Some(worker) => {
            let _ = worker.send(job);
        }
        // No writer thread: report the failure instead of doing storage
        // work (sealing, lock waits) on the caller's frame thread.
        None => {
            let _ = tx.send(Err(io::Error::other("script history writer unavailable")));
        }
    }
    rx
}

/// Wait until every queued write has run (the sentinel rides the same
/// queue behind them): true when the queue drained within the limit.
pub(crate) fn flush(limit: Duration) -> bool {
    let Some(worker) = write_worker() else { return true };
    let (tx, rx) = crossbeam_channel::bounded(1);
    let started = Instant::now();
    let drained = worker
        .send(Box::new(move || {
            let _ = tx.send(());
        }))
        .is_ok()
        && rx.recv_timeout(limit.saturating_sub(started.elapsed())).is_ok();
    if !drained {
        log::warn!("script history: still writing at exit");
    }
    drained
}
pub(super) fn background<T: Send + 'static>(
    ctx: &egui::Context,
    task: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Option<crossbeam_channel::Receiver<io::Result<T>>> {
    let worker = WORKER
        .get_or_init(|| {
            let (tx, rx) = crossbeam_channel::bounded::<Job>(32);
            std::thread::Builder::new()
                .name("aurora-script-history".into())
                .spawn(move || {
                    for job in rx {
                        job();
                    }
                })
                .ok()?;
            Some(tx)
        })
        .as_ref()?;
    let ctx = ctx.clone();
    let (tx, rx) = crossbeam_channel::bounded(1);
    worker
        .try_send(Box::new(move || {
            let _ = tx.send(task());
            ctx.request_repaint();
        }))
        .ok()?;
    Some(rx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_identity_follows_the_item_across_prims_and_grids() {
        let account = PathBuf::from("account/script-history");
        let scope = Scope {
            account,
            agent: Uuid::new_v4(),
            grid: "one".into(),
            demo: true,
        };
        let item = Uuid::from_u128(1);
        let a = ScriptTarget { item, object: Uuid::nil() };
        let b = ScriptTarget {
            item,
            object: Uuid::from_u128(2),
        };
        // The same script item in another prim (an attachment taken off
        // and worn again gets a new prim id) keeps its history.
        assert_eq!(scope.identity(a), scope.identity(b));
        let other_item = ScriptTarget {
            item: Uuid::from_u128(3),
            object: Uuid::nil(),
        };
        assert_ne!(scope.identity(a), scope.identity(other_item));
        let other = Scope {
            grid: "two".into(),
            ..scope.clone()
        };
        assert_ne!(scope.identity(a), other.identity(a));
    }

    #[test]
    fn concurrent_writers_keep_both_saves() {
        let scope = Scope::new(Uuid::new_v4(), "demo".into(), true);
        let target = ScriptTarget {
            item: Uuid::new_v4(),
            object: Uuid::nil(),
        };
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|threads| {
            for text in ["one", "two"] {
                let scope = &scope;
                let barrier = &barrier;
                threads.spawn(move || {
                    // Each writer opened a different text, as two
                    // viewers of external changes would: the first
                    // writer's opened text is kept as its save's
                    // predecessor, the second's differs from the
                    // newest revision too, so both are kept.
                    let opened = Revision::new(Uuid::new_v4(), format!("opened by {text}"), CompileTarget::Mono, Outcome::Opened);
                    let saved = Revision::new(Uuid::new_v4(), text.into(), CompileTarget::Mono, Outcome::Compiled);
                    barrier.wait();
                    append(scope, target, Some(opened), Some(0), saved, 50).unwrap();
                });
            }
        });
        let list = list(&scope, target).unwrap();
        assert_eq!(list.revisions.len(), 4);
        for expected in ["one", "two", "opened by one", "opened by two"] {
            assert!(list.revisions.iter().any(|revision| revision.source == expected));
        }
        clear_grid(&scope, "test").unwrap();
    }

    #[test]
    fn sealed_revisions_preserve_opened_text_then_prune_and_deduplicate() {
        let temp = std::env::temp_dir().join(format!("aurora-history-test-{}", Uuid::new_v4()));
        fs::create_dir(&temp).unwrap();
        let scope = Scope {
            account: temp.clone(),
            agent: Uuid::new_v4(),
            grid: "demo".into(),
            demo: true,
        };
        let target = ScriptTarget {
            item: Uuid::new_v4(),
            object: Uuid::nil(),
        };
        let key = vault_key(&scope, true).unwrap();
        let revision = |source: &str, outcome| Revision::new(Uuid::new_v4(), source.into(), CompileTarget::Mono, outcome);
        let opened = revision("previous saved source", Outcome::Opened);
        let saved = revision("new source", Outcome::Compiled);
        append_with_key(&scope, target, Some(opened.clone()), Some(0), saved.clone(), 2, &key).unwrap();
        assert_eq!(list(&scope, target).unwrap().revisions, [saved.clone(), opened.clone()]);
        append_with_key(&scope, target, Some(opened.clone()), Some(0), saved.clone(), 2, &key).unwrap();
        assert_eq!(list(&scope, target).unwrap().revisions.len(), 2);
        let failed = revision("saved with a compile error", Outcome::CompileFailed);
        append_with_key(&scope, target, Some(opened.clone()), Some(0), failed.clone(), 2, &key).unwrap();
        // The opened text differs from the newest revision ("new
        // source"), so it is kept between them as well.
        assert_eq!(list(&scope, target).unwrap().revisions, [failed, opened.clone()]);
        // The script changed elsewhere since the newest revision: the
        // text opened here differs from it, so it is kept too (between
        // the newest revision and this save), not only for an empty
        // history.
        let changed_elsewhere = revision("changed elsewhere", Outcome::Opened);
        let saved_again = revision("another save", Outcome::Compiled);
        append_with_key(
            &scope,
            target,
            Some(changed_elsewhere.clone()),
            Some(0),
            saved_again.clone(),
            2,
            &key,
        )
        .unwrap();
        assert_eq!(list(&scope, target).unwrap().revisions, [saved_again, changed_elsewhere]);
        let stored = generation(&scope).unwrap();
        assert!(stored > 0);
        assert_eq!(list(&scope, target).unwrap().generation, stored);
        let files = snapshots(&scope.folder(), None).unwrap();
        let bytes = fs::read(&files[0].path).unwrap();
        assert!(aurora_assets::sealed::is_sealed(&bytes));
        assert!(decode(&key, Uuid::nil(), &files[0]).is_err());
        assert!(!clear_incomplete(&scope));
        note_clear_incomplete(&scope, "test").unwrap();
        assert!(clear_incomplete(&scope));
        remove_clear_marker(&scope, "other").unwrap();
        assert!(clear_incomplete(&scope), "another clear's marker survives");
        remove_clear_marker(&scope, "test").unwrap();
        assert!(!clear_incomplete(&scope));
        clear_grid(&scope, "test").unwrap();
        assert!(list(&scope, target).unwrap().revisions.is_empty());
        assert!(generation(&scope).unwrap() > stored);
        fs::remove_file(temp.join("demo").join(GENERATION)).unwrap();
        fs::remove_file(temp.join("demo").join(CLEARED)).unwrap();
        fs::remove_file(temp.join("history.lock")).unwrap();
        fs::remove_file(temp.join("clear-marker.lock")).unwrap();
        fs::remove_dir(temp.join("demo")).unwrap();
        fs::remove_dir(temp).unwrap();
    }

    #[test]
    fn a_new_key_keeps_the_old_keys_files() {
        // A just-created key (another desktop's wallet has no entry)
        // must not delete what an older key sealed: the files are
        // named from their key, and read again if that key returns.
        let temp = std::env::temp_dir().join(format!("aurora-history-test-{}", Uuid::new_v4()));
        fs::create_dir(&temp).unwrap();
        let scope = Scope {
            account: temp.clone(),
            agent: Uuid::new_v4(),
            grid: "demo".into(),
            demo: true,
        };
        let target = ScriptTarget {
            item: Uuid::new_v4(),
            object: Uuid::nil(),
        };
        let key1 = Key::random().expect("first key");
        let key2 = Key::random().expect("second key");
        let first = Revision::new(Uuid::new_v4(), "first".into(), CompileTarget::Mono, Outcome::Compiled);
        let second = Revision::new(Uuid::new_v4(), "second".into(), CompileTarget::Mono, Outcome::Compiled);
        append_with_key(&scope, target, None, None, first.clone(), 50, &key1).unwrap();
        append_with_key(&scope, target, None, None, second.clone(), 50, &key2).unwrap();
        let files = snapshots(&scope.folder(), None).unwrap();
        assert_eq!(files.len(), 2, "both keys' files remain on disk");
        let identity = scope.identity(target);
        let read = |key: &Key| {
            files
                .iter()
                .find_map(|file| decode(key, identity, file).ok())
                .map(|revision| revision.source.as_str().to_owned())
        };
        assert_eq!(read(&key1).as_deref(), Some("first"), "the old key's revision reads again");
        assert_eq!(read(&key2).as_deref(), Some("second"));
        fs::remove_dir_all(&temp).unwrap();
    }
}
