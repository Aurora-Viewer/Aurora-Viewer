// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llxml/llcontrol.cpp, newview/llinventorymodel.cpp,
//   newview/llinventorymodel.h
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The user's files written off the frame thread. A write flushes the file
//! to the disk (atomic_file.rs, #1809), a few milliseconds and more on a
//! busy disk, and waits up to 2 s on Windows while another program holds
//! the file: on the frame thread it stalls the display, and at exit it held
//! a closing viewer frozen inside the inventory cache's write for over a
//! minute (#3466). The callers hand the write here and go on:
//!
//! - the saves of one file are written in the order they were asked, by one
//!   thread at a time, so an older state never lands after a newer one;
//! - [`replace`]: a save that writes the whole file drops the saves of that
//!   file not started yet, which held an older state of it;
//! - [`change`]: a save that changes the file from what it holds (read,
//!   change, write) runs after every save of the file asked before it;
//! - [`in_turn`]: work tied to the file's saves that a newer save does not
//!   make useless (a reply to a caller, another file whose steps must follow
//!   this one's saves) runs after every save of the file asked before it,
//!   and is never dropped;
//! - each file with saves waiting has a thread of its own, which ends once
//!   they are written: a file held for 2 s, or a large cache file, never
//!   holds the saves of the others back;
//! - [`wait`] before the viewer ends, [`wait_for`] before a file is read
//!   back, each with a bound: a disk that does not answer never keeps the
//!   viewer from closing;
//! - a file whose thread cannot start (the system refuses one: out of
//!   memory or of threads) keeps its saves, in their order, and its thread
//!   is tried again at the next save asked, while a wait runs and at
//!   [`retry`]: the caller, often the frame thread, never writes them. Only
//!   the exit's [`wait`], as a last resort, writes them itself, within its
//!   bound;
//! - [`ticket`]: a write made by a thread of its own (the social history's
//!   worker) takes its place among the saves of its file, and the saves
//!   asked after it wait until it is dropped. No thread waits for it: the
//!   file's thread stops there, and the saves after it run on the thread
//!   that drops it.
//!
//! A save reports its own failure (a log line, or a message it hands back
//! to the frame through a channel of its own): the queue only orders them.
//! A save held for want of a thread answers late, once a thread starts (or
//! never, when the exit writes it): every caller polls its answer without
//! blocking (`try_recv`, `login_accounts::answer`), none waits for it.
//! Aurora's own: the Legacy Viewer writes these files on its main thread
//! (LLControlGroup::saveToFile, indra/llxml/llcontrol.cpp;
//! LLInventoryModel::saveToFile, indra/newview/llinventorymodel.cpp). The
//! files and what they hold are the same.
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

type Job = Box<dyn FnOnce() + Send>;

/// How a save stands against the newer ones of its file.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Writes the whole file: drops the saves not started yet ([`replace`]).
    Whole,
    /// Changes the file: dropped by a newer whole-file save ([`change`]).
    Change,
    /// Never dropped ([`in_turn`]).
    InTurn,
}

/// How long a read of a file waits for the saves of it still under way
/// ([`wait_for`]): a flush and the 2 s a held file may take on Windows
/// (atomic_file.rs). Nothing is waited for when the file has none, the
/// usual case: the saves of a logout are long written when the next login
/// reads the files back.
pub const BEFORE_READ: Duration = Duration::from_secs(3);

/// How often a wait tries again to start the thread of a file that has
/// none.
const RETRY: Duration = Duration::from_millis(50);

/// A save not started yet, or the place of a [`Ticket`] among them.
enum Entry {
    Save(Kind, Job),
    Ticket(u64),
}

#[derive(Default)]
struct State {
    /// The files with saves left, each the saves not started yet. A file is
    /// listed for as long as its thread runs or a ticket holds it: until its
    /// last save is written.
    files: HashMap<PathBuf, VecDeque<Entry>>,
    /// The files whose thread stopped at a ticket still held: no thread
    /// runs them, the ticket's drop goes on with their saves. Never in
    /// `no_thread` meanwhile.
    parked: HashMap<PathBuf, u64>,
    /// The tickets dropped before their file's thread reached them.
    released: HashSet<u64>,
    next_ticket: u64,
    /// The files listed whose thread is not started: just asked, or refused
    /// by the system and kept until one starts.
    no_thread: Vec<PathBuf>,
    /// The last thread asked was refused (logged once until one starts).
    refused: bool,
    /// After a refusal, when a wait may try the threads again: the waits
    /// that wake each other try them once per [`RETRY`] between them all.
    retry_at: Option<Instant>,
}

