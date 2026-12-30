// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterpreference.cpp, newview/lllogininstance.cpp,
//   newview/lllogininstance.h, newview/llsecapi.cpp, newview/llsecapi.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Remembered login password, like Firestorm's "Remember password": only the
//! `$1$` + md5 form the login sends is kept (never the password itself), in
//! the system credential store (Windows Credential Manager, the macOS
//! keychain, the Secret Service on Linux, each protected by the user's
//! session) instead of the Legacy Viewer's bin_conf.dat file. With no store
//! at hand nothing is kept: there is no fallback file.
//!
//! The login screen never calls the store itself: a locked Secret Service
//! collection (Linux) opens the desktop's unlock dialog, and the read waits
//! for its answer with no time limit. The reads, writes and removals of the
//! login therefore run in order on one thread of their own (`Worker`), and
//! the app collects their results each frame (`poll`). Aurora's own: the
//! Second Life viewer, Firestorm and Alchemy read bin_conf.dat, which has no
//! lock to wait for.

const SERVICE: &str = "Aurora Viewer";
const MFA_SERVICE: &str = "Aurora Viewer MFA";
const MFA_LIFETIME: u64 = 30 * 24 * 60 * 60;

/// Firestorm LLLoginInstance::saveMFAHash: separate protected map per user/grid.
/// The authorization is not an OTP and never belongs in the settings JSON.
#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MfaAuthorization {
    pub hash: String,
    expires_at: u64,
}

/// Never the hash itself: a debug print must not carry it into a log.
impl std::fmt::Debug for MfaAuthorization {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MfaAuthorization")
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

impl MfaAuthorization {
    pub fn renewed(hash: String, previous: Option<&Self>, now: u64) -> Self {
        Self {
            hash,
            // Reusing an authorization must not renew its 30-day lifetime.
            expires_at: previous.map_or_else(|| now.saturating_add(MFA_LIFETIME), |old| old.expires_at),
        }
    }

    pub fn valid_at(&self, now: u64) -> bool {
        !self.hash.is_empty() && self.hash.len() <= 16 * 1024 && now < self.expires_at && self.expires_at - now <= MFA_LIFETIME
    }
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

/// Credential name: the grid and the user name (case-insensitive).
fn account(grid: &str, username: &str) -> String {
    format!("{}|{}", grid.trim(), username.trim().to_lowercase())
}

/// The credential store's entries of one saved login, as (service, account):
/// its password hash and its second-factor authorization. The removal from
/// this computer (`uninstall.rs`) deletes them without reading them.
pub fn store_entries(grid: &str, username: &str) -> [(&'static str, String); 2] {
    let account = account(grid, username);
    [(SERVICE, account.clone()), (MFA_SERVICE, account)]
}

/// Whether this run leaves what the user keeps in the store alone: the
/// isolated update tests, and the demo, whose made-up logins may carry a
/// real user name (never saved over, removed or shown).
fn out_of_reach() -> bool {
    static DEMO: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        let demo = std::env::var_os("AURORA_DEMO").is_some();
        if demo {
            log::info!("credential store: the saved logins, the proxy's credentials and GitHub's authorization are not used in the demo");
        }
        demo
    });
    *DEMO || aurora_updater::test_environment().is_some()
}

/// The running viewer's one way to an entry that holds something of the
/// user's (a login, the proxy's, GitHub's authorization): none when it is
/// out of reach. (The cache's key and the removal from this computer have
/// their own: `cache_key.rs`, `uninstall/system.rs`.)
pub(crate) fn open_entry(service: &str, account: &str) -> keyring::Result<Option<keyring::Entry>> {
    if out_of_reach() {
        return Ok(None);
    }
    #[cfg(test)]
    if let Some(opened) = tests::OPENED.get() {
        // the test of this function: noted, and the store not touched
        opened.lock().expect("the list of entries").push(service.to_owned());
        return Ok(None);
    }
    keyring::Entry::new(service, account).map(Some)
}

fn service_entry(service: &str, grid: &str, username: &str) -> Option<keyring::Entry> {
    service_entry_or_refused(service, grid, username).ok().flatten()
}

/// The entry, none when nothing may be kept (`open_entry`, no user name), or
/// `Err` when the store cannot be reached (on Linux, a Secret Service that
/// does not start): a read then says the store refused, not that nothing
/// is kept.
fn service_entry_or_refused(service: &str, grid: &str, username: &str) -> Result<Option<keyring::Entry>, ()> {
    if username.trim().is_empty() {
        return Ok(None);
    }
    open_entry(service, &account(grid, username)).map_err(|e| log::warn!("credential store unavailable: {e}"))
}

/// Keeps this account's authorization, on the worker: its answer comes
/// back from `poll` as `Done::Written` with the returned id (none when
/// there is nothing valid to keep).
pub fn store_mfa(grid: &str, username: &str, authorization: &MfaAuthorization) -> Option<u64> {
    save_mfa_at(&SystemStore, (grid, username), authorization, now())
}

pub fn forget_mfa(grid: &str, username: &str) {
    SystemStore.remove(grid, username);
}

/// A one-use choice removes only this account's authorization after success.
pub fn complete_mfa(
    grid: &str,
    username: &str,
    remember: bool,
    hash: Option<&str>,
    previous: Option<&MfaAuthorization>,
) -> Option<MfaAuthorization> {
    complete_mfa_at(&SystemStore, (grid, username), remember, hash, previous, now())
}

trait MfaStore {
    #[cfg(test)]
    fn read(&self, grid: &str, username: &str) -> Option<String>;
    /// The id of the write, when the store answers one (`Done::Written`).
    fn write(&self, grid: &str, username: &str, value: &str) -> Option<u64>;
    fn remove(&self, grid: &str, username: &str);
}

struct SystemStore;

/// The system store, seen from the app: its writes and removals are queued
/// for the worker (a locked store would hold the frame); the app's reads go
/// through `request_read`.
impl MfaStore for SystemStore {
    #[cfg(test)]
    fn read(&self, grid: &str, username: &str) -> Option<String> {
        match KeyringBackend.get(MFA_SERVICE, grid, username) {
            Read::Found(value) => Some(value),
            Read::Missing | Read::Refused => None,
        }
    }

    fn write(&self, grid: &str, username: &str, value: &str) -> Option<u64> {
        let id = next_id();
        queue(Job::Write {
            id,
            service: MFA_SERVICE,
            grid: grid.to_owned(),
            username: username.to_owned(),
            value: value.to_owned(),
            asked: stamp(),
        });
        Some(id)
    }

    fn remove(&self, grid: &str, username: &str) {
        queue(Job::Remove {
            id: next_id(),
            service: MFA_SERVICE,
            grid: grid.to_owned(),
            username: username.to_owned(),
            asked: stamp(),
            replayed: false,
        });
    }
}

/// A kept authorization, when it is one and still valid.
fn parse_mfa(value: &str, now: u64) -> Option<MfaAuthorization> {
    if value.len() > 32 * 1024 {
        return None;
    }
    let authorization = serde_json::from_str::<MfaAuthorization>(value).ok()?;
    authorization.valid_at(now).then_some(authorization)
}

#[cfg(test)]
fn load_mfa_at(store: &impl MfaStore, (grid, username): (&str, &str), now: u64) -> Option<MfaAuthorization> {
    parse_mfa(&store.read(grid, username)?, now)
}

fn save_mfa_at(store: &impl MfaStore, (grid, username): (&str, &str), authorization: &MfaAuthorization, now: u64) -> Option<u64> {
    if authorization.valid_at(now)
        && let Ok(value) = serde_json::to_string(authorization)
    {
        return store.write(grid, username, &value);
    }
    None
}

fn complete_mfa_at(
    store: &impl MfaStore,
    user: (&str, &str),
    remember: bool,
    hash: Option<&str>,
    previous: Option<&MfaAuthorization>,
    now: u64,
) -> Option<MfaAuthorization> {
    if !remember {
        store.remove(user.0, user.1);
        return None;
    }
    let Some(hash) = hash.filter(|hash| !hash.is_empty()) else {
        return previous.filter(|authorization| authorization.valid_at(now)).cloned();
    };
    let authorization = MfaAuthorization::renewed(hash.to_owned(), previous, now);
    save_mfa_at(store, user, &authorization, now);
    authorization.valid_at(now).then_some(authorization)
}

/// A login hash looks like `$1$` + 32 hex digits.
fn is_hash(s: &str) -> bool {
    s.len() == 35 && s.starts_with("$1$") && s[3..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// Keep `hash` for this user on this grid, on the worker: its answer comes
/// back from `poll` as `Done::Stored` with the returned id (false when it was
/// not kept: Linux without a running Secret Service, a refused write, a
/// locked store whose unlock was dismissed).
pub fn store(grid: &str, username: &str, hash: &str) -> u64 {
    let id = next_id();
    queue(Job::Store {
        id,
        grid: grid.to_owned(),
        username: username.to_owned(),
        hash: hash.to_owned(),
        asked: stamp(),
    });
    id
}

/// Removes the remembered hash, on the worker.
pub fn forget(grid: &str, username: &str) {
    queue(Job::Remove {
        id: next_id(),
        service: SERVICE,
        grid: grid.to_owned(),
        username: username.to_owned(),
        asked: stamp(),
        replayed: false,
    });
}

/// What one read of the store gave.
#[derive(Clone, PartialEq, Eq)]
pub enum Read<T> {
    Found(T),
    /// Nothing kept for this account (or something that is not ours).
    Missing,
    /// The store did not answer: a locked collection whose unlock was
    /// dismissed, a refused access, no store running.
    Refused,
}

/// Never the value: what the store gave is a secret.
impl<T> std::fmt::Debug for Read<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Read::Found(_) => "Found(..)",
            Read::Missing => "Missing",
            Read::Refused => "Refused",
        })
    }
}

impl<T> Read<T> {
    fn map<U>(self, f: impl FnOnce(T) -> Option<U>) -> Read<U> {
        match self {
            Read::Found(value) => f(value).map_or(Read::Missing, Read::Found),
            Read::Missing => Read::Missing,
            Read::Refused => Read::Refused,
        }
    }
}

/// The reads of one login screen account, as `request_read` asked for them.
pub struct LoginRead {
    pub id: u64,
    /// The remembered hash, when it was asked for.
    pub password: Option<Read<String>>,
    /// The second-factor authorization, when it was asked for and the store
    /// did not refuse the password just before (`None` then: a dismissed
    /// unlock dialog is not followed by a second one).
    pub mfa: Option<Read<MfaAuthorization>>,
}

impl LoginRead {
    /// The answer for the log: found, missing, refused or not asked, for
    /// each part; never the value, the account or the grid.
    pub fn describe(&self) -> String {
        fn part<T>(read: Option<&Read<T>>) -> &'static str {
            match read {
                Some(Read::Found(_)) => "found",
                Some(Read::Missing) => "none kept",
                Some(Read::Refused) => "refused",
                None => "not asked",
            }
        }
        format!(
            "answered: password {}, 2FA authorization {}",
            part(self.password.as_ref()),
            part(self.mfa.as_ref())
        )
    }
}

/// A result of the worker, collected by the app each frame.
pub enum Done {
    Read(LoginRead),
    Stored {
        id: u64,
        kept: bool,
    },
    /// A removal that is done (`removed`), or that the store refused and
    /// that stays pending for the exit (`finish_for_exit`).
    Removed {
        id: u64,
        removed: bool,
    },
    /// The second-factor authorization write `id` (`store_mfa`) settled:
    /// the store took it, or a newer save or removal of the entry replaced
    /// it (`settled`); or nothing was written (a refused write, a file that
    /// could not list it, no thread to run it).
    Written {
        id: u64,
        settled: bool,
    },
}

/// Reads the remembered hash (when `password`) and the second-factor
/// authorization (when `mfa`) of this account, on the worker; the answer
/// comes back from `poll` as `Done::Read` with the returned id. A newer
/// request supersedes the ones still waiting: only the last runs.
pub fn request_read(grid: &str, username: &str, password: bool, mfa: bool, fresh: bool) -> u64 {
    let id = next_id();
    queue(Job::Read {
        id,
        grid: grid.to_owned(),
        username: username.to_owned(),
        password,
        mfa,
        fresh,
    });
    id
}

/// The worker's results since the last call.
pub fn poll() -> Vec<Done> {
    WORKER.get().map(|worker| worker.done.try_iter().collect()).unwrap_or_default()
}

/// Waits (at most `limit`, counted from the first call: the exit calls it
/// twice) for the queued writes and removals before the process ends, so
/// that a password the user asked to forget is not left in the store. A
/// store waiting on its unlock dialog is not waited for. The removals not
/// started by then go to the file for the next start within the same
/// limit (its last quarter is kept for that): the file's lock, which
/// another viewer may hold, is waited for no longer.
pub fn finish_for_exit(limit: std::time::Duration) -> bool {
    static END: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let Some(worker) = WORKER.get() else {
        return true;
    };
    let end = *END.get_or_init(|| std::time::Instant::now() + limit);
    let wait_end = end.checked_sub(limit / 4).unwrap_or(end);
    let mut done = true;
    while worker.queued.load(std::sync::atomic::Ordering::Acquire) > 0 {
        if std::time::Instant::now() >= wait_end {
            log::warn!("credential store still busy at exit");
            done = false;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // past this point the app takes a save still unanswered as not kept:
    // none begins any more (`begin_save`), and those still waiting leave the
    // file (`save_unsaved`, under the file's lock, as their listing is)
    EXITING.store(true, std::sync::atomic::Ordering::Release);
    if !done || pending().iter().any(|pending| !pending.saved) || !saving().is_empty() || !withdrawals().is_empty() {
        // on a thread of its own: a disk that does not answer keeps the
        // exit no longer than its limit
        let (sent, written) = crossbeam_channel::bounded(1);
        let path = journal_path();
        let spawned = std::thread::Builder::new().name("credential-exit".into()).spawn(move || {
            let _ = sent.send(save_unsaved(&path, end));
        });
        let saved = match spawned {
            Ok(_) => written
                .recv_timeout(end.saturating_duration_since(std::time::Instant::now()))
                .unwrap_or_else(|_| {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "the file was still being written",
                    ))
                }),
            // no synchronous write in its place: it could hold the exit
            Err(err) => Err(err),
        };
        if let Err(err) = saved {
            log::warn!("credential removals not kept for the next start: {err}");
        }
    }
    done
}

/// The removals not started yet go to the file, read under its lock,
/// which the worker holds while it settles a removal: one done meanwhile
/// is not written back.
/// The saves still waiting on the store are withdrawn from the file's
/// list too, with the withdrawals an earlier change could not publish
/// (`withdrawals`): the app takes them as not kept (`saving_ended`). A
/// change that fails is tried again until `end`. The file's lock alone is
/// taken, never the store's order lock, which another viewer holds as long
/// as its store waits: the exit keeps its time limit. A save of another
/// viewer that this exit's newer removal follows is answered as not kept
/// when it is recorded (`record_kept`).
///
/// The withdrawals are written first, alone: they only make the file
/// smaller, so removals too many for it (`JOURNAL_LIMIT`) do not keep them
/// out. Then the removals, in the order asked, as many as the file holds
/// (`merge_fitting`); the others are said not kept, in the log.
fn save_unsaved(path: &std::path::Path, end: std::time::Instant) -> std::io::Result<()> {
    retried_until(end, || {
        change_journal(path, Some(end), |_| {
            // under the file's lock, as their listing is (`begin_save`)
            let given_up: Vec<u64> = saving().drain(..).map(|(_, op)| op).collect();
            withdrawals().extend(given_up.into_iter().map(|op| (path.to_owned(), op)));
        })
    })?;
    let (mut written, mut left) = (Vec::new(), 0);
    retried_until(end, || {
        change_journal(path, Some(end), |journal| {
            let unsaved = pending()
                .iter()
                .filter(|pending| !pending.saved)
                .map(|pending| {
                    let mut removal = pending.removal.clone();
                    removal.asked = rebased(removal.asked);
                    (pending.id, removal)
                })
                .collect::<Vec<_>>();
            (written, left) = merge_fitting(journal, unsaved, end);
        })
    })?;
    mark_saved(&written);
    if left > 0 {
        log::warn!("credential removals: {left} not kept for the next start, the file is full or the exit out of time");
    }
    Ok(())
}

