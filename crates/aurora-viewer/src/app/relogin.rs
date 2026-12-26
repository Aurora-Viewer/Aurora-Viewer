//! Logging in again to an account whose previous session may still be on the
//! grid (#956): the login waits for it on the login screen, then starts by
//! itself (login_wait.rs).
use super::App;
use crate::login_wait::{self, Pending, Reason};
use aurora_net::login::LastExec;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Relogin {
    /// The login held back, with its countdown.
    pending: Option<Pending>,
    /// The next `start_login` goes through: its wait just ended.
    skip: bool,
    /// Automatic attempts after a "presence" refusal in a row.
    retries: u32,
    /// The account of the running session, and its last heartbeat.
    session: Option<((String, String), Instant)>,
}

impl App {
    fn login_key(&self) -> (String, String) {
        (self.settings.login_uri(), self.settings.username.trim().to_lowercase())
    }

    /// The last session of the account about to log in (the demo's made-up
    /// one with `AURORA_DEMO_LOGIN_WAIT`).
    fn previous_session(&self) -> Option<login_wait::Session> {
        if self.demo {
            return demo_session();
        }
        login_wait::load(&self.login_key())
    }

    /// Whether the updater refuses a login about to start: with what its
    /// check has found up to now, read this frame or not (#4168), on the
    /// channel chosen now.
    pub(super) fn update_blocks_login(&mut self) -> bool {
        update_blocks(&mut self.updater, &mut self.settings, self.net.runtime())
    }

    /// A login asked for from outside the form (`--login`, a card) whose
    /// password was found.
    pub(super) fn asked_login(&mut self) -> HeldLogin {
        let update_blocks = self.update_blocks_login();
        held_login(true, self.updater.required(), update_blocks)
    }

    /// What the login server is told of that session.
    pub(super) fn last_exec(&self) -> LastExec {
        login_wait::last_exec(self.previous_session().as_ref())
    }

    /// `start_login`: true when the login waits for the previous session
    /// first (it starts again by itself, `poll_login_wait`).
    pub(super) fn hold_login(&mut self) -> bool {
        if std::mem::take(&mut self.relogin.skip) {
            return false;
        }
        let Some((wait, reason)) = login_wait::wait(self.previous_session().as_ref(), crate::credentials::now()) else {
            return false;
        };
        log::info!("login waits {} s for the previous session ({reason:?})", wait.as_secs());
        self.begin_login_wait(Pending::new(Instant::now(), wait, reason, None));
        true
    }

    fn begin_login_wait(&mut self, pending: Pending) {
        self.login_form.busy = true;
        self.login_form.error = None;
        self.login_progress = Some(pending.progress(Instant::now()));
        self.relogin.pending = Some(pending);
    }

    /// Whether the login screen counts down to a login held back.
    pub(super) fn relogin_waiting(&self) -> bool {
        self.relogin.pending.is_some()
    }

    /// The countdown's Escape, or the Cancel beside it: the held login is
    /// dropped, and the form is idle again ([`idle_after_cancelled_wait`]).
    pub(super) fn cancel_login_wait(&mut self) {
        let Some(pending) = self.relogin.pending.take() else {
            return;
        };
        log::info!("login wait cancelled");
        self.relogin.retries = 0;
        self.login_progress = None;
        idle_after_cancelled_wait(&mut self.login_form, pending.message);
    }

    /// Each frame of the login screen: the countdown, Escape to cancel it,
    /// and the login once it is over.
    pub(super) fn poll_login_wait(&mut self, ctx: &egui::Context) {
        if self.relogin.pending.is_none() {
            return;
        }
        let update_blocks = self.update_blocks_login();
        let Some(pending) = &self.relogin.pending else {
            return;
        };
        let now = Instant::now();
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.cancel_login_wait();
            return;
        }
        // a required update found while the login was held (its check may
        // end after the login's own wait, #4168) stops it: the form is back,
        // with the reason the update gives
        match held_login(now >= pending.until, self.updater.required(), update_blocks) {
            HeldLogin::Drop => {
                log::info!("held login dropped: an update is required");
                self.cancel_login_wait();
            }
            HeldLogin::Start => {
                self.relogin.pending = None;
                self.relogin.skip = true;
                self.login_progress = None;
                self.start_login();
            }
            HeldLogin::Wait => {
                let (mut text, done) = pending.progress(now);
                if now >= pending.until
                    && let Some(reason) = self.updater.login_block_reason()
                {
                    text = reason.to_owned();
                }
                self.login_progress = Some((text, done));
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        }
    }