#[derive(Default)]
struct Saves {
    state: Mutex<State>,
    /// A file's last save was written.
    done: Condvar,
    /// The tests' stand-in for a system that refuses threads, and the
    /// threads it refused.
    #[cfg(test)]
    refuse_threads: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    refused_threads: std::sync::atomic::AtomicUsize,
}

/// Write the whole file at `path` with `job`, after its saves under way;
/// its saves not started yet are dropped.
pub fn replace(path: impl Into<PathBuf>, job: impl FnOnce() + Send + 'static) {
    queue(saves(), path.into(), Kind::Whole, Box::new(job));
}

/// Change the file at `path` with `job`, after every save of it asked
/// before.
pub fn change(path: impl Into<PathBuf>, job: impl FnOnce() + Send + 'static) {
    queue(saves(), path.into(), Kind::Change, Box::new(job));
}

/// Run `job` on the save thread of `path`, after every save of it asked
/// before, and never drop it for a newer save: it does more than write a
/// state of the file that a newer one replaces. Held for want of a thread
/// like any save, never run on the caller: it answers once one starts (or
/// at exit, when [`wait`] writes the saves left).
pub fn in_turn(path: impl Into<PathBuf>, job: impl FnOnce() + Send + 'static) {
    queue(saves(), path.into(), Kind::InTurn, Box::new(job));
}

/// Hold the saves of `path` asked from now on until the ticket is dropped:
/// a write made elsewhere, ordered among them. The waits of this module
/// count it as a save under way. Nothing waits for it on a thread: a ticket
/// still held when its turn comes stops its file's thread, and the thread
/// that drops it writes the saves after it.
#[must_use = "the saves of the file wait until the ticket is dropped"]
pub fn ticket(path: impl Into<PathBuf>) -> Ticket {
    saves().ticket(path.into())
}

/// The place of a write in the saves of its file ([`ticket`]).
pub struct Ticket {
    saves: Arc<Saves>,
    path: PathBuf,
    id: u64,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        let mut state = self.saves.lock();
        if state.parked.get(&self.path) == Some(&self.id) {
            state.parked.remove(&self.path);
            drop(state);
            // its thread stopped here: the saves after it are written now
            self.saves.run(&self.path, None);
        } else {
            state.released.insert(self.id);
        }
    }
}

/// Try again to start the threads the system refused: for a thread that
/// waits by its own means for a save to run (the social history's worker),
/// or a frame that comes back to a file [`waiting`]. Waits for nothing.
pub fn retry() {
    let saves = saves();
    drop(saves.start(saves.lock(), true));
}

/// Until every save asked is written, `timeout` at most: before the viewer
/// ends. The saves of a file with no thread are written here, the last
/// resort, while the time lasts: none starts once it has passed, but one
/// begun is not cut short. The files left are logged.
pub fn wait(timeout: Duration) -> bool {
    let left = saves().wait(None, timeout, true);
    if !left.is_empty() {
        log::warn!("saves: not written within {timeout:?}: {}", names(&left));
    }
    left.is_empty()
}

/// At exit, until `path` has no save left, `timeout` at most, as [`wait`]
/// does for every file: a save of it with no thread is written here, the
/// last resort. For an answer the exit waits for from the saves of one
/// file (the safe graphics' steps, on the settings' queue), before the
/// exit's [`wait`] and within its bound: without a thread, nothing else
/// would give it in that time. Whether none is left; nothing is logged, the
/// caller says what was not answered.
pub fn wait_for_at_exit(path: &Path, timeout: Duration) -> bool {
    saves().wait(Some(path), timeout, true).is_empty()
}

/// Until `path` has no save left, `timeout` at most: before it is read
/// back. Nothing to wait for when it has none. Never from one of its own
/// saves, which would wait for itself. A save with no thread is never
/// written here: its thread is only tried again.
pub fn wait_for(path: &Path, timeout: Duration) -> bool {
    let left = saves().wait(Some(path), timeout, false);
    if !left.is_empty() {
        log::warn!("saves: {} read before its save was written", names(&left));
    }
    left.is_empty()
}

/// `path` has a save not written yet: for a read on the frame thread, which
/// comes back later instead of waiting ([`wait_for`]).
pub fn waiting(path: &Path) -> bool {
    !Saves::left(&saves().lock(), Some(path)).is_empty()
}

fn names(paths: &[PathBuf]) -> String {
    let names: Vec<_> = paths.iter().map(|p| name(p)).collect();
    names.join(", ")
}

fn name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

fn saves() -> &'static Arc<Saves> {
    static SAVES: OnceLock<Arc<Saves>> = OnceLock::new();
    SAVES.get_or_init(Default::default)
}

