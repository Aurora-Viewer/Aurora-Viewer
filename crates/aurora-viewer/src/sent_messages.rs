// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] llwindow/llwindowwin32.cpp, llwindow/llwindowwin32.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! Messages other threads and programs send the viewer's windows, answered
//! during the frame limiter's wait on Windows (#2161).
//!
//! A message sent to a window (`SendMessage` from another thread or
//! program) waits until the window's thread reads its queue; the viewer's
//! main thread reads it between two frames only, so the sender waited up to
//! a frame for each answer. The Windows On-Screen Keyboard, with its text
//! prediction on, asks the focused window a run of accessibility questions
//! (`WM_GETOBJECT`, eight one after the other) at each layout switch and
//! each change of the window's IME context, and the mouse pointer froze for
//! as long as it waited: about 140 ms each time. The Second Life viewer,
//! Firestorm and Alchemy read their window's messages on a thread of its own,
//! always waiting in `GetMessage` (`LLWindowWin32::LLWindowWin32Thread::run`,
//! the same in all three for this; followed here from the Second Life viewer,
//! indra/llwindow/llwindowwin32.cpp, originally LGPL 2.1), and answer at once.
//!
//! Here the main thread, while the limiter waits for the next frame, waits
//! for sent messages instead of sleeping (`MsgWaitForMultipleObjectsEx`,
//! `QS_SENDMESSAGE`) and lets Windows deliver them (`PeekMessageW` with
//! `PM_QS_SENDMESSAGE`: sent messages only, nothing posted is taken). Their
//! window procedure runs inside the frame's event handler, where winit puts
//! the events they raise in its buffer and hands them to the viewer after the
//! frame, as during Windows' own loops. The one event winit does not buffer,
//! `RedrawRequested` from a sent `WM_PAINT`, is kept from it by the window
//! procedure hook of `window_hold.rs`, so the deliveries only happen with
//! that hook in place and never while Windows holds the window (its helper
//! sends `WM_PAINT` then). With no limiter's wait (no frame cap, or a frame
//! cap the frames already take), the messages are still read between
//! frames only. Linux and macOS sleep as before.

use std::time::Duration;

/// The whole milliseconds a wait of `left` may block for (rounded down: the
/// caller spins the rest).
fn whole_ms(left: Duration) -> u32 {
    left.as_millis().min(u128::from(u32::MAX)) as u32
}

/// Sleep for `duration` on the main thread; on Windows, answer the messages
/// sent to the viewer's windows meanwhile when that is safe.
pub fn sleep(duration: Duration) {
    #[cfg(windows)]
    if crate::window_hold::may_deliver_sent() {
        win32::sleep(duration);
        return;
    }
    std::thread::sleep(duration);
}

#[cfg(windows)]
mod win32 {
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_NOREMOVE, PM_QS_SENDMESSAGE, PeekMessageW, QS_SENDMESSAGE,
    };

    /// Deliver what other threads sent this thread's windows, nothing else.
    fn deliver() {
        crate::window_hold::delivering_sent(true);
        // SAFETY: an MSG the call may write; with PM_NOREMOVE and
        // PM_QS_SENDMESSAGE it delivers the sent messages to their window
        // procedures and takes no posted message from the queue.
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE);
        }
        crate::window_hold::delivering_sent(false);
    }

    pub fn sleep(duration: Duration) {
        let end = Instant::now() + duration;
        // (one already waiting)
        deliver();
        loop {
            let ms = super::whole_ms(end.saturating_duration_since(Instant::now()));
            if ms == 0 {
                return;
            }
            // SAFETY: no handle; wakes for a sent message in this thread's
            // queue, seen or not (MWMO_INPUTAVAILABLE), or at the timeout.
            let woke = unsafe { MsgWaitForMultipleObjectsEx(0, std::ptr::null(), ms, QS_SENDMESSAGE, MWMO_INPUTAVAILABLE) };
            if woke != WAIT_OBJECT_0 {
                return;
            }
            deliver();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The wait blocks whole milliseconds, rounded down, so it never
    /// overshoots the limiter's target; the caller spins the rest.
    #[test]
    fn the_wait_blocks_whole_milliseconds_rounded_down() {
        assert_eq!(whole_ms(Duration::ZERO), 0);
        assert_eq!(whole_ms(Duration::from_micros(999)), 0);
        assert_eq!(whole_ms(Duration::from_micros(13_700)), 13);
        assert_eq!(whole_ms(Duration::from_secs(u64::MAX / 1_000_000)), u32::MAX);
    }

    /// Without a window hook to keep `WM_PAINT` away, or while Windows holds
    /// the window, the sleep is a plain sleep and still lasts its duration.
    #[test]
    fn a_sleep_lasts_its_duration() {
        let start = std::time::Instant::now();
        sleep(Duration::from_millis(3));
        assert!(start.elapsed() >= Duration::from_millis(3));
    }
}