/// The `removals` (with their job ids) merged into `journal` in order, each
/// only while the file still holds it (`JOURNAL_LIMIT`, after `prune`),
/// and while `end` leaves time to write them: the ids merged, and how many
/// were left out. Those the file's records cancel are decided first,
/// against the file as read: pruning a record to make room for one never
/// lets a later one through.
fn merge_fitting(journal: &mut Journal, removals: Vec<(u64, Removal)>, end: std::time::Instant) -> (Vec<u64>, usize) {
    let (mut merged, mut left) = (Vec::new(), 0);
    let (cancelled, removals): (Vec<_>, Vec<_>) = removals.into_iter().partition(|(_, removal)| journal.cancels(removal));
    // a later save cancels them: done, as `merge` would have it
    merged.extend(cancelled.into_iter().map(|(id, _)| id));
    for (id, removal) in removals {
        if std::time::Instant::now() + std::time::Duration::from_millis(100) >= end {
            left += 1;
            continue;
        }
        let mut trial = journal.clone();
        trial.merge(removal);
        trial.prune();
        let fits = serde_json::to_vec(&trial).is_ok_and(|bytes| bytes.len() as u64 <= JOURNAL_LIMIT);
        if fits {
            *journal = trial;
            merged.push(id);
        } else {
            left += 1;
        }
    }
    (merged, left)
}

/// `change` tried again every 50 ms until `end`, unless the file is too
/// full for it: that does not pass by waiting.
fn retried_until(end: std::time::Instant, mut change: impl FnMut() -> std::io::Result<()>) -> std::io::Result<()> {
    loop {
        match change() {
            Ok(()) => return Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::FileTooLarge => return Err(err),
            Err(err) if std::time::Instant::now() + std::time::Duration::from_millis(50) >= end => return Err(err),
            Err(err) => {
                log::info!("credential removals file not written at exit, tried again: {err}");
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }
}

/// The removals and saves of the store that outlive a session, in one file
/// that every viewer of this computer changes under the same OS lock
/// (`change_journal`). Entries' names and times only, never a secret.
///
/// A removal the store did not do (a store waiting on its unlock dialog,
/// or one that refused it) is written there by the worker as soon as the
/// store refuses it, or at the exit while it still waits; the next start
/// queues it again (`Job::Resume`), and it stays until the store has done
/// it. A save is listed there before the store is asked, and recorded once
/// the store kept it, with the time it was asked: a removal asked before
/// it no longer applies, in this viewer or another one (it would delete
/// what the user chose to keep after), and is dropped at the exit, at the
/// next start and when its turn comes; while the save is only listed (its
/// record could not be written), such a removal waits. A save the file
/// cannot list is not written.
const REMOVALS_FILE: &str = "credential_removals.json";

/// Larger, the file is not read (and is replaced whole by the next change).
const JOURNAL_LIMIT: u64 = 256 * 1024;

fn journal_path() -> std::path::PathBuf {
    crate::settings::config_dir().join(REMOVALS_FILE)
}

/// The last time given to a request (`stamp`).
static CLOCK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// The first time given to a request of this session.
static FIRST: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
/// The newest time the file named at the first start of the login screen
/// (`resume`), when it is later than the computer's clock then (the clock
/// was set back since it was written): this session's requests come after
/// everything it records. 0 otherwise: the times stay as asked, and a
/// file another viewer wrote meanwhile cannot move them.
static FLOOR: std::sync::OnceLock<u64> = std::sync::OnceLock::new();

/// The time of a request (Unix ms), later than any earlier one of this
/// process: two requests of the same millisecond stay in their order.
fn stamp() -> u64 {
    let now = now_ms();
    let mut last = CLOCK.load(std::sync::atomic::Ordering::Acquire);
    loop {
        let next = now.max(last.saturating_add(1));
        match CLOCK.compare_exchange_weak(
            last,
            next,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
        ) {
            Ok(_) => {
                FIRST.get_or_init(|| next);
                return next;
            }
            Err(seen) => last = seen,
        }
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| u64::try_from(time.as_millis()).unwrap_or(u64::MAX))
}

/// The floor of this session's times, from the file's newest time and the
/// clock when it is read: none unless the file is ahead of the clock by
/// more than `SET_BACK` (another viewer's time of the same moment, a few
/// requests in one millisecond, are not a clock set back).
fn floor_of(latest: u64, now: u64) -> u64 {
    if latest > now.saturating_add(SET_BACK) { latest } else { 0 }
}

/// How far ahead of the clock the file must be to tell a clock set back.
const SET_BACK: u64 = 10_000;

/// A request of this session, as the file sees it: every time of the
/// session moved by the same amount, after the file's newest one at the
/// start, when the clock was set back since (their order is kept).
fn rebased(asked: u64) -> u64 {
    shifted(asked, FLOOR.get().copied().unwrap_or(0), FIRST.get().copied().unwrap_or(asked))
}

fn shifted(asked: u64, floor: u64, first: u64) -> u64 {
    if floor < first {
        asked
    } else {
        asked.saturating_add(floor - first + 1)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Removal {
    service: String,
    grid: String,
    username: String,
    /// When it was asked (`stamp`); 0 in a file of the first version, which
    /// had no times: any save the file records is then newer.
    #[serde(default)]
    asked: u64,
}

impl Removal {
    fn is_for(&self, service: &str, written: &str) -> bool {
        self.service == service && account(&self.grid, &self.username) == written
    }

    fn entry(&self) -> (String, String) {
        (self.service.clone(), account(&self.grid, &self.username))
    }
}

/// The latest save or removal the store did of an entry, by any viewer:
/// an older request of the other kind no longer applies.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Last {
    service: String,
    account: String,
    /// When it was asked (`stamp`).
    at: u64,
    /// A removal, not a save.
    #[serde(default)]
    removed: bool,
}

/// What makes a save come too late (`Journal::newer_than`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Newer {
    /// A save recorded: the store took it.
    Save,
    Removal,
    /// A save listed only (`Journal::saving`): the store may hold it or
    /// not, its viewer may have ended before writing it.
    Listed,
}

/// How long the file keeps the record of a save or a removal: a request
/// of a viewer still running that long ago could still come after it.
const RETENTION: u64 = 30 * 24 * 60 * 60 * 1000;

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Journal {
    #[serde(default)]
    removals: Vec<Removal>,
    #[serde(default)]
    last: Vec<Last>,
    /// The saves the store may have kept without their end in the file: each
    /// is listed before the store is asked (`Journal::begin_save`), and
    /// leaves once the save is recorded (`kept`) or the store refused it
    /// (`withdraw_save`). While one is listed, a removal of its entry asked
    /// before it is neither done nor dropped (`held`): a record that could
    /// not be written after the store took the save never lets an older
    /// removal delete it. Never pruned: they are few, one per save whose end
    /// went unrecorded, and a later save or removal of the entry ends them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    saving: Vec<Listing>,
}

/// A save listed in the file before the store is asked (`Journal::saving`).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Listing {
    service: String,
    account: String,
    /// When it was asked (`stamp`): its order against the other requests.
    at: u64,
    /// The listing's own id, random, so that unique across the viewers:
    /// two of them may ask a save of the same entry in the same
    /// millisecond, and the one withdrawn must not take the other's out.
    #[serde(default)]
    op: u64,
}

impl Journal {
    fn last_of(&self, service: &str, written: &str) -> Option<&Last> {
        self.last.iter().find(|last| last.service == service && last.account == written)
    }

    /// A save of the removal's entry was asked after it, or at the same
    /// time in another viewer (requests of one viewer never share a time,
    /// `stamp`): the save wins a tie.
    fn cancels(&self, removal: &Removal) -> bool {
        let (service, written) = removal.entry();
        self.last_of(&service, &written)
            .is_some_and(|last| !last.removed && last.at >= removal.asked)
    }

    /// A save of the removal's entry asked after it (or at its time) may
    /// have been kept, its end unrecorded (`saving`): the removal waits,
    /// still listed, neither done nor dropped.
    fn held(&self, removal: &Removal) -> bool {
        let (service, written) = removal.entry();
        self.saving
            .iter()
            .any(|saving| saving.service == service && saving.account == written && saving.at >= removal.asked)
    }

    /// The save of `written` asked at `at`, listed as `op`, is about to
    /// reach the store.
    fn begin_save(&mut self, service: &str, written: &str, at: u64, op: u64) {
        self.saving.push(Listing {
            service: service.to_owned(),
            account: written.to_owned(),
            at,
            op,
        });
    }

    /// The saves listed as `ops` were not kept (refused, or given up by
    /// the exit): they no longer hold any removal.
    fn withdraw_saves(&mut self, ops: &[u64]) {
        self.saving.retain(|saving| !ops.contains(&saving.op));
    }

    /// The saves of the entry asked at `at` or before are settled: by a save
    /// recorded, or by a removal done after them.
    fn settle_saves(&mut self, service: &str, written: &str, at: u64) {
        self.saving
            .retain(|saving| !(saving.service == service && saving.account == written && saving.at <= at));
    }

    /// A save or a removal of the entry asked after the save `at`: the
    /// save is not written (it would bring back what the user forgot
    /// after, or put an older password over a newer one). A removal still
    /// listed counts as much as a done one: the next start would do it,
    /// and it may be done already with its end not recorded; so does a
    /// save still listed (`saving`): the store may keep it, its record
    /// unwritten.
    fn newer_than(&self, service: &str, written: &str, at: u64) -> Option<Newer> {
        if self
            .removals
            .iter()
            .any(|removal| removal.is_for(service, written) && removal.asked > at && !self.cancels(removal))
        {
            return Some(Newer::Removal);
        }
        let recorded = self
            .last_of(service, written)
            .filter(|last| last.at > at)
            .map(|last| (last.at, if last.removed { Newer::Removal } else { Newer::Save }));
        let listed = self
            .saving
            .iter()
            .filter(|saving| saving.service == service && saving.account == written && saving.at > at)
            .map(|saving| (saving.at, Newer::Listed));
        recorded
            .into_iter()
            .chain(listed)
            .max_by_key(|(when, _)| *when)
            .map(|(_, newer)| newer)
    }

    /// The records of saves and removals asked more than `RETENTION` before
    /// the newest one leave: no request that old is still on its way. Then,
    /// while the file would be too large to be read back, the oldest
    /// records leave too; the removals to do and the saves still listed
    /// (`saving`) always stay, and a change they leave too large is not
    /// written (`change_journal`).
    fn prune(&mut self) {
        // a removal goes before the record that cancels it can
        let cancelled: Vec<bool> = self.removals.iter().map(|removal| self.cancels(removal)).collect();
        let mut cancelled = cancelled.into_iter();
        self.removals.retain(|_| !cancelled.next().unwrap_or(false));
        let oldest = self.latest().saturating_sub(RETENTION);
        self.last.retain(|last| last.at >= oldest);
        while !self.last.is_empty() && serde_json::to_vec(self).map_or(0, |bytes| bytes.len() as u64) > JOURNAL_LIMIT {
            self.last.sort_by_key(|last| std::cmp::Reverse(last.at));
            let keep = self.last.len() - self.last.len().div_ceil(10);
            self.last.truncate(keep);
        }
    }

    /// The newest time the file names, the floor of this session's
    /// requests (`stamp`).
    fn latest(&self) -> u64 {
        let removals = self.removals.iter().map(|removal| removal.asked);
        let records = self
            .last
            .iter()
            .map(|last| last.at)
            .chain(self.saving.iter().map(|saving| saving.at));
        removals.chain(records).max().unwrap_or(0)
    }

    /// A removal not done, unless a later save cancels it: one per entry,
    /// the latest asked (a save between two removals cancels the first
    /// only, and the entry goes all the same).
    fn merge(&mut self, removal: Removal) {
        if self.cancels(&removal) {
            return;
        }
        let (service, written) = removal.entry();
        match self.removals.iter_mut().find(|saved| saved.is_for(&service, &written)) {
            Some(saved) => saved.asked = saved.asked.max(removal.asked),
            None => self.removals.push(removal),
        }
    }

    /// The removals of the entry asked at `asked` or before leave the list.
    fn drop_removals(&mut self, service: &str, written: &str, asked: u64) {
        self.removals
            .retain(|removal| removal.asked > asked || !removal.is_for(service, written));
    }

    fn record(&mut self, service: &str, written: &str, at: u64, removed: bool) {
        match self.last.iter_mut().find(|last| last.service == service && last.account == written) {
            Some(last) if last.at > at => {}
            Some(last) => (last.at, last.removed) = (at, removed),
            None => self.last.push(Last {
                service: service.to_owned(),
                account: written.to_owned(),
                at,
                removed,
            }),
        }
    }

    /// The store kept a save of `written` (its service and account) asked
    /// at `at`: the removals of the entry asked before it go, and one asked
    /// at the same time in another viewer (the save wins a tie, `cancels`).
    fn kept(&mut self, service: &str, written: &str, at: u64) {
        self.drop_removals(service, written, at);
        self.record(service, written, at, false);
        self.settle_saves(service, written, at);
    }

    /// `kept`, from the worker once the store took the save listed with
    /// `begin_save`: when the file is too full to keep its record
    /// (`prune` drops the oldest records first), the save stays listed,
    /// so that an older removal still never deletes it.
    fn kept_listed(&mut self, service: &str, written: &str, at: u64, op: u64) {
        self.kept(service, written, at);
        self.prune();
        if self.last_of(service, written).is_none_or(|last| last.at < at) {
            self.begin_save(service, written, at, op);
        }
    }

    /// The store did the removal `done`: it leaves, with the older ones of
    /// its entry, and a save asked before it is no longer written.
    fn removed(&mut self, done: &Removal) {
        let (service, written) = done.entry();
        self.drop_removals(&service, &written, done.asked);
        self.record(&service, &written, done.asked, true);
        self.settle_saves(&service, &written, done.asked);
    }
}

/// A removal queued in this session and not done yet.
struct Pending {
    id: u64,
    removal: Removal,
    /// In the file already: refused once, or read from it at the start.
    saved: bool,
}

static REMOVALS: std::sync::Mutex<Vec<Pending>> = std::sync::Mutex::new(Vec::new());

fn pending() -> std::sync::MutexGuard<'static, Vec<Pending>> {
    REMOVALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A save on its way to the store, recorded in the file once kept.
struct Written {
    id: u64,
    service: &'static str,
    account: String,
    at: u64,
    /// Its listing in the file (`Listing::op`).
    op: u64,
}

impl Written {
    fn new(id: u64, service: &'static str, account: String, asked: u64) -> Self {
        Written {
            id,
            service,
            account,
            at: rebased(asked),
            op: uuid::Uuid::new_v4().as_u64_pair().0,
        }
    }
}

/// The saves listed in the file (`Journal::begin_save`) whose store write
/// has not answered yet, as (job id, listing): the exit withdraws those
/// still waiting (`save_unsaved`), since the app takes them as not kept.
static SAVING: std::sync::Mutex<Vec<(u64, u64)>> = std::sync::Mutex::new(Vec::new());

/// The listings of saves not kept (refused, or given up by the exit), with
/// their file, until a change of that file that takes them out is
/// published (`change_journal`): one that failed is tried again at every
/// later change, the exit's included.
static WITHDRAWALS: std::sync::Mutex<Vec<(std::path::PathBuf, u64)>> = std::sync::Mutex::new(Vec::new());

fn withdrawals() -> std::sync::MutexGuard<'static, Vec<(std::path::PathBuf, u64)>> {
    WITHDRAWALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The exit stopped waiting for the store (`finish_for_exit`): no save is
/// listed in the file any more, and none written.
static EXITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn saving() -> std::sync::MutexGuard<'static, Vec<(u64, u64)>> {
    SAVING.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The save `id` is no longer waiting: false when the exit withdrew it.
/// One the store did not take (`withdraw`: its file and listing) goes to
/// the withdrawal queue in the same step, under `SAVING`'s lock: the exit
/// finds it in one list or the other, never in neither.
fn saving_ended(id: u64, withdraw: Option<(&std::path::Path, u64)>) -> bool {
    let mut saving = saving();
    let before = saving.len();
    saving.retain(|(job, _)| *job != id);
    let ended = saving.len() < before;
    if ended && let Some((path, op)) = withdraw {
        withdrawals().push((path.to_owned(), op));
    }
    ended
}

/// How the file answered before a save reached the store (`begin_save`).
enum Begun {
    /// Listed in the file: the store may be asked.
    Listed,
    /// A newer save or removal of the entry is in the file: not written.
    Outdated(Newer),
    /// The file could not be read, or the save not listed in it: not
    /// written, its order against the other requests is unknown.
    Unlisted,
}

/// Looks for a newer save or removal of `written`'s entry and, when none
/// is, lists the save in the file, both under its lock: once the store
/// takes it, no removal asked before it is done, whether or not its end
/// is recorded (`Journal::held`). A save the file cannot hold is never
/// written.
fn begin_save(path: &std::path::Path, written: &Written) -> Begun {
    let (mut newer, mut read, mut closing) = (None, false, false);
    let listed = change_journal(path, None, |journal| {
        read = true;
        newer = journal.newer_than(written.service, &written.account, written.at);
        if newer.is_some() {
            return;
        }
        // the exit has given up the saves still waiting (`save_unsaved`):
        // one listed after it would stay listed
        if EXITING.load(std::sync::atomic::Ordering::Acquire) {
            closing = true;
            return;
        }
        journal.begin_save(written.service, &written.account, written.at, written.op);
        // under the file's lock, as the exit's withdrawal is
        saving().push((written.id, written.op));
    });
    match (newer, listed) {
        // decided from a readable file, even when its pruning was not written
        (Some(newer), _) => Begun::Outdated(newer),
        (None, Ok(())) if !closing => Begun::Listed,
        (None, Ok(())) => {
            log::info!("credential store: request {}: not written, the viewer is closing", written.id);
            Begun::Unlisted
        }
        (None, Err(err)) => {
            saving_ended(written.id, None);
            log::warn!(
                "{}: not written, the credential removals file {}: {err}",
                written.service,
                if read { "cannot list it" } else { "is unreadable" }
            );
            Begun::Unlisted
        }
    }
}

/// The store kept `written`, listed by `begin_save`: recorded in the file,
/// which drops the removals of its entry asked before it. True when the
/// save stands as kept: false when a newer removal of the entry was listed
/// meanwhile (another viewer's exit, `save_unsaved`, which does not take
/// the store's order lock: the save then answers as if that removal had
/// been listed before it, and the next start does the removal), or when
/// the file cannot be read to tell. When only the record cannot be
/// written, the save stays listed and holds the older removals: kept.
fn record_kept(path: &std::path::Path, written: &Written) -> bool {
    let mut newer_removal = false;
    let mut read = false;
    let recorded = change_journal(path, None, |journal| {
        read = true;
        newer_removal = journal.newer_than(written.service, &written.account, written.at) == Some(Newer::Removal);
        journal.kept_listed(written.service, &written.account, written.at, written.op);
    });
    if let Err(err) = &recorded {
        log::warn!(
            "{}: its record not written, the save stays listed in the credential removals file: {err}",
            written.service
        );
    }
    if newer_removal {
        log::info!(
            "{}: a newer removal of the entry was listed meanwhile: not kept, the next start removes it",
            written.service
        );
    }
    read && !newer_removal
}

/// The store did not keep `written`: its listing (its own, not another
/// viewer's of the same entry and time) leaves the file, and the older
/// removals of its entry apply again. Queued already (`saving_ended`): a
/// file that cannot be changed now takes it out at its next change, or the
/// exit's.
fn withdraw_save(path: &std::path::Path, written: &Written) {
    if let Err(err) = change_journal(path, None, |_| {}) {
        log::warn!(
            "{}: a save not kept stays listed in the credential removals file until its next change: {err}",
            written.service
        );
    }
}

/// The removals queued before the write `write` of `written` (its service
/// and account) leave `removals`; one asked after it (a later id) stays.
fn supersede(removals: &mut Vec<Pending>, write: u64, service: &str, written: &str) {
    removals.retain(|pending| pending.id > write || !pending.removal.is_for(service, written));
}

/// The removal `id` no longer waits, in this session.
fn forget_pending(id: u64) {
    pending().retain(|pending| pending.id != id);
}

fn mark_saved(ids: &[u64]) {
    for pending in pending().iter_mut().filter(|pending| ids.contains(&pending.id)) {
        pending.saved = true;
    }
}

/// Every viewer's writes and removals of the store's entries take this OS
/// lock, beside the file's own (which the exit takes alone): a removal
/// looks for a newer save and deletes, a save writes and is recorded, each
/// as one step that another viewer's cannot split. It is held while the
/// store waits on its unlock dialog: another viewer's write or removal
/// waits for it on its own worker, as it would for that store. None when
/// it cannot be taken: the order is then left to chance.
fn store_order(path: &std::path::Path) -> Option<std::fs::File> {
    let taken = (|| -> std::io::Result<std::fs::File> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_extension("store.lock"))?;
        lock.lock()?;
        Ok(lock)
    })();
    taken.map_err(|err| log::warn!("credential store order not kept: {err}")).ok()
}