fn queue(saves: &Arc<Saves>, path: PathBuf, kind: Kind, job: Job) {
    let mut stale = VecDeque::new();
    let mut state = saves.lock();
    if let Some(waiting) = state.files.get_mut(&path) {
        // its thread (running, or to be started) takes it, or the ticket
        // that holds it does
        if kind == Kind::Whole {
            // a ticket is a write of its own, not an older state of the file
            (*waiting, stale) = std::mem::take(waiting)
                .into_iter()
                .partition(|entry| matches!(entry, Entry::Ticket(_) | Entry::Save(Kind::InTurn, _)));
        }
        waiting.push_back(Entry::Save(kind, job));
    } else {
        state.files.insert(path.clone(), VecDeque::from([Entry::Save(kind, job)]));
        state.no_thread.push(path);
    }
    // this file's thread, and those refused before
    drop(saves.start(state, false));
    // dropped out of the lock: what a save captured may drop a ticket
    drop(stale);
}

impl Saves {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// A thread for each file that has none; the files the system refuses
    /// one keep their saves for the next try. Never writes them here.
    /// `paced` (a wait's retry): not before `retry_at`; a save asked always
    /// tries.
    fn start<'a>(self: &'a Arc<Self>, mut state: MutexGuard<'a, State>, paced: bool) -> MutexGuard<'a, State> {
        if state.no_thread.is_empty() || paced && state.retry_at.is_some_and(|at| Instant::now() < at) {
            return state;
        }
        // taken out of the list while their threads start: nothing else
        // starts one for them meanwhile, and a save asked meanwhile joins
        // its file's queue
        let mut pending = std::mem::take(&mut state.no_thread);
        drop(state);
        let mut refusal = None;
        while let Some(path) = pending.pop() {
            if let Err(e) = self.spawn(path.clone()) {
                pending.push(path);
                refusal = Some(e);
                // the next ones would be refused too
                break;
            }
        }
        let mut state = self.lock();
        match refusal {
            Some(e) => {
                if !state.refused {
                    log::warn!(
                        "saves: no thread for {}, kept until one starts (not written on the caller): {e}",
                        names(&pending)
                    );
                }
                state.refused = true;
                state.retry_at = Some(Instant::now() + RETRY);
                state.no_thread.append(&mut pending);
                // a wait that saw them starting tries again (or, at exit,
                // writes them)
                self.done.notify_all();
            }
            // (another start, refused meanwhile, keeps its pace and its log)
            None if state.no_thread.is_empty() => {
                if state.refused {
                    log::info!("saves: save threads start again");
                }
                state.refused = false;
                state.retry_at = None;
            }
            None => {}
        }
        state
    }

    fn spawn(self: &Arc<Self>, path: PathBuf) -> std::io::Result<()> {
        #[cfg(test)]
        if self.refuse_threads.load(std::sync::atomic::Ordering::SeqCst) {
            self.refused_threads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            return Err(std::io::Error::other("refused by the test"));
        }
        let worker = Arc::clone(self);
        std::thread::Builder::new()
            .name("aurora-save".into())
            .spawn(move || worker.run(&path, None))
            .map(drop)
    }

    fn ticket(self: &Arc<Self>, path: PathBuf) -> Ticket {
        let mut state = self.lock();
        let id = state.next_ticket;
        state.next_ticket += 1;
        if let Some(waiting) = state.files.get_mut(&path) {
            waiting.push_back(Entry::Ticket(id));
        } else {
            // nothing before it: its turn has come, with no thread to stop
            state.files.insert(path.clone(), VecDeque::new());
            state.parked.insert(path.clone(), id);
        }
        Ticket {
            saves: Arc::clone(self),
            path,
            id,
        }
    }

    /// Write the saves of `path` until none is left, or until `until`
    /// passes: the saves left then wait for a thread again. Stops too at a
    /// ticket still held, which goes on with the saves once dropped.
    fn run(&self, path: &Path, until: Option<Instant>) {
        loop {
            let job = {
                let mut state = self.lock();
                let waiting = state.files.get(path).is_some_and(|waiting| !waiting.is_empty());
                if waiting && until.is_some_and(|until| Instant::now() >= until) {
                    state.no_thread.push(path.to_path_buf());
                    // another wait tries its thread again
                    self.done.notify_all();
                    return;
                }
                match state.files.get_mut(path).and_then(VecDeque::pop_front) {
                    Some(Entry::Save(_, job)) => job,
                    Some(Entry::Ticket(id)) => {
                        if state.released.remove(&id) {
                            continue;
                        }
                        state.parked.insert(path.to_path_buf(), id);
                        return;
                    }
                    None => {
                        state.files.remove(path);
                        self.done.notify_all();
                        return;
                    }
                }
            };
            // (a panic is logged by the hook; the next saves still go)
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
        }
    }

