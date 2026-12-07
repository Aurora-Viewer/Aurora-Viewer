//! Setup work on the render thread: a library's one-time start that holds
//! a frame for seconds without the graphics card being stuck. NVIDIA's NGX
//! rebuilds its cache on the first DLSS start after a driver update: about
//! 5 s to start, about 7 s to make the feature, inside the frame that asked
//! for them. Counted apart, the main thread does not take that frame for a
//! card that stopped answering (app/gpu_stall.rs): its notice counts only
//! the time outside setup ([`Ledger::spent_at`],
//! `render_thread::Owner::held_outside_setup`). The crash records count the
//! whole hold and name the setup in it (`Renderer::stall_setup`), so a
//! viewer closed during a setup that hangs still offers the safe graphics
//! at its next start.
//!
//! Each render thread has its own [`Ledger`], entered by its thread
//! ([`enter`]) and read by the main thread through the hand-off; a [`begin`]
//! on a thread with none (the main thread, a worker) counts nothing.
//! Nesting is allowed: only the outermost [`Guard`] counts, so a start made
//! inside a feature's creation is not counted twice.

use parking_lot::Mutex;
use std::cell::RefCell;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The setup time a held frame may leave out, at most: past it, the
/// library is taken as stuck in the driver like any other hold, and the
/// notice and the crash records see it (NGX's longest seen was 7.4 s).
pub(crate) const SETUP_CAP: Duration = Duration::from_secs(60);

#[derive(Default)]
struct State {
    /// Guards open; only the outermost counts.
    depth: u32,
    /// The outermost setup running, and since when.
    running: Option<(&'static str, Instant)>,
    /// Setup time of the setups over.
    done: Duration,
}

/// One render thread's setup time.
#[derive(Default)]
pub(crate) struct Ledger(Mutex<State>);

impl Ledger {
    fn begin_at(&self, what: &'static str, now: Instant) {
        let mut s = self.0.lock();
        if s.depth == 0 {
            s.running = Some((what, now));
        }
        s.depth += 1;
    }

    fn end_at(&self, now: Instant) {
        let mut s = self.0.lock();
        s.depth = s.depth.saturating_sub(1);
        if s.depth == 0
            && let Some((_, since)) = s.running.take()
        {
            s.done += now.saturating_duration_since(since);
        }
    }

    /// All the setup time of this thread at `now`, the setup running
    /// included: only grows, so the setup during a frame is the difference
    /// of two readings.
    pub(crate) fn spent_at(&self, now: Instant) -> Duration {
        let s = self.0.lock();
        s.done + s.running.map_or(Duration::ZERO, |(_, since)| now.saturating_duration_since(since))
    }