    /// The login server is still logging out a previous session of this
    /// account: tried again after a minute, `MAX_AUTO_RETRIES` times in a
    /// row. False when the refusal is to be shown as it is.
    pub(super) fn retry_after_refusal(&mut self, message: &str) -> bool {
        if self.relogin.retries >= login_wait::MAX_AUTO_RETRIES {
            self.relogin.retries = 0;
            return false;
        }
        self.relogin.retries += 1;
        log::info!(
            "login refused, the grid is still logging out the previous session: try {} in {} s",
            self.relogin.retries,
            login_wait::AFTER_REFUSAL.as_secs()
        );
        let message = (!message.trim().is_empty()).then(|| message.to_owned());
        self.begin_login_wait(Pending::new(Instant::now(), login_wait::AFTER_REFUSAL, Reason::Refused, message));
        true
    }

    /// LoggedIn: the session is recorded for the next login to this account.
    pub(super) fn session_started(&mut self, session_id: uuid::Uuid) {
        self.relogin.retries = 0;
        let key = self.login_key();
        if !self.demo {
            login_wait::started(&key, session_id, crate::credentials::now());
        }
        self.relogin.session = Some((key, Instant::now()));
    }

    /// While logged in: the session's sign of life, every `HEARTBEAT`.
    pub(super) fn session_heartbeat(&mut self, now: Instant) {
        let demo = self.demo;
        let Some((key, last)) = &mut self.relogin.session else {
            return;
        };
        if now.duration_since(*last) < login_wait::HEARTBEAT {
            return;
        }
        *last = now;
        if !demo {
            login_wait::alive(key, crate::credentials::now());
        }
    }

    /// The viewer saw the session end (logout, lost link, kick).
    pub(super) fn session_ended(&mut self) {
        if let Some((key, _)) = self.relogin.session.take()
            && !self.demo
        {
            login_wait::ended(&key, crate::credentials::now());
        }
    }

    /// `AURORA_DEMO_LOGIN_WAIT=refused`: the offline login server answers as
    /// the grid does while it logs out a previous session, once.
    pub(super) fn demo_refusal(&mut self) -> bool {
        if std::env::var("AURORA_DEMO_LOGIN_WAIT").as_deref() != Ok("refused") || self.relogin.retries > 0 {
            return false;
        }
        log::info!("demo login: refused, a previous session is still on the grid");
        self.on_app_event(aurora_net::NetEvent::LoginFailed {
            error: aurora_i18n::tr!("app-demo-login-pending-logout").into(),
            mfa_required: false,
            tos_required: false,
            critical_required: false,
            bad_credentials: false,
            previous_session: true,
            next_server: None,
            unencrypted_server: None,
        });
        true
    }
}

fn update_blocks(
    updater: &mut crate::updater::Updater,
    settings: &mut crate::settings::Settings,
    runtime: &tokio::runtime::Handle,
) -> bool {
    updater.read_required(settings);
    updater.sync_channel(settings, runtime);
    updater.blocks_login()
}

/// What becomes of a login held back.
#[derive(Debug, PartialEq)]
pub(super) enum HeldLogin {
    Wait,
    Start,
    Drop,
}

/// `over`: its countdown has ended. It then starts as a click on Log In would:
/// not while the update check holds logins (`Updater::blocks_login`).
fn held_login(over: bool, update_required: bool, update_blocks: bool) -> HeldLogin {
    if update_required {
        HeldLogin::Drop
    } else if over && !update_blocks {
        HeldLogin::Start
    } else {
        HeldLogin::Wait
    }
}

/// The login form's message once a countdown is cancelled: the grid's refusal
/// that held the login, when there is one, since it says what the user needs
/// next (the previous session is still on the grid, and a login now is
/// refused again); else "Login canceled.", as every other cancel of a login
/// says (login_cancel.rs), not an empty form.
fn wait_cancelled_message(held: Option<String>) -> String {
    held.unwrap_or_else(|| aurora_i18n::tr!("app-login-canceled").into())
}