    /// The files with saves left: `path`, or every file.
    fn left(state: &State, path: Option<&Path>) -> Vec<PathBuf> {
        match path {
            Some(path) => state.files.get_key_value(path).map(|(p, _)| p.clone()).into_iter().collect(),
            None => state.files.keys().cloned().collect(),
        }
    }

    /// Until `path` (or every file) has no save left, `timeout` at most:
    /// the files still waiting. The threads refused before are tried again
    /// meanwhile; `at_exit`, a file still refused one is written here.
    fn wait(self: &Arc<Self>, path: Option<&Path>, timeout: Duration, at_exit: bool) -> Vec<PathBuf> {
        let deadline = Instant::now() + timeout;
        let mut state = self.lock();
        loop {
            let mut left = Self::left(&state, path);
            if !left.is_empty() && Instant::now() < deadline && !state.no_thread.is_empty() {
                // read again after: `start` lets the lock go, and what is
                // left must be read under the lock the sleep below lets go,
                // so that no save written meanwhile is missed
                state = self.start(state, true);
                left = Self::left(&state, path);
            }
            let time = deadline.saturating_duration_since(Instant::now());
            if left.is_empty() || time.is_zero() {
                return left;
            }
            let stalled = state.no_thread.iter().position(|p| left.contains(p));
            if let Some(at) = stalled
                && at_exit
            {
                // the last resort: no thread will write it before the end
                let stalled = state.no_thread.swap_remove(at);
                drop(state);
                log::warn!("saves: no thread at exit, {} written on the caller", name(&stalled));
                self.run(&stalled, Some(deadline));
                state = self.lock();
                continue;
            }
            let nap = if stalled.is_some() { time.min(RETRY) } else { time };
            state = self
                .done
                .wait_timeout(state, nap)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind, Saves, queue};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Barrier, Mutex};
    use std::thread::ThreadId;
    use std::time::{Duration, Instant};

    const LONG: Duration = Duration::from_secs(10);

    /// A save that notes `n` in `written` once it runs.
    fn note(written: &Arc<Mutex<Vec<u32>>>, n: u32) -> Box<dyn FnOnce() + Send> {
        let written = Arc::clone(written);
        Box::new(move || written.lock().expect("written").push(n))
    }

    /// A save that holds its file's thread until the test lets it go.
    fn held(written: &Arc<Mutex<Vec<u32>>>, n: u32) -> (Box<dyn FnOnce() + Send>, Arc<Barrier>, Arc<Barrier>) {
        let (started, gate) = (Arc::new(Barrier::new(2)), Arc::new(Barrier::new(2)));
        let (w, s, g) = (Arc::clone(written), Arc::clone(&started), Arc::clone(&gate));
        let job = Box::new(move || {
            s.wait();
            g.wait();
            w.lock().expect("written").push(n);
        });
        (job, started, gate)
    }

    fn file(name: &str) -> PathBuf {
        Path::new("saves-test").join(name)
    }

    #[test]
    fn a_whole_file_save_not_started_is_replaced_by_the_newer_one() {
        let saves = Arc::new(Saves::default());
        let written = Arc::new(Mutex::new(Vec::new()));
        // the first save holds the thread while three more are asked
        let (first, started, gate) = held(&written, 0);
        queue(&saves, file("a"), Kind::Whole, first);
        started.wait();
        for n in 1..=3 {
            queue(&saves, file("a"), Kind::Whole, note(&written, n));
        }
        gate.wait();
        assert!(saves.wait(None, LONG, false).is_empty());
        assert_eq!(*written.lock().expect("written"), vec![0, 3]);
    }

    #[test]
    fn changes_of_a_file_all_run_in_their_order() {
        let saves = Arc::new(Saves::default());
        let written = Arc::new(Mutex::new(Vec::new()));
        let (first, started, gate) = held(&written, 0);
        queue(&saves, file("a"), Kind::Change, first);
        started.wait();
        for n in 1..=3 {
            queue(&saves, file("a"), Kind::Change, note(&written, n));
        }
        gate.wait();
        assert!(saves.wait(None, LONG, false).is_empty());
        assert_eq!(*written.lock().expect("written"), vec![0, 1, 2, 3]);
    }

