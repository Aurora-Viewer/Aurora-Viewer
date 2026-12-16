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

//! Cancel of a login by hand (#5035): the Cancel beside the login progress,
//! or Escape, before the login server answers, and the loading screen's
//! Cancel after it.
//!
//! The Second Life viewer, Firestorm and Alchemy label that button "Quit"
//! and close the viewer (`LLProgressView::onCancelButtonClicked`,
//! indra/newview/llprogressview.cpp, then `LLAppViewer::requestQuit`). Aurora
//! returns to the login screen instead, as the issue asks, so that the user
//! can log in again at once. A deliberate difference, noted in TASKS.md.
//!
//! The form stays busy until the network side says the session is over: a
//! login sent at once would otherwise queue behind the old session, and that
//! session's late end would reset the form under the new one.
use super::App;
use aurora_net::{NetCommand, NetEvent};
use std::time::{Duration, Instant};

/// Past this, a cancel the network side has not confirmed ends anyway (it
/// answers within milliseconds before the login reply, and within the
/// logout's 6 seconds after it; a login still queued behind a previous
/// session's end answers once it starts). The cancel stays the login's own
/// (`NetClient::cancel_login`): a login sent after it is not cancelled.
const CONFIRM_LIMIT: Duration = Duration::from_secs(15);

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LoginCancel {
    #[default]
    None,
    /// Cancelled before the login server's answer: waiting for the session
    /// to end (`LoginCanceled`), or for the answer that crossed the cancel.
    Asked(Instant),
    /// Cancelled after the answer: the logout is sent, waiting for its end.
    LoggingOut(Instant),
}

/// What an event of the network side does to a cancel under way.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    /// Not the cancel's: handled as usual.
    Pass,
    /// The session is over: back to the login screen, the cancel said.
    Finish,
    /// The login's answer crossed the cancel: the session starts, then is
    /// logged out at once.
    LogOut,
}

fn step(state: LoginCancel, event: &NetEvent) -> Step {
    match (state, event) {
        (LoginCancel::None, _) => Step::Pass,
        (LoginCancel::Asked(_), NetEvent::LoggedIn(_)) => Step::LogOut,
        (
            LoginCancel::Asked(_),
            NetEvent::LoginCanceled | NetEvent::LoginFailed { .. } | NetEvent::LoggedOut | NetEvent::Disconnected { .. },
        ) => Step::Finish,
        // (a session that fails after its answer, a UDP socket refused,
        // ends with LoginFailed and no LoggedOut)
        (LoginCancel::LoggingOut(_), NetEvent::LoggedOut | NetEvent::Disconnected { .. } | NetEvent::LoginFailed { .. }) => Step::Finish,
        _ => Step::Pass,
    }
}

fn overdue(state: LoginCancel, now: Instant) -> bool {
    match state {
        LoginCancel::None => false,
        LoginCancel::Asked(since) | LoginCancel::LoggingOut(since) => now.duration_since(since) >= CONFIRM_LIMIT,
    }
}

impl App {
    /// The login screen's Cancel or Escape while a login is under way.
    pub(super) fn cancel_login(&mut self) {
        if self.relogin_waiting() {
            self.cancel_login_wait();
            return;
        }
        if !self.login_form.busy || self.login_cancel != LoginCancel::None {
            return;
        }
        log::info!("login cancelled by the user");
        if self.demo {
            // the demo's logins never reach the network side
            self.demo_mfa_challenge = None;
            self.end_login_cancel();
            return;
        }
        self.login_cancel = LoginCancel::Asked(Instant::now());
        self.login_form.cancelling = true;
        self.net.cancel_login();
    }

    /// The loading screen's Cancel: the session is logged out and the login
    /// screen comes back, busy until the session is over.
    pub(super) fn cancel_loading(&mut self) {
        self.release_bridge();
        self.net.send(NetCommand::Logout);
        let canceled = aurora_i18n::tr!("app-login-canceled").into();
        self.back_to_login(Some(canceled));
        if self.demo {
            // the demo's session ends with the logout
            return;
        }
        self.login_cancel = LoginCancel::LoggingOut(Instant::now());
        self.login_form.busy = true;
        self.login_form.cancelling = true;
        self.login_progress = Some((aurora_i18n::tr!("app-logging-out").into(), 0.5));
    }

