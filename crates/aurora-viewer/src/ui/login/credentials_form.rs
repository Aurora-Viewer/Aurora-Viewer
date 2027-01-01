// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fspanellogin.cpp, newview/fspanellogin.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Full first-account/Add form, and a compact prompt for an existing account.
use super::{LoginForm, REMEMBERED_PASSWORD_MASK, field};
use crate::login_accounts::Account;
use crate::settings::Settings;
use crate::theme::Palette;
use crate::ui::{
    icons::Icons,
    widgets::{self, ActionKind},
};
use egui::{Id, RichText, Vec2};

/// The side of the Cancel beside the login progress.
pub(super) const CANCEL_SIDE: f32 = 16.0;

/// The Cancel of a login under way (#5035): asks the app through
/// `LoginForm::cancel_login`, greyed while a cancel waits for its end.
pub(super) fn cancel_button(ui: &mut egui::Ui, p: &Palette, form: &mut LoginForm) {
    let enabled = !form.cancelling && !form.cancel_login;
    if widgets::icon_button_sized(ui, p, "x", aurora_i18n::tr!("common-cancel"), enabled, CANCEL_SIDE) {
        form.cancel_login = true;
    }
}

pub(super) fn connection_progress(ui: &mut egui::Ui, p: &Palette, progress: Option<(&str, f32)>, form: &mut LoginForm) {
    let (message, fraction) = progress.unwrap_or((aurora_i18n::tr!("app-connecting"), 0.05));
    let width = ui.available_width();
    // a row no taller than its button: the progress keeps the height of the
    // login button it replaces (derez.rs)
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = CANCEL_SIDE;
        ui.horizontal(|ui| {
            let label = width - CANCEL_SIDE - ui.spacing().item_spacing.x;
            ui.add(widgets::elided_label(
                ui,
                RichText::new(message).size(11.5).color(p.violet_pale),
                label,
            ));
            cancel_button(ui, p, form);
        });
    });
    widgets::progress(ui, p, "account_connection_progress", fraction, width, "", None);
}

