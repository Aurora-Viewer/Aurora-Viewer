//! The frame limiter's wait (`App::frame`): a sleep to just before the
//! frame's time, then a spin for the rest.
//!
//! On macOS a plain sleep wakes late: the kernel gives an ordinary thread's
//! timer a leeway of a quarter of its length, to group the wakeups (timer
//! coalescing), so a 14.7 ms sleep woke 3.7 ms late. The default 60 fps cap
//! then held the frames to 18-20 ms, 50 to 54 fps (demo, Apple M6, macOS 27,
//! 2026-12-01). A kqueue timer marked `NOTE_CRITICAL` has no leeway: it
//! woke 0.02 to 0.035 ms late on the same Mac. It also leaves the thread's
//! QoS class as it is. The other way to an exact wakeup, the Mach
//! time-constraint policy, takes the main thread out of its QoS class for
//! the rest of the session: `pthread_set_qos_class_self_np` no longer puts
//! it back after `THREAD_STANDARD_POLICY`.

use std::time::{Duration, Instant};

/// How long before the frame's time a plain sleep ends, the spin doing the
/// rest: the scheduler's grain.
const SPIN: Duration = Duration::from_millis(1);

/// How long before the frame's time the macOS critical timer ends: a margin
/// over its lateness, so that the main thread does not spin a whole
/// millisecond of every frame.
#[cfg(target_os = "macos")]
const CRITICAL_SPIN: Duration = Duration::from_micros(250);

/// Waits until `until`: never returns before it.
pub(super) fn wait_until(until: Instant) {
    if until <= Instant::now() {
        return;
    }
    sleep_before(until);
    while Instant::now() < until {
        std::hint::spin_loop();
    }
}

/// Sleeps to just before `until` on the critical timer; when it cannot be
/// used, the plain sleep with its own margin, as on the other systems.
#[cfg(target_os = "macos")]
fn sleep_before(until: Instant) {
    let rest = until.saturating_duration_since(Instant::now());
    if rest > 2 * CRITICAL_SPIN && mac::sleep_until(until - CRITICAL_SPIN) {
        return;
    }
    plain_sleep_before(until);
}

#[cfg(not(target_os = "macos"))]
fn sleep_before(until: Instant) {
    plain_sleep_before(until);
}

/// Sleeps to `SPIN` before `until`, when there is time for it.
fn plain_sleep_before(until: Instant) {
    let rest = until.saturating_duration_since(Instant::now());
    if rest > 2 * SPIN {
        std::thread::sleep(rest - SPIN);
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::Cell;
    use std::time::Instant;

    thread_local! {
        /// The calling thread's kqueue for the timer: made at its first wait
        /// and kept for the thread's life (the main thread's, in practice);
        /// -1 when `kqueue` failed, the plain sleep then waits.
        pub(super) static QUEUE: Cell<Option<libc::c_int>> = const { Cell::new(None) };
    }

    /// Sleeps until `deadline` on a one-shot critical timer. False when the
    /// timer could not be used: the caller sleeps the rest the plain way.
    pub(super) fn sleep_until(deadline: Instant) -> bool {
        let kq = QUEUE.with(|q| {
            q.get().unwrap_or_else(|| {
                // SAFETY: kqueue takes no argument and returns a descriptor
                // or -1.
                let kq = unsafe { libc::kqueue() };
                q.set(Some(kq));
                kq
            })
        });
        if kq < 0 {
            return false;
        }
        loop {
            let rest = deadline.saturating_duration_since(Instant::now());
            if rest.is_zero() {
                return true;
            }
            let timer = libc::kevent {
                ident: 1,
                filter: libc::EVFILT_TIMER,
                // EV_ADD on the same ident replaces a timer left by a wait
                // that a signal broke
                flags: libc::EV_ADD | libc::EV_ONESHOT,
                fflags: libc::NOTE_NSECONDS | libc::NOTE_CRITICAL,
                data: rest.as_nanos().min(libc::intptr_t::MAX as u128) as libc::intptr_t,
                udata: std::ptr::null_mut(),
            };
            let mut fired = timer;
            // SAFETY: `timer` and `fired` are valid kevent records, one each,
            // as the counts say; a null timeout blocks until the timer fires.
            let n = unsafe { libc::kevent(kq, &timer, 1, &mut fired, 1, std::ptr::null()) };
            if n == 1 {
                // a refused registration comes back as an EV_ERROR record
                return fired.flags & libc::EV_ERROR == 0;
            }
            if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_until_never_returns_early() {
        for ms in [0, 1, 3, 8] {
            let until = Instant::now() + Duration::from_millis(ms);
            wait_until(until);
            assert!(Instant::now() >= until, "{ms} ms");
        }
        // a time already past returns at once
        wait_until(Instant::now() - Duration::from_millis(5));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn critical_timer_sleeps_to_its_deadline_on_one_queue() {
        let queue = || mac::QUEUE.with(std::cell::Cell::get);
        assert_eq!(queue(), None, "each test has a thread of its own");
        let mut first = None;
        for _ in 0..3 {
            let deadline = Instant::now() + Duration::from_millis(4);
            assert!(mac::sleep_until(deadline));
            assert!(Instant::now() >= deadline);
            // the thread keeps the queue of its first wait: a new one each
            // wait would leak a descriptor per frame
            let kq = queue().expect("the queue is kept");
            assert!(kq >= 0);
            assert_eq!(*first.get_or_insert(kq), kq);
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_refused_timer_falls_back_to_the_plain_sleep() {
        // the mark of a failed kqueue
        mac::QUEUE.with(|q| q.set(Some(-1)));
        assert!(!mac::sleep_until(Instant::now() + Duration::from_millis(4)));
        for ms in [1, 3, 8] {
            let until = Instant::now() + Duration::from_millis(ms);
            wait_until(until);
            assert!(Instant::now() >= until, "{ms} ms");
        }
    }
}
