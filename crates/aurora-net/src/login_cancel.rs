// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/llprogressview.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llappviewer.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! Cancel of a login by hand, before the login server's answer (#5035).
//!
//! The Second Life viewer, Firestorm and Alchemy show "Quit" on the login
//! progress (`LLProgressView::onCancelButtonClicked`,
//! indra/newview/llprogressview.cpp): before the login has an answer,
//! `LLAppViewer::requestQuit` sends nothing and the request ends with the
//! viewer. Aurora returns to the login screen instead (the issue's request):
//! the wait for the proxy and the login server stops, nothing is sent, and
//! the user can log in again at once. Once the login has an answer the
//! session goes on to the region, and a cancel then is a logout
//! (`LogoutRequest`, as `requestQuit` sends once there is a region).

use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::Notify;

/// The cancels of the logins, each scoped to its own login: the app numbers
/// the logins it sends (`sent`), the network side numbers them the same way
/// as it takes them from the queue (`next_attempt`, commands keep their
/// order), and a cancel covers every login sent until then. A login still
/// queued behind a previous session's end is cancelled when it starts; a
/// login sent after the cancel is not.
#[derive(Default)]
pub(crate) struct LoginCancel {
    /// Logins the app sent.
    sent: AtomicU64,
    /// Logins the network side took from the queue.
    taken: AtomicU64,
    /// The newest login cancelled (0: none).
    cancelled: AtomicU64,
    notify: Notify,
}

impl LoginCancel {
    /// A login is about to be sent: its number.
    pub fn send(&self) -> u64 {
        self.sent.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// The network side takes a login from the queue (run, or dropped as
    /// "already logged in"): its number, the one `send` gave it.
    pub fn next_attempt(&self) -> u64 {
        self.taken.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// The user cancels the logins sent so far.
    pub fn cancel(&self) {
        self.cancelled.fetch_max(self.sent.load(Ordering::SeqCst), Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    fn is_cancelled(&self, attempt: u64) -> bool {
        self.cancelled.load(Ordering::SeqCst) >= attempt
    }

    /// Resolves once `attempt` is cancelled, at once if it already is.
    async fn cancelled(&self, attempt: u64) {
        loop {
            // registered before the number is read, so a cancel between the
            // two is not missed
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.is_cancelled(attempt) {
                return;
            }
            notified.await;
        }
    }

    /// `step` of login `attempt`, unless that login is cancelled first
    /// (None; `step` is dropped, which ends its request).
    pub async fn until<F: std::future::Future>(&self, attempt: u64, step: F) -> Option<F::Output> {
        tokio::select! {
            biased;
            () = self.cancelled(attempt) => None,
            out = step => Some(out),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Duration;

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime")
    }

    #[test]
    fn a_cancel_stops_a_step_that_never_ends() {
        rt().block_on(async {
            let cancel = Arc::new(LoginCancel::default());
            let attempt = cancel.send();
            assert_eq!(cancel.next_attempt(), attempt);
            let later = cancel.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(20)).await;
                later.cancel();
            });
            let out = tokio::time::timeout(Duration::from_secs(5), cancel.until(attempt, std::future::pending::<()>())).await;
            assert_eq!(out, Ok(None), "the cancel ends the wait");
        });
    }

    #[test]
    fn a_login_cancelled_while_queued_is_cancelled_when_it_starts() {
        rt().block_on(async {
            let cancel = LoginCancel::default();
            cancel.send();
            cancel.cancel();
            let attempt = cancel.next_attempt();
            assert_eq!(cancel.until(attempt, async { 7 }).await, None);
        });
    }

    #[test]
    fn a_cancel_belongs_to_the_logins_sent_before_it() {
        rt().block_on(async {
            let cancel = LoginCancel::default();
            // B is sent and cancelled while a previous session still ends,
            // then C is sent: B starts cancelled, C runs
            cancel.send();
            cancel.cancel();
            cancel.send();
            let b = cancel.next_attempt();
            let c = cancel.next_attempt();
            assert_eq!(cancel.until(b, async { "b" }).await, None);
            assert_eq!(cancel.until(c, async { "c" }).await, Some("c"));
        });
    }

    #[test]
    fn a_step_that_ends_is_not_cancelled() {
        rt().block_on(async {
            let cancel = LoginCancel::default();
            let attempt = cancel.send();
            assert_eq!(cancel.until(attempt, async { "answer" }).await, Some("answer"));
        });
    }
}
