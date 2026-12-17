//! The model on a thread of its own, so that the frame never waits for it.
//!
//! - It is loaded on the first request after [`Translator::configure`] names
//!   a model, and dropped, its memory with it, when the configuration goes
//!   back to `None` (the feature off) or names another file.
//! - Requests wait in a bounded queue: the user's own (an outgoing line)
//!   go first and are never dropped; past [`INCOMING_CAP`] incoming lines,
//!   the oldest waiting one is dropped, a translation that late being of no
//!   use.
//! - Results come back through a channel the viewer reads each frame
//!   ([`Translator::poll`]), and the worker calls the viewer's waker (a
//!   repaint request) after each.
//! - Every engine call runs inside a rayon pool of the worker's
//!   (`threads.rs`), made with the engine and dropped with it, and inside
//!   `catch_unwind`: a malformed file that makes candle panic ends as an
//!   error status, not as a dead thread.

use std::collections::VecDeque;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::{Duration, Instant};

use crate::engine::{Engine, TokenizerSource};
use crate::validate::Discard;
use crate::{Language, threads};

/// Incoming lines that may wait: about 25 s of work at 3 s a line.
pub const INCOMING_CAP: usize = 8;

/// The model to run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub model: PathBuf,
    /// None: the `tokenizer.json` next to the model, else the GGUF's own
    /// (also when the file given or found is another model's,
    /// `TokenizerSource::GgufInsteadOf`).
    pub tokenizer: Option<PathBuf>,
}

impl Config {
    /// The tokenizer file to load, if any.
    fn tokenizer_file(&self) -> Option<PathBuf> {
        self.tokenizer.clone().or_else(|| crate::engine::tokenizer_beside(&self.model))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A line someone else wrote: may be dropped when too many wait.
    Incoming,
    /// The user's own text, waited for: goes first, never dropped.
    Outgoing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    /// The caller's id, unique among its requests (never 0).
    pub id: u64,
    pub kind: Kind,
    /// The text to translate; a leading `/me ` stays out of it and comes
    /// back in front of the translation.
    pub text: String,
    pub target: Language,
    /// Additional languages to leave unchanged (incoming chat only).
    pub skip: Vec<Language>,
}

/// What the worker is doing, for the interface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// No model configured: the feature is off.
    Off,
    /// A model configured, not loaded yet (it loads with the first request).
    Idle,
    Loading,
    Ready,
    /// The model could not be loaded, or stopped: tried again once the
    /// configuration changes, or after [`Translator::retry`].
    Error(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The text to show, `/me ` back in front.
    Translated(String),
    /// The model answered, but its answer is not shown (`validate.rs`).
    Discarded(Discard),
    Failed(String),
    /// Never translated: dropped from a full queue, cancelled, or the
    /// feature turned off.
    Dropped,
}

/// How long a translation took.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    pub prompt_tokens: usize,
    pub generated_tokens: usize,
    pub first_token: Duration,
    pub total: Duration,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Done {
        id: u64,
        kind: Kind,
        outcome: Outcome,
        timing: Option<Timing>,
    },
    /// The model is loaded (before its first translation).
    Loaded { elapsed: Duration, tokenizer: TokenizerSource },
    /// The model was dropped.
    Unloaded,
}

/// The waiting requests: the outgoing ones first, in order, then the
/// incoming ones, in order, at most `cap` of those.
#[derive(Debug, Default)]
pub struct Queue {
    items: VecDeque<Request>,
}

impl Queue {
    /// Adds a request; returns the incoming ones dropped to make room.
    pub fn push(&mut self, request: Request, cap: usize) -> Vec<Request> {
        match request.kind {
            Kind::Outgoing => {
                let at = self.items.iter().take_while(|r| r.kind == Kind::Outgoing).count();
                self.items.insert(at, request);
            }
            Kind::Incoming => self.items.push_back(request),
        }
        let mut dropped = Vec::new();
        while self.items.iter().filter(|r| r.kind == Kind::Incoming).count() > cap {
            if let Some(at) = self.items.iter().position(|r| r.kind == Kind::Incoming)
                && let Some(r) = self.items.remove(at)
            {
                dropped.push(r);
            }
        }
        dropped
    }