    /// Before an event is handled: true when the cancel took it.
    pub(super) fn login_cancel_event(&mut self, ev: &NetEvent) -> bool {
        match step(self.login_cancel, ev) {
            // the end of a login cancelled earlier, whose cancel already
            // ended by its time limit: nothing left to do
            Step::Pass => matches!(ev, NetEvent::LoginCanceled),
            Step::Finish => {
                log::info!("login cancel confirmed");
                if matches!(self.login_cancel, LoginCancel::LoggingOut(_)) || matches!(ev, NetEvent::LoggedOut) {
                    self.session_ended();
                }
                self.end_login_cancel();
                true
            }
            Step::LogOut => {
                log::info!("login answered before its cancel: logging out");
                self.login_cancel = LoginCancel::None;
                self.login_form.cancelling = false;
                false
            }
        }
    }

    /// Each frame of the login screen: a cancel the network side never
    /// confirmed ends anyway.
    pub(super) fn poll_login_cancel(&mut self) {
        if overdue(self.login_cancel, Instant::now()) {
            log::warn!("login cancel not confirmed by the network side: back to the login screen");
            if matches!(self.login_cancel, LoginCancel::LoggingOut(_)) {
                self.session_ended();
            }
            self.end_login_cancel();
        }
    }

    fn end_login_cancel(&mut self) {
        let was_logging_out = matches!(self.login_cancel, LoginCancel::LoggingOut(_));
        self.login_cancel = LoginCancel::None;
        let canceled = aurora_i18n::tr!("app-login-canceled").into();
        if was_logging_out {
            self.back_to_login(Some(canceled));
        } else {
            self.login_form.busy = false;
            self.login_form.transition = None;
            self.login_form.pending_connect = None;
            self.login_form.focused = false;
            self.login_progress = None;
            self.login_form.error = Some(canceled);
        }
        self.login_form.cancelling = false;
    }

    /// Whether this event is the login answer that crossed a cancel.
    pub(super) fn login_answer_crossed_cancel(&self, ev: &NetEvent) -> bool {
        step(self.login_cancel, ev) == Step::LogOut
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed() -> NetEvent {
        NetEvent::LoginFailed {
            error: String::new(),
            mfa_required: false,
            tos_required: false,
            critical_required: false,
            bad_credentials: false,
            previous_session: true,
            next_server: None,
            unencrypted_server: None,
        }
    }

    fn logged_in() -> NetEvent {
        // the demo's answer: the test needs one of the kind only
        crate::demo::events()
            .into_iter()
            .find(|ev| matches!(ev, NetEvent::LoggedIn(_)))
            .expect("the demo logs in")
    }

    #[test]
    fn no_cancel_lets_every_event_pass() {
        for ev in [NetEvent::LoginCanceled, failed(), logged_in(), NetEvent::LoggedOut] {
            assert_eq!(step(LoginCancel::None, &ev), Step::Pass);
        }
    }

    #[test]
    fn a_cancel_before_the_answer_ends_with_the_session() {
        let asked = LoginCancel::Asked(Instant::now());
        assert_eq!(step(asked, &NetEvent::LoginCanceled), Step::Finish);
        // a refusal that crossed the cancel is not shown, nor retried
        // (a "presence" refusal would start the countdown)
        assert_eq!(step(asked, &failed()), Step::Finish);
        // an answer that crossed it: the session starts, then logs out
        assert_eq!(step(asked, &logged_in()), Step::LogOut);
        // other news of the login passes
        let progress = NetEvent::LoginProgress {
            message: String::new(),
            fraction: 0.1,
        };
        assert_eq!(step(asked, &progress), Step::Pass);
    }

    #[test]
    fn a_cancel_after_the_answer_waits_for_the_logout() {
        let out = LoginCancel::LoggingOut(Instant::now());
        assert_eq!(step(out, &NetEvent::LoggedOut), Step::Finish);
        let lost = NetEvent::Disconnected {
            reason: String::new(),
            lost: true,
        };
        assert_eq!(step(out, &lost), Step::Finish);
        // a session that fails after its answer sends no LoggedOut
        assert_eq!(step(out, &failed()), Step::Finish);
        // the region's news until then is the old session's, handled as usual
        assert_eq!(step(out, &logged_in()), Step::Pass);
    }

    #[test]
    fn an_unconfirmed_cancel_ends_after_its_limit() {
        let now = Instant::now();
        assert!(!overdue(LoginCancel::None, now));
        assert!(!overdue(LoginCancel::Asked(now), now));
        assert!(overdue(LoginCancel::Asked(now), now + CONFIRM_LIMIT));
        assert!(overdue(LoginCancel::LoggingOut(now), now + CONFIRM_LIMIT + Duration::from_secs(1)));
    }
}