pub fn content(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    settings: &mut Settings,
    form: &mut LoginForm,
    new_account: bool,
    progress: Option<(&str, f32)>,
) -> bool {
    let grids_open = crate::ui::grids::is_open(ui.ctx());
    // the keys typed in the sign-up page reach egui too: its Enter is not
    // ours; nor is the Enter of a focused Try again, which presses it; nor
    // is Enter under a dialog over the login screen (the update prompt's
    // Enter clicks its own main button, #7260). The password window is a
    // dialog too: Enter logs in from its fields, their eye and switches,
    // and presses any other button that has the focus
    let retry_focused = form.store_retry_button.is_some_and(|id| ui.ctx().memory(|m| m.has_focus(id)));
    let rows = std::mem::take(&mut form.enter_rows);
    let in_a_row = || {
        let focused = ui.ctx().memory(|m| m.focused()).and_then(|id| ui.ctx().read_response(id));
        focused.is_some_and(|focused| rows.iter().any(|row| row.contains(focused.rect.center().y)))
    };
    let enter = !grids_open
        && !form.signup_open
        && !retry_focused
        && !egui::Popup::is_any_open(ui.ctx())
        && ui
            .ctx()
            .memory(|m| m.top_modal_layer())
            .is_none_or(|top| top == ui.layer_id() && in_a_row())
        && widgets::enter_pressed(ui);
    let can = ui
        .add_enabled_ui(!form.busy && !grids_open, |ui| {
            ui.label(
                RichText::new(if new_account {
                    aurora_i18n::tr!("login-accounts-add")
                } else {
                    &settings.username
                })
                .size(20.0)
                .strong()
                .color(p.ink),
            );
            ui.add_space(10.0);
            let user = if new_account {
                let mut options = Account::from_settings(settings, form.remember_mfa, None);
                // the name typed so far: an account stored here offers its
                // favourites (FSPanelLogin::onUsernameTextChanged)
                let key = options.key();
                let mut favorites = super::StartFavorites::of(&form.favorites, &form.start_favorite, &key);
                let edited = super::carousel::controls(ui, p, icons, &mut options, &mut form.start_slurl, &mut favorites, &settings.grids);
                favorites.keep(&mut form.start_favorite, key);
                if edited {
                    let changed_grid = options.uri != settings.login_uri();
                    options.apply(settings);
                    if changed_grid {
                        form.stored = None;
                        form.stored_for = None;
                        form.password.clear();
                        form.mfa_authorization = None;
                        form.mfa_for = None;
                        form.mfa_token.clear();
                        form.show_mfa = false;
                        form.error = None;
                        form.tos_message = None;
                        form.agree_tos = false;
                        form.critical_message = None;
                        form.read_critical = false;
                        form.forget_next_server();
                    }
                }
                ui.add_space(8.0);
                super::caption(ui, p, aurora_i18n::tr!("common-username"));
                let user = field(
                    ui,
                    p,
                    icons,
                    "new_account_user",
                    "user-filled",
                    aurora_i18n::tr!("extra-first-last-or-username"),
                    &mut settings.username,
                    None,
                );
                if user.changed() {
                    form.show_mfa = false;
                    form.mfa_token.clear();
                    form.error = None;
                    form.tos_message = None;
                    form.agree_tos = false;
                    form.critical_message = None;
                    form.read_critical = false;
                    form.forget_next_server();
                }
                Some(user)
            } else {
                None
            };
            let key = (settings.login_uri(), settings.username.trim().to_lowercase());
            let password = if new_account || !form.show_mfa || (form.stored.is_none() && form.password.is_empty()) {
                super::caption(ui, p, aurora_i18n::tr!("ui-login-password"));
                let response = field(
                    ui,
                    p,
                    icons,
                    "account_login_password",
                    "lock-filled",
                    if form.stored.is_some() { REMEMBERED_PASSWORD_MASK } else { "" },
                    &mut form.password,
                    Some(&mut form.show_password),
                );
                let remember = widgets::switch_labeled(
                    ui,
                    p,
                    &mut settings.remember_password,
                    aurora_i18n::tr!("ui-login-remember-password"),
                )
                .on_hover_text(super::remember_password_hint());
                form.enter_rows.push(egui::Rangef::new(response.rect.top(), remember.rect.bottom()));
                super::store_notice(ui, p, form, settings.remember_password, &key);
                Some(response)
            } else {
                // the 2FA authorization still read, or refused
                super::store_notice(ui, p, form, settings.remember_password, &key);
                None
            };
            let mfa = if form.show_mfa {
                ui.add_space(8.0);
                super::caption(ui, p, aurora_i18n::tr!("ui-login-authentication-code-2fa"));
                let response = field(
                    ui,
                    p,
                    icons,
                    "account_mfa",
                    "shield-lock-filled",
                    "000000",
                    &mut form.mfa_token,
                    None,
                );
                let remember = widgets::checkbox(ui, p, &mut form.remember_mfa, aurora_i18n::tr!("login-accounts-remember-mfa"));
                if remember.changed() {
                    form.remember_mfa_touched = true;
                }
                form.enter_rows.push(egui::Rangef::new(response.rect.top(), remember.rect.bottom()));
                ui.label(RichText::new(aurora_i18n::tr!("login-accounts-mfa-once")).size(11.0).color(p.muted));
                Some(response)
            } else {
                None
            };
            if !form.focused && !form.busy {
                if let Some(mfa) = mfa {
                    mfa.request_focus();
                } else if settings.username.is_empty()
                    && let Some(user) = user
                {
                    user.request_focus();
                } else if let Some(password) = password {
                    password.request_focus();
                }
                form.focused = true;
            }
            if let Some(terms) = &form.tos_message {
                crate::ui::scroll_area::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
                    ui.label(terms);
                });
                if let Some(url) = super::terms_url(terms, &settings.login_uri()) {
                    super::terms_link(ui, p, &url);
                }
                widgets::checkbox(
                    ui,
                    p,
                    &mut form.agree_tos,
                    aurora_i18n::tr!("ui-login-i-accept-the-terms-and-want-to-log-in"),
                );
            }
            // its own step: reading it acknowledges this message only
            if let Some(message) = &form.critical_message {
                ui.label(RichText::new(aurora_i18n::tr!("ui-login-critical-message")).strong().color(p.amber));
                crate::ui::scroll_area::ScrollArea::vertical()
                    .id_salt("critical_message")
                    .max_height(120.0)
                    .show(ui, |ui| {
                        ui.label(message);
                    });
                widgets::checkbox(ui, p, &mut form.read_critical, aurora_i18n::tr!("ui-login-critical-message-read"));
            }
            // the login would go on to another server: the user decides
            if let Some(server) = &form.next_server {
                ui.add_space(8.0);
                ui.label(RichText::new(aurora_i18n::tr!("ui-login-next-server")).strong());
                ui.label(aurora_i18n::tr!("ui-login-next-server-body", server = server.as_str()));
                widgets::checkbox(ui, p, &mut form.accept_next_server, aurora_i18n::tr!("ui-login-next-server-accept"));
            }
            // the login would travel unencrypted: the user decides
            if let Some(server) = &form.unencrypted_server {
                ui.add_space(8.0);
                ui.label(RichText::new(aurora_i18n::tr!("ui-login-unencrypted")).strong().color(p.amber));
                ui.label(aurora_i18n::tr!("ui-login-unencrypted-body", server = server.as_str()));
                widgets::checkbox(ui, p, &mut form.accept_unencrypted, aurora_i18n::tr!("ui-login-unencrypted-accept"));
            }
            if let Some(error) = &form.error {
                ui.label(RichText::new(error).color(p.danger));
            }
            if let Some(reason) = form.block_reason {
                ui.label(RichText::new(reason).color(p.warn));
            }
            form.block_reason.is_none()
                && !settings.username.trim().is_empty()
                && !settings.login_uri().is_empty()
                && (!form.password.is_empty() || form.stored.is_some())
                && (!form.show_mfa || !form.mfa_token.trim().is_empty())
                // a login that would send the remembered 2FA authorization
                // waits for its read, unless a code is typed
                && !form.mfa_waiting(&key)
                && (form.tos_message.is_none() || form.agree_tos)
                && (form.critical_message.is_none() || form.read_critical)
                && (form.next_server.is_none() || form.accept_next_server)
                && (form.unencrypted_server.is_none() || form.accept_unencrypted)
        })
        .inner
        && !grids_open;
    ui.add_space(10.0);
    if form.busy {
        connection_progress(ui, p, progress, form);
        return false;
    }
    // after a region restart cut the session: "Reconnect"
    let label = if form.reconnect && !new_account {
        aurora_i18n::tr!("ui-login-reconnect")
    } else {
        aurora_i18n::tr!("ui-login-log-in")
    };
    let pressed = widgets::action_button_if(
        ui,
        p,
        "login-2",
        label,
        ActionKind::Primary,
        Vec2::new(ui.available_width(), 38.0),
        can,
    )
    .clicked()
        || (can && enter && !egui::Popup::is_any_open(ui.ctx()));
    // a new account: "Create an account" under the login button
    if new_account && !grids_open {
        ui.add_space(4.0);
        super::create_account_button(ui, p, settings, form, Vec2::new(ui.available_width(), 28.0));
    }
    if pressed {
        settings.remember_username = true;
        form.show_password = false;
        form.reconnect = false;
        form.error = None;
        form.tos_message = None;
        form.critical_message = None;
        form.show_mfa = false;
        let next_server = form.next_server.take();
        if std::mem::take(&mut form.accept_next_server)
            && let Some(server) = next_server
        {
            form.accepted_next_servers.push(server);
        }
        let unencrypted = form.unencrypted_server.take();
        if std::mem::take(&mut form.accept_unencrypted)
            && let Some(server) = unencrypted
        {
            form.accepted_unencrypted.push(server);
        }
    }
    pressed
}

