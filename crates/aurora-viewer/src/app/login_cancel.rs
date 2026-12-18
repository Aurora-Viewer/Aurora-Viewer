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
//! before the login server answers, and the loading screen's Cancel after
//! it.
//!
//! The Second Life viewer, Firestorm and Alchemy label that button "Quit"
//! and close the viewer (`LLProgressView::onCancelButtonClicked`,
//! indra/newview/llprogressview.cpp, then `LLAppViewer::requestQuit`). Aurora
//! returns to the login screen instead, as the issue asks, so that the user
//! can log in again at once. A deliberate difference, noted in the AV plan.
//!
//! The form stays busy until the network side says the session is over, so
//! that two logins never overlap: a login sent at once would otherwise queue
//! behind the old session, whose late end, or late answer, would be taken
//! for the new one's. The network side always says it: a cancelled login
//! ends with `LoginCanceled` as soon as it waits (or starts, when it was
//! queued behind a previous session's end), or with the answer that crossed
//! the cancel; a logout ends with `LoggedOut` within its 6 seconds.
use super::App;
use aurora_net::{NetCommand, NetEvent};

/// The app's side of a cancel: where it stands, and whether the network side
/// runs a session that a logout would end.
#[derive(Default)]
pub(super) struct Tracker {
    pub(super) state: LoginCancel,
    /// From the login's answer to the session's end (LoggedOut, Disconnected,
    /// or a LoginFailed after the answer, a UDP socket refused): only such a
    /// session answers a logout.
    live: bool,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LoginCancel {
    #[default]
    None,
    /// Cancelled before the login server's answer: waiting for the session
    /// to end (`LoginCanceled`), or for the answer that crossed the cancel.
    Asked,
    /// Cancelled after the answer: the logout is sent, waiting for its end.
    LoggingOut,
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
        (LoginCancel::Asked, NetEvent::LoggedIn(_)) => Step::LogOut,
        (
            LoginCancel::Asked,
            NetEvent::LoginCanceled | NetEvent::LoginFailed { .. } | NetEvent::LoggedOut | NetEvent::Disconnected { .. },
        ) => Step::Finish,
        // (a session that fails after its answer, a UDP socket refused,
        // ends with LoginFailed and no LoggedOut)
        (LoginCancel::LoggingOut, NetEvent::LoggedOut | NetEvent::Disconnected { .. } | NetEvent::LoginFailed { .. }) => Step::Finish,
        _ => Step::Pass,
    }
}

impl App {
    /// The login screen's Cancel while a login is under way. True when it
    /// came before the login was sent (the transition's first tenth of a
    /// second, `derez.rs`): the caller drops a `LoginAction::Login` of the
    /// same frame.
    pub(super) fn cancel_login(&mut self) -> bool {
        if self.relogin_waiting() {
            self.cancel_login_wait();
            return false;
        }
        if !self.login_form.busy && self.login_form.transition.is_some() {
            // nothing sent yet: the transition stops, and its login with it
            log::info!("login cancelled by the user before it was sent");
            self.end_login_cancel();
            return true;
        }
        if !self.login_form.busy || self.login_cancel.state != LoginCancel::None {
            return false;
        }
        log::info!("login cancelled by the user");
        if self.demo {
            // the demo's logins never reach the network side
            self.demo_mfa_challenge = None;
            self.end_login_cancel();
            return false;
        }
        self.login_cancel.state = LoginCancel::Asked;
        self.login_form.cancelling = true;
        self.net.cancel_login();
        false
    }

    /// The loading screen's Cancel: the session is logged out and the login
    /// screen comes back, busy until the session is over.
    pub(super) fn cancel_loading(&mut self) {
        self.release_bridge();
        self.net.send(NetCommand::Logout);
        let canceled = aurora_i18n::tr!("app-login-canceled").into();
        self.back_to_login(Some(canceled));
        if self.demo || !self.login_cancel.live {
            // the demo's session ends with the logout; a session that already
            // ended (its setup failed after the answer) answers nothing
            return;
        }
        self.login_cancel.state = LoginCancel::LoggingOut;
        self.login_form.busy = true;
        self.login_form.cancelling = true;
        self.login_progress = Some((aurora_i18n::tr!("app-logging-out").into(), 0.5));
    }

    /// Before an event is handled: true when the cancel took it.
    pub(super) fn login_cancel_event(&mut self, ev: &NetEvent) -> bool {
        match ev {
            NetEvent::LoggedIn(_) => self.login_cancel.live = true,
            NetEvent::LoggedOut | NetEvent::Disconnected { .. } | NetEvent::LoginFailed { .. } | NetEvent::LoginCanceled => {
                self.login_cancel.live = false;
            }
            _ => {}
        }
        match step(self.login_cancel.state, ev) {
            // (no cancel under way: a LoginCanceled cannot come, nothing to do)
            Step::Pass => {
                // the timeline lane still notes the cancellation
                // (the caller returns on it before its own hook)
                if matches!(ev, NetEvent::LoginCanceled) {
                    self.frame_profile.note_network_event(ev);
                    true
                } else {
                    false
                }
            }
            Step::Finish => {
                self.frame_profile.note_network_event(ev);
                log::info!("login cancel confirmed");
                if matches!(self.login_cancel.state, LoginCancel::LoggingOut) || matches!(ev, NetEvent::LoggedOut) {
                    self.session_ended();
                }
                self.end_login_cancel();
                true
            }
            Step::LogOut => {
                log::info!("login answered before its cancel: logging out");
                self.login_cancel.state = LoginCancel::None;
                self.login_form.cancelling = false;
                false
            }
        }
    }

    fn end_login_cancel(&mut self) {
        let was_logging_out = matches!(self.login_cancel.state, LoginCancel::LoggingOut);
        self.login_cancel.state = LoginCancel::None;
        // a cancelled attempt spends its code as a refused one does (the
        // LoginFailed of app.rs, which a cancel takes instead): the next
        // login sends none, and the grid asks for a new one
        self.login_form.mfa_token.clear();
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
        step(self.login_cancel.state, ev) == Step::LogOut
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
        let asked = LoginCancel::Asked;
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
        let out = LoginCancel::LoggingOut;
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
}