    #[test]
    fn a_whole_file_save_drops_the_changes_before_it_and_keeps_those_after() {
        let saves = Arc::new(Saves::default());
        let written = Arc::new(Mutex::new(Vec::new()));
        let (first, started, gate) = held(&written, 0);
        queue(&saves, file("a"), Kind::Change, first);
        started.wait();
        queue(&saves, file("a"), Kind::Change, note(&written, 1));
        queue(&saves, file("a"), Kind::Whole, note(&written, 2));
        queue(&saves, file("a"), Kind::Change, note(&written, 3));
        gate.wait();
        assert!(saves.wait(None, LONG, false).is_empty());
        assert_eq!(*written.lock().expect("written"), vec![0, 2, 3]);
    }

    /// What `in_turn` asks still runs, in its turn, once a newer whole-file
    /// save drops the saves not started yet around it.
    #[test]
    fn work_in_turn_is_never_dropped_by_a_newer_save() {
        let saves = Arc::new(Saves::default());
        let written = Arc::new(Mutex::new(Vec::new()));
        let (first, started, gate) = held(&written, 0);
        queue(&saves, file("a"), Kind::Whole, first);
        started.wait();
        queue(&saves, file("a"), Kind::Whole, note(&written, 1));
        queue(&saves, file("a"), Kind::InTurn, note(&written, 2));
        queue(&saves, file("a"), Kind::Change, note(&written, 3));
        queue(&saves, file("a"), Kind::Whole, note(&written, 4));
        gate.wait();
        assert!(saves.wait(None, LONG, false).is_empty());
        assert_eq!(*written.lock().expect("written"), vec![0, 2, 4]);
    }

    #[test]
    fn a_file_held_does_not_hold_back_the_others() {
        let saves = Arc::new(Saves::default());
        let written = Arc::new(Mutex::new(Vec::new()));
        let (first, started, gate) = held(&written, 0);
        queue(&saves, file("slow"), Kind::Whole, first);
        started.wait();
        queue(&saves, file("quick"), Kind::Whole, note(&written, 1));
        assert!(saves.wait(Some(&file("quick")), LONG, false).is_empty());
        assert_eq!(*written.lock().expect("written"), vec![1]);
        // the held one is still left, and named
        assert_eq!(saves.wait(None, Duration::from_millis(20), false), vec![file("slow")]);
        gate.wait();
        assert!(saves.wait(None, LONG, false).is_empty());
        assert_eq!(*written.lock().expect("written"), vec![1, 0]);
    }

    #[test]
    fn wait_returns_at_once_with_nothing_to_write_and_gives_up_after_its_timeout() {
        let saves = Arc::new(Saves::default());
        assert!(saves.wait(None, Duration::ZERO, false).is_empty());
        assert!(saves.wait(Some(&file("a")), Duration::ZERO, false).is_empty());
        let written = Arc::new(Mutex::new(Vec::new()));
        let (first, started, gate) = held(&written, 0);
        queue(&saves, file("a"), Kind::Whole, first);
        started.wait();
        assert_eq!(saves.wait(Some(&file("a")), Duration::from_millis(20), false), vec![file("a")]);
        assert!(
            saves.wait(Some(&file("b")), Duration::ZERO, false).is_empty(),
            "another file has nothing to wait for"
        );
        gate.wait();
        assert!(saves.wait(Some(&file("a")), LONG, false).is_empty());
        assert_eq!(*written.lock().expect("written"), vec![0]);
    }

    #[test]
    fn a_save_that_panics_does_not_stop_the_next() {
        let saves = Arc::new(Saves::default());
        let written = Arc::new(Mutex::new(Vec::new()));
        let (first, started, gate) = held(&written, 0);
        queue(&saves, file("a"), Kind::Change, first);
        started.wait();
        queue(&saves, file("a"), Kind::Change, Box::new(|| panic!("a save that fails")));
        queue(&saves, file("a"), Kind::Change, note(&written, 1));
        gate.wait();
        assert!(saves.wait(None, LONG, false).is_empty());
        assert_eq!(*written.lock().expect("written"), vec![0, 1]);
    }

    /// A save that notes `n` and the thread that wrote it.
    fn note_on(written: &Arc<Mutex<Vec<(u32, ThreadId)>>>, n: u32) -> Box<dyn FnOnce() + Send> {
        let written = Arc::clone(written);
        Box::new(move || written.lock().expect("written").push((n, std::thread::current().id())))
    }

    fn numbers(written: &Arc<Mutex<Vec<(u32, ThreadId)>>>) -> Vec<u32> {
        written.lock().expect("written").iter().map(|(n, _)| *n).collect()
    }