/// Changes the file under the OS lock every viewer of this computer takes
/// for it (as `login_wait` and `login_accounts` do), and publishes it
/// whole (`atomic_file::write`): never half written, nor written over by
/// another viewer's change made in between. An emptied file is removed.
/// With a `deadline` (the exit), the lock is waited for until then only.
fn change_journal(path: &std::path::Path, deadline: Option<std::time::Instant>, update: impl FnOnce(&mut Journal)) -> std::io::Result<()> {
    let _lock = journal_lock(path, deadline)?;
    // a file that cannot be read is not written over with what it lacks
    let mut journal = read_journal(path)?;
    let before = journal.clone();
    // the withdrawals waiting, taken out before `update` decides anything,
    // and again after it (the exit's queues its own), then dropped from
    // the queue once the change is published
    let queued = || -> Vec<u64> { withdrawals().iter().filter(|(file, _)| file == path).map(|(_, op)| *op).collect() };
    journal.withdraw_saves(&queued());
    update(&mut journal);
    let withdrawn = queued();
    journal.withdraw_saves(&withdrawn);
    journal.prune();
    let published = publish_journal(path, &before, &journal);
    if published.is_ok() && !withdrawn.is_empty() {
        withdrawals().retain(|(file, op)| file != path || !withdrawn.contains(op));
    }
    published
}

/// Writes `journal`, read as `before`, at `path`: nothing when it did not
/// change, the file removed when it is empty.
fn publish_journal(path: &std::path::Path, before: &Journal, journal: &Journal) -> std::io::Result<()> {
    if journal == before {
        return Ok(());
    }
    if journal.removals.is_empty() && journal.last.is_empty() && journal.saving.is_empty() {
        return match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err),
        };
    }
    let bytes = serde_json::to_vec(journal).map_err(std::io::Error::other)?;
    // only removals and listed saves left, and too many to read back: the
    // file stays as it is (a save then is not written, `settle_with`)
    if bytes.len() as u64 > JOURNAL_LIMIT {
        return Err(std::io::Error::new(
            std::io::ErrorKind::FileTooLarge,
            "the credential removals would not fit in the file",
        ));
    }
    crate::atomic_file::write(path, &bytes)
}

/// The OS lock every viewer of this computer takes to read or change the
/// file, waited for until `deadline` only when there is one (the exit).
fn journal_lock(path: &std::path::Path, deadline: Option<std::time::Instant>) -> std::io::Result<std::fs::File> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))?;
    match deadline {
        None => lock.lock()?,
        Some(end) => loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < end => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(std::fs::TryLockError::WouldBlock) => {
                    return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "another viewer holds the file"));
                }
                Err(std::fs::TryLockError::Error(err)) => return Err(err),
            }
        },
    }
    Ok(lock)
}

/// The removals the earlier sessions could not finish, queued again (at
/// the login screen's first frame): the worker reads the file, before the
/// login's reads, and they stay in it until done.
pub fn resume_removals() {
    static RESUMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if first_resume(&RESUMED) {
        queue(Job::Resume);
    }
}

/// Once per start: the login screen's accounts are read again at each
/// focus of the window, and the focus coming back from a dismissed unlock
/// dialog must not ask the store for anything (a removal another viewer
/// left meanwhile is done at the next start, or at this viewer's exit).
fn first_resume(done: &std::sync::atomic::AtomicBool) -> bool {
    !done.swap(true, std::sync::atomic::Ordering::AcqRel)
}

/// The file's removals to do, read under its lock (a removal another
/// viewer is settling is not taken half done).
fn resume(path: &std::path::Path) -> Vec<Job> {
    if !path.exists() {
        FLOOR.get_or_init(|| 0);
        return Vec::new();
    }
    let mut jobs = Vec::new();
    if let Err(err) = change_journal(path, None, |journal| {
        // once: the file holds this session's own times after that
        FLOOR.get_or_init(|| floor_of(journal.latest(), now_ms()));
        jobs = resumed(journal, &mut pending());
    }) {
        log::warn!("credential removals file not read: {err}");
    }
    jobs
}

/// The file's removals to do, once each, as jobs: not those a later save
/// cancels or holds (`Journal::held`, they stay listed), nor those already
/// pending in this session (the login screen shown again), which become
/// pending as read from the file. Each job checks the file again before
/// its deletion (`remove`): another viewer may save the entry meanwhile.
fn resumed(journal: &Journal, removals: &mut Vec<Pending>) -> Vec<Job> {
    let mut seen: std::collections::HashSet<(String, String)> = removals.iter().map(|pending| pending.removal.entry()).collect();
    let mut jobs = Vec::new();
    for removal in &journal.removals {
        let service = match removal.service.as_str() {
            SERVICE => SERVICE,
            MFA_SERVICE => MFA_SERVICE,
            _ => continue,
        };
        if journal.cancels(removal) || journal.held(removal) || !seen.insert(removal.entry()) {
            continue;
        }
        let id = next_id();
        removals.push(Pending {
            id,
            removal: removal.clone(),
            saved: true,
        });
        jobs.push(Job::Remove {
            id,
            service,
            grid: removal.grid.clone(),
            username: removal.username.clone(),
            asked: removal.asked,
            replayed: true,
        });
    }
    jobs
}

/// The file, read under its lock (`change_journal`), or an
/// empty one when it is missing (its size is checked before anything is
/// read). One that cannot be opened or read is an
/// error: nothing is decided, nor written, on what it may hold. One whose
/// content is not a list of removals (damaged, or larger than any this
/// viewer writes, `Journal::prune`) is set aside beside it, and the list
/// starts again: kept whole for whoever looks, and the store is not left
/// without the order of its saves for good.
fn read_journal(path: &std::path::Path) -> std::io::Result<Journal> {
    use std::io::Read as _;
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Journal::default()),
        Err(err) => return Err(err),
    };
    let mut bytes = Vec::new();
    let parsed = if file.metadata()?.len() > JOURNAL_LIMIT {
        None
    } else {
        file.take(JOURNAL_LIMIT + 1).read_to_end(&mut bytes)?;
        (bytes.len() as u64 <= JOURNAL_LIMIT).then(|| parse_journal(&bytes)).flatten()
    };
    match parsed {
        Some(journal) => Ok(journal),
        None => {
            let aside = path.with_extension("unreadable.json");
            std::fs::rename(path, &aside)?;
            log::warn!("credential removals file unreadable: set aside as {}", aside.display());
            Ok(Journal::default())
        }
    }
}

/// The file as this version writes it, or as the first one did (a list of
/// removals without times); none when it is neither.
fn parse_journal(bytes: &[u8]) -> Option<Journal> {
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum Saved {
        Journal(Journal),
        First(Vec<Removal>),
    }
    match serde_json::from_slice::<Saved>(bytes) {
        Ok(Saved::Journal(journal)) => Some(journal),
        Ok(Saved::First(removals)) => Some(Journal {
            removals,
            ..Journal::default()
        }),
        Err(_) => None,
    }
}

impl Job {
    /// What the request asks of the store, for the log: never a user name
    /// nor a secret.
    fn describe(&self) -> String {
        match self {
            Job::Read { id, password, mfa, .. } => {
                format!("request {id}: read (password {password}, 2FA authorization {mfa})")
            }
            Job::Store { id, .. } => format!("request {id}: save of a password"),
            Job::Write { id, service, .. } => format!("request {id}: save in \"{service}\""),
            Job::Remove { id, service, replayed, .. } => format!(
                "request {id}: removal from \"{service}\"{}",
                if *replayed { ", left by an earlier session" } else { "" }
            ),
            Job::Resume => "the removals earlier sessions left, read from the file".to_owned(),
        }
    }
}

enum Job {
    Read {
        id: u64,
        grid: String,
        username: String,
        password: bool,
        mfa: bool,
        /// Asked by Try again or for an account just shown, rather than
        /// widened or asked again by the same screen (`Latch`).
        fresh: bool,
    },
    Store {
        id: u64,
        grid: String,
        username: String,
        hash: String,
        asked: u64,
    },
    Write {
        id: u64,
        service: &'static str,
        grid: String,
        username: String,
        value: String,
        asked: u64,
    },
    Remove {
        id: u64,
        service: &'static str,
        grid: String,
        username: String,
        asked: u64,
        /// From the file: its time is an earlier session's, kept as it is.
        replayed: bool,
    },
    /// The removals of the file (`resume_removals`).
    Resume,
}

struct Worker {
    /// The thread's queue; none until it starts, or once it could not
    /// start or has ended: the next request starts it again.
    jobs: std::sync::Mutex<Option<crossbeam_channel::Sender<Job>>>,
    done_tx: crossbeam_channel::Sender<Done>,
    done: crossbeam_channel::Receiver<Done>,
    /// Jobs sent and not finished yet (`finish_for_exit`).
    queued: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

static WORKER: std::sync::OnceLock<Worker> = std::sync::OnceLock::new();

/// The start's replay could not run (no thread): the next thread started
/// runs it first, before the reads.
static RESUME_OWED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn next_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// The account whose read the store refused last, on the worker: its
/// reads asked again by the same screen (widened by Remember password,
/// asked again while the dialog was shown, or before the app saw the
/// refusal) are answered as refused without asking the store, so a Cancel
/// is not followed by another dialog. Only a fresh read (Try again, the
/// account shown again after another) asks the store again.
#[derive(Default)]
struct Latch {
    refused: Option<(String, String)>,
}

impl Latch {
    fn skips(&self, grid: &str, username: &str, fresh: bool) -> bool {
        !fresh && self.refused.as_ref().is_some_and(|(g, u)| g == grid && u == username)
    }