/// The login form once a countdown is cancelled: idle, saying why, and without
/// the two-factor code typed for the held login, as every other cancel of a
/// login drops it (`end_login_cancel`, login_cancel.rs). A code held through
/// the countdown is likely expired anyway, and the next login asks for a new
/// one instead of sending it unseen.
fn idle_after_cancelled_wait(form: &mut crate::ui::login::LoginForm, held: Option<String>) {
    form.busy = false;
    form.transition = None;
    form.mfa_token.clear();
    form.error = Some(wait_cancelled_message(held));
}

/// `AURORA_DEMO_LOGIN_WAIT=logout|sudden`: the demo account's previous
/// session logged out, or was never seen ending, when the viewer started.
fn demo_session() -> Option<login_wait::Session> {
    static START: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let mode = std::env::var("AURORA_DEMO_LOGIN_WAIT").ok()?;
    let at = *START.get_or_init(crate::credentials::now);
    let ended = match mode.as_str() {
        "logout" => Some(at),
        "sudden" => None,
        _ => return None,
    };
    Some(login_wait::Session {
        session_id: uuid::Uuid::from_u128(0xa0e0_a6e1_0000_0000_0000_0000_0000_0956),
        started: at.saturating_sub(600),
        alive: at,
        ended,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #4168: a held login starts at the end of its countdown, unless the
    /// update check holds logins; a required update drops it at any time.
    #[test]
    fn a_held_login_waits_for_the_update_check_too() {
        for over in [false, true] {
            assert_eq!(held_login(over, true, true), HeldLogin::Drop);
            assert_eq!(held_login(over, false, true), HeldLogin::Wait);
        }
        assert_eq!(held_login(false, false, false), HeldLogin::Wait);
        assert_eq!(held_login(true, false, false), HeldLogin::Start);
    }

    /// The countdown over and the login's wait for the check too, with a
    /// required update found that no frame has read: dropped, unless this
    /// version may still sign in for a while.
    #[test]
    fn a_held_login_reads_the_required_update_just_found() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        for (grace, becomes) in [(0, HeldLogin::Drop), (3600, HeldLogin::Start)] {
            let mut updater = crate::updater::Updater::new(rt.handle(), aurora_updater::feed::Channel::Stable);
            updater.find_required_for_test(Duration::from_secs(grace));
            let mut settings = crate::settings::Settings::default();
            let blocks = update_blocks(&mut updater, &mut settings, rt.handle());
            assert_eq!(held_login(true, updater.required(), blocks), becomes);
        }
    }

    /// A channel changed in the frame of the click: the login waits for that
    /// channel's check instead of leaving before it.
    #[test]
    fn a_login_waits_for_the_channel_just_chosen() {
        use aurora_updater::feed::Channel;
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let mut updater = crate::updater::Updater::new(rt.handle(), Channel::Stable);
        updater.end_check_for_test();
        let mut settings = crate::settings::Settings {
            update_channel: Channel::Stable,
            ..Default::default()
        };
        assert!(!update_blocks(&mut updater, &mut settings, rt.handle()));
        settings.update_channel = Channel::Beta;
        assert!(update_blocks(&mut updater, &mut settings, rt.handle()));
        assert_eq!(held_login(true, updater.required(), true), HeldLogin::Wait);
    }

    /// #5035: a countdown cancelled before any refusal (the wait for a
    /// previous session not seen ending) says the login was cancelled; one
    /// held by the grid's refusal keeps that refusal.
    #[test]
    fn a_cancelled_countdown_says_why_the_form_is_idle() {
        assert_eq!(wait_cancelled_message(None), aurora_i18n::tr!("app-login-canceled"));
        let refusal = "Your previous session is still logging out.".to_owned();
        assert_eq!(wait_cancelled_message(Some(refusal.clone())), refusal);
    }

    /// A countdown cancelled after a two-factor code was typed leaves the form
    /// idle without that code, so the next login asks for a new one.
    #[test]
    fn a_cancelled_countdown_drops_the_typed_two_factor_code() {
        let mut form = crate::ui::login::LoginForm {
            busy: true,
            mfa_token: "123456".into(),
            ..Default::default()
        };
        idle_after_cancelled_wait(&mut form, None);
        assert!(!form.busy);
        assert!(form.transition.is_none());
        assert!(form.mfa_token.is_empty());
        assert_eq!(form.error, Some(wait_cancelled_message(None)));
    }
}
