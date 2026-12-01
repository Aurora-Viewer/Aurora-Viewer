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

/// How long before the frame's time the sleep ends, the spin doing the rest:
/// the scheduler's grain on Windows and Linux; on macOS, a margin over the
/// critical timer's lateness, so that the main thread does not spin a whole
/// millisecond of every frame.
#[cfg(target_os = "macos")]
const SPIN: Duration = Duration::from_micros(250);
#[cfg(not(target_os = "macos"))]
const SPIN: Duration = Duration::from_millis(1);

/// Waits until `until`: never returns before it.
pub(super) fn wait_until(until: Instant) {
    let now = Instant::now();
    if until <= now {
        return;
    }
    if until - now > 2 * SPIN {
        sleep_until(until - SPIN);
    }
    while Instant::now() < until {
        std::hint::spin_loop();
    }
}

#[cfg(target_os = "macos")]
fn sleep_until(deadline: Instant) {
    if !mac::sleep_until(deadline) {
        std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
    }
}

#[cfg(not(target_os = "macos"))]
fn sleep_until(deadline: Instant) {
    std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
}

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::Cell;
    use std::time::Instant;

    thread_local! {
        /// The calling thread's kqueue for the timer: made at its first wait
        /// and kept for the thread's life (the main thread's, in practice);
        /// -1 when `kqueue` failed, the plain sleep then waits.
        static QUEUE: Cell<Option<libc::c_int>> = const { Cell::new(None) };
    }

    /// Sleeps until `deadline` on a one-shot critical timer. False when the
    /// timer could not be used: the caller sleeps the rest the plain way.
    pub(super) fn sleep_until(deadline: Instant) -> bool {
        let kq = QUEUE.with(|q| {
            *q.get().get_or_insert_with(|| {
                // SAFETY: kqueue takes no argument and returns a descriptor
                // or -1.
                unsafe { libc::kqueue() }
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
    fn critical_timer_sleeps_to_its_deadline() {
        for _ in 0..2 {
            // the second turn reuses the thread's queue
            let deadline = Instant::now() + Duration::from_millis(4);
            assert!(mac::sleep_until(deadline));
            assert!(Instant::now() >= deadline);
        }
    }
}