    /// The answer to a read that ran: a refusal latches its account, any
    /// other answer lets it go.
    fn answered(&mut self, grid: String, username: String, refused: bool) {
        self.refused = refused.then_some((grid, username));
    }
}

fn queue(job: Job) {
    let worker = WORKER.get_or_init(|| {
        let (done_tx, done) = crossbeam_channel::unbounded();
        Worker {
            jobs: std::sync::Mutex::new(None),
            done_tx,
            done,
            queued: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        }
    });
    if let Job::Remove {
        id,
        service,
        grid,
        username,
        asked,
        ..
    } = &job
    {
        pending().push(Pending {
            id: *id,
            removal: Removal {
                service: (*service).to_owned(),
                grid: grid.clone(),
                username: username.clone(),
                asked: *asked,
            },
            saved: false,
        });
    }
    worker.queued.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    let mut jobs = worker.jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if jobs.is_none() {
        *jobs = start_worker(&worker.done_tx, &worker.queued);
        if let Some(sender) = jobs.as_ref()
            && RESUME_OWED.swap(false, std::sync::atomic::Ordering::AcqRel)
        {
            worker.queued.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            if sender.send(Job::Resume).is_err() {
                worker.queued.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
                RESUME_OWED.store(true, std::sync::atomic::Ordering::Release);
            }
        }
    }
    let unsent = match jobs.as_ref() {
        Some(sender) => sender.send(job).err().map(crossbeam_channel::SendError::into_inner),
        None => Some(job),
    };
    if let Some(job) = unsent {
        // no thread to run it: answered as refused, and the next request
        // tries to start one again
        *jobs = None;
        worker.queued.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        if matches!(job, Job::Resume) {
            RESUME_OWED.store(true, std::sync::atomic::Ordering::Release);
        }
        log::warn!("credential store: {}: no thread to run it, answered as refused", job.describe());
        if let Some(done) = refused(job) {
            if let Done::Read(read) = &done {
                log::info!("credential store: request {}: {}", read.id, read.describe());
            }
            let _ = worker.done_tx.send(done);
        }
    }
}

fn start_worker(
    done: &crossbeam_channel::Sender<Done>,
    queued: &std::sync::Arc<std::sync::atomic::AtomicUsize>,
) -> Option<crossbeam_channel::Sender<Job>> {
    let (jobs, job_rx) = crossbeam_channel::unbounded::<Job>();
    let (done, count) = (done.clone(), queued.clone());
    let spawned = std::thread::Builder::new().name("credential-store".into()).spawn(move || {
        let path = journal_path();
        let mut latch = Latch::default();
        while let Ok(first) = job_rx.recv() {
            let mut batch = vec![first];
            batch.extend(job_rx.try_iter());
            let total = batch.len();
            for job in coalesce(batch) {
                settle_with(&KeyringBackend, &path, job, &done, &mut latch);
            }
            count.fetch_sub(total, std::sync::atomic::Ordering::AcqRel);
        }
    });
    match spawned {
        Ok(_) => Some(jobs),
        Err(err) => {
            log::warn!("credential store thread not started: {err}");
            None
        }
    }
}

/// The answer of a job no thread could run, as a store that refused it:
/// the login form offers Try again, and the save says it was not kept. A
/// removal stays pending, for the exit's file.
fn refused(job: Job) -> Option<Done> {
    match job {
        Job::Read { id, password, mfa, .. } => Some(Done::Read(LoginRead {
            id,
            password: password.then_some(Read::Refused),
            mfa: (mfa && !password).then_some(Read::Refused),
        })),
        Job::Store { id, .. } => Some(Done::Stored { id, kept: false }),
        Job::Write { id, .. } => Some(Done::Written { id, settled: false }),
        Job::Remove { .. } | Job::Resume => None,
    }
}

/// The answer of a store that refuses the read `id` of the login screen,
/// as the worker gives it (`refused`): the authorization is not asked after
/// a refused password.
#[cfg(test)]
pub(crate) fn refused_read(id: u64, password: bool, mfa: bool) -> LoginRead {
    match refused(Job::Read {
        id,
        grid: String::new(),
        username: String::new(),
        password,
        mfa,
        fresh: false,
    }) {
        Some(Done::Read(read)) => read,
        _ => unreachable!("a read is answered"),
    }
}

/// One job on the worker, with the bookkeeping of its removals and saves
/// in the file at `path`; the app's answers go to `done`.
#[cfg(test)]
fn settle(backend: &impl Backend, path: &std::path::Path, job: Job, done: &crossbeam_channel::Sender<Done>) {
    settle_with(backend, path, job, done, &mut Latch::default());
}

/// `settle`, with the worker's `Latch` of the last refused account.
fn settle_with(backend: &impl Backend, path: &std::path::Path, job: Job, done: &crossbeam_channel::Sender<Done>, latch: &mut Latch) {
    // every request of this thread in the log, before the store may show
    // its dialog; the proxy's credentials and the cache key are read
    // elsewhere, once, and log their own refusal
    log::info!("credential store: {}", job.describe());
    match job {
        Job::Resume => {
            for job in resume(path) {
                settle_with(backend, path, job, done, latch);
            }
        }
        Job::Remove {
            id,
            service,
            grid,
            username,
            asked,
            replayed,
        } => remove(
            backend,
            path,
            id,
            Removal {
                service: service.to_owned(),
                grid,
                username,
                asked: if replayed { asked } else { rebased(asked) },
            },
        ),
        Job::Read {
            id,
            ref grid,
            ref username,
            fresh,
            ..
        } => {
            if latch.skips(grid, username, fresh) {
                log::info!("credential store: request {id}: not run, asked before the store refused this account");
                if let Some(Done::Read(read)) = refused(job) {
                    log::info!("credential store: request {}: {}", read.id, read.describe());
                    let _ = done.send(Done::Read(read));
                }
                return;
            }
            let account = (grid.clone(), username.clone());
            if let Some(answer) = run(backend, job, now()) {
                if let Done::Read(read) = &answer {
                    log::info!("credential store: request {}: {}", read.id, read.describe());
                    let refused = read.password == Some(Read::Refused) || matches!(read.mfa, Some(Read::Refused));
                    latch.answered(account.0, account.1, refused);
                }
                let _ = done.send(answer);
            }
        }
        Job::Store { .. } | Job::Write { .. } => {
            let written = match &job {
                Job::Store {
                    id, grid, username, asked, ..
                } => Written::new(*id, SERVICE, account(grid, username), *asked),
                Job::Write {
                    id,
                    service,
                    grid,
                    username,
                    asked,
                    ..
                } => Written::new(*id, service, account(grid, username), *asked),
                Job::Read { .. } | Job::Remove { .. } | Job::Resume => return,
            };
            let _order = store_order(path);
            let password = matches!(job, Job::Store { .. });
            let answer = |kept: bool| {
                if password {
                    Done::Stored { id: written.id, kept }
                } else {
                    Done::Written {
                        id: written.id,
                        settled: kept,
                    }
                }
            };
            // a newer save or removal was asked meanwhile, by any viewer:
            // kept, as far as the user is concerned, only after a recorded
            // save (a 2FA authorization is settled by a removal too: the
            // user forgot it since); a save only listed may not be in the
            // store, so neither is said to be kept. A file that cannot list
            // the save says nothing, and nothing is written
            match begin_save(path, &written) {
                Begun::Listed => {}
                Begun::Outdated(newer) => {
                    let kept = match newer {
                        Newer::Save => true,
                        Newer::Removal => !password,
                        Newer::Listed => false,
                    };
                    let _ = done.send(answer(kept));
                    return;
                }
                Begun::Unlisted => {
                    let _ = done.send(answer(false));
                    return;
                }
            }
            let taken = match run(backend, job, now()) {
                Some(Done::Stored { kept, .. }) => kept,
                Some(Done::Written { settled, .. }) => settled,
                _ => false,
            };
            // the exit withdrew it while the store waited: the app took it
            // as not kept, and the older removals apply at the next start;
            // refused, it is queued for withdrawal in the same step
            if !saving_ended(written.id, (!taken).then_some((path, written.op))) {
                log::info!(
                    "credential store: request {}: answered after the exit gave it up, not recorded",
                    written.id
                );
                let _ = done.send(answer(false));
                return;
            }
            if !taken {
                withdraw_save(path, &written);
                let _ = done.send(answer(false));
                return;
            }
            // this session's removals asked before it no longer apply, the
            // file's record or not
            supersede(&mut pending(), written.id, written.service, &written.account);
            let kept = record_kept(path, &written);
            // a 2FA authorization the store took is settled whatever the
            // file says: the old settings value it migrates may go
            let _ = done.send(answer(kept || !password));
        }
    }
}

/// The removal `removal` (the job `id`), in the store's order: first in
/// the file, so that one still waiting on the unlock dialog when the
/// process ends is done at the next start, or dropped when a save of its
/// entry was asked since, by any viewer; then in the store. Done, it
/// leaves the file; refused, it stays there for the next start.
fn remove(backend: &impl Backend, path: &std::path::Path, id: u64, removal: Removal) {
    let _order = store_order(path);
    // the file is read again here, under the store's order lock, for every
    // removal, a replayed one included: another viewer may have saved the
    // entry since the start chose it (`resumed`)
    let (mut read, mut cancelled, mut held) = (false, false, false);
    let listed = change_journal(path, None, |journal| {
        read = true;
        if journal.cancels(&removal) {
            cancelled = true;
            let (service, written) = removal.entry();
            journal.drop_removals(&service, &written, removal.asked);
        } else {
            held = journal.held(&removal);
            journal.merge(removal.clone());
        }
    });
    if let Err(err) = &listed {
        log::warn!("credential removals file not changed: {err}");
    }
    // a later save found: never deleted, even when the file kept its old
    // list (its record of that save still drops the removal at the start)
    if cancelled {
        log::info!("credential store: request {id}: removal dropped, a later save of the entry kept it");
        forget_pending(id);
        return;
    }
    // a file that could not be read says nothing of a later save: the
    // removal waits, for the exit's file and the next start
    if !read {
        log::info!(
            "credential store: request {id}: removal not done, the credential removals file is unreadable; kept for the exit and the next start"
        );
        return;
    }
    // listed, or done all the same, as asked; the exit lists it if refused
    if listed.is_ok() {
        mark_saved(&[id]);
    }
    // a later save the store may have kept, its end unrecorded: the removal
    // stays listed, and a later save or removal of the entry settles it
    if held {
        log::info!("credential store: request {id}: removal not done, a later save of the entry may have been kept");
        return;
    }
    if !backend.delete(&removal.service, &removal.grid, &removal.username) {
        log::info!("credential store: request {id}: removal refused, kept for the exit and the next start");
        return;
    }
    log::info!("credential store: request {id}: removal done");
    if let Err(err) = change_journal(path, None, |journal| {
        journal.removed(&removal);
        forget_pending(id);
    }) {
        log::warn!("credential removals file not changed: {err}");
        forget_pending(id);
    }
}

/// The jobs of one batch in their order, without the reads a later read of
/// the same batch supersedes (the app only waits for its last request):
/// account names typed while a locked store waits do not each open an
/// unlock dialog. Writes and removals all stay, in order.
fn coalesce(batch: Vec<Job>) -> Vec<Job> {
    let last_read = batch.iter().rposition(|job| matches!(job, Job::Read { .. }));
    // a Try again or an account shown in the batch keeps the read that
    // replaces it fresh (`Latch`)
    let any_fresh = batch.iter().any(|job| matches!(job, Job::Read { fresh: true, .. }));
    batch
        .into_iter()
        .enumerate()
        .filter(|(index, job)| !matches!(job, Job::Read { .. }) || Some(*index) == last_read)
        .map(|(_, mut job)| {
            if let Job::Read { fresh, .. } = &mut job {
                *fresh |= any_fresh;
            }
            job
        })
        .collect()
}

/// The store as the worker uses it (`KeyringBackend`; a memory one in the
/// tests).
trait Backend {
    fn get(&self, service: &str, grid: &str, username: &str) -> Read<String>;
    fn set(&self, service: &str, grid: &str, username: &str, value: &str) -> bool;
    /// True once nothing is kept for the entry any more.
    fn delete(&self, service: &str, grid: &str, username: &str) -> bool;
}

struct KeyringBackend;

impl Backend for KeyringBackend {
    fn get(&self, service: &str, grid: &str, username: &str) -> Read<String> {
        let entry = match service_entry_or_refused(service, grid, username) {
            Ok(Some(entry)) => entry,
            Ok(None) => return Read::Missing,
            Err(()) => return Read::Refused,
        };
        match entry.get_password() {
            Ok(value) => Read::Found(value),
            Err(keyring::Error::NoEntry) => Read::Missing,
            Err(err) => {
                log::warn!("{service}: remembered credential unreadable: {err}");
                Read::Refused
            }
        }
    }

    fn set(&self, service: &str, grid: &str, username: &str, value: &str) -> bool {
        let Some(entry) = service_entry(service, grid, username) else {
            return false;
        };
        match entry.set_password(value) {
            Ok(()) => true,
            Err(err) => {
                log::warn!("{service}: credential not remembered: {err}");
                false
            }
        }
    }

    fn delete(&self, service: &str, grid: &str, username: &str) -> bool {
        let entry = match service_entry_or_refused(service, grid, username) {
            Ok(Some(entry)) => entry,
            Ok(None) => return true,
            Err(()) => return false,
        };
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => true,
            Err(err) => {
                log::warn!("{service}: remembered credential not removed: {err}");
                false
            }
        }
    }
}

/// One job on `backend`. The password is read before the authorization,
/// and a refused password read skips the authorization's: the user who
/// dismissed the unlock dialog is not asked a second time.
fn run(backend: &impl Backend, job: Job, now: u64) -> Option<Done> {
    match job {
        Job::Read {
            id,
            grid,
            username,
            password,
            mfa,
            ..
        } => {
            let password = password.then(|| backend.get(SERVICE, &grid, &username).map(|hash| is_hash(&hash).then_some(hash)));
            let mfa = (mfa && password != Some(Read::Refused))
                .then(|| backend.get(MFA_SERVICE, &grid, &username).map(|value| parse_mfa(&value, now)));
            Some(Done::Read(LoginRead { id, password, mfa }))
        }
        Job::Store {
            id, grid, username, hash, ..
        } => Some(Done::Stored {
            id,
            kept: is_hash(&hash) && backend.set(SERVICE, &grid, &username, &hash),
        }),
        Job::Write {
            id,
            service,
            grid,
            username,
            value,
            ..
        } => Some(Done::Written {
            id,
            settled: backend.set(service, &grid, &username, &value),
        }),
        Job::Remove {
            id,
            service,
            grid,
            username,
            ..
        } => Some(Done::Removed {
            id,
            removed: backend.delete(service, &grid, &username),
        }),
        Job::Resume => None,
    }
}

/// The SOCKS 5 proxy's user name and password (Preferences › Network ›
/// Proxy), like the Legacy Viewer's "SOCKS5" credential of LLSecAPI
/// (LLFloaterPreferenceProxy::onBtnOk): one entry of the credential store,
/// never the settings file, the log or a report. With no store at hand
/// nothing is kept, and the login says the credentials are missing.
const PROXY_SERVICE: &str = "Aurora Viewer Proxy";
const PROXY_ACCOUNT: &str = "SOCKS5";

#[derive(serde::Serialize, serde::Deserialize)]
struct ProxySecret {
    username: String,
    password: String,
}

/// The proxy credential's entry, as (service, account), for the removal
/// from this computer.
pub fn proxy_store_entry() -> (&'static str, &'static str) {
    (PROXY_SERVICE, PROXY_ACCOUNT)
}

fn proxy_entry() -> Option<keyring::Entry> {
    open_entry(PROXY_SERVICE, PROXY_ACCOUNT)
        .map_err(|_| log::warn!("credential store unavailable for the proxy"))
        .ok()
        .flatten()
}

fn proxy_secret() -> Option<ProxySecret> {
    match proxy_entry()?.get_password() {
        Ok(value) if value.len() <= 4 * 1024 => serde_json::from_str(&value).ok(),
        Ok(_) | Err(keyring::Error::NoEntry) => None,
        Err(_) => {
            log::warn!("proxy credentials unreadable");
            None
        }
    }
}

/// The saved proxy credentials, checked (1 to 255 bytes each).
pub fn load_proxy() -> Option<aurora_proxy::Credentials> {
    let secret = proxy_secret()?;
    aurora_proxy::Credentials::new(secret.username, secret.password).ok()
}

/// The saved user name alone, for the Preferences (the password is never
/// read back into the window).
pub fn proxy_username() -> Option<String> {
    proxy_secret().map(|secret| secret.username)
}