    fn on_caller(written: &Arc<Mutex<Vec<(u32, ThreadId)>>>, n: u32) -> bool {
        let caller = std::thread::current().id();
        written.lock().expect("written").iter().any(|&(m, on)| m == n && on == caller)
    }

    fn refuse(saves: &Saves, refused: bool) {
        saves.refuse_threads.store(refused, Ordering::SeqCst);
    }

    #[test]
    fn a_save_refused_a_thread_is_not_written_on_the_caller_and_the_next_save_starts_it() {
        let saves = Arc::new(Saves::default());
        let written = Arc::new(Mutex::new(Vec::new()));
        refuse(&saves, true);
        queue(&saves, file("a"), Kind::Whole, note_on(&written, 1));
        assert!(numbers(&written).is_empty(), "written on the caller");
        // a read's wait only tries the thread again, it never writes it
        assert_eq!(saves.wait(Some(&file("a")), Duration::from_millis(120), false), vec![file("a")]);
        assert!(numbers(&written).is_empty(), "written by a read's wait");
        // the next save asked, of another file, starts the thread kept
        refuse(&saves, false);
        queue(&saves, file("b"), Kind::Whole, note_on(&written, 2));
        assert!(saves.wait(None, LONG, false).is_empty());
        let mut all = numbers(&written);
        all.sort_unstable();
        assert_eq!(all, vec![1, 2]);
        assert!(!on_caller(&written, 1) && !on_caller(&written, 2));
    }

    /// Work asked in turn (the safe graphics' backup steps, a save that
    /// removes a file once written) is held like any save when the system
    /// refuses a thread: never run on the caller, and never dropped by a
    /// newer whole-file save meanwhile.
    #[test]
    fn work_in_turn_refused_a_thread_waits_for_one_in_its_turn() {
        let saves = Arc::new(Saves::default());
        let written = Arc::new(Mutex::new(Vec::new()));
        refuse(&saves, true);
        queue(&saves, file("a"), Kind::Whole, note_on(&written, 1));
        queue(&saves, file("a"), Kind::InTurn, note_on(&written, 2));
        queue(&saves, file("a"), Kind::Whole, note_on(&written, 3));
        assert!(numbers(&written).is_empty(), "run on the caller");
        refuse(&saves, false);
        assert!(saves.wait(Some(&file("a")), LONG, false).is_empty());
        assert_eq!(numbers(&written), vec![2, 3]);
        assert!(!on_caller(&written, 2), "run on the caller");
    }

    #[test]
    fn a_wait_starts_the_thread_once_the_system_gives_one() {
        let saves = Arc::new(Saves::default());
        let written = Arc::new(Mutex::new(Vec::new()));
        refuse(&saves, true);
        queue(&saves, file("a"), Kind::Change, note_on(&written, 1));
        assert_eq!(saves.refused_threads.load(Ordering::SeqCst), 1);
        // the system gives threads again once the wait below has been
        // refused one itself: it is its retry that starts the thread
        let later = Arc::clone(&saves);
        let freed = std::thread::spawn(move || {
            while later.refused_threads.load(Ordering::SeqCst) < 2 {
                std::thread::sleep(Duration::from_millis(5));
            }
            refuse(&later, false);
        });
        assert!(saves.wait(Some(&file("a")), LONG, false).is_empty());
        freed.join().expect("freed");
        assert_eq!(numbers(&written), vec![1]);
        assert!(!on_caller(&written, 1), "written on the caller");
    }