    /// The setup running now and for how long, for the log.
    pub(crate) fn current_at(&self, now: Instant) -> Option<(&'static str, Duration)> {
        let s = self.0.lock();
        s.running.map(|(what, since)| (what, now.saturating_duration_since(since)))
    }
}

/// How long a frame was held outside setup: `held` less the setup during
/// it, that setup counted up to [`SETUP_CAP`].
pub(crate) fn outside_setup(held: Duration, setup: Duration) -> Duration {
    held.saturating_sub(setup.min(SETUP_CAP))
}

thread_local! {
    static LEDGER: RefCell<Option<Arc<Ledger>>> = const { RefCell::new(None) };
}

/// Makes `ledger` this thread's until the scope drops (the render thread,
/// for its whole loop).
pub(crate) fn enter(ledger: Arc<Ledger>) -> Entered {
    Entered(LEDGER.with(|l| l.replace(Some(ledger))), std::marker::PhantomData)
}

/// [`enter`]'s scope; not `Send`, it ends on the thread it began.
#[must_use = "the scope ends when this is dropped"]
pub(crate) struct Entered(Option<Arc<Ledger>>, std::marker::PhantomData<*const ()>);

impl Drop for Entered {
    fn drop(&mut self) {
        let outer = self.0.take();
        LEDGER.with(|l| *l.borrow_mut() = outer);
    }
}

/// Counts the time until the guard drops as setup (`what`: named in the
/// log while a frame waits on it), on a thread that [`enter`]ed a ledger.
pub(crate) fn begin(what: &'static str) -> Guard {
    let ledger = LEDGER.with(|l| l.borrow().clone());
    if let Some(ledger) = &ledger {
        ledger.begin_at(what, Instant::now());
    }
    Guard(ledger, std::marker::PhantomData)
}

/// [`begin`]'s count; ends on the thread it began, a panic included.
#[must_use = "the setup ends when this is dropped"]
pub(crate) struct Guard(Option<Arc<Ledger>>, std::marker::PhantomData<*const ()>);

impl Guard {
    /// Whether this setup is counted: begun on a thread with a ledger
    /// (the render thread), for the log. Only DLSS's log asks.
    #[cfg_attr(not(feature = "dlss"), allow(dead_code))]
    pub(crate) fn counted(&self) -> bool {
        self.0.is_some()
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(ledger) = self.0.take() {
            ledger.end_at(Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);

    /// The setup time grows while a setup runs, only once for nested
    /// ones, and stays when it ends.
    #[test]
    fn setup_time_counts_the_outermost_setup_once() {
        let ledger = Ledger::default();
        let t = Instant::now();
        assert_eq!(ledger.spent_at(t), Duration::ZERO);
        assert_eq!(ledger.current_at(t), None);
        ledger.begin_at("start", t);
        assert_eq!(ledger.spent_at(t + 2 * S), 2 * S, "the setup running counts");
        ledger.begin_at("feature", t + 2 * S);
        assert_eq!(ledger.current_at(t + 3 * S), Some(("start", 3 * S)), "the outermost is named");
        ledger.end_at(t + 4 * S);
        assert_eq!(ledger.spent_at(t + 4 * S), 4 * S, "a nested setup is not counted twice");
        ledger.end_at(t + 5 * S);
        assert_eq!(ledger.current_at(t + 6 * S), None);
        assert_eq!(ledger.spent_at(t + 9 * S), 5 * S, "nothing grows between setups");
        ledger.begin_at("again", t + 10 * S);
        ledger.end_at(t + 12 * S);
        assert_eq!(ledger.spent_at(t + 20 * S), 7 * S);
        // an end without a begin changes nothing
        ledger.end_at(t + 21 * S);
        assert_eq!(ledger.spent_at(t + 22 * S), 7 * S);
    }

    /// A frame held by setup alone is not held outside it; setup past the
    /// cap counts as a hold again (a library stuck in the driver).
    #[test]
    fn a_hold_outside_setup_leaves_out_setup_up_to_the_cap() {
        assert_eq!(outside_setup(13 * S, 12 * S), S);
        assert_eq!(outside_setup(13 * S, Duration::ZERO), 13 * S);
        assert_eq!(outside_setup(5 * S, 9 * S), Duration::ZERO, "setup begun before the frame");
        assert_eq!(
            outside_setup(SETUP_CAP + 30 * S, SETUP_CAP + 30 * S),
            SETUP_CAP + 30 * S - SETUP_CAP
        );
    }

    /// A guard counts only on a thread with a ledger, and the scope gives
    /// the thread's earlier one back.
    #[test]
    fn guards_count_only_where_a_ledger_was_entered() {
        std::thread::spawn(|| {
            assert!(!begin("nowhere").counted());
            let ledger = Arc::new(Ledger::default());
            {
                let _entered = enter(ledger.clone());
                let guard = begin("counted");
                assert!(guard.counted());
                assert_eq!(ledger.current_at(Instant::now()).map(|(what, _)| what), Some("counted"));
                drop(guard);
                assert_eq!(ledger.current_at(Instant::now()), None);
            }
            LEDGER.with(|l| assert!(l.borrow().is_none(), "the scope ended"));
            let before = ledger.spent_at(Instant::now());
            drop(begin("after the scope"));
            assert_eq!(ledger.spent_at(Instant::now() + S), before, "nothing counted after the scope");
        })
        .join()
        .expect("thread");
    }
}