/// Keeps the proxy credentials; false when they are invalid or the store
/// refused them.
#[must_use]
pub fn store_proxy(username: &str, password: &str) -> bool {
    if aurora_proxy::Credentials::new(username.to_owned(), password.to_owned()).is_err() {
        return false;
    }
    let Some(entry) = proxy_entry() else {
        return false;
    };
    let Ok(value) = serde_json::to_string(&ProxySecret {
        username: username.to_owned(),
        password: password.to_owned(),
    }) else {
        return false;
    };
    match entry.set_password(&value) {
        Ok(()) => true,
        Err(_) => {
            log::warn!("proxy credentials not saved");
            false
        }
    }
}

/// Removes them (authentication back to none, as onBtnOk does).
pub fn forget_proxy() {
    if let Some(entry) = proxy_entry() {
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => {}
            Err(_) => log::warn!("proxy credentials not removed"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct MemoryStore(std::cell::RefCell<std::collections::HashMap<String, String>>);

    impl MfaStore for MemoryStore {
        fn read(&self, grid: &str, username: &str) -> Option<String> {
            self.0.borrow().get(&account(grid, username)).cloned()
        }
        fn write(&self, grid: &str, username: &str, value: &str) -> Option<u64> {
            self.0.borrow_mut().insert(account(grid, username), value.to_owned());
            None
        }
        fn remove(&self, grid: &str, username: &str) {
            self.0.borrow_mut().remove(&account(grid, username));
        }
    }

    #[test]
    fn mfa_survives_account_switches_and_one_use_affects_only_that_account() {
        let store = MemoryStore::default();
        let now = 1_000_000;
        let users = [
            ("test-grid-a", "synthetic-alpha"),
            ("test-grid-a", "synthetic-beta"),
            ("test-grid-b", "synthetic-alpha"),
        ];
        for (index, user) in users.iter().enumerate() {
            complete_mfa_at(&store, *user, true, Some(&format!("synthetic-{index}")), None, now);
        }
        for (index, user) in users.iter().enumerate().rev() {
            assert_eq!(
                load_mfa_at(&store, *user, now + 1).expect("synthetic authorization").hash,
                format!("synthetic-{index}")
            );
        }
        assert!(complete_mfa_at(&store, users[1], false, Some("synthetic-one-use"), None, now).is_none());
        assert!(load_mfa_at(&store, users[1], now).is_none());
        assert!(load_mfa_at(&store, users[0], now).is_some());
        assert!(load_mfa_at(&store, users[2], now).is_some());
        assert!(load_mfa_at(&store, users[0], now + MFA_LIFETIME).is_none());
    }

    #[test]
    fn mfa_expiry_does_not_slide_on_password_only_login() {
        let issued = 1_000_000;
        let first = MfaAuthorization::renewed("synthetic-mfa".into(), None, issued);
        let later = MfaAuthorization::renewed("synthetic-rotation".into(), Some(&first), issued + 500);
        assert!(later.valid_at(issued + MFA_LIFETIME - 1));
        assert!(!later.valid_at(issued + MFA_LIFETIME));
        let fresh = MfaAuthorization::renewed("synthetic-fresh".into(), None, issued + MFA_LIFETIME);
        assert!(fresh.valid_at(issued + MFA_LIFETIME));
        assert!(!fresh.valid_at(issued + 2 * MFA_LIFETIME));
        assert_ne!(account("test-grid-a", "synthetic-user"), account("test-grid-b", "synthetic-user"));
        assert_ne!(account("test-grid-a", "synthetic-user"), account("test-grid-a", "synthetic-other"));
    }

    #[test]
    fn only_login_hashes_are_kept() {
        assert!(is_hash("$1$098f6bcd4621d373cade4e832627b4f6"));
        assert!(!is_hash("hunter2"));
        assert!(!is_hash("$1$098f6bcd4621d373cade4e832627b4fZ"));
        assert_eq!(account(" Second Life ", " Prenom.Nom "), "Second Life|prenom.nom");
    }

    /// A store whose every call is counted; `refuse` answers like a locked
    /// collection whose unlock dialog was dismissed.
    #[derive(Default)]
    struct MemoryBackend {
        kept: std::cell::RefCell<std::collections::HashMap<(String, String), String>>,
        calls: std::cell::RefCell<Vec<String>>,
        refuse: bool,
    }

    impl Backend for MemoryBackend {
        fn get(&self, service: &str, grid: &str, username: &str) -> Read<String> {
            self.calls.borrow_mut().push(format!("get {service}"));
            if self.refuse {
                return Read::Refused;
            }
            self.kept
                .borrow()
                .get(&(service.to_owned(), account(grid, username)))
                .cloned()
                .map_or(Read::Missing, Read::Found)
        }
        fn set(&self, service: &str, grid: &str, username: &str, value: &str) -> bool {
            self.calls.borrow_mut().push(format!("set {service}"));
            if self.refuse {
                return false;
            }
            self.kept
                .borrow_mut()
                .insert((service.to_owned(), account(grid, username)), value.to_owned());
            true
        }
        fn delete(&self, service: &str, grid: &str, username: &str) -> bool {
            self.calls.borrow_mut().push(format!("delete {service}"));
            if self.refuse {
                return false;
            }
            self.kept.borrow_mut().remove(&(service.to_owned(), account(grid, username)));
            true
        }
    }

    const HASH: &str = "$1$098f6bcd4621d373cade4e832627b4f6";

    fn read(id: u64, password: bool, mfa: bool) -> Job {
        Job::Read {
            id,
            grid: "test-grid".into(),
            username: "synthetic.resident".into(),
            password,
            mfa,
            fresh: true,
        }
    }

    fn login_read(backend: &MemoryBackend, password: bool, mfa: bool) -> LoginRead {
        match run(backend, read(7, password, mfa), 1_000_000) {
            Some(Done::Read(read)) => read,
            _ => panic!("not a read"),
        }
    }

    #[test]
    fn a_refused_password_read_does_not_ask_for_the_authorization_too() {
        let locked = MemoryBackend {
            refuse: true,
            ..MemoryBackend::default()
        };
        let read = login_read(&locked, true, true);
        assert_eq!(read.id, 7);
        assert_eq!(read.password, Some(Read::Refused));
        assert!(read.mfa.is_none());
        // one unlock dialog, not two
        assert_eq!(*locked.calls.borrow(), ["get Aurora Viewer"]);
        // the authorization alone (Remember password off) still asks once
        let read = login_read(&locked, false, true);
        assert_eq!((read.password, read.mfa), (None, Some(Read::Refused)));
    }

    #[test]
    fn reads_of_a_refused_account_asked_again_by_the_same_screen_do_not_ask_the_store() {
        let locked = MemoryBackend {
            refuse: true,
            ..MemoryBackend::default()
        };
        let path = std::path::Path::new("unused-by-reads.json");
        let (done, answers) = crossbeam_channel::unbounded();
        let mut latch = Latch::default();
        let job = |id, username: &str, password, fresh| Job::Read {
            id,
            grid: "test-grid".into(),
            username: username.into(),
            password,
            mfa: true,
            fresh,
        };
        // the authorization alone is refused (Remember password off); a read
        // of the same account widened by Remember password, before or after
        // the app saw the refusal, and one asked again meanwhile
        settle_with(&locked, path, job(1, "synthetic.resident", false, true), &done, &mut latch);
        settle_with(&locked, path, job(2, "synthetic.resident", true, false), &done, &mut latch);
        settle_with(&locked, path, job(3, "synthetic.resident", false, false), &done, &mut latch);
        assert_eq!(locked.calls.borrow().len(), 1, "one dialog: {:?}", locked.calls.borrow());
        let refused: Vec<_> = answers
            .try_iter()
            .map(|answer| match answer {
                Done::Read(read) => (read.id, read.password, read.mfa),
                _ => panic!("not a read"),
            })
            .collect();
        assert_eq!(
            refused,
            [
                (1, None, Some(Read::Refused)),
                (2, Some(Read::Refused), None),
                (3, None, Some(Read::Refused)),
            ]
        );
        // another account asks the store, and so does the first one shown
        // again after it, or Try again (fresh reads)
        settle_with(&locked, path, job(4, "synthetic.other", false, true), &done, &mut latch);
        assert_eq!(locked.calls.borrow().len(), 2);
        settle_with(&locked, path, job(5, "synthetic.resident", false, true), &done, &mut latch);
        assert_eq!(locked.calls.borrow().len(), 3);
        // a store that answers lets the account go
        let open = MemoryBackend::default();
        settle_with(&open, path, job(6, "synthetic.resident", false, true), &done, &mut latch);
        settle_with(&open, path, job(7, "synthetic.resident", true, false), &done, &mut latch);
        assert_eq!(open.calls.borrow().len(), 3, "{:?}", open.calls.borrow());
    }

    #[test]
    fn a_fresh_read_replaced_in_its_batch_keeps_the_read_that_replaces_it_fresh() {
        let read = |id, fresh| Job::Read {
            id,
            grid: "test-grid".into(),
            username: "synthetic.resident".into(),
            password: false,
            mfa: true,
            fresh,
        };
        let kept = coalesce(vec![read(1, true), read(2, false)]);
        assert!(matches!(kept.as_slice(), [Job::Read { id: 2, fresh: true, .. }]));
        let kept = coalesce(vec![read(1, false), read(2, false)]);
        assert!(matches!(kept.as_slice(), [Job::Read { id: 2, fresh: false, .. }]));
    }

    #[test]
    fn the_password_is_read_before_the_authorization() {
        let store = MemoryBackend::default();
        let authorization = MfaAuthorization::renewed("synthetic-mfa".into(), None, 1_000_000);
        store.set(
            MFA_SERVICE,
            "test-grid",
            "synthetic.resident",
            &serde_json::to_string(&authorization).expect("json"),
        );
        store.calls.borrow_mut().clear();
        let read = login_read(&store, true, true);
        assert_eq!(*store.calls.borrow(), ["get Aurora Viewer", "get Aurora Viewer MFA"]);
        assert_eq!(read.password, Some(Read::Missing));
        assert!(matches!(read.mfa, Some(Read::Found(ref found)) if found.hash == "synthetic-mfa"));
        // something kept that is not a login hash is not used
        store.set(SERVICE, "test-grid", "synthetic.resident", "not-a-hash");
        assert_eq!(login_read(&store, true, false).password, Some(Read::Missing));
        store.set(SERVICE, "test-grid", "synthetic.resident", HASH);
        let read = login_read(&store, true, false);
        assert_eq!(read.password, Some(Read::Found(HASH.to_owned())));
        assert!(read.mfa.is_none());
    }

    #[test]
    fn a_store_answers_whether_the_hash_was_kept() {
        let store = MemoryBackend::default();
        let job = |hash: &str| Job::Store {
            id: 3,
            grid: "test-grid".into(),
            username: "synthetic.resident".into(),
            hash: hash.into(),
            asked: 1,
        };
        assert!(matches!(run(&store, job(HASH), 0), Some(Done::Stored { id: 3, kept: true })));
        assert!(matches!(run(&store, job("hunter2"), 0), Some(Done::Stored { kept: false, .. })));
        let locked = MemoryBackend {
            refuse: true,
            ..MemoryBackend::default()
        };
        assert!(matches!(run(&locked, job(HASH), 0), Some(Done::Stored { kept: false, .. })));
        let remove = Job::Remove {
            id: 4,
            service: SERVICE,
            grid: "test-grid".into(),
            username: "synthetic.resident".into(),
            asked: 1,
            replayed: false,
        };
        assert!(matches!(run(&store, remove, 0), Some(Done::Removed { id: 4, removed: true })));
        assert_eq!(login_read(&store, true, false).password, Some(Read::Missing));
    }

    #[test]
    fn only_the_last_waiting_read_runs_and_every_write_stays_in_order() {
        let remove = |service| Job::Remove {
            id: 5,
            service,
            grid: "test-grid".into(),
            username: "synthetic.resident".into(),
            asked: 1,
            replayed: false,
        };
        let batch = vec![
            read(1, true, true),
            remove(SERVICE),
            read(2, true, true),
            remove(MFA_SERVICE),
            read(3, false, true),
        ];
        let kept: Vec<String> = coalesce(batch)
            .into_iter()
            .map(|job| match job {
                Job::Read { id, .. } => format!("read {id}"),
                Job::Remove { service, .. } => format!("remove {service}"),
                Job::Store { .. } | Job::Write { .. } | Job::Resume => unreachable!(),
            })
            .collect();
        assert_eq!(kept, ["remove Aurora Viewer", "remove Aurora Viewer MFA", "read 3"]);
        assert!(coalesce(Vec::new()).is_empty());
    }

    fn removal(service: &str, username: &str, asked: u64) -> Removal {
        Removal {
            service: service.into(),
            grid: "test-grid".into(),
            username: username.into(),
            asked,
        }
    }

    /// A folder of its own for one test's file.
    fn journal_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("aurora-credential-journal-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn removals_left_at_exit_stay_in_the_file_until_done() {
        let dir = journal_dir("exit");
        let path = dir.join(REMOVALS_FILE);
        let (password, mfa) = (
            removal(SERVICE, "synthetic.resident", 10),
            removal(MFA_SERVICE, "synthetic.resident", 11),
        );
        change_journal(&path, None, |journal| journal.merge(password.clone())).expect("written");
        // read at the next start, and still there until the store does it
        assert_eq!(read_journal(&path).expect("readable").removals, std::slice::from_ref(&password));
        assert_eq!(read_journal(&path).expect("readable").removals, std::slice::from_ref(&password));
        // another viewer's exit adds its own, once per entry, the latest kept
        change_journal(&path, None, |journal| {
            journal.merge(mfa.clone());
            journal.merge(removal(SERVICE, "Synthetic.Resident", 5));
        })
        .expect("written");
        assert_eq!(read_journal(&path).expect("readable").removals, [password.clone(), mfa.clone()]);
        // done one after the other; the file remembers them, for a save
        // asked before them that comes late
        change_journal(&path, None, |journal| journal.removed(&password)).expect("written");
        assert_eq!(read_journal(&path).expect("readable").removals, std::slice::from_ref(&mfa));
        change_journal(&path, None, |journal| journal.removed(&mfa)).expect("written");
        let journal = read_journal(&path).expect("readable");
        assert!(journal.removals.is_empty());
        assert!(journal.newer_than(MFA_SERVICE, &account("test-grid", "synthetic.resident"), 10) == Some(Newer::Removal));
        std::fs::remove_file(&path).expect("removed");
        // a damaged file is set aside whole, and the list starts again
        let aside = path.with_extension("unreadable.json");
        std::fs::write(&path, b"not json").expect("write");
        change_journal(&path, None, |journal| journal.merge(mfa.clone())).expect("written");
        assert_eq!(read_journal(&path).expect("readable").removals, std::slice::from_ref(&mfa));
        assert_eq!(std::fs::read(&aside).expect("set aside"), b"not json");
        // too large: set aside too, without being read
        std::fs::write(&path, vec![b' '; JOURNAL_LIMIT as usize + 1]).expect("write");
        assert_eq!(read_journal(&path).expect("readable"), Journal::default());
        assert_eq!(std::fs::metadata(&aside).expect("set aside").len(), JOURNAL_LIMIT + 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_opened_is_neither_decided_on_nor_written_over() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = journal_dir("unopened");
        let path = dir.join(REMOVALS_FILE);
        let listed = removal(SERVICE, "synthetic.unopened", 100);
        change_journal(&path, None, |journal| journal.merge(listed.clone())).expect("written");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).expect("chmod");
        // running as root opens it all the same: nothing to check then
        if std::fs::File::open(&path).is_err() {
            assert!(read_journal(&path).is_err());
            let other = removal(SERVICE, "synthetic.other", 200);
            assert!(change_journal(&path, None, |journal| journal.merge(other)).is_err());
            // a save of that time is not written: the file may name a newer removal
            let store = MemoryBackend::default();
            let (done, answers) = crossbeam_channel::unbounded();
            let save = Job::Store {
                id: next_id(),
                grid: "test-grid".into(),
                username: "synthetic.unopened".into(),
                hash: HASH.into(),
                asked: 50,
            };
            settle(&store, &path, save, &done);
            assert!(matches!(answers.try_recv(), Ok(Done::Stored { kept: false, .. })));
            assert_eq!(login_read_of(&store, "synthetic.unopened"), Some(Read::Missing));
        }
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        assert_eq!(read_journal(&path).expect("readable").removals, [listed]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_file_keeps_the_removals_and_the_newest_records_within_its_limit() {
        let mut journal = Journal::default();
        journal.merge(removal(SERVICE, "synthetic.listed", 5));
        let day = 24 * 60 * 60 * 1000;
        journal.kept(SERVICE, "test-grid|synthetic.old", 1_000);
        journal.kept(SERVICE, "test-grid|synthetic.recent", 1_000 + RETENTION - day);
        journal.kept(SERVICE, "test-grid|synthetic.newest", 1_000 + RETENTION + day);
        journal.prune();
        let names: Vec<_> = journal.last.iter().map(|last| last.account.as_str()).collect();
        assert_eq!(names, ["test-grid|synthetic.recent", "test-grid|synthetic.newest"]);
        assert_eq!(journal.removals.len(), 1);
        // a removal and a save of the same time in two viewers: the save
        // wins, the removal leaves at once and does not outdate older saves
        let mut tie = Journal {
            removals: vec![removal(SERVICE, "synthetic.tie", 7_000)],
            ..Default::default()
        };
        tie.record(SERVICE, &account("test-grid", "synthetic.tie"), 7_000, false);
        assert_eq!(
            tie.newer_than(SERVICE, &account("test-grid", "synthetic.tie"), 6_000),
            Some(Newer::Save)
        );
        // and pruning drops that removal before the save's record, however old
        tie.record(SERVICE, "test-grid|synthetic.later", 7_000 + RETENTION + day, false);
        tie.prune();
        assert!(tie.removals.is_empty());
        assert!(tie.last.iter().all(|last| last.account != account("test-grid", "synthetic.tie")));
        let mut kept = Journal::default();
        kept.merge(removal(SERVICE, "synthetic.tie", 300));
        kept.kept(SERVICE, &account("test-grid", "synthetic.tie"), 300);
        assert!(kept.removals.is_empty(), "the save kept at the removal's time drops it");
        // more records than the file holds: the oldest go, the removal stays
        let base = journal.latest();
        for n in 0..4_000u64 {
            journal.kept(SERVICE, &format!("test-grid|synthetic.resident-{n:05}"), base + n);
        }
        assert!(serde_json::to_vec(&journal).expect("json").len() as u64 > JOURNAL_LIMIT);
        journal.prune();
        let size = serde_json::to_vec(&journal).expect("json").len() as u64;
        assert!(size <= JOURNAL_LIMIT && size > JOURNAL_LIMIT / 2, "{size}");
        assert_eq!(journal.removals.len(), 1);
        assert!(journal.last.iter().any(|last| last.at == base + 3_999));
        let oldest = journal.last.iter().map(|last| last.at).min().expect("records");
        assert!(journal.last.iter().all(|last| last.at >= oldest) && oldest > base);
        // removals alone past the limit: the file stays as it was
        let dir = journal_dir("limit");
        let path = dir.join(REMOVALS_FILE);
        change_journal(&path, None, |file| file.merge(removal(SERVICE, "synthetic.kept", 1))).expect("written");
        let before = std::fs::read(&path).expect("file");
        let refused = change_journal(&path, None, |file| {
            for n in 0..4_000u64 {
                file.merge(removal(SERVICE, &format!("synthetic.resident-{n:05}"), 10 + n));
            }
        });
        assert!(refused.is_err());
        assert_eq!(std::fs::read(&path).expect("file"), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_removal_a_later_save_cancels_is_not_done_when_the_file_cannot_be_written() {
        use std::os::unix::fs::PermissionsExt as _;
        let user = "synthetic.cancel-unwritten";
        let dir = journal_dir("cancel-unwritten");
        let path = dir.join(REMOVALS_FILE);
        let store = MemoryBackend::default();
        store.set(SERVICE, "test-grid", user, HASH);
        // an older removal still listed beside the later save's record
        let file = Journal {
            removals: vec![removal(SERVICE, user, 150)],
            last: vec![Last {
                service: SERVICE.into(),
                account: account("test-grid", user),
                at: 300,
                removed: false,
            }],
            ..Journal::default()
        };
        // the lock files first: the file is written as it stands, unpruned
        drop(store_order(&path));
        drop(journal_lock(&path, None).expect("lock file made"));
        std::fs::write(&path, serde_json::to_vec(&file).expect("json")).expect("write");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("chmod");
        // running as root writes all the same: nothing to check then
        if std::fs::write(dir.join("probe"), b"").is_err() {
            remove(&store, &path, next_id(), removal(SERVICE, user, 200));
            assert_eq!(login_read_of(&store, user), Some(Read::Found(HASH.to_owned())));
            assert_eq!(read_journal(&path).expect("readable"), file, "the file kept its old list");
        }
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_removal_listed_but_not_recorded_done_keeps_out_an_older_save() {
        let user = "synthetic.listed-done";
        let dir = journal_dir("listed-done");
        let path = dir.join(REMOVALS_FILE);
        let store = MemoryBackend::default();
        let (done, answers) = crossbeam_channel::unbounded();
        // deleted at 300, but its end never reached the file
        change_journal(&path, None, |journal| journal.merge(removal(SERVICE, user, 300))).expect("written");
        let save = |asked| Job::Store {
            id: next_id(),
            grid: "test-grid".into(),
            username: user.into(),
            hash: HASH.into(),
            asked,
        };
        settle(&store, &path, save(200), &done);
        assert!(matches!(answers.try_recv(), Ok(Done::Stored { kept: false, .. })));
        assert_eq!(login_read_of(&store, user), Some(Read::Missing));
        // asked after it: written, and the removal leaves
        settle(&store, &path, save(400), &done);
        assert!(matches!(answers.try_recv(), Ok(Done::Stored { kept: true, .. })));
        assert!(read_journal(&path).expect("readable").removals.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A store that runs `on_set` while it writes, as the unlock dialog
    /// keeps the worker waiting: what another viewer or the exit does
    /// meanwhile.
    struct WaitingBackend<'a> {
        store: MemoryBackend,
        on_set: Box<dyn Fn() + 'a>,
    }

    impl Backend for WaitingBackend<'_> {
        fn get(&self, service: &str, grid: &str, username: &str) -> Read<String> {
            self.store.get(service, grid, username)
        }
        fn set(&self, service: &str, grid: &str, username: &str, value: &str) -> bool {
            (self.on_set)();
            self.store.set(service, grid, username, value)
        }
        fn delete(&self, service: &str, grid: &str, username: &str) -> bool {
            self.store.delete(service, grid, username)
        }
    }

    fn store_job(id: u64, username: &str, asked: u64) -> Job {
        Job::Store {
            id,
            grid: "test-grid".into(),
            username: username.into(),
            hash: HASH.into(),
            asked,
        }
    }

    #[test]
    fn a_save_is_listed_before_the_store_and_holds_the_older_removals_until_recorded() {
        let written = account("test-grid", "synthetic.listed-save");
        let older = removal(SERVICE, "synthetic.listed-save", 100);
        let mut journal = Journal::default();
        journal.merge(older.clone());
        journal.begin_save(SERVICE, &written, 200, 200);
        // listed only: the older removal is neither done nor dropped
        assert!(journal.held(&older) && !journal.cancels(&older));
        assert!(
            !journal.held(&removal(SERVICE, "synthetic.listed-save", 300)),
            "a later removal still applies"
        );
        assert!(!journal.held(&removal(MFA_SERVICE, "synthetic.listed-save", 100)), "another entry");
        journal.prune();
        assert_eq!(journal.removals, std::slice::from_ref(&older));
        assert!(resumed(&journal, &mut Vec::new()).is_empty(), "the start does not replay it");
        // another viewer's exit lists another older removal: listed too, so
        // that a refused save leaves it to apply
        journal.merge(removal(SERVICE, "synthetic.listed-save", 150));
        assert_eq!(journal.removals.len(), 1);
        assert_eq!(journal.removals[0].asked, 150);
        // refused: withdrawn, the removal applies again
        let mut refused = journal.clone();
        refused.withdraw_saves(&[200]);
        assert!(refused.saving.is_empty() && !refused.held(&refused.removals[0]));
        assert_eq!(resumed(&refused, &mut Vec::new()).len(), 1);
        // kept and recorded: the removal goes with the listing
        journal.kept_listed(SERVICE, &written, 200, 200);
        assert!(journal.removals.is_empty() && journal.saving.is_empty());
        assert!(journal.last_of(SERVICE, &written).is_some_and(|last| last.at == 200));
        // a save listed after an older one outdates it, as a recorded one
        // does: the store may keep it, its record unwritten
        let mut listed = Journal::default();
        listed.begin_save(SERVICE, &written, 200, 200);
        assert_eq!(listed.newer_than(SERVICE, &written, 100), Some(Newer::Listed));
        assert_eq!(listed.newer_than(SERVICE, &written, 200), None, "its own listing");
        listed.removed(&removal(SERVICE, "synthetic.listed-save", 150));
        assert_eq!(
            listed.newer_than(SERVICE, &written, 100),
            Some(Newer::Listed),
            "the newest of the two"
        );
        // a removal done after a listed save settles it as well
        let mut done = Journal::default();
        done.begin_save(SERVICE, &written, 200, 200);
        done.removed(&removal(SERVICE, "synthetic.listed-save", 300));
        assert!(done.saving.is_empty());
        // the file of the version before reads without the list
        let before = br#"{"removals":[],"last":[]}"#;
        assert_eq!(parse_journal(before), Some(Journal::default()));
        assert!(
            !String::from_utf8(serde_json::to_vec(&Journal::default()).expect("json"))
                .expect("utf8")
                .contains("saving")
        );
    }

    /// The file holds removals up to its limit: the record of a save kept
    /// after them would be pruned at once. The save is not written when it
    /// cannot be listed, and a save recorded when only its record does not
    /// fit stays listed, holding the older removals.
    /// The exit's removals go to the file as long as it holds them; the
    /// ones after are left out, not the whole batch.
    #[test]
    fn the_removals_that_fit_are_kept_when_the_others_do_not() {
        let size = |journal: &Journal| serde_json::to_vec(journal).expect("json").len() as u64;
        let mut full = Journal::default();
        let mut n = 0u64;
        while size(&full) <= JOURNAL_LIMIT - 300 {
            for _ in 0..64 {
                full.removals.push(removal(SERVICE, &format!("synthetic.room-{n:05}"), 10 + n));
                n += 1;
            }
        }
        while size(&full) > JOURNAL_LIMIT - 300 {
            full.removals.pop();
        }
        let before = full.removals.len();
        let small = removal(SERVICE, "synthetic.small", 90_000);
        let large = removal(SERVICE, &format!("synthetic.large-{}", "x".repeat(400)), 90_001);
        let last = removal(SERVICE, "synthetic.last", 90_002);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let (merged, left) = merge_fitting(&mut full, vec![(1, small.clone()), (2, large), (3, last.clone())], end);
        assert_eq!(merged, [1, 3], "the ones that fit, in order");
        assert_eq!(left, 1);
        assert!(size(&full) <= JOURNAL_LIMIT);
        assert_eq!(full.removals.len(), before + 2);
        assert!(full.removals.contains(&small) && full.removals.contains(&last));
        // a removal a recorded save cancels is decided against the file as
        // read: done, never written, not counted as left
        let mut journal = Journal::default();
        journal.record(SERVICE, &account("test-grid", "synthetic.saved"), 50, false);
        let cancelled = removal(SERVICE, "synthetic.saved", 40);
        let (merged, left) = merge_fitting(&mut journal, vec![(4, cancelled)], end);
        assert_eq!((merged, left), (vec![4], 0));
        assert!(journal.removals.is_empty());
        // no time left to write: nothing more is taken
        let (merged, left) = merge_fitting(
            &mut journal,
            vec![(5, removal(SERVICE, "synthetic.late", 60))],
            std::time::Instant::now(),
        );
        assert_eq!((merged, left), (vec![], 1));
    }

    /// A file too full for one more removal still takes a withdrawal
    /// alone: the exit writes its withdrawals first (`save_unsaved`), and
    /// does not wait for room that waiting does not make.
    #[test]
    fn a_full_file_still_takes_a_withdrawal_written_alone() {
        let size = |journal: &Journal| serde_json::to_vec(journal).expect("json").len() as u64;
        let mut full = Journal::default();
        full.begin_save(SERVICE, &account("test-grid", "synthetic.full-listed"), 5, 41);
        let mut n = 0u64;
        while size(&full) <= JOURNAL_LIMIT - 40 {
            for _ in 0..64 {
                full.removals.push(removal(SERVICE, &format!("synthetic.full-{n:05}"), 10 + n));
                n += 1;
            }
        }
        while size(&full) > JOURNAL_LIMIT - 40 {
            full.removals.pop();
        }
        let dir = journal_dir("full-withdrawal");
        let path = dir.join(REMOVALS_FILE);
        drop(journal_lock(&path, None).expect("lock file made"));
        std::fs::write(&path, serde_json::to_vec(&full).expect("json")).expect("write");
        withdrawals().push((path.clone(), 41));
        let more = removal(SERVICE, &format!("synthetic.one-more-{}", "x".repeat(200)), 90_000);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let started = std::time::Instant::now();
        let refused = retried_until(end, || change_journal(&path, Some(end), |journal| journal.merge(more.clone())));
        assert_eq!(refused.map_err(|err| err.kind()), Err(std::io::ErrorKind::FileTooLarge));
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "not tried again until the deadline"
        );
        assert_eq!(read_journal(&path).expect("readable").saving.len(), 1, "nothing written with it");
        // alone, it is written
        retried_until(end, || change_journal(&path, Some(end), |_| {})).expect("written");
        assert!(read_journal(&path).expect("readable").saving.is_empty());
        assert!(!withdrawals().iter().any(|(file, _)| *file == path));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_the_full_file_cannot_hold_is_not_written_and_its_record_is_never_pruned_away() {
        // a name longer than the room the removals leave
        let user = &format!("synthetic.full-file-{}", "x".repeat(200));
        let written = account("test-grid", user);
        // removals of other accounts, up to a few bytes under the limit
        let size = |journal: &Journal| serde_json::to_vec(journal).expect("json").len() as u64;
        let mut full = Journal::default();
        let mut n = 0u64;
        while size(&full) <= JOURNAL_LIMIT - 40 {
            for _ in 0..64 {
                full.removals.push(removal(SERVICE, &format!("synthetic.refused-{n:05}"), 10 + n));
                n += 1;
            }
        }
        while size(&full) > JOURNAL_LIMIT - 40 {
            full.removals.pop();
        }
        // the record of a save kept after them does not fit: it stays listed
        let mut journal = full.clone();
        journal.kept_listed(SERVICE, &written, 50_000, 50_000);
        assert!(journal.last.is_empty(), "the record was pruned");
        assert!(journal.saving.iter().any(|saving| saving.account == written && saving.at == 50_000));
        assert!(journal.held(&removal(SERVICE, user, 40_000)));
        // in the file: the save cannot be listed, so it is not written
        let dir = journal_dir("full-file");
        let path = dir.join(REMOVALS_FILE);
        drop(journal_lock(&path, None).expect("lock file made"));
        std::fs::write(&path, serde_json::to_vec(&full).expect("json")).expect("write");
        let store = MemoryBackend::default();
        let (done, answers) = crossbeam_channel::unbounded();
        settle(&store, &path, store_job(next_id(), user, 50_000), &done);
        assert!(matches!(answers.try_recv(), Ok(Done::Stored { kept: false, .. })));
        assert_eq!(login_read_of(&store, user), Some(Read::Missing), "not written");
        assert!(store.calls.borrow().iter().all(|call| !call.starts_with("set")));
        assert_eq!(read_journal(&path).expect("readable"), full, "the file as it was");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Another viewer's exit lists a removal asked after this save while
    /// the store waits on its dialog (`save_unsaved` takes the file's lock
    /// only): the save answers as not kept, as it would with that removal
    /// listed before it, and the next start does the removal.
    #[test]
    fn a_newer_removal_listed_while_the_store_writes_makes_the_save_not_kept() {
        let user = "synthetic.newer-meanwhile";
        let dir = journal_dir("newer-meanwhile");
        let path = dir.join(REMOVALS_FILE);
        let newer = removal(SERVICE, user, 300);
        let store = WaitingBackend {
            store: MemoryBackend::default(),
            on_set: Box::new(|| {
                change_journal(
                    &path,
                    Some(std::time::Instant::now() + std::time::Duration::from_secs(1)),
                    |journal| journal.merge(newer.clone()),
                )
                .expect("listed by the other viewer's exit");
            }),
        };
        let (done, answers) = crossbeam_channel::unbounded();
        settle(&store, &path, store_job(next_id(), user, 200), &done);
        assert!(matches!(answers.try_recv(), Ok(Done::Stored { kept: false, .. })));
        let journal = read_journal(&path).expect("readable");
        assert_eq!(journal.removals, std::slice::from_ref(&newer), "the newer removal stays");
        assert!(journal.saving.is_empty());
        // the next start does it
        for job in resume(&path) {
            settle(&store.store, &path, job, &done);
        }
        assert_eq!(login_read_of(&store.store, user), Some(Read::Missing));
        // an older one listed meanwhile is dropped by the save's record
        let older_user = "synthetic.older-meanwhile";
        let older = removal(SERVICE, older_user, 100);
        let store = WaitingBackend {
            store: MemoryBackend::default(),
            on_set: Box::new(|| {
                change_journal(&path, None, |journal| journal.merge(older.clone())).expect("listed");
            }),
        };
        settle(&store, &path, store_job(next_id(), older_user, 200), &done);
        assert!(matches!(answers.try_recv(), Ok(Done::Stored { kept: true, .. })));
        assert!(read_journal(&path).expect("readable").removals.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Another viewer listed a newer save and never recorded it (it ended
    /// before writing, or its write and its withdrawal failed): an older
    /// save is not written over it, and is not said to be kept either.
    #[test]
    fn an_older_save_after_a_newer_save_only_listed_is_not_written_nor_kept() {
        let user = "synthetic.listed-elsewhere";
        let dir = journal_dir("listed-elsewhere");
        let path = dir.join(REMOVALS_FILE);
        change_journal(&path, None, |journal| {
            journal.begin_save(SERVICE, &account("test-grid", user), 300, 300);
        })
        .expect("listed by the other viewer");
        let store = MemoryBackend::default();
        let (done, answers) = crossbeam_channel::unbounded();
        settle(&store, &path, store_job(next_id(), user, 200), &done);
        assert!(matches!(answers.try_recv(), Ok(Done::Stored { kept: false, .. })));
        assert_eq!(login_read_of(&store, user), Some(Read::Missing), "not written");
        // once that save is recorded, an older one is outdated and kept
        change_journal(&path, None, |journal| {
            journal.kept_listed(SERVICE, &account("test-grid", user), 300, 300);
        })
        .expect("recorded");
        settle(&store, &path, store_job(next_id(), user, 250), &done);
        assert!(matches!(answers.try_recv(), Ok(Done::Stored { kept: true, .. })));
        assert_eq!(login_read_of(&store, user), Some(Read::Missing), "still not written");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The store takes the save, then its record cannot be written (the
    /// folder turned read-only): the save stays listed, an older removal in
    /// the file never deletes it, and it answers as kept.
    #[cfg(unix)]
    #[test]
    fn a_save_whose_record_cannot_be_written_is_never_deleted_by_an_older_removal() {
        use std::os::unix::fs::PermissionsExt as _;
        let user = "synthetic.unrecorded";
        let dir = journal_dir("unrecorded");
        let path = dir.join(REMOVALS_FILE);
        let (done, answers) = crossbeam_channel::unbounded();
        change_journal(&path, None, |journal| journal.merge(removal(SERVICE, user, 100))).expect("written");
        drop(store_order(&path));
        // running as root writes all the same: nothing to check then
        let probe = dir.join("probe");
        let store = WaitingBackend {
            store: MemoryBackend::default(),
            on_set: Box::new(|| {
                std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("chmod");
            }),
        };
        settle(&store, &path, store_job(next_id(), user, 200), &done);
        let unwritable = std::fs::write(&probe, b"").is_err();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        assert!(matches!(answers.try_recv(), Ok(Done::Stored { kept: true, .. })));
        if unwritable {
            let journal = read_journal(&path).expect("readable");
            assert_eq!(journal.removals, [removal(SERVICE, user, 100)], "the record was not written");
            assert_eq!(journal.saving.len(), 1, "listed before the store was asked");
            // the next start: the older removal is held, the password stays
            for job in resume(&path) {
                settle(&store.store, &path, job, &done);
            }
            assert_eq!(login_read_of(&store.store, user), Some(Read::Found(HASH.to_owned())));
            // and its own turn in this session deletes nothing either
            let id = next_id();
            remove(&store.store, &path, id, removal(SERVICE, user, 100));
            assert_eq!(login_read_of(&store.store, user), Some(Read::Found(HASH.to_owned())));
            forget_pending(id);
            // a removal asked after the save still does its work, and
            // settles the listing
            remove(&store.store, &path, next_id(), removal(SERVICE, user, 300));
            assert_eq!(login_read_of(&store.store, user), Some(Read::Missing));
            let journal = read_journal(&path).expect("readable");
            assert!(journal.removals.is_empty() && journal.saving.is_empty());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two viewers list saves of one entry in the same millisecond: the
    /// one the store refuses takes out its own listing only, by its id.
    #[test]
    fn a_refused_save_withdraws_its_own_listing_only() {
        let user = "synthetic.same-time";
        let mut journal = Journal::default();
        let older = removal(SERVICE, user, 100);
        journal.merge(older.clone());
        journal.begin_save(SERVICE, &account("test-grid", user), 200, 1);
        journal.begin_save(SERVICE, &account("test-grid", user), 200, 2);
        journal.withdraw_saves(&[2]);
        assert!(journal.held(&older), "the other viewer's save still holds it");
        assert_eq!(journal.saving.iter().map(|saving| saving.op).collect::<Vec<_>>(), [1]);
        // through the worker: another viewer's listing at the same time
        let dir = journal_dir("same-time");
        let path = dir.join(REMOVALS_FILE);
        let at = rebased(200);
        change_journal(&path, None, |journal| {
            journal.merge(older.clone());
            journal.begin_save(SERVICE, &account("test-grid", user), at, 7);
        })
        .expect("listed by the other viewer");
        let locked = MemoryBackend {
            refuse: true,
            ..MemoryBackend::default()
        };
        let (done, answers) = crossbeam_channel::unbounded();
        settle(&locked, &path, store_job(next_id(), user, 200), &done);
        assert!(matches!(answers.try_recv(), Ok(Done::Stored { kept: false, .. })));
        let journal = read_journal(&path).expect("readable");
        assert_eq!(journal.saving.len(), 1);
        assert_eq!((journal.saving[0].op, journal.saving[0].at), (7, at), "the other viewer's");
        assert!(journal.held(&older));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The store refused a save, and its withdrawal could not be written
    /// (the folder turned read-only): it stays queued, and the next change
    /// of the file takes the listing out.
    #[cfg(unix)]
    #[test]
    fn a_withdrawal_that_could_not_be_written_is_written_by_the_next_change() {
        use std::os::unix::fs::PermissionsExt as _;
        let user = "synthetic.withdrawal-later";
        let dir = journal_dir("withdrawal-later");
        let path = dir.join(REMOVALS_FILE);
        change_journal(&path, None, |journal| journal.merge(removal(SERVICE, user, 100))).expect("written");
        drop(store_order(&path));
        let probe = dir.join("probe");
        let store = WaitingBackend {
            store: MemoryBackend {
                refuse: true,
                ..MemoryBackend::default()
            },
            on_set: Box::new(|| {
                std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("chmod");
            }),
        };
        let (done, answers) = crossbeam_channel::unbounded();
        settle(&store, &path, store_job(next_id(), user, 200), &done);
        let unwritable = std::fs::write(&probe, b"").is_err();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        assert!(matches!(answers.try_recv(), Ok(Done::Stored { kept: false, .. })));
        // running as root writes all the same: nothing to check then
        if unwritable {
            let journal = read_journal(&path).expect("readable");
            assert_eq!(journal.saving.len(), 1, "the withdrawal was not written");
            let op = journal.saving[0].op;
            assert!(withdrawals().iter().any(|(file, queued)| *file == path && *queued == op));
            change_journal(&path, None, |_| {}).expect("written now");
            let journal = read_journal(&path).expect("readable");
            assert!(journal.saving.is_empty(), "taken out at the next change");
            assert!(resume(&path).len() == 1, "the older removal applies again");
            assert!(!withdrawals().iter().any(|(file, _)| *file == path), "nothing left to retry");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_refused_or_given_up_by_the_exit_leaves_the_older_removals_to_apply() {
        let user = "synthetic.save-given-up";
        let dir = journal_dir("save-given-up");
        let path = dir.join(REMOVALS_FILE);
        let (done, answers) = crossbeam_channel::unbounded();
        change_journal(&path, None, |journal| journal.merge(removal(MFA_SERVICE, user, 100))).expect("written");
        let write = |id| Job::Write {
            id,
            service: MFA_SERVICE,
            grid: "test-grid".into(),
            username: user.into(),
            value: "synthetic-authorization".into(),
            asked: 200,
        };
        // refused by the store: withdrawn
        let locked = MemoryBackend {
            refuse: true,
            ..MemoryBackend::default()
        };
        let id = next_id();
        settle(&locked, &path, write(id), &done);
        assert!(matches!(answers.try_recv(), Ok(Done::Written { id: answered, settled: false }) if answered == id));
        let journal = read_journal(&path).expect("readable");
        assert!(journal.saving.is_empty() && journal.removals.len() == 1);
        // given up by the exit while the store waits: withdrawn by the exit,
        // and not recorded once the store answers
        let id = next_id();
        let store = WaitingBackend {
            store: MemoryBackend::default(),
            on_set: Box::new(|| {
                // as `save_unsaved` does
                change_journal(&path, None, |_| {
                    let mut waiting = saving();
                    let index = waiting.iter().position(|(job, _)| *job == id).expect("listed and waiting");
                    let (_, op) = waiting.remove(index);
                    drop(waiting);
                    withdrawals().push((path.clone(), op));
                })
                .expect("withdrawn");
            }),
        };
        settle(&store, &path, write(id), &done);
        assert!(matches!(answers.try_recv(), Ok(Done::Written { id: answered, settled: false }) if answered == id));
        let journal = read_journal(&path).expect("readable");
        assert!(journal.saving.is_empty() && journal.last.is_empty());
        assert_eq!(journal.removals, [removal(MFA_SERVICE, user, 100)]);
        // taken and recorded: settled, the older removal goes
        let id = next_id();
        settle(&store.store, &path, write(id), &done);
        assert!(matches!(answers.try_recv(), Ok(Done::Written { id: answered, settled: true }) if answered == id));
        assert!(read_journal(&path).expect("readable").removals.is_empty());
        assert!(!saving().iter().any(|(job, _)| *job == id));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A removal whose file cannot be read cannot tell whether another
    /// viewer saved the entry after it: it waits, for the exit and the
    /// next start, and deletes nothing.
    #[cfg(unix)]
    #[test]
    fn a_removal_whose_file_cannot_be_read_waits() {
        use std::os::unix::fs::PermissionsExt as _;
        let user = "synthetic.removal-unread";
        let dir = journal_dir("removal-unread");
        let path = dir.join(REMOVALS_FILE);
        let store = MemoryBackend::default();
        store.set(SERVICE, "test-grid", user, HASH);
        // another viewer's later save, recorded
        change_journal(&path, None, |journal| journal.kept(SERVICE, &account("test-grid", user), 300)).expect("written");
        drop(store_order(&path));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).expect("chmod");
        // running as root opens it all the same: nothing to check then
        if std::fs::File::open(&path).is_err() {
            let id = next_id();
            pending().push(Pending {
                id,
                removal: removal(SERVICE, user, 200),
                saved: false,
            });
            remove(&store, &path, id, removal(SERVICE, user, 200));
            assert_eq!(login_read_of(&store, user), Some(Read::Found(HASH.to_owned())));
            assert!(
                pending().iter().any(|pending| pending.id == id && !pending.saved),
                "still pending, for the exit's file"
            );
            forget_pending(id);
        }
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        // readable again: the later save cancels it
        remove(&store, &path, next_id(), removal(SERVICE, user, 200));
        assert_eq!(login_read_of(&store, user), Some(Read::Found(HASH.to_owned())));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_removals_left_by_earlier_sessions_are_read_once_per_start() {
        let resumed = std::sync::atomic::AtomicBool::new(false);
        assert!(first_resume(&resumed));
        // the login screen focused again, after a dismissed unlock dialog
        for _ in 0..3 {
            assert!(!first_resume(&resumed));
        }
    }

    #[test]
    fn every_request_names_what_it_asks_without_the_account() {
        let read = Job::Read {
            id: 7,
            grid: "test-grid".into(),
            username: "synthetic.secret-name".into(),
            password: true,
            mfa: false,
            fresh: true,
        };
        assert_eq!(read.describe(), "request 7: read (password true, 2FA authorization false)");
        let replay = Job::Remove {
            id: 8,
            service: MFA_SERVICE,
            grid: "test-grid".into(),
            username: "synthetic.secret-name".into(),
            asked: 1,
            replayed: true,
        };
        assert!(replay.describe().contains("left by an earlier session"));
        let save = Job::Store {
            id: 9,
            grid: "test-grid".into(),
            username: "synthetic.secret-name".into(),
            hash: HASH.into(),
            asked: 1,
        };
        for job in [read, replay, save, Job::Resume] {
            let line = job.describe();
            assert!(
                !line.contains("synthetic.secret-name") && !line.contains("test-grid") && !line.contains(HASH),
                "{line}"
            );
        }
        // every answer too, a refusal included, and never what was found
        let answer = |password, mfa| LoginRead { id: 7, password, mfa }.describe();
        assert_eq!(
            answer(None, Some(Read::Refused)),
            "answered: password not asked, 2FA authorization refused"
        );
        assert_eq!(
            answer(Some(Read::Refused), None),
            "answered: password refused, 2FA authorization not asked"
        );
        let found = answer(
            Some(Read::Found(HASH.to_owned())),
            Some(Read::Found(MfaAuthorization::renewed("synthetic-mfa-secret".into(), None, 1))),
        );
        assert_eq!(found, "answered: password found, 2FA authorization found");
        assert_eq!(
            answer(Some(Read::Missing), Some(Read::Missing)),
            "answered: password none kept, 2FA authorization none kept"
        );
    }

    #[test]
    fn the_first_versions_file_is_read_with_its_removals_older_than_any_save() {
        let first = br#"[{"service":"Aurora Viewer","grid":"test-grid","username":"synthetic.resident"}]"#;
        let mut journal = parse_journal(first).expect("parsed");
        assert_eq!(journal.removals, [removal(SERVICE, "synthetic.resident", 0)]);
        assert!(journal.last.is_empty());
        assert_eq!(journal.latest(), 0);
        assert!(!journal.cancels(&journal.removals[0]));
        journal.kept(MFA_SERVICE, &account("test-grid", "synthetic.resident"), 1);
        assert!(!journal.cancels(&journal.removals[0]), "another service's save");
        journal.kept(SERVICE, &account("test-grid", "synthetic.resident"), 1);
        assert!(journal.removals.is_empty());
        assert_eq!(parse_journal(b"[]"), Some(Journal::default()));
    }

    #[test]
    fn a_save_cancels_the_older_removals_of_its_entry_only() {
        for service in [SERVICE, MFA_SERVICE] {
            let other = if service == SERVICE { MFA_SERVICE } else { SERVICE };
            let written = account("test-grid", "synthetic.resident");
            let pending = |id, removal| Pending { id, removal, saved: false };
            let mut removals = vec![
                pending(1, removal(service, "synthetic.resident", 1)),
                pending(2, removal(other, "synthetic.resident", 2)),
                pending(3, removal(service, "synthetic.other", 3)),
                // asked after the save (b4eb0b679): it still applies
                pending(5, removal(service, "Synthetic.Resident", 5)),
            ];
            supersede(&mut removals, 4, service, &written);
            let ids: Vec<u64> = removals.iter().map(|pending| pending.id).collect();
            assert_eq!(ids, [2, 3, 5], "{service}");
            // the same in the file, by the times asked
            let mut journal = Journal {
                removals: removals.iter().map(|pending| pending.removal.clone()).collect(),
                ..Journal::default()
            };
            journal.removals.insert(0, removal(service, "synthetic.resident", 1));
            journal.kept(service, &written, 4);
            let asked: Vec<u64> = journal.removals.iter().map(|removal| removal.asked).collect();
            assert_eq!(asked, [2, 3, 5], "{service}");
            assert!(journal.cancels(&removal(service, "synthetic.resident", 3)));
            // asked at the same time in two viewers: the save wins
            assert!(journal.cancels(&removal(service, "synthetic.resident", 4)));
            assert!(!journal.cancels(&removal(service, "synthetic.resident", 5)));
            // a later removal done: a save asked before it, late, is not
            // written; one asked after it is
            journal.removed(&removal(service, "synthetic.resident", 5));
            assert!(journal.newer_than(service, &written, 4) == Some(Newer::Removal));
            assert!(journal.newer_than(service, &written, 5).is_none(), "a tie goes to the save");
            assert!(journal.newer_than(other, &written, 4).is_none());
            assert_eq!(journal.latest(), 5);
            // a save asked before another viewer's newer one is not written
            // over it either
            journal.kept(service, &written, 8);
            assert!(journal.newer_than(service, &written, 6) == Some(Newer::Save));
            assert_eq!(journal.latest(), 8);
        }
    }

    fn remove_job(id: u64, username: &str, asked: u64) -> Job {
        Job::Remove {
            id,
            service: SERVICE,
            grid: "test-grid".into(),
            username: username.into(),
            asked,
            replayed: false,
        }
    }

    fn pending_ids(username: &str) -> Vec<u64> {
        pending()
            .iter()
            .filter(|pending| pending.removal.username == username)
            .map(|pending| pending.id)
            .collect()
    }

    /// Viewer one's removal is refused (a locked store), viewer two then
    /// saves the same password: neither the first's exit nor the next start
    /// deletes it; a removal asked after the save still does.
    #[test]
    fn a_removal_refused_in_one_viewer_does_not_delete_a_later_save_of_another() {
        let user = "synthetic.journal-viewers";
        let dir = journal_dir("viewers");
        let path = dir.join(REMOVALS_FILE);
        let (done, answers) = crossbeam_channel::unbounded();
        let locked = MemoryBackend {
            refuse: true,
            ..MemoryBackend::default()
        };
        let store = MemoryBackend::default();
        // viewer one: the removal refused goes to the file at once
        let first = next_id();
        let forget = remove_job(first, user, 100);
        pending().push(Pending {
            id: first,
            removal: removal(SERVICE, user, 100),
            saved: false,
        });
        settle(&locked, &path, forget, &done);
        assert_eq!(read_journal(&path).expect("readable").removals, [removal(SERVICE, user, 100)]);
        assert!(pending().iter().any(|pending| pending.id == first && pending.saved));
        // viewer two keeps a save of it, asked later
        let save = Job::Store {
            id: next_id(),
            grid: "test-grid".into(),
            username: user.into(),
            hash: HASH.into(),
            asked: 200,
        };
        settle(&store, &path, save, &done);
        assert!(matches!(answers.try_recv(), Ok(Done::Stored { kept: true, .. })));
        assert!(read_journal(&path).expect("readable").removals.is_empty());
        // viewer one's exit: its removal is cancelled, not written back
        change_journal(&path, None, |journal| journal.merge(removal(SERVICE, user, 100))).expect("written");
        assert!(read_journal(&path).expect("readable").removals.is_empty());
        // and its turn on the worker deletes nothing
        settle(&store, &path, remove_job(first, user, 100), &done);
        assert_eq!(login_read_of(&store, user), Some(Read::Found(HASH.to_owned())));
        assert!(pending_ids(user).is_empty());
        // the next start: nothing to replay
        settle(&store, &path, Job::Resume, &done);
        assert_eq!(login_read_of(&store, user), Some(Read::Found(HASH.to_owned())));
        // a removal asked after the save does its work
        let later = next_id();
        pending().push(Pending {
            id: later,
            removal: removal(SERVICE, user, 300),
            saved: false,
        });
        settle(&store, &path, remove_job(later, user, 300), &done);
        assert_eq!(login_read_of(&store, user), Some(Read::Missing));
        assert!(pending_ids(user).is_empty());
        assert!(read_journal(&path).expect("readable").removals.is_empty());
        // a save asked before that removal, late on another viewer's
        // worker: not written, and said as not kept
        let late = |asked| Job::Store {
            id: next_id(),
            grid: "test-grid".into(),
            username: user.into(),
            hash: HASH.into(),
            asked,
        };
        settle(&store, &path, late(250), &done);
        assert!(matches!(answers.try_recv(), Ok(Done::Stored { kept: false, .. })));
        assert_eq!(login_read_of(&store, user), Some(Read::Missing));
        settle(&store, &path, late(400), &done);
        assert!(matches!(answers.try_recv(), Ok(Done::Stored { kept: true, .. })));
        assert_eq!(login_read_of(&store, user), Some(Read::Found(HASH.to_owned())));
        // an older save that comes late does not write over the newer one
        let older = Job::Store {
            id: next_id(),
            grid: "test-grid".into(),
            username: user.into(),
            hash: "$1$00000000000000000000000000000000".into(),
            asked: 350,
        };
        settle(&store, &path, older, &done);
        assert!(matches!(answers.try_recv(), Ok(Done::Stored { kept: true, .. })));
        assert_eq!(login_read_of(&store, user), Some(Read::Found(HASH.to_owned())));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn login_read_of(backend: &MemoryBackend, user: &str) -> Option<Read<String>> {
        match run(
            backend,
            Job::Read {
                id: 1,
                grid: "test-grid".into(),
                username: user.into(),
                password: true,
                mfa: false,
                fresh: true,
            },
            0,
        ) {
            Some(Done::Read(read)) => read.password,
            _ => None,
        }
    }

    #[test]
    fn the_start_replays_each_entry_once_and_not_what_this_session_already_has() {
        let user = "synthetic.journal-resume";
        let journal = Journal {
            removals: vec![
                removal(SERVICE, user, 1),
                removal(SERVICE, user, 2),
                removal(MFA_SERVICE, user, 3),
                removal("Another Service", user, 4),
            ],
            ..Journal::default()
        };
        let mut removals = Vec::new();
        let jobs = resumed(&journal, &mut removals);
        let services: Vec<&str> = jobs
            .iter()
            .map(|job| match job {
                Job::Remove {
                    service, asked, replayed, ..
                } => {
                    assert!(*asked == 1 || *asked == 3, "the time asked travels with it");
                    assert!(*replayed);
                    *service
                }
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(services, [SERVICE, MFA_SERVICE]);
        assert!(removals.iter().all(|pending| pending.saved));
        // the login screen shown again: nothing queued twice
        assert!(resumed(&journal, &mut removals).is_empty());
    }

    #[test]
    fn a_replayed_removal_keeps_its_own_time() {
        let user = "synthetic.journal-replay";
        let dir = journal_dir("replay");
        let path = dir.join(REMOVALS_FILE);
        let (done, answers) = crossbeam_channel::unbounded();
        let store = MemoryBackend::default();
        store.set(SERVICE, "test-grid", user, HASH);
        // left by an earlier session, with another entry's newer time
        change_journal(&path, None, |journal| {
            journal.merge(removal(SERVICE, user, 100));
            journal.kept(SERVICE, &account("test-grid", "synthetic.journal-other"), 300);
        })
        .expect("written");
        for job in resume(&path) {
            settle(&store, &path, job, &done);
        }
        assert_eq!(login_read_of(&store, user), Some(Read::Missing));
        // done as asked at 100: a save another viewer asked at 200 still
        // comes after it
        let journal = read_journal(&path).expect("readable");
        assert!(journal.removals.is_empty());
        assert!(journal.newer_than(SERVICE, &account("test-grid", user), 200).is_none());
        let save = Job::Store {
            id: next_id(),
            grid: "test-grid".into(),
            username: user.into(),
            hash: HASH.into(),
            asked: 200,
        };
        settle(&store, &path, save, &done);
        assert!(matches!(answers.try_recv(), Ok(Done::Stored { kept: true, .. })));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_exit_waits_for_the_files_lock_until_its_deadline_only() {
        let dir = journal_dir("lock");
        let path = dir.join(REMOVALS_FILE);
        let held = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_extension("lock"))
            .expect("lock file");
        held.lock().expect("held by another viewer");
        let start = std::time::Instant::now();
        let deadline = start + std::time::Duration::from_millis(60);
        let err = change_journal(&path, Some(deadline), |journal| {
            journal.merge(removal(SERVICE, "synthetic.lock", 1))
        })
        .expect_err("the lock is held");
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
        assert!(!path.exists());
        held.unlock().expect("released");
        change_journal(&path, Some(std::time::Instant::now()), |journal| {
            journal.merge(removal(SERVICE, "synthetic.lock", 1))
        })
        .expect("free again");
        assert_eq!(read_journal(&path).expect("readable").removals.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_job_no_thread_can_run_is_answered_as_refused() {
        let read = |password, mfa| match refused(Job::Read {
            id: 9,
            grid: "test-grid".into(),
            username: "synthetic.resident".into(),
            password,
            mfa,
            fresh: true,
        }) {
            Some(Done::Read(read)) => (read.id, read.password, read.mfa),
            _ => panic!("not a read"),
        };
        // as `run` does: no second refusal for the authorization
        assert_eq!(read(true, true), (9, Some(Read::Refused), None));
        assert_eq!(read(false, true), (9, None, Some(Read::Refused)));
        let store = Job::Store {
            id: 4,
            grid: "test-grid".into(),
            username: "synthetic.resident".into(),
            hash: HASH.into(),
            asked: 1,
        };
        assert!(matches!(refused(store), Some(Done::Stored { id: 4, kept: false })));
        // a removal stays pending, for the exit's file
        assert!(refused(remove_job(5, "synthetic.resident", 1)).is_none());
        assert!(refused(Job::Resume).is_none());
    }

    #[test]
    fn a_session_asks_after_everything_the_file_named_at_its_start() {
        // the computer's clock set back since: the file's newest time is
        // the floor
        assert_eq!(shifted(100, 0, 100), 100);
        assert_eq!(shifted(900, 500, 900), 900);
        // every request of the session moved by the same amount: a save
        // then a forget asked before the file was read keep their order
        let (save, forget) = (shifted(100, 500, 100), shifted(101, 500, 100));
        assert_eq!((save, forget), (501, 502));
        let mut journal = Journal::default();
        journal.kept(SERVICE, &account("test-grid", "synthetic.resident"), save);
        assert!(!journal.cancels(&removal(SERVICE, "synthetic.resident", forget)));
        // only a file ahead of the clock moves them: another viewer's
        // newer time, written while this one started, does not
        assert_eq!(floor_of(800, 1_000), 0);
        assert_eq!(floor_of(1_000, 1_000), 0, "the same moment");
        assert_eq!(floor_of(1_000 + SET_BACK, 1_000), 0);
        assert_eq!(floor_of(1_001 + SET_BACK, 1_000), 1_001 + SET_BACK);
        let journal = Journal {
            removals: vec![removal(SERVICE, "synthetic.resident", 700)],
            last: vec![Last {
                service: SERVICE.into(),
                account: account("test-grid", "synthetic.other"),
                at: 800,
                removed: false,
            }],
            ..Journal::default()
        };
        assert_eq!(journal.latest(), 800);
    }

    #[test]
    fn requests_are_stamped_in_their_order() {
        let stamps: Vec<u64> = (0..100).map(|_| stamp()).collect();
        assert!(stamps.windows(2).all(|pair| pair[0] < pair[1]));
    }

    /// The services `open_entry` was asked for, once a test process of its
    /// own set the list: the system's store is not touched there.
    pub(super) static OPENED: std::sync::OnceLock<std::sync::Mutex<Vec<String>>> = std::sync::OnceLock::new();

    /// Set in the processes the next test starts.
    const DOOR_ALONE: &str = "AURORA_TEST_CREDENTIAL_DOOR";

    /// In a demo nothing opens an entry of the user's; outside it, the same
    /// calls open each of them. In processes of their own: the demo is a
    /// variable of the whole process. The proxy's and GitHub's entries have
    /// no made-up name, so they are only read here: a caller that went
    /// around `open_entry` again would reach the real ones.
    #[test]
    fn the_demo_opens_none_of_the_users_entries() {
        if std::env::var_os(DOOR_ALONE).is_some() {
            OPENED.set(std::sync::Mutex::default()).expect("set once");
            let (grid, user) = ("test-grid", "aurora-selftest");
            request_read(grid, user, true, true, true);
            store(grid, user, "$1$00000000000000000000000000000000");
            forget(grid, user);
            store_mfa(grid, user, &MfaAuthorization::renewed("synthetic-mfa".into(), None, now()));
            forget_mfa(grid, user);
            assert!(finish_for_exit(std::time::Duration::from_secs(60)), "the requests end");
            assert_eq!(proxy_username(), None);
            assert!(!crate::crash::github::Session::new(false).connected());
            let opened: std::collections::BTreeSet<_> = OPENED.get().expect("set above").lock().expect("the list").drain(..).collect();
            println!("opened: {opened:?}");
            return;
        }
        let path = format!("{}::the_demo_opens_none_of_the_users_entries", module_path!());
        let test = path.split_once("::").map_or(&*path, |(_, rest)| rest);
        let all = "opened: {\"Aurora Viewer\", \"Aurora Viewer GitHub\", \"Aurora Viewer MFA\", \"Aurora Viewer Proxy\"}";
        for (demo, expected) in [(false, all), (true, "opened: {}")] {
            let mut command = std::process::Command::new(std::env::current_exe().expect("the test binary"));
            command
                .args([test, "--exact", "--test-threads=1", "--nocapture"])
                .env(DOOR_ALONE, "1")
                .env_remove("AURORA_DEMO");
            if demo {
                command.env("AURORA_DEMO", "1");
            }
            let run = command.output().expect("the test binary starts");
            let out = String::from_utf8_lossy(&run.stdout);
            assert!(run.status.success(), "demo {demo}: {out}\n{}", String::from_utf8_lossy(&run.stderr));
            assert!(out.contains(expected), "demo {demo}, expected {expected}: {out}");
        }
    }

    /// Real round trip through the system store (run by hand:
    /// `cargo test --workspace credentials -- --ignored`).
    #[test]
    #[ignore]
    fn store_round_trip() {
        let (grid, user) = ("test-grid", "aurora-selftest");
        let h = "$1$00000000000000000000000000000000";
        assert!(KeyringBackend.set(SERVICE, grid, user, h));
        assert_eq!(KeyringBackend.get(SERVICE, grid, user), Read::Found(h.to_owned()));
        KeyringBackend.delete(SERVICE, grid, user);
        assert_eq!(KeyringBackend.get(SERVICE, grid, user), Read::Missing);
    }
}