    /// A frame that comes back to a file still waiting ([`retry`]).
    #[test]
    fn a_refused_thread_starts_at_a_later_try_with_no_save_nor_wait() {
        let saves = Arc::new(Saves::default());
        let written = Arc::new(Mutex::new(Vec::new()));
        refuse(&saves, true);
        queue(&saves, file("a"), Kind::Change, note_on(&written, 1));
        refuse(&saves, false);
        let until = std::time::Instant::now() + LONG;
        while !Saves::left(&saves.lock(), None).is_empty() {
            assert!(std::time::Instant::now() < until, "its thread never started");
            drop(saves.start(saves.lock(), true));
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(numbers(&written), vec![1]);
        assert!(!on_caller(&written, 1), "written on the caller");
    }

    #[test]
    fn the_exit_writes_the_saves_with_no_thread_itself_within_its_bound() {
        let saves = Arc::new(Saves::default());
        let written = Arc::new(Mutex::new(Vec::new()));
        refuse(&saves, true);
        queue(&saves, file("a"), Kind::Change, note_on(&written, 1));
        queue(&saves, file("a"), Kind::Change, note_on(&written, 2));
        assert!(numbers(&written).is_empty());
        // the last resort: the exit's wait writes them, in their order
        assert!(saves.wait(None, LONG, true).is_empty());
        assert_eq!(numbers(&written), vec![1, 2]);
        assert!(on_caller(&written, 1) && on_caller(&written, 2));

        // a save longer than the bound: once it has passed, the next one
        // is left for a thread (the slow one is written unless the test was
        // held past the bound before it began)
        let w = Arc::clone(&written);
        queue(
            &saves,
            file("a"),
            Kind::Change,
            Box::new(move || {
                std::thread::sleep(Duration::from_millis(100));
                w.lock().expect("written").push((3, std::thread::current().id()));
            }),
        );
        queue(&saves, file("a"), Kind::Change, note_on(&written, 4));
        assert_eq!(saves.wait(None, Duration::from_millis(20), true), vec![file("a")]);
        assert!(!numbers(&written).contains(&4), "written past the bound");
        // still kept for a thread, which writes it once one starts
        refuse(&saves, false);
        assert!(saves.wait(None, LONG, false).is_empty());
        assert_eq!(numbers(&written), vec![1, 2, 3, 4]);
        assert!(!on_caller(&written, 4));
    }

    /// Codex on #6669: the exit's wait for the safe graphics' answer, on
    /// the settings' queue, only slept while no thread could start, and
    /// left nothing of the 5 s to the exit's wait that writes such saves.
    /// Waiting at exit for one file writes that file's saves itself, and
    /// leaves the others to the exit's wait.
    #[test]
    fn an_exit_wait_for_one_file_writes_its_saves_with_no_thread_itself() {
        let saves = Arc::new(Saves::default());
        let written = Arc::new(Mutex::new(Vec::new()));
        refuse(&saves, true);
        queue(&saves, file("a"), Kind::Whole, note_on(&written, 1));
        queue(&saves, file("a"), Kind::InTurn, note_on(&written, 2));
        queue(&saves, file("b"), Kind::Whole, note_on(&written, 3));
        assert!(saves.wait(Some(&file("a")), LONG, true).is_empty());
        assert_eq!(numbers(&written), vec![1, 2]);
        assert!(on_caller(&written, 1) && on_caller(&written, 2));
        // the other file is still the exit's wait's
        assert!(saves.wait(None, LONG, true).is_empty());
        assert_eq!(numbers(&written), vec![1, 2, 3]);
    }

    #[test]
    fn waits_that_wake_each_other_retry_the_threads_at_their_pace() {
        let saves = Arc::new(Saves::default());
        let written = Arc::new(Mutex::new(Vec::new()));
        refuse(&saves, true);
        queue(&saves, file("a"), Kind::Change, note(&written, 1));
        // both begin together and wait 300 ms each: they wait side by side
        let together = Arc::new(Barrier::new(2));
        let waits: Vec<_> = (0..2)
            .map(|_| {
                let (saves, together) = (Arc::clone(&saves), Arc::clone(&together));
                std::thread::spawn(move || {
                    together.wait();
                    saves.wait(Some(&file("a")), Duration::from_millis(300), false)
                })
            })
            .collect();
        for wait in waits {
            assert_eq!(wait.join().expect("wait"), vec![file("a")]);
        }
        // about one try per 50 ms between them; waking each other at every
        // refusal tried thousands of times
        let tries = saves.refused_threads.load(Ordering::SeqCst);
        assert!(tries <= 20, "{tries} threads asked in 300 ms");
        assert!(written.lock().expect("written").is_empty());
        refuse(&saves, false);
        assert!(saves.wait(None, LONG, false).is_empty());
        assert_eq!(*written.lock().expect("written"), vec![1]);
    }

    #[test]
    fn the_saves_kept_for_a_thread_keep_their_order() {
        let saves = Arc::new(Saves::default());
        let written = Arc::new(Mutex::new(Vec::new()));
        refuse(&saves, true);
        queue(&saves, file("a"), Kind::Change, note(&written, 1));
        queue(&saves, file("a"), Kind::Change, note(&written, 2));
        // a whole-file save still drops those not started
        queue(&saves, file("a"), Kind::Whole, note(&written, 3));
        queue(&saves, file("a"), Kind::Change, note(&written, 4));
        queue(&saves, file("a"), Kind::Change, note(&written, 5));
        assert!(written.lock().expect("written").is_empty());
        refuse(&saves, false);
        queue(&saves, file("a"), Kind::Change, note(&written, 6));
        assert!(saves.wait(None, LONG, false).is_empty());
        assert_eq!(*written.lock().expect("written"), vec![3, 4, 5, 6]);
    }

    /// Until the thread of `path` stopped at a ticket.
    fn parked(saves: &Saves, path: &Path) {
        let deadline = Instant::now() + LONG;
        while !saves.lock().parked.contains_key(path) {
            assert!(Instant::now() < deadline, "the file's thread never reached the ticket");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn a_ticket_holds_the_saves_after_it_and_counts_until_dropped() {
        let saves = Arc::new(Saves::default());
        let written = Arc::new(Mutex::new(Vec::new()));
        let (first, started, gate) = held(&written, 0);
        queue(&saves, file("a"), Kind::Change, first);
        started.wait();
        let ticket = saves.ticket(file("a"));
        queue(&saves, file("a"), Kind::Whole, note(&written, 1));
        gate.wait();
        parked(&saves, &file("a"));
        // the file's thread stopped at the ticket, and the waits count it
        assert_eq!(saves.wait(None, Duration::from_millis(20), false), vec![file("a")]);
        assert_eq!(*written.lock().expect("written"), vec![0]);
        drop(ticket);
        assert!(saves.wait(None, Duration::ZERO, false).is_empty(), "written by the drop");
        assert_eq!(*written.lock().expect("written"), vec![0, 1]);
    }

    #[test]
    fn a_ticket_dropped_before_its_turn_lets_the_saves_after_it_go() {
        let saves = Arc::new(Saves::default());
        let written = Arc::new(Mutex::new(Vec::new()));
        let (first, started, gate) = held(&written, 0);
        queue(&saves, file("a"), Kind::Change, first);
        started.wait();
        drop(saves.ticket(file("a")));
        queue(&saves, file("a"), Kind::Change, note(&written, 1));
        gate.wait();
        assert!(saves.wait(None, LONG, false).is_empty());
        assert_eq!(*written.lock().expect("written"), vec![0, 1]);
    }

    #[test]
    fn a_whole_file_save_keeps_the_tickets_before_it() {
        let saves = Arc::new(Saves::default());
        let written = Arc::new(Mutex::new(Vec::new()));
        let ticket = saves.ticket(file("a"));
        queue(&saves, file("a"), Kind::Whole, note(&written, 1));
        queue(&saves, file("a"), Kind::Whole, note(&written, 2));
        assert_eq!(saves.wait(None, Duration::from_millis(20), false), vec![file("a")]);
        assert!(written.lock().expect("written").is_empty());
        drop(ticket);
        assert!(saves.wait(None, Duration::ZERO, false).is_empty());
        assert_eq!(*written.lock().expect("written"), vec![2]);
    }

    /// While the system refuses threads, a ticket still held never holds
    /// the caller, even the exit's wait that writes the saves itself: it
    /// stops at the ticket, which stays counted for as long as it is held
    /// and goes on with the saves after it on the thread that drops it.
    #[test]
    fn without_a_thread_a_ticket_never_holds_the_caller_and_stays_counted() {
        let saves = Arc::new(Saves::default());
        let written = Arc::new(Mutex::new(Vec::new()));
        refuse(&saves, true);
        queue(&saves, file("a"), Kind::Change, note_on(&written, 1));
        let slow = saves.ticket(file("a"));
        queue(&saves, file("a"), Kind::Change, note_on(&written, 2));
        assert!(numbers(&written).is_empty(), "written on the caller");
        // the exit writes what comes before the ticket, and stops there
        assert_eq!(saves.wait(None, Duration::from_millis(300), true), vec![file("a")], "still counted");
        assert_eq!(numbers(&written), vec![1]);
        assert!(on_caller(&written, 1));
        let worker = std::thread::spawn(move || drop(slow));
        assert!(saves.wait(Some(&file("a")), LONG, false).is_empty());
        worker.join().expect("worker");
        assert_eq!(numbers(&written), vec![1, 2]);
        assert!(!on_caller(&written, 2), "written by the worker");
        // a ticket with nothing before it, then a second one: the saves
        // between them go with the first, the rest wait for the second
        let first = saves.ticket(file("b"));
        queue(&saves, file("b"), Kind::Change, note_on(&written, 3));
        let second = saves.ticket(file("b"));
        queue(&saves, file("b"), Kind::Change, note_on(&written, 4));
        drop(first);
        assert_eq!(numbers(&written), vec![1, 2, 3]);
        assert_eq!(saves.wait(None, Duration::ZERO, false), vec![file("b")]);
        drop(second);
        assert!(saves.wait(None, Duration::ZERO, false).is_empty());
        assert_eq!(numbers(&written), vec![1, 2, 3, 4]);
    }
}