pub fn dialog(
    ctx: &egui::Context,
    p: &Palette,
    icons: &Icons,
    settings: &mut Settings,
    form: &mut LoginForm,
    progress: Option<(&str, f32)>,
) -> bool {
    let adding = form.adding;
    let mut submitted = false;
    let mut cancelled = false;
    let response = widgets::Modal::new(Id::unique("account_login_dialog"))
        .login_surface(p)
        .show(ctx, |ui| {
            ui.set_width(if adding { 340.0 } else { 320.0 });
            ui.set_max_height((ctx.content_rect().height() - 100.0).max(200.0));
            submitted = content(ui, p, icons, settings, form, adding, progress);
            cancelled = ui
                .add_enabled_ui(!form.busy, |ui| {
                    widgets::flat_button_sized(ui, p, aurora_i18n::tr!("common-cancel"), Vec2::new(ui.available_width(), 30.0))
                })
                .inner
                .clicked();
        });
    if !form.busy && (cancelled || response.should_close()) {
        form.editing = false;
        form.adding = false;
        // a cancelled form does not log in once the store answers
        form.auto_login = None;
        form.error = None;
        form.reconnect = false;
        form.show_mfa = false;
        form.tos_message = None;
        form.critical_message = None;
        form.forget_next_server();
        form.password.clear();
        form.mfa_token.clear();
        if adding
            && let Some(key) = form.add_return.take()
            && let Some(index) = form.accounts.iter().position(|account| account.key() == key)
        {
            super::carousel::select(settings, form, index);
        }
    }
    if submitted {
        form.editing = false;
        if !adding {
            form.pending_connect = form
                .accounts
                .iter()
                .position(|account| account.key() == (settings.login_uri(), settings.username.trim().to_lowercase()));
            form.pending_since = Some(ctx.input(|i| i.time));
        }
    }
    submitted && adding
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_connection_keeps_fields_read_only_and_enter_does_not_resubmit() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let mut settings = Settings::default();
        let mut form = LoginForm {
            password: "synthetic-input".into(),
            ..Default::default()
        };
        let _ = super::super::test_output(ctx.run_ui(egui::RawInput::default(), |ui| {
            content(ui, &theme.palette(), &Icons::default(), &mut settings, &mut form, true, None);
        }));
        settings.username = "synthetic-alpha".into();
        form.busy = true;
        let mut submitted = false;
        let output = super::super::test_output(ctx.run_ui(
            egui::RawInput {
                events: vec![
                    egui::Event::Text("ignored-input".into()),
                    egui::Event::Key {
                        key: egui::Key::Enter,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| {
                submitted = content(
                    ui,
                    &theme.palette(),
                    &Icons::default(),
                    &mut settings,
                    &mut form,
                    true,
                    Some((aurora_i18n::tr!("session-connecting-to-login-server"), 0.35)),
                );
            },
        ));
        assert!(!submitted);
        assert_eq!(settings.username, "synthetic-alpha");
        assert_eq!(form.password, "synthetic-input");
        assert!(output.shapes.iter().any(|source| matches!(&source.shape, egui::Shape::Text(text) if text.galley.text() == aurora_i18n::tr!("session-connecting-to-login-server"))));
    }

    #[test]
    fn enter_on_a_focused_try_again_retries_without_logging_in() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let mut settings = Settings {
            username: "synthetic-alpha".into(),
            remember_password: true,
            ..Default::default()
        };
        // a marker that would let Enter log in, were it the form's
        let mut form = LoginForm {
            stored: Some("synthetic-marker".into()),
            store_refused: true,
            focused: true,
            ..Default::default()
        };
        let mut frame = |form: &mut LoginForm, events: Vec<egui::Event>| {
            let mut submitted = false;
            let _ = super::super::test_output(ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| submitted = content(ui, &theme.palette(), &Icons::default(), &mut settings, form, false, None),
            ));
            submitted
        };
        let enter = || {
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]
        };
        assert!(!frame(&mut form, Vec::new()));
        let retry = form.store_retry_button.expect("Try again drawn");
        ctx.memory_mut(|m| m.request_focus(retry));
        assert!(!frame(&mut form, Vec::new()));
        assert!(!frame(&mut form, enter()), "Enter on Try again does not log in");
        assert!(form.store_retry, "Enter pressed Try again");
        // with the focus elsewhere, Enter logs in as before
        form.store_retry = false;
        ctx.memory_mut(|m| m.surrender_focus(retry));
        assert!(frame(&mut form, enter()));
        assert!(!form.store_retry);
        // Remember password off: the refusal is not said, and Try again
        // is not drawn (it comes back with the switch)
        settings.remember_password = false;
        let mut form_off = LoginForm {
            store_refused: true,
            ..Default::default()
        };
        let _ = super::super::test_output(ctx.run_ui(egui::RawInput::default(), |ui| {
            content(ui, &theme.palette(), &Icons::default(), &mut settings, &mut form_off, false, None);
        }));
        assert!(form_off.store_retry_button.is_none());
    }

    /// A dialog over the login screen owns Enter: the update prompt's
    /// Enter must not log in behind it (#7260).
    #[test]
    fn enter_under_a_modal_does_not_log_in() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let mut settings = Settings {
            username: "synthetic-alpha".into(),
            ..Default::default()
        };
        let mut form = LoginForm {
            stored: Some("synthetic-marker".into()),
            focused: true,
            ..Default::default()
        };
        let mut frame = |form: &mut LoginForm, events: Vec<egui::Event>, modal: bool| {
            let mut submitted = false;
            let _ = super::super::test_output(ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    if modal {
                        crate::ui::widgets::Modal::new(egui::Id::unique("synthetic_modal")).show(ui.ctx(), |ui| {
                            ui.label("synthetic dialog");
                        });
                    }
                    submitted = content(ui, &theme.palette(), &Icons::default(), &mut settings, form, false, None);
                },
            ));
            submitted
        };
        let enter = || {
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]
        };
        assert!(!frame(&mut form, Vec::new(), true));
        assert!(!frame(&mut form, Vec::new(), true));
        assert!(!frame(&mut form, enter(), true), "Enter under a modal does not log in");
        assert!(!frame(&mut form, Vec::new(), false));
        assert!(!frame(&mut form, Vec::new(), false));
        assert!(frame(&mut form, enter(), false), "Enter logs in once the modal is gone");
    }

    /// The password window as the login screen draws it, through `dialog`,
    /// and how many logins it asked for.
    struct Window {
        ctx: egui::Context,
        settings: Settings,
        form: LoginForm,
        frames: u32,
        logins: usize,
        /// Another dialog drawn over it, and the clicks of its main button.
        over: bool,
        over_clicks: usize,
    }

    impl Window {
        fn open(form: LoginForm) -> Self {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let settings = Settings {
                username: "synthetic-alpha".into(),
                ..Default::default()
            };
            let mut window = Self {
                ctx,
                form: LoginForm {
                    accounts: vec![Account::from_settings(&settings, false, None)],
                    editing: true,
                    ..form
                },
                settings,
                frames: 0,
                logins: 0,
                over: false,
                over_clicks: 0,
            };
            window.wait();
            window
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            let p = crate::theme::Theme::default().palette();
            self.frames += 1;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 720.0))),
                time: Some(f64::from(self.frames) / 30.0),
                events,
                ..Default::default()
            };
            let ctx = self.ctx.clone();
            let _ = super::super::test_output(ctx.run_ui(input, |ui| {
                let asked = dialog(ui.ctx(), &p, &Icons::default(), &mut self.settings, &mut self.form, None);
                // a new account logs in at once, a saved one through its card
                self.logins += usize::from(asked || self.form.pending_connect.take().is_some());
                if self.over {
                    widgets::Modal::new(Id::unique("synthetic_over")).show(ui.ctx(), |ui| {
                        self.over_clicks += usize::from(widgets::default_button(ui.button("synthetic")).clicked());
                    });
                }
            }));
        }

        /// A few frames without a key: a dialog's main button is clicked on
        /// the one after Enter.
        fn wait(&mut self) {
            for _ in 0..4 {
                self.frame(Vec::new());
            }
        }

        fn press(&mut self, key: egui::Key) {
            for pressed in [true, false] {
                self.frame(vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
            self.wait();
        }

        /// Tab, up to the control that `state` reads: the one Space changes,
        /// put back by a second Space.
        fn tab_to(&mut self, state: fn(&Self) -> bool) {
            for _ in 0..4 {
                self.press(egui::Key::Tab);
                let before = state(self);
                self.press(egui::Key::Space);
                if state(self) != before {
                    self.press(egui::Key::Space);
                    assert_eq!((state(self), self.logins), (before, 0));
                    return;
                }
            }
            panic!("Tab does not reach the control");
        }
    }

    fn typed_password() -> LoginForm {
        LoginForm {
            password: "synthetic-input".into(),
            ..Default::default()
        }
    }

    fn new_account() -> LoginForm {
        LoginForm {
            adding: true,
            ..typed_password()
        }
    }

    /// The password window is a dialog itself: it does not keep its own
    /// Enter from logging in.
    #[test]
    fn enter_in_the_password_window_logs_in_once_from_its_fields_eye_and_switches() {
        let code = || LoginForm {
            show_mfa: true,
            mfa_token: "123456".into(),
            ..typed_password()
        };
        let remember_password: fn(&Window) -> bool = |w| w.settings.remember_password;
        let eye: fn(&Window) -> bool = |w| w.form.show_password;
        let remember_mfa: fn(&Window) -> bool = |w| w.form.remember_mfa;
        for (case, form, control) in [
            ("the password", typed_password(), None),
            ("Remember password", typed_password(), Some(remember_password)),
            ("the eye", typed_password(), Some(eye)),
            ("a new account's password", new_account(), None),
            ("a new account's Remember password", new_account(), Some(remember_password)),
            ("the code", code(), None),
            ("Remember 2FA", code(), Some(remember_mfa)),
        ] {
            let mut window = Window::open(form);
            if let Some(control) = control {
                window.tab_to(control);
            }
            let before = control.map(|control| control(&window));
            window.press(egui::Key::Enter);
            assert_eq!(window.logins, 1, "Enter on {case}");
            assert_eq!(control.map(|control| control(&window)), before, "Enter leaves {case} as it was");
        }
    }

    /// Its other buttons keep Enter when they have the focus, as they keep
    /// Space.
    #[test]
    fn enter_on_a_button_of_the_password_window_presses_it_without_logging_in() {
        let cancelled: fn(&Window) -> bool = |w| !w.form.editing && w.form.password.is_empty();
        let signs_up: fn(&Window) -> bool = |w| w.form.create_account.is_some();
        let after = |form: fn() -> LoginForm, tabs: usize, key: egui::Key| {
            let mut window = Window::open(form());
            for _ in 0..tabs {
                window.press(egui::Key::Tab);
            }
            window.press(key);
            window
        };
        for (case, form, pressed) in [
            ("Cancel", typed_password as fn() -> LoginForm, cancelled),
            ("a new account's Cancel", new_account, cancelled),
            ("Create an account", new_account, signs_up),
        ] {
            let tabs = (1..12)
                .find(|&tabs| pressed(&after(form, tabs, egui::Key::Space)))
                .expect("Tab reaches the button");
            let window = after(form, tabs, egui::Key::Enter);
            assert!(pressed(&window), "Enter presses {case}");
            assert_eq!(window.logins, 0, "Enter on {case} does not log in");
        }
    }

    #[test]
    fn enter_in_the_password_window_waits_for_a_password_and_for_the_login_under_way() {
        let remember_password: fn(&Window) -> bool = |w| w.settings.remember_password;
        let mut window = Window::open(LoginForm::default());
        window.press(egui::Key::Enter);
        window.tab_to(remember_password);
        window.press(egui::Key::Enter);
        assert_eq!(window.logins, 0, "no password yet");
        assert!(!window.settings.remember_password, "Enter does not flip the switch");
        let mut window = Window::open(typed_password());
        window.tab_to(remember_password);
        window.form.busy = true;
        window.press(egui::Key::Enter);
        assert_eq!(window.logins, 0, "the login already runs");
        assert!(!window.settings.remember_password);
    }

    /// A dialog over the password window keeps Enter for itself (#7260).
    #[test]
    fn enter_in_a_dialog_over_the_password_window_does_not_log_in() {
        let mut window = Window::open(typed_password());
        window.over = true;
        window.wait();
        window.press(egui::Key::Enter);
        assert_eq!((window.logins, window.over_clicks), (0, 1), "Enter answers the dialog on top");
        window.over = false;
        window.wait();
        window.press(egui::Key::Enter);
        assert_eq!((window.logins, window.over_clicks), (1, 1), "then logs in once it is gone");
    }

    /// One frame of the form, with what it drew: whether it logs in, and
    /// the texts' positions.
    fn form_frame(
        ctx: &egui::Context,
        settings: &mut Settings,
        form: &mut LoginForm,
        events: Vec<egui::Event>,
    ) -> (bool, Vec<(String, egui::Pos2)>) {
        fn texts(shape: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
            match shape {
                egui::Shape::Text(text) => out.push((text.galley.text().to_owned(), text.pos + egui::vec2(3.0, 5.0))),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, out)),
                _ => {}
            }
        }
        let theme = crate::theme::Theme::default();
        let mut submitted = false;
        let output = super::super::test_output(ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| submitted = content(ui, &theme.palette(), &Icons::default(), settings, form, false, None),
        ));
        let mut drawn = Vec::new();
        output.shapes.iter().for_each(|clipped| texts(&clipped.shape, &mut drawn));
        (submitted, drawn)
    }

    fn enter_key() -> Vec<egui::Event> {
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]
    }

    fn drawn(texts: &[(String, egui::Pos2)], label: &str) -> Option<egui::Pos2> {
        texts.iter().rev().find(|(text, _)| text == label).map(|(_, pos)| *pos)
    }

    #[test]
    fn a_login_that_would_send_the_remembered_2fa_authorization_waits_for_its_read_or_a_code() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut settings = Settings {
            username: "synthetic-alpha".into(),
            ..Default::default()
        };
        let key = (settings.login_uri(), "synthetic-alpha".to_owned());
        // Remember password off: the authorization is read alone, and the
        // card remembers 2FA
        let waiting = |form: &mut LoginForm| {
            form.store_read = Some(super::super::StoreRead {
                id: 1,
                key: key.clone(),
                password: false,
                mfa: true,
            });
        };
        let mut form = LoginForm {
            password: "synthetic-typed".into(),
            remember_mfa: true,
            focused: true,
            ..Default::default()
        };
        waiting(&mut form);
        assert!(form.mfa_waiting(&key));
        let (submitted, texts) = form_frame(&ctx, &mut settings, &mut form, enter_key());
        assert!(!submitted, "the login waits for the read");
        assert!(
            drawn(&texts, aurora_i18n::tr!("ui-login-store-waiting-mfa")).is_some(),
            "and says so"
        );
        // a code typed instead: its field first, then the login goes ahead
        let code = drawn(&texts, aurora_i18n::tr!("ui-login-store-mfa-code")).expect("the way to type a code");
        for pressed in [true, false] {
            form_frame(
                &ctx,
                &mut settings,
                &mut form,
                vec![
                    egui::Event::PointerMoved(code),
                    egui::Event::PointerButton {
                        pos: code,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        assert!(form.show_mfa, "the code field shows");
        assert!(!form_frame(&ctx, &mut settings, &mut form, enter_key()).0, "no code yet");
        form.mfa_token = "123456".into();
        assert!(!form.mfa_waiting(&key));
        let (submitted, texts) = form_frame(&ctx, &mut settings, &mut form, enter_key());
        assert!(submitted, "a typed code needs no read");
        assert!(drawn(&texts, aurora_i18n::tr!("ui-login-store-waiting-mfa")).is_none());
        // the read answered: no wait, no code needed
        let mut form = LoginForm {
            password: "synthetic-typed".into(),
            remember_mfa: true,
            focused: true,
            ..Default::default()
        };
        assert!(form_frame(&ctx, &mut settings, &mut form, enter_key()).0);
        // Remember 2FA off: nothing would be sent, nothing to wait for
        form.remember_mfa = false;
        waiting(&mut form);
        assert!(!form.mfa_waiting(&key));
        let (submitted, texts) = form_frame(&ctx, &mut settings, &mut form, enter_key());
        assert!(submitted && drawn(&texts, aurora_i18n::tr!("ui-login-store-waiting-mfa")).is_none());
    }

    #[test]
    fn a_refused_2fa_read_offers_try_again_without_remember_password() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut settings = Settings {
            username: "synthetic-alpha".into(),
            ..Default::default()
        };
        let key = (settings.login_uri(), "synthetic-alpha".to_owned());
        // the authorization's read was refused, Remember password off
        let mut form = LoginForm {
            password: "synthetic-typed".into(),
            remember_mfa: true,
            focused: true,
            store_dismissed: true,
            refused_for: Some(key.clone()),
            ..Default::default()
        };
        let (submitted, texts) = form_frame(&ctx, &mut settings, &mut form, Vec::new());
        assert!(!submitted);
        assert!(drawn(&texts, aurora_i18n::tr!("ui-login-store-refused-mfa")).is_some());
        let retry = form.store_retry_button.expect("Try again drawn");
        ctx.memory_mut(|m| m.request_focus(retry));
        form_frame(&ctx, &mut settings, &mut form, Vec::new());
        assert!(
            !form_frame(&ctx, &mut settings, &mut form, enter_key()).0,
            "Enter on Try again does not log in"
        );
        assert!(form.store_retry_mfa && !form.store_retry, "the 2FA authorization's Try again");
        assert!(!settings.remember_password, "Remember password stays off");
        // nothing is said when Remember 2FA is off: no authorization to send
        let mut off = LoginForm {
            store_dismissed: true,
            refused_for: Some(key),
            ..Default::default()
        };
        let (_, texts) = form_frame(&ctx, &mut settings, &mut off, Vec::new());
        assert!(drawn(&texts, aurora_i18n::tr!("ui-login-store-refused-mfa")).is_none());
        assert!(off.store_retry_button.is_none());
    }

    #[test]
    fn first_account_and_existing_password_mfa_use_the_required_fields() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let mut settings = Settings {
            username: "synthetic-alpha".into(),
            ..Default::default()
        };
        let mut form = LoginForm {
            password: "synthetic-input".into(),
            ..Default::default()
        };
        let mut submitted = false;
        let mut draw = |new_account: bool, mfa: bool, enter: bool| {
            form.show_mfa = mfa;
            let output = super::super::test_output(
                ctx.run_ui(
                    egui::RawInput {
                        events: enter
                            .then_some(egui::Event::Key {
                                key: egui::Key::Enter,
                                physical_key: None,
                                pressed: true,
                                repeat: false,
                                modifiers: egui::Modifiers::NONE,
                            })
                            .into_iter()
                            .collect(),
                        ..Default::default()
                    },
                    |ui| {
                        submitted = content(ui, &theme.palette(), &Icons::default(), &mut settings, &mut form, new_account, None);
                    },
                ),
            );
            output
                .shapes
                .iter()
                .filter_map(|shape| {
                    if let egui::Shape::Text(text) = &shape.shape {
                        Some(text.galley.text().to_owned())
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
        };
        let first = draw(true, false, false);
        assert!(first.iter().any(|text| text == aurora_i18n::tr!("common-username")));
        assert!(first.iter().any(|text| text == aurora_i18n::tr!("ui-login-password")));
        // the grid menu (its icon stands for its label), only in the full form
        assert!(first.iter().any(|text| text == "Second Life"));
        let compact = draw(false, false, false);
        assert!(!compact.iter().any(|text| text == aurora_i18n::tr!("common-username")));
        assert!(!compact.iter().any(|text| text == "Second Life"));
        assert!(compact.iter().any(|text| text == aurora_i18n::tr!("ui-login-remember-password")));
        let mfa = draw(false, true, false);
        assert!(!mfa.iter().any(|text| text == aurora_i18n::tr!("ui-login-password")));
        assert!(mfa.iter().any(|text| text == aurora_i18n::tr!("login-accounts-remember-mfa")));
        draw(true, false, true);
        assert!(submitted);
        assert!(form.accounts.is_empty(), "profiles are registered only after a successful login");
    }
}