    pub fn pop(&mut self) -> Option<Request> {
        self.items.pop_front()
    }

    /// Takes a waiting request out; None when it is not waiting.
    pub fn cancel(&mut self, id: u64) -> Option<Request> {
        let at = self.items.iter().position(|r| r.id == id)?;
        self.items.remove(at)
    }

    pub fn drain(&mut self) -> Vec<Request> {
        self.items.drain(..).collect()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

struct State {
    queue: Queue,
    config: Option<Config>,
    /// Counts [`Translator::retry`]: a load that failed at an earlier count
    /// is tried again.
    attempt: u64,
    status: Status,
    /// The request being translated.
    current: Option<u64>,
    shutdown: bool,
}

type Waker = Box<dyn Fn() + Send + Sync>;

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    /// The id of the request whose generation must stop (0: none).
    abort: AtomicU64,
    wake: Waker,
    /// Called on the worker once the model is dropped: the caller's
    /// allocator gives the freed memory back to the system (mimalloc keeps
    /// a thread's freed pages until that thread asks).
    trim: Waker,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The handle the viewer keeps; dropping it ends the worker.
pub struct Translator {
    shared: Arc<Shared>,
    events: mpsc::Receiver<Event>,
    sender: mpsc::Sender<Event>,
}

impl Translator {
    /// Starts the worker thread, idle and off. `wake` is called after
    /// each event, from the worker (the viewer asks for a repaint); `trim`
    /// on the worker, once the model is dropped.
    pub fn start(wake: impl Fn() + Send + Sync + 'static, trim: impl Fn() + Send + Sync + 'static) -> std::io::Result<Self> {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                queue: Queue::default(),
                config: None,
                attempt: 0,
                status: Status::Off,
                current: None,
                shutdown: false,
            }),
            changed: Condvar::new(),
            abort: AtomicU64::new(0),
            wake: Box::new(wake),
            trim: Box::new(trim),
        });
        let (sender, events) = mpsc::channel();
        let (worker, to_viewer) = (shared.clone(), sender.clone());
        std::thread::Builder::new()
            .name("aurora-translate".into())
            .spawn(move || run(&worker, &to_viewer))?;
        Ok(Self { shared, events, sender })
    }

    /// The model to use, None to turn the feature off: the waiting
    /// requests are dropped, the one running stops, the model is dropped.
    /// Another model drops the loaded one too.
    pub fn configure(&self, config: Option<Config>) {
        let mut s = self.shared.lock();
        if s.config == config {
            return;
        }
        let off = config.is_none();
        s.config = config;
        s.status = if off { Status::Off } else { Status::Idle };
        if let Some(id) = s.current {
            self.shared.abort.store(id, Ordering::Relaxed);
        }
        if off {
            for r in s.queue.drain() {
                self.dropped(&r);
            }
        }
        drop(s);
        self.shared.changed.notify_all();
    }

    /// Tries the configured model again at the next request, after a load
    /// that failed (the same file picked again, perhaps replaced or no
    /// longer locked). A model loaded or not tried yet stays as it is.
    pub fn retry(&self) {
        let mut s = self.shared.lock();
        s.attempt = s.attempt.wrapping_add(1);
        if s.config.is_some() && matches!(s.status, Status::Error(_)) {
            s.status = Status::Idle;
        }
    }

    /// Asks for a translation; its answer comes through [`Translator::poll`].
    pub fn submit(&self, request: Request) {
        let mut s = self.shared.lock();
        if s.config.is_none() {
            drop(s);
            self.dropped(&request);
            return;
        }
        for r in s.queue.push(request, INCOMING_CAP) {
            self.dropped(&r);
        }
        drop(s);
        self.shared.changed.notify_all();
    }

    /// Drops a request: waiting, it never runs; running, it stops at the
    /// next token. Either way it ends as `Outcome::Dropped`.
    pub fn cancel(&self, id: u64) {
        let mut s = self.shared.lock();
        if let Some(r) = s.queue.cancel(id) {
            drop(s);
            self.dropped(&r);
        } else if s.current == Some(id) {
            self.shared.abort.store(id, Ordering::Relaxed);
        }
    }

    pub fn status(&self) -> Status {
        self.shared.lock().status.clone()
    }

    /// Requests waiting, the one running included.
    pub fn pending(&self) -> usize {
        let s = self.shared.lock();
        s.queue.len() + usize::from(s.current.is_some())
    }

    /// The events since the last call.
    pub fn poll(&self) -> Vec<Event> {
        self.events.try_iter().collect()
    }

    fn dropped(&self, r: &Request) {
        self.sender
            .send(Event::Done {
                id: r.id,
                kind: r.kind,
                outcome: Outcome::Dropped,
                timing: None,
            })
            .ok();
    }
}

