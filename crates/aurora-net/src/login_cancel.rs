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

use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::Notify;

/// The cancel of the login the app sent last. The app clears it before it
/// sends a login (`NetClient::login`), so a cancel always belongs to the
/// newest login, even one still queued behind a previous session's logout.
#[derive(Default)]
pub(crate) struct LoginCancel {
    asked: AtomicBool,
    notify: Notify,
}

impl LoginCancel {
    /// Before a new login is sent: an earlier cancel no longer counts.
    pub fn clear(&self) {
        self.asked.store(false, Ordering::SeqCst);
    }

    /// The user cancels the login in progress (or about to start).
    pub fn cancel(&self) {
        self.asked.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    /// Resolves once the login is cancelled, at once if it already is.
    async fn cancelled(&self) {
        loop {
            // registered before the flag is read, so a cancel between the
            // two is not missed
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.asked.load(Ordering::SeqCst) {
                return;
            }
            notified.await;
        }
    }

    /// `step`, unless the login is cancelled first (None; `step` is dropped,
    /// which ends its request).
    pub async fn until<F: std::future::Future>(&self, step: F) -> Option<F::Output> {
        tokio::select! {
            biased;
            () = self.cancelled() => None,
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
            let later = cancel.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(20)).await;
                later.cancel();
            });
            let out = tokio::time::timeout(Duration::from_secs(5), cancel.until(std::future::pending::<()>())).await;
            assert_eq!(out, Ok(None), "the cancel ends the wait");
        });
    }

    #[test]
    fn a_cancel_sent_before_the_login_starts_still_counts() {
        rt().block_on(async {
            let cancel = LoginCancel::default();
            cancel.clear();
            cancel.cancel();
            assert_eq!(cancel.until(async { 7 }).await, None, "the queued login is cancelled");
        });
    }

    #[test]
    fn a_new_login_forgets_an_earlier_cancel() {
        rt().block_on(async {
            let cancel = LoginCancel::default();
            cancel.cancel();
            cancel.clear();
            assert_eq!(cancel.until(async { 7 }).await, Some(7));
        });
    }

    #[test]
    fn a_step_that_ends_is_not_cancelled() {
        rt().block_on(async {
            let cancel = LoginCancel::default();
            assert_eq!(cancel.until(async { "answer" }).await, Some("answer"));
        });
    }
}