impl Drop for Translator {
    fn drop(&mut self) {
        let mut s = self.shared.lock();
        s.shutdown = true;
        if let Some(id) = s.current {
            self.shared.abort.store(id, Ordering::Relaxed);
        }
        drop(s);
        self.shared.changed.notify_all();
    }
}

/// The engine with its pool, for one configuration.
struct Loaded {
    engine: Engine,
    pool: rayon::ThreadPool,
    config: Config,
}

fn load(config: &Config) -> Result<Loaded, String> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads::candle_count())
        .thread_name(|i| format!("aurora-translate-{i}"))
        .build()
        .map_err(|e| e.to_string())?;
    let tokenizer = config.tokenizer_file();
    let engine = std::panic::catch_unwind(AssertUnwindSafe(|| {
        pool.install(|| Engine::load(&config.model, tokenizer.as_deref()))
    }))
    .map_err(|_| "the model file could not be read".to_owned())?
    .map_err(|e| e.to_string())?;
    Ok(Loaded {
        engine,
        pool,
        config: config.clone(),
    })
}

enum Job {
    Exit,
    Unload,
    /// A request, the configuration and the retry count it runs with.
    Run(Request, Config, u64),
}

fn run(shared: &Shared, events: &mpsc::Sender<Event>) {
    let mut loaded: Option<Loaded> = None;
    // the configuration whose load failed, at which retry count, and why:
    // not tried again before the next `Translator::retry`
    let mut failed: Option<Failed> = None;
    let send = |event: Event| {
        events.send(event).ok();
        (shared.wake)();
    };
    loop {
        let job = {
            let mut s = shared.lock();
            loop {
                if s.shutdown {
                    break Job::Exit;
                }
                if loaded.as_ref().is_some_and(|l| Some(&l.config) != s.config.as_ref()) {
                    break Job::Unload;
                }
                if let Some(config) = s.config.clone()
                    && let Some(r) = s.queue.pop()
                {
                    s.current = Some(r.id);
                    break Job::Run(r, config, s.attempt);
                }
                s = shared.changed.wait(s).unwrap_or_else(PoisonError::into_inner);
            }
        };
        match job {
            Job::Exit => return,
            Job::Unload => {
                drop(loaded.take());
                (shared.trim)();
                send(Event::Unloaded);
            }
            Job::Run(r, config, attempt) => {
                let outcome = translate(shared, &mut loaded, &mut failed, &r, (config, attempt), &send);
                {
                    let mut s = shared.lock();
                    s.current = None;
                    shared.abort.compare_exchange(r.id, 0, Ordering::Relaxed, Ordering::Relaxed).ok();
                    // (a failure leaves the status `translate` set, a new
                    // configuration the one `configure` set)
                    if loaded.as_ref().is_some_and(|l| Some(&l.config) == s.config.as_ref()) {
                        s.status = Status::Ready;
                    }
                }
                let (outcome, timing) = outcome;
                send(Event::Done {
                    id: r.id,
                    kind: r.kind,
                    outcome,
                    timing,
                });
            }
        }
    }
}

fn set_status(shared: &Shared, config: &Config, status: Status) {
    let mut s = shared.lock();
    // (unless the configuration changed meanwhile)
    if s.config.as_ref() == Some(config) {
        s.status = status;
    }
}

/// A load that failed: its configuration, the retry count, and why.
struct Failed {
    config: Config,
    attempt: u64,
    why: String,
}

/// Loads the model if needed, then translates one request.
fn translate(
    shared: &Shared,
    loaded: &mut Option<Loaded>,
    failed: &mut Option<Failed>,
    r: &Request,
    (config, attempt): (Config, u64),
    send: &dyn Fn(Event),
) -> (Outcome, Option<Timing>) {
    if loaded.is_none() {
        if let Some(same) = failed.as_ref().filter(|f| f.config == config && f.attempt == attempt) {
            set_status(shared, &same.config, Status::Error(same.why.clone()));
            return (Outcome::Failed(same.why.clone()), None);
        }
        set_status(shared, &config, Status::Loading);
        (shared.wake)();
        let started = Instant::now();
        match load(&config) {
            Ok(l) => {
                let tokenizer = l.engine.tokenizer_source.clone();
                *loaded = Some(l);
                *failed = None;
                set_status(shared, &config, Status::Ready);
                send(Event::Loaded {
                    elapsed: started.elapsed(),
                    tokenizer,
                });
            }
            Err(why) => {
                set_status(shared, &config, Status::Error(why.clone()));
                *failed = Some(Failed {
                    config,
                    attempt,
                    why: why.clone(),
                });
                return (Outcome::Failed(why), None);
            }
        }
    }
    let Some(l) = loaded.as_mut() else {
        return (Outcome::Failed("no model".to_owned()), None);
    };
    let id = r.id;
    let keep_going = || shared.abort.load(Ordering::Relaxed) != id;
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        l.pool
            .install(|| l.engine.translate_skipping(&r.text, r.target, &r.skip, &keep_going))
    }));
    match result {
        Ok(Ok(t)) => {
            let timing = Some(Timing {
                prompt_tokens: t.prompt_tokens,
                generated_tokens: t.generated_tokens,
                first_token: t.first_token,
                total: t.total,
            });
            let outcome = match t.verdict {
                _ if t.aborted => Outcome::Dropped,
                Ok(()) => Outcome::Translated(t.text),
                Err(why) => Outcome::Discarded(why),
            };
            (outcome, timing)
        }
        Ok(Err(e)) => (Outcome::Failed(e.to_string()), None),
        Err(_) => {
            // the engine's state is unknown after a panic: dropped
            let why = "the model stopped on an internal error".to_owned();
            *loaded = None;
            set_status(shared, &config, Status::Error(why.clone()));
            *failed = Some(Failed {
                config,
                attempt,
                why: why.clone(),
            });
            (Outcome::Failed(why), None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(id: u64, kind: Kind) -> Request {
        Request {
            id,
            kind,
            text: format!("line {id}"),
            target: Language::English,
            skip: Vec::new(),
        }
    }

    fn ids(q: &mut Queue) -> Vec<u64> {
        q.drain().into_iter().map(|r| r.id).collect()
    }

    #[test]
    fn outgoing_requests_go_first_in_their_order() {
        let mut q = Queue::default();
        q.push(req(1, Kind::Incoming), 8);
        q.push(req(2, Kind::Outgoing), 8);
        q.push(req(3, Kind::Incoming), 8);
        q.push(req(4, Kind::Outgoing), 8);
        assert_eq!(ids(&mut q), [2, 4, 1, 3]);
    }

    #[test]
    fn a_full_queue_drops_its_oldest_incoming_line() {
        let mut q = Queue::default();
        for id in 1..=3 {
            assert!(q.push(req(id, Kind::Incoming), 3).is_empty());
        }
        assert!(q.push(req(10, Kind::Outgoing), 3).is_empty(), "outgoing lines do not count");
        let dropped: Vec<u64> = q.push(req(4, Kind::Incoming), 3).into_iter().map(|r| r.id).collect();
        assert_eq!(dropped, [1]);
        assert_eq!(ids(&mut q), [10, 2, 3, 4]);
    }

    #[test]
    fn outgoing_requests_are_never_dropped() {
        let mut q = Queue::default();
        for id in 1..=5 {
            assert!(q.push(req(id, Kind::Outgoing), 1).is_empty());
        }
        assert_eq!(q.len(), 5);
    }

    #[test]
    fn a_cancelled_request_leaves_the_queue() {
        let mut q = Queue::default();
        q.push(req(1, Kind::Incoming), 8);
        q.push(req(2, Kind::Outgoing), 8);
        assert_eq!(q.cancel(2).map(|r| r.kind), Some(Kind::Outgoing));
        assert!(q.cancel(2).is_none());
        assert_eq!(q.pop().map(|r| r.id), Some(1));
        assert!(q.is_empty());
    }

    /// The worker without a model: off drops what is asked, a missing file
    /// ends as an error status, tried once per configuration.
    #[test]
    fn the_worker_reports_off_and_a_missing_model() {
        let t = Translator::start(|| {}, || {}).expect("worker");
        assert_eq!(t.status(), Status::Off);
        t.submit(req(1, Kind::Incoming));
        let wait_for = |n: usize| {
            let until = Instant::now() + Duration::from_secs(10);
            let mut got = Vec::new();
            while got.len() < n && Instant::now() < until {
                got.extend(t.poll());
                std::thread::yield_now();
            }
            got
        };
        assert_eq!(
            wait_for(1),
            [Event::Done {
                id: 1,
                kind: Kind::Incoming,
                outcome: Outcome::Dropped,
                timing: None
            }]
        );
        let missing = std::env::temp_dir().join("aurora-translate-no-such-model.gguf");
        t.configure(Some(Config {
            model: missing,
            tokenizer: None,
        }));
        assert_eq!(t.status(), Status::Idle);
        t.submit(req(2, Kind::Outgoing));
        t.submit(req(3, Kind::Incoming));
        let events = wait_for(2);
        assert_eq!(events.len(), 2, "{events:?}");
        assert!(
            events.iter().all(|e| matches!(
                e,
                Event::Done {
                    outcome: Outcome::Failed(_),
                    ..
                }
            )),
            "{events:?}"
        );
        assert!(matches!(t.status(), Status::Error(_)), "{:?}", t.status());
        t.configure(None);
        assert_eq!(t.status(), Status::Off);
    }

    /// A load that failed is not tried again for each line, but is after
    /// `retry` (the same file picked again): a file put at the missing path
    /// meanwhile fails for another reason, which the retry reports.
    #[test]
    fn a_failed_load_is_tried_again_after_retry() {
        let t = Translator::start(|| {}, || {}).expect("worker");
        let next_failure = || {
            let until = Instant::now() + Duration::from_secs(10);
            while Instant::now() < until {
                for e in t.poll() {
                    if let Event::Done { outcome, .. } = e {
                        return outcome;
                    }
                }
                std::thread::yield_now();
            }
            panic!("no answer");
        };
        let dir = std::env::temp_dir().join(format!("aurora-translate-retry-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("test folder");
        let model = dir.join("model.gguf");
        std::fs::remove_file(&model).ok();
        t.configure(Some(Config {
            model: model.clone(),
            tokenizer: None,
        }));
        t.submit(req(1, Kind::Outgoing));
        let Outcome::Failed(missing) = next_failure() else {
            panic!("a missing model fails");
        };
        assert_eq!(t.status(), Status::Error(missing.clone()));

        // the file comes, but the failure is remembered
        std::fs::write(&model, b"not a model").expect("test file");
        t.submit(req(2, Kind::Outgoing));
        assert_eq!(next_failure(), Outcome::Failed(missing.clone()));

        // picked again: the status leaves the error, the next line loads it
        t.retry();
        assert_eq!(t.status(), Status::Idle);
        t.submit(req(3, Kind::Outgoing));
        let Outcome::Failed(unreadable) = next_failure() else {
            panic!("a file that is no model fails");
        };
        assert_ne!(unreadable, missing, "the load was tried again");
        assert_eq!(t.status(), Status::Error(unreadable));

        // a retry with no model configured changes nothing
        t.configure(None);
        t.retry();
        assert_eq!(t.status(), Status::Off);
        std::fs::remove_dir_all(&dir).ok();
    }
}
