// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fspanellogin.cpp, newview/fspanellogin.h,
//   newview/llfloatertos.cpp, newview/llfloatertos.h,
//   newview/lllogininstance.cpp, newview/lllogininstance.h,
//   newview/llpanellogin.cpp, newview/llpanellogin.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Login screen: animated aurora background, brand block and the login
//! card in the middle, version and news panels on the right, community
//! links at the bottom left. Cards and buttons use the surfaces of the
//! in-world windows (`widgets::overlay_frame`, `widgets::action_button`);
//! their blur needs a world behind, the aurora is soft enough without it.

use super::icons::Icons;
use super::news::LoginInfo;
use super::widgets::{self, ActionKind, ChoiceList as _};
use crate::settings::{GridChoice, Settings};
use crate::theme::Palette;
use egui::{Color32, Frame, Margin, RichText, Sense, Stroke, TextEdit, Vec2};
mod camera_limits_notice;
mod carousel;
mod chrome;
mod cover;
mod credentials_form;
mod derez;
mod driver_notice;
mod fade;
mod layout;
pub(crate) mod manager;
mod manager_drag;
pub(crate) mod motion;
pub mod photo_quality_notice;
pub mod safe_graphics_notice;
pub(crate) mod software_notice;
pub mod vr_start_notice;

const REMEMBERED_PASSWORD_MASK: &str = "••••••••••••••••";

/// One read of the credential store for the login screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreRead {
    pub id: u64,
    /// The grid and user name it reads.
    pub key: (String, String),
    /// Whether it reads the remembered password (and not only the
    /// second-factor authorization).
    pub password: bool,
    pub mfa: bool,
}

#[derive(Default)]
pub struct LoginForm {
    pub accounts: Vec<crate::login_accounts::Account>,
    pub accounts_loaded: bool,
    pub remember_checked: bool,
    pub remember_mfa: bool,
    /// The user ticked or unticked Remember 2FA for the shown account: the
    /// store's answer no longer sets it (`remembered_mfa_choice`).
    pub remember_mfa_touched: bool,
    pub mfa_authorization: Option<crate::credentials::MfaAuthorization>,
    pub mfa_for: Option<(String, String)>,
    /// The store answered the read of `mfa_for`'s authorization (found or
    /// none kept), rather than refusing it or not being asked: only then
    /// does the form know what the store keeps for it (`may_forget_mfa`).
    pub mfa_answered: bool,
    /// The login being answered sent the account's remembered
    /// authorization: a challenge then says it is no longer valid.
    pub mfa_sent: bool,
    /// The store's write of the old single-account 2FA value of the
    /// settings (`migrate_legacy_mfa`), and its account, until the store
    /// answers it: the settings keep that value until then.
    pub mfa_migration: Option<(u64, (String, String))>,
    /// The window got the focus back and the shown account is read again
    /// (`focus_returned`): the reason the log gives for that read.
    pub store_focus: bool,
    pub content_height: f32,
    pub editing: bool,
    pub adding: bool,
    pub add_return: Option<(String, String)>,
    pub places: crate::login_places::Cache,
    pub managing: bool,
    pub show_info: bool,
    pub page: usize,
    pub selection_shown_for: Option<(String, String)>,
    pub pending_connect: Option<usize>,
    /// The Cancel beside the login progress was pressed: the app cancels
    /// the login (#5035).
    pub cancel_login: bool,
    /// A cancel is under way: its button waits for the session's end.
    pub cancelling: bool,
    pub pending_since: Option<f64>,
    pub wheel_scroll: f32,
    pub wheel_time: Option<f64>,
    pub motion: motion::State,
    pub manager: manager::State,
    pub transition: Option<derez::Transition>,
    pub portraits: std::collections::HashMap<uuid::Uuid, egui::TextureHandle>,
    pub portrait_rx: Option<crossbeam_channel::Receiver<(uuid::Uuid, egui::ColorImage)>>,
    pub password: String,
    /// "Create an account" was pressed: the page the app opens
    /// (`ui/signup.rs`).
    pub create_account: Option<super::signup::SignupPage>,
    /// The sign-up window is open over the form: the keys typed in its page
    /// reach egui too, so the form's Enter and arrow shortcuts wait.
    pub signup_open: bool,
    pub mfa_token: String,
    pub show_mfa: bool,
    pub tos_message: Option<String>,
    pub agree_tos: bool,
    /// The login server's critical message (reason "critical"), to read
    /// before the next attempt; `read_critical` is its own acknowledgement,
    /// apart from the Terms of Service (LLLoginInstance::handleTOSResponse).
    pub critical_message: Option<String>,
    pub read_critical: bool,
    /// The other server the login server sends the login on to
    /// (`NetEvent::LoginFailed::next_server`), until the next attempt;
    /// `accept_next_server` is its own checkbox.
    pub next_server: Option<String>,
    pub accept_next_server: bool,
    /// The other servers agreed to for this account and grid, named in
    /// every attempt (`LoginRequest::accepted_next_servers`).
    pub accepted_next_servers: Vec<String>,
    /// The login server the login would reach over plain http
    /// (`NetEvent::LoginFailed::unencrypted_server`), until the next
    /// attempt; `accept_unencrypted` is its own checkbox.
    pub unencrypted_server: Option<String>,
    pub accept_unencrypted: bool,
    /// The plain http servers agreed to since the viewer started; the app
    /// keeps them in `Settings::unencrypted_logins` outside demo mode.
    pub accepted_unencrypted: Vec<String>,
    pub error: Option<String>,
    /// The session ended with its region's restart: the login button reads
    /// "Reconnect" (region_restart.rs).
    pub reconnect: bool,
    pub busy: bool,
    /// A visible reason keeps the button and all login paths disabled together.
    pub block_reason: Option<&'static str>,
    /// Password shown in clear (eye button).
    pub show_password: bool,
    /// The first field to fill already has the keyboard focus (set again
    /// when the login screen comes back).
    pub focused: bool,
    /// Remembered login hash for the shown user (never displayed).
    pub stored: Option<String>,
    /// Grid and user name `stored` was read for.
    pub stored_for: Option<(String, String)>,
    /// The credential store's read in flight for the shown account
    /// (`credentials::request_read`, off the frame: a locked store waits on
    /// its unlock dialog).
    pub store_read: Option<StoreRead>,
    /// The store did not give the remembered password (locked and its
    /// unlock dismissed, access refused, no store running): the form says
    /// so, and the account keeps Remember password. Kept while Remember
    /// password is off, when the form does not say it, until Try again or
    /// another account.
    pub store_refused: bool,
    /// The last read of the shown account was refused, for its password or
    /// its authorization: the focus coming back from the store's dialog
    /// does not read again (it would open the dialog again).
    pub store_dismissed: bool,
    /// "Try again" was pressed under that message.
    pub store_retry: bool,
    /// "Try again" was pressed under the 2FA authorization's message
    /// (`mfa_refused`): only the authorization is read again, not a
    /// password typed or not remembered.
    pub store_retry_mfa: bool,
    /// The account whose read the store refused, kept when the login screen
    /// forgets which account it read (a login, then the screen again): it
    /// is not read again before Try again, another account or a new start.
    pub refused_for: Option<(String, String)>,
    /// The reads asked and not answered yet, with their accounts (the last
    /// few): a refusal that comes after its read stopped being waited for
    /// (a login meanwhile) still marks its account (`store_answered`).
    pub store_asked: Vec<(u64, (String, String))>,
    /// The account the screen showed last, kept when it forgets which
    /// account it read (a login, the focus back): a read of the same account
    /// again is not fresh (`StoreStep::fresh`).
    pub shown: Option<(String, String)>,
    /// The account `--login` selected, or a card clicked, while its
    /// remembered password and authorization are still being read: the
    /// login starts once they are (`auto_login_step`).
    pub auto_login: Option<(String, String)>,
    /// The store refused that account's password, and the form already
    /// waits for Try again or a typed password (`AutoLoginStep::Refused`,
    /// given once).
    pub auto_login_refused: bool,
    /// The id of that button, as last drawn: while it has the keyboard
    /// focus, Enter presses it and does not log in (`credentials_form`).
    pub store_retry_button: Option<egui::Id>,
    /// Where the password and code fields were last drawn, each with its eye
    /// and its switch, top to bottom: in the password window, Enter logs in
    /// from there (`credentials_form`).
    pub enter_rows: Vec<egui::Rangef>,
    /// The saves of the passwords typed for the logins, until the store
    /// answers (`credentials::store`): their ids and accounts.
    pub store_saves: Vec<(u64, (String, String))>,
    /// A place given from outside (command line, a link of a web page):
    /// where the next login starts, whatever the account's choice, shown in
    /// the start menus (FSPanelLogin::onUpdateStartSLURL). Not saved.
    pub start_slurl: Option<crate::slurl::Location>,
    /// Every account's favourite landmarks, written by the sessions
    /// (`login_favorites.rs`), offered in the start menus.
    pub favorites: crate::login_favorites::Store,
    /// The favourite chosen in an account's start menu: where that
    /// account's next login starts. Not saved, like the Legacy Viewer's
    /// start combo (only Home and Last are kept as LoginLocation).
    pub start_favorite: Option<(crate::login_favorites::Key, uuid::Uuid)>,
    /// The graphics driver is out of date (`gpu_driver::check`), and the
    /// user has not dismissed the warning for this driver.
    pub driver_notice: Option<crate::gpu_driver::Notice>,
    /// A software renderer draws in place of a graphics card
    /// (`software_notice.rs`), until the user dismisses it this session.
    pub software_notice: Option<aurora_render::adapter_choice::Software>,
    /// The safe graphics offered after the GPU stopped answering, or the
    /// way back from them (`app/safe_graphics.rs`).
    pub safe_graphics: Option<safe_graphics_notice::SafeGraphics>,
    /// "Photo quality" was switched off after the last session crashed with
    /// it on (`app/snapshot.rs`, `photo_quality_at_start`).
    pub photo_quality_off: bool,
    /// This start opened without VR: the last one ended while the VR
    /// runtime opened the graphics card (`app/vr_start.rs`).
    pub vr_start_off: bool,
    /// The camera's limits went back on with the settings' version 33
    /// (`Settings::camera_limits_restored`).
    pub camera_limits_restored: bool,
}

/// The account the login screen's cards select when they first show,
/// selected now, before the store is asked for it (`carousel::preselect`).
pub fn first_selection(settings: &mut Settings, form: &mut LoginForm) -> bool {
    carousel::preselect(settings, form)
}

impl LoginForm {
    /// A login was asked for and starts on its own, though none runs yet
    /// (`busy`): the saved account's card about to play its animation,
    /// playing it, or waiting for its password. A refused read is no longer
    /// one: only Try again starts that login.
    pub fn login_queued(&self) -> bool {
        self.transition.is_some() || self.pending_connect.is_some() || (self.auto_login.is_some() && !self.auto_login_refused)
    }

    /// The login asked for is refused here, before anything is sent (a start
    /// location this grid cannot use): the form comes back with the reason,
    /// its animation over, since no answer will end it.
    pub fn refuse(&mut self, reason: String) {
        self.busy = false;
        self.transition = None;
        self.pending_connect = None;
        self.error = Some(reason);
    }

    /// The login asked for does not start (an update is required): the Add
    /// form, closed by its submit, comes back with what was typed. A saved
    /// account has its card to log in from again.
    pub fn reopen_add(&mut self) {
        self.editing |= self.adding && !self.busy;
    }

    /// Another account or grid: no other login server is agreed to any more,
    /// and the unencrypted login step of the previous one goes (the servers
    /// agreed to over plain http stay agreed to).
    pub fn forget_next_server(&mut self) {
        self.next_server = None;
        self.accept_next_server = false;
        self.accepted_next_servers.clear();
        self.unencrypted_server = None;
        self.accept_unencrypted = false;
    }
}

#[derive(Default)]
pub enum LoginAction {
    ReportBug,
    /// The bug button's right click, as in the top bar.
    CopyVersion,
    /// "Ignore for this driver" on the out of date driver warning.
    DismissDriverNotice,
    /// "Got it" on the software renderer card.
    DismissSoftwareNotice,
    /// A button of the safe graphics card.
    SafeGraphics(safe_graphics_notice::Choice),
    /// A button of the photo quality card: turned back on (true) or read.
    PhotoQualityOff(bool),
    /// A button of the VR start card: VR set up at startup again (true) or
    /// read.
    VrStartOff(bool),
    /// A button of the camera limits card: the camera preferences (true) or
    /// read.
    CameraLimits(bool),
    #[default]
    None,
    Login,
    Quit,
    CheckUpdates,
    /// The cogwheel: the preferences window over the login screen.
    Preferences,
    /// The accessibility button beside it: the preferences on their
    /// Accessibility page.
    Accessibility,
}

/// "Second Life client · Rust · <graphics API>" under the name (login
/// screen, its carousel, About), with the API this build draws with.
pub(crate) fn client_tagline() -> &'static str {
    if cfg!(target_os = "macos") {
        aurora_i18n::tr!("ui-login-second-life-client-rust-metal")
    } else {
        aurora_i18n::tr!("ui-login-second-life-client-rust-vulkan")
    }
}

/// The Terms of Service page of Linden Lab's grids (the `real_url` of
/// LLFloaterTOS, floater_tos.xml).
const SECOND_LIFE_TERMS: &str = "https://secondlife.com/app/tos/";

/// The page of the Terms of Service a login asks to accept: the first web
/// address of the login server's `message` (an OpenSim grid names its page
/// there, LLFloaterTOS::postBuild), else Linden Lab's page on their grids.
pub(crate) fn terms_url(message: &str, login_uri: &str) -> Option<String> {
    let named = message.split_whitespace().find_map(|word| {
        let word = word.trim_matches(|c: char| matches!(c, '<' | '>' | '(' | ')' | '[' | ']' | '"' | '\'' | ',' | ';' | '.'));
        let url = reqwest::Url::parse(word).ok()?;
        matches!(url.scheme(), "http" | "https").then(|| String::from(url))
    });
    named.or_else(|| aurora_net::login::is_linden_login(login_uri).then(|| SECOND_LIFE_TERMS.to_owned()))
}

/// The link to the Terms of Service page, opened in the browser.
pub(crate) fn terms_link(ui: &mut egui::Ui, p: &Palette, url: &str) {
    let label = aurora_i18n::tr!("ui-login-terms-of-service-read");
    let size = Vec2::new(ui.available_width(), 28.0);
    if widgets::action_button(ui, p, "external-link-filled", label, ActionKind::Flat, size)
        .on_hover_text(url)
        .clicked()
    {
        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
    }
}

/// "Create an account" (LLPanelLogin::onClickSignUp, FSPanelLogin::
/// onClickNewAccount): Second Life's sign-up page, or the grid's own
/// registration page, in the sign-up window; hidden on a grid that has none.
/// `size`: its room (a width of 0 fits the label).
pub(crate) fn create_account_button(ui: &mut egui::Ui, p: &Palette, settings: &Settings, form: &mut LoginForm, size: Vec2) {
    let Some(page) = super::signup::signup_page(settings) else {
        return;
    };
    let hint = match &page {
        super::signup::SignupPage::SecondLife => aurora_i18n::tr!("ui-login-create-account-hint").to_owned(),
        super::signup::SignupPage::Grid(url) => url.clone(),
    };
    if widgets::action_button(
        ui,
        p,
        "user-plus",
        aurora_i18n::tr!("ui-login-create-account"),
        ActionKind::Flat,
        size,
    )
    .on_hover_text(hint)
    .clicked()
    {
        form.create_account = Some(page);
    }
}

/// The new account the sign-up page created, in the login form, as
/// LLPanelLogin::setCredentialFields does: its name and password, with
/// "Remember me" and "Remember password" on. On the account cards, the
/// "Add an account" form opens for it. The form then reads as typed: the
/// password is not saved before a login, like any typed one.
pub fn fill_from_signup(settings: &mut Settings, form: &mut LoginForm, username: String, password: String) {
    if form.accounts_loaded && !form.accounts.is_empty() && !form.adding {
        carousel::begin_adding(settings, form);
    }
    settings.username = username;
    settings.remember_username = true;
    settings.remember_password = true;
    form.password = password;
    form.show_password = false;
    // the name and password arrive together: the remembered one of another
    // name must not clear the password given here (`sync_remembered_password`)
    form.stored = None;
    form.stored_for = Some((settings.login_uri(), settings.username.trim().to_lowercase()));
    form.show_mfa = false;
    form.mfa_token.clear();
    form.error = None;
    form.tos_message = None;
    form.agree_tos = false;
    form.critical_message = None;
    form.read_critical = false;
    form.forget_next_server();
    // the login button takes the keyboard
    form.focused = false;
}

/// Animated aurora background (also behind the loading screens without a
/// last view).
pub fn draw_background(ui: &egui::Ui, p: &Palette) {
    let ctx = ui.ctx();
    let rect = ctx.content_rect();
    let painter = ctx.layer_painter(egui::LayerId::background());
    let t = ctx.input(|i| i.time) as f32;
    super::aurora_bg::paint(&painter, p, rect, t, 1.0, super::aurora_bg::snow::amount(ctx));
    // slow animation: ~30 images/s are plenty
    ctx.request_repaint_after(std::time::Duration::from_millis(33));
}

fn img(ui: &egui::Ui, icons: &Icons, name: &str, rect: egui::Rect, tint: Color32) {
    if let Some(t) = icons.get(name) {
        ui.painter().image(
            t.id(),
            rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            tint,
        );
    }
}

/// Text field with a leading icon (and an optional eye toggle for passwords).
#[allow(clippy::too_many_arguments)]
fn field(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    id: &str,
    icon: &str,
    hint: &str,
    text: &mut String,
    password: Option<&mut bool>,
) -> egui::Response {
    // Only the username and editable grid match ASCII-restricted combo
    // editors in panel_login.xml/panel_fs_login.xml. Passwords, MFA, region
    // locations and the account search retain their independent policies.
    let restriction = matches!(id, "login_user" | "new_account_user" | "login_grid").then_some(widgets::TextPolicy::Ascii);
    let id = egui::Id::unique(id);
    let focused = ui.memory(|m| m.has_focus(id));
    let stroke = if focused {
        Stroke::new(1.0, p.violet)
    } else {
        Stroke::new(1.0, p.muted_dim.gamma_multiply(0.65))
    };
    Frame::new()
        .fill(p.field)
        .stroke(stroke)
        .corner_radius(ui.visuals().widgets.inactive.corner_radius)
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                img(ui, icons, icon, r, if focused { p.violet_light } else { p.muted });
                let eye_w = if password.is_some() { 26.0 } else { 0.0 };
                let w = ui.available_width() - eye_w;
                let remembered = password.is_some() && text.is_empty() && !hint.is_empty();
                if remembered {
                    // The saved-password marker should look filled, not like a placeholder.
                    ui.visuals_mut().weak_text_color = Some(p.ink);
                }
                let hidden = remembered || password.as_deref().is_some_and(|show| !*show);
                // Interactivity comes from the disabled UI and TextEdit.
                // Keep this form's explicit ink color while it is disabled.
                let resp = widgets::text_field_with_policy(ui, true, text, restriction, |b, ui| {
                    TextEdit::singleline(b)
                        .id(id)
                        .interactive(ui.is_enabled())
                        .frame(
                            egui::Frame::NONE
                                .inner_margin(crate::ui::widgets::field_text_margin(ui.ctx(), &egui::FontId::proportional(14.0))),
                        )
                        .password(hidden)
                        .hint_text(RichText::new(hint).color(p.muted_dim))
                        .font(egui::FontId::proportional(14.0))
                        .text_color(p.ink)
                        .desired_width(w)
                });
                if let Some(show) = password {
                    let (r, eye) = ui.allocate_exact_size(Vec2::splat(18.0), if remembered { Sense::hover() } else { Sense::click() });
                    let col = if !remembered && eye.hovered() { p.ink } else { p.muted };
                    img(ui, icons, if *show && !remembered { "eye-off" } else { "eye-filled" }, r, col);
                    let tip = if remembered {
                        aurora_i18n::tr!("ui-login-password-remembered-enter-a-new-one-to-replace-it")
                    } else if *show {
                        aurora_i18n::tr!("ui-login-hide")
                    } else {
                        aurora_i18n::tr!("common-show")
                    };
                    if eye.on_hover_text(tip).clicked() && !remembered {
                        *show = !*show;
                    }
                }
                resp
            })
            .inner
        })
        .inner
}

/// What the login `--login` asked for does once the store answered its
/// account's reads (`LoginForm::auto_login_step`).
#[derive(Debug, PartialEq, Eq)]
pub enum AutoLoginStep {
    /// The remembered password was found: the login starts.
    Start,
    /// The store keeps none: the account waits for a typed password.
    TypePassword,
    /// The store refused the read: the account waits for Try again or a
    /// typed password, and the login stays asked for.
    Refused,
}

/// Where "Remember password" keeps the login hash on this system.
/// What the shown account asks of the credential store at one frame
/// (`LoginForm::store_step`), for the app to carry out.
#[derive(Debug, PartialEq, Eq)]
pub struct StoreStep {
    /// Remember password was switched off: the remembered password goes.
    pub forget_password: bool,
    /// Whether the remembered password is read (`password_read_wanted`).
    pub password: bool,
    /// The code typed stays with a read asked again (Try again).
    pub keep_code: bool,
    /// Try again, or another account shown: the store's thread asks the
    /// store even for an account it saw refused (`credentials::Latch`). The
    /// same account read again (after a login, the focus back, Remember
    /// password) is not.
    pub fresh: bool,
    /// Why, for the log.
    pub why: &'static str,
}

impl LoginForm {
    /// The store's part of the login screen at each frame, for the shown
    /// account `key`: what changed since the last frame (another account,
    /// Remember password, Try again, the focus back) and what the store is
    /// asked for (`ask_store` then asks it). `remember_password` is the
    /// setting, set from the account's card when another account is shown.
    /// A refused read is asked again only by Try again or another account.
    pub fn store_step(&mut self, key: &(String, String), remember_password: &mut bool) -> StoreStep {
        let was_checked = self.remember_checked;
        let changed = self.stored_for.as_ref() != Some(key);
        // another account than the one shown last: not the same one read
        // again after a login or the focus back
        let other = self.shown.as_ref() != Some(key);
        self.shown = Some(key.clone());
        let retry_mfa = std::mem::take(&mut self.store_retry_mfa);
        let retry_password = std::mem::take(&mut self.store_retry);
        let retry = retry_password || retry_mfa;
        let focus = std::mem::take(&mut self.store_focus);
        // the refused account shown again after a login keeps its mark
        if retry_password || (changed && self.refused_for.as_ref() != Some(key)) {
            self.store_refused = false;
            self.store_dismissed = false;
            self.refused_for = None;
        } else if retry_mfa {
            // the password is not read again: its refusal, and its Try
            // again once the typed password is erased, stay
            self.store_dismissed = false;
            self.refused_for = None;
        } else if changed {
            self.store_dismissed = true;
        }
        if retry {
            self.mfa_for = None;
        }
        if changed {
            if self.stored_for.is_some() {
                self.password.clear();
                self.mfa_token.clear();
            }
            self.stored = None;
            self.account_shown(key);
            if !self.editing
                && let Some(account) = self.accounts.iter().find(|a| a.key() == *key)
            {
                *remember_password = account.remember_password;
            }
            self.stored_for = Some(key.clone());
        }
        self.remember_checked = *remember_password;
        let mut forget_password = false;
        // switching Remember password off removes the password even after a
        // refused read: the user asked for it, and a refused removal waits
        // in the file for the exit and the next start
        // the password's refusal stays while the switch is off (its notice
        // hides, `store_notice`): turned on again, Try again is offered
        // again, and nothing reads the store before it is pressed
        if !*remember_password {
            // switched off: forgotten even while its read still waits
            if self.stored.take().is_some() || (was_checked && !changed) {
                self.password_forgotten(key);
                forget_password = true;
            }
        }
        let password = Self::password_read_wanted(*remember_password, changed, was_checked, retry_password);
        let why = if retry {
            "Try again"
        } else if changed && focus {
            "window focused again"
        } else if changed {
            "account shown"
        } else if password {
            "Remember password turned on"
        } else {
            "its 2FA authorization not read yet"
        };
        StoreStep {
            forget_password,
            password,
            // the code typed for the account read again goes with the
            // request, not with its answer: a code typed while the store
            // waits stays, and Try again keeps the one already typed
            keep_code: retry && !changed,
            fresh: retry || (changed && other),
            why,
        }
    }

    /// Asks the store (`request`, given what to read; it returns the id of
    /// the read) for what the shown account still lacks: its remembered
    /// password (`password`) and its second-factor authorization (until
    /// `mfa_for` names it). A read already waiting for this account and
    /// covering both is left to finish; otherwise a new one takes its
    /// place, and the old answer is dropped (`store_answered`). What was
    /// asked, if anything.
    pub fn ask_store(
        &mut self,
        key: &(String, String),
        password: bool,
        keep_code: bool,
        request: impl FnOnce(bool, bool) -> u64,
    ) -> Option<(bool, bool)> {
        // the account the store refused is not asked again, whatever asks
        // (Remember password turned on included), before Try again or
        // another account clear the mark (`store_step`)
        if self.store_dismissed {
            return None;
        }
        let (password, mfa) = self.store_read_needed(key, password)?;
        if self.fresh_mfa_read(key, mfa) && !keep_code {
            self.mfa_token.clear();
        }
        let id = request(password, mfa);
        self.store_asked.push((id, key.clone()));
        let excess = self.store_asked.len().saturating_sub(8);
        self.store_asked.drain(..excess);
        self.stored_for = Some(key.clone());
        self.store_read = Some(StoreRead {
            id,
            key: key.clone(),
            password,
            mfa,
        });
        Some((password, mfa))
    }

    /// The store's answer to a read, for the shown account `key`: dropped
    /// when the account or the request changed since. A refusal of either
    /// part, the authorization alone included, marks the account dismissed:
    /// nothing reads it again before Try again, another account or a new
    /// start (the focus coming back from the dialog does not). A refused
    /// password is recorded whatever Remember password says now
    /// (`store_refused`): switched off while the read waited, then on
    /// again, the form offers Try again, the only way back to the store;
    /// the hash found is kept only while Remember password is on. The
    /// authorization read, and whether the store answered it, when it was
    /// asked: the app applies it (`App::apply_remembered_mfa`, then
    /// `mfa_read`).
    pub fn store_answered(
        &mut self,
        read: crate::credentials::LoginRead,
        key: &(String, String),
        remember_password: bool,
    ) -> Option<(Option<crate::credentials::MfaAuthorization>, bool)> {
        use crate::credentials::Read;
        let refusal = read.password == Some(Read::Refused) || matches!(read.mfa, Some(Read::Refused));
        let asked = self
            .store_asked
            .iter()
            .position(|(id, _)| *id == read.id)
            .map(|index| self.store_asked.remove(index).1);
        let Some(request) = self.take_store_read(read.id, key) else {
            // no longer waited for (a login, a wider read meanwhile): its
            // credentials are not applied, but its refusal still keeps the
            // account it was asked for, still shown, from the store
            if refusal && asked.as_ref() == Some(key) {
                self.store_dismissed = true;
                self.refused_for = Some(key.clone());
                // and Try again is offered for it, the only way back
                if read.password == Some(Read::Refused) {
                    self.store_refused = true;
                }
            }
            return None;
        };
        // a password refused and not read since (a 2FA-only Try again, which
        // lifted the marks to ask the store) keeps the account from being
        // read again on its own: the focus back included
        self.store_dismissed = refusal || (read.password.is_none() && self.store_refused);
        self.refused_for = self.store_dismissed.then(|| key.clone());
        if let Some(password) = read.password {
            // recorded even with Remember password switched off while the
            // read waited: the account is dismissed above, so without it
            // the switch turned on again would offer no Try again
            self.store_refused = password == Read::Refused;
            if remember_password {
                self.stored = match password {
                    Read::Found(hash) => Some(hash),
                    Read::Missing | Read::Refused => None,
                };
            }
        }
        request.mfa.then_some(match read.mfa {
            Some(Read::Found(authorization)) => (Some(authorization), true),
            Some(Read::Missing) => (None, true),
            // refused, or not asked after a refused password
            Some(Read::Refused) | None => (None, false),
        })
    }

    /// The authorization of `key` is applied (`mfa_authorization`, which
    /// the store `answered` or not): Remember 2FA follows it, or the
    /// account's card, unless the user changed it meanwhile.
    pub fn mfa_read(&mut self, key: &(String, String), answered: bool) {
        let remembered = self.mfa_authorization.is_some()
            || self
                .accounts
                .iter()
                .find(|account| account.key() == *key)
                .is_some_and(|account| account.remember_mfa);
        self.remembered_mfa_choice(remembered);
        self.mfa_for = Some(key.clone());
        self.mfa_answered = answered;
    }

    /// Whether a login of `key` that ends with Remember 2FA off may remove
    /// the authorization the store keeps for it, as the Second Life viewer
    /// does (`LLLoginInstance::saveMFA` false in
    /// `LLLoginInstance::handleLoginSuccess`). Not when the box was only
    /// left as the card said while the store refused or never answered
    /// the read: the form does not know what the store keeps, and the
    /// authorization of a refused read is never deleted because of it.
    /// Stricter than the reference viewers, which read the store at once.
    pub fn may_forget_mfa(&self, key: &(String, String)) -> bool {
        // and never while the account's read is refused or still waits,
        // the user's own choice included: the removal would open the
        // unlock dialog again (the next login removes it)
        self.may_forget_password(key) && (self.remember_mfa_touched || (self.mfa_answered && self.mfa_for.as_ref() == Some(key)))
    }

    /// Whether a login of `key` with Remember password off removes the
    /// password the store may still keep for it, as the reference viewers
    /// do, and whether a refused login forgets the remembered password it
    /// used. Not when the store refused this account's read in this session:
    /// the removal would open its unlock dialog again; switching Remember
    /// password off already removed it, and the next login does it.
    pub fn may_forget_password(&self, key: &(String, String)) -> bool {
        // nor while its read still waits: refused, the removal would come
        // right after it
        let waiting = self.store_read.as_ref().is_some_and(|read| read.key == *key);
        !waiting && self.refused_for.as_ref() != Some(key)
    }

    /// Whether the shown account's remembered password is read now: with
    /// Remember password on, for an account just shown, a switch just turned
    /// on, or Try again. Never because the store refused it before: a
    /// refused read is asked again only by Try again or another account.
    pub fn password_read_wanted(remember: bool, changed: bool, was_checked: bool, retry: bool) -> bool {
        remember && (changed || !was_checked || retry)
    }

    /// The window has the focus again: the accounts are read again from
    /// their file, and the shown account from the store, unless the store
    /// is still answering or refused (the focus comes back from its unlock
    /// dialog, which must not open again until Try again). True when the
    /// account is read again.
    pub fn focus_returned(&mut self) -> bool {
        self.accounts_loaded = false;
        if self.store_read.is_some() || self.store_dismissed {
            return false;
        }
        self.mfa_for = None;
        self.stored = None;
        self.stored_for = None;
        self.store_focus = true;
        true
    }

    /// The remembered password of the shown account is still being read.
    pub fn store_waiting(&self) -> bool {
        self.store_read.as_ref().is_some_and(|read| read.password)
    }

    /// The remembered 2FA authorization of `key` is still being read, and
    /// a login would send it (Remember 2FA on, no code typed): the login
    /// waits for the read, or for a code typed (`ui-login-store-mfa-code`
    /// shows its field). Aurora's own, as the store's thread is: the
    /// reference viewers read it at once.
    pub fn mfa_waiting(&self, key: &(String, String)) -> bool {
        self.remember_mfa && self.mfa_token.trim().is_empty() && self.store_read.as_ref().is_some_and(|read| read.key == *key && read.mfa)
    }

    /// The store refused the read of `key` (its 2FA authorization, or its
    /// password before it), and the form does not offer the password's Try
    /// again (`password_notice`: Remember password off, or a password
    /// typed): it offers its own, for the authorization Remember 2FA would
    /// send. Like the password's, it reads the account again only when
    /// pressed, without turning Remember password on.
    pub fn mfa_refused(&self, key: &(String, String), password_notice: bool) -> bool {
        // not once its read was answered (found or none kept): the account
        // may stay dismissed for its refused password alone
        let answered = self.mfa_answered && self.mfa_for.as_ref() == Some(key);
        self.remember_mfa && !password_notice && !answered && self.store_dismissed && self.refused_for.as_ref() == Some(key)
    }

    /// The old single-account 2FA value of the settings (`legacy`), once
    /// the store answered the read of `key` (its authorization applied to
    /// `mfa_authorization`): dropped when the store keeps one, else written
    /// to it (`write`, which gives the write's id) and kept in the settings
    /// until that write is answered (`legacy_mfa_written`): an exit while
    /// the store waits loses nothing. True when the settings' value goes
    /// now.
    pub fn migrate_legacy_mfa(
        &mut self,
        key: &(String, String),
        legacy: &str,
        now: u64,
        write: impl FnOnce(&crate::credentials::MfaAuthorization) -> Option<u64>,
    ) -> bool {
        if self.mfa_authorization.is_some() {
            self.mfa_migration = None;
            return true;
        }
        let authorization = crate::credentials::MfaAuthorization::renewed(legacy.to_owned(), None, now);
        let written = write(&authorization);
        self.mfa_authorization = Some(authorization);
        match written {
            Some(id) => {
                self.mfa_migration = Some((id, key.clone()));
                false
            }
            // nothing valid to keep: nothing to wait for
            None => {
                self.mfa_migration = None;
                true
            }
        }
    }

    /// The store answered the 2FA write `id`: true when it is the old
    /// settings value's (`migrate_legacy_mfa`) and the store settled it, so
    /// that value goes now. A write not done keeps it, still waiting for
    /// its account (a login keeping 2FA does not drop it), and the next
    /// read the store answers for that account writes it again.
    pub fn legacy_mfa_written(&mut self, id: u64, settled: bool) -> bool {
        if self.mfa_migration.as_ref().is_none_or(|(write, _)| *write != id) {
            return false;
        }
        if !settled {
            log::info!("credential store: the old 2FA value was not written, kept in the settings for the next answered read");
            return false;
        }
        self.mfa_migration = None;
        true
    }

    /// A login of `key`, the old settings value's account, succeeded: true
    /// when that value goes now, with the same decision as the store's copy
    /// (`forgets`: Remember 2FA off, and `may_forget_mfa`, taken before the
    /// login clears the read's state). The box left off as the card said
    /// while the store refused or never answered is no consent: the value
    /// stays, as the store's copy does. A login that keeps 2FA leaves it
    /// too, its migration started or not (the read may have been refused,
    /// and the new authorization's write may fail too): it goes once a
    /// write of it is settled (`legacy_mfa_written`), or at a read that
    /// finds the store holds one (`migrate_legacy_mfa`). Another account's
    /// login leaves it.
    pub fn legacy_mfa_done_at_login(&mut self, key: &(String, String), forgets: bool) -> bool {
        match &self.mfa_migration {
            Some((_, account)) if account != key => false,
            _ if !forgets => false,
            _ => {
                self.mfa_migration = None;
                true
            }
        }
    }

    /// A 2FA challenge answered a login of `key` that sent the old
    /// settings value (migrated or not): no longer worth writing to the
    /// store, it goes, and its migration's answer no longer matters.
    pub fn legacy_mfa_invalidated(&mut self, key: &(String, String)) {
        if self.mfa_migration.as_ref().is_some_and(|(_, account)| account == key) {
            self.mfa_migration = None;
        }
    }

    /// Remember 2FA as the store's answer sets it (`default`), unless the
    /// user changed it for this account while the store was read.
    pub fn remembered_mfa_choice(&mut self, default: bool) {
        if !self.remember_mfa_touched {
            self.remember_mfa = default;
        }
    }

    /// What the login `--login` asked for does now, for the shown account
    /// `key`: nothing while its reads wait (`None`), then the login with
    /// the password found, or the account left waiting for a typed password
    /// (`AutoLoginStep`). A refused read keeps the login asked for: Try
    /// again that finds the password starts it. Another account shown
    /// meanwhile drops it, and so does a password typed meanwhile: the user
    /// logs in when it is whole. It never logs in without a remembered
    /// password.
    pub fn auto_login_step(&mut self, key: &(String, String)) -> Option<AutoLoginStep> {
        let waiting = self.auto_login.as_ref()?;
        if waiting != key || !self.password.is_empty() {
            self.auto_login = None;
            self.auto_login_refused = false;
            return None;
        }
        if self.store_read.as_ref().is_some_and(|read| read.key == *key) {
            return None;
        }
        if self.store_refused && self.stored.is_none() {
            // said once; the login waits for Try again's answer
            return (!std::mem::replace(&mut self.auto_login_refused, true)).then_some(AutoLoginStep::Refused);
        }
        self.auto_login = None;
        self.auto_login_refused = false;
        Some(if self.stored.is_some() {
            AutoLoginStep::Start
        } else {
            AutoLoginStep::TypePassword
        })
    }

    /// What the store still has to read for the shown account `key`, as
    /// (password, authorization), or none: its remembered password when
    /// `password` asks for it, its authorization until `mfa_for` names it.
    /// A read already waiting for this account and covering both is left to
    /// finish; otherwise the new one also asks for what that one asked, and
    /// takes its place (its answer is then dropped, `take_store_read`).
    pub fn store_read_needed(&mut self, key: &(String, String), password: bool) -> Option<(bool, bool)> {
        let mfa = self.mfa_for.as_ref() != Some(key);
        match self.store_read.as_ref().filter(|read| read.key == *key) {
            Some(read) if (read.password || !password) && (read.mfa || !mfa) => None,
            Some(read) => Some((password || read.password, mfa || read.mfa)),
            None if !password && !mfa => {
                self.store_read = None;
                None
            }
            None => Some((password, mfa)),
        }
    }

    /// The account `key` is shown in place of another: the other's
    /// authorization goes at once, before this one's is read, and so does
    /// the mark that it was read (`mfa_for`), so that an account shown again
    /// before the other's answer reads its own anew.
    pub fn account_shown(&mut self, key: &(String, String)) {
        self.remember_mfa_touched = false;
        if self.mfa_for.as_ref() != Some(key) {
            self.mfa_authorization = None;
            self.mfa_for = None;
            self.mfa_answered = false;
        }
    }

    /// A read of `key` asking for its authorization (`mfa`) where none
    /// waiting asked for it already: the account's authorization is read
    /// anew, and the code typed before goes (`App::request_store_read`).
    pub fn fresh_mfa_read(&self, key: &(String, String), mfa: bool) -> bool {
        mfa && !self.store_read.as_ref().is_some_and(|read| read.key == *key && read.mfa)
    }

    /// The request a store answer `id` belongs to, when it is still the one
    /// waiting and for the account shown (`key`); an older or superseded
    /// answer is dropped.
    pub fn take_store_read(&mut self, id: u64, key: &(String, String)) -> Option<StoreRead> {
        self.store_read.take_if(|read| read.id == id).filter(|read| read.key == *key)
    }

    /// The remembered password of `key` was just forgotten: a read still
    /// waiting must not bring it back (the removal is queued after it), and
    /// a later one is asked anew, after the removal.
    pub fn password_forgotten(&mut self, key: &(String, String)) {
        self.stored = None;
        if let Some(read) = self.store_read.as_mut().filter(|read| read.key == *key) {
            read.password = false;
        }
    }

    /// The shown account's second-factor authorization was just forgotten:
    /// a read still waiting must not bring it back, and none is read again
    /// for this account.
    pub fn mfa_forgotten(&mut self, key: (String, String)) {
        self.mfa_authorization = None;
        if let Some(read) = self.store_read.as_mut().filter(|read| read.key == key) {
            read.mfa = false;
        }
        self.mfa_for = Some(key);
    }
}

/// What the form says about the credential store, under the password,
/// for the shown account `key`: while no password is typed, the read still
/// waiting (the store may be showing its unlock dialog), or the store that
/// did not give the remembered password, with Try again, while Remember
/// password (`remember`) is on; else the 2FA authorization a login would
/// send still being read, with a way to type a code instead, or not given,
/// with its own Try again (`LoginForm::mfa_refused`).
fn store_notice(ui: &mut egui::Ui, p: &Palette, form: &mut LoginForm, remember: bool, key: &(String, String)) {
    let typed = !form.password.is_empty();
    let retry = if !typed && form.store_waiting() {
        ui.label(RichText::new(aurora_i18n::tr!("ui-login-store-waiting")).size(12.0).color(p.muted));
        None
    } else if !typed && form.store_refused && remember {
        ui.label(RichText::new(aurora_i18n::tr!("ui-login-store-refused")).size(12.0).color(p.warn));
        Some(widgets::flat_button(ui, p, aurora_i18n::tr!("ui-login-store-retry")))
    } else if form.mfa_waiting(key) {
        ui.label(
            RichText::new(aurora_i18n::tr!("ui-login-store-waiting-mfa"))
                .size(12.0)
                .color(p.muted),
        );
        if !form.show_mfa && widgets::flat_button(ui, p, aurora_i18n::tr!("ui-login-store-mfa-code")).clicked() {
            form.show_mfa = true;
            // the code field takes the keyboard
            form.focused = false;
        }
        None
    } else if form.mfa_refused(key, !typed && form.store_refused && remember) {
        ui.label(
            RichText::new(aurora_i18n::tr!("ui-login-store-refused-mfa"))
                .size(12.0)
                .color(p.warn),
        );
        let retry = widgets::flat_button(ui, p, aurora_i18n::tr!("ui-login-store-retry"));
        form.store_retry_button = Some(retry.id);
        // the authorization alone: a typed password is not read over
        form.store_retry_mfa |= retry.clicked();
        None
    } else {
        None
    };
    if let Some(retry) = retry {
        form.store_retry_button = Some(retry.id);
        if retry.clicked() {
            form.store_retry = true;
        }
    }
}

fn remember_password_hint() -> &'static str {
    if cfg!(windows) {
        aurora_i18n::tr!("ui-login-stored-in-windows-credential-manager-as-the-hash-sent")
    } else if cfg!(target_os = "macos") {
        aurora_i18n::tr!("ui-login-stored-in-the-macos-keychain-as-the-hash-sent")
    } else {
        aurora_i18n::tr!("ui-login-stored-in-the-secret-service-as-the-hash-sent")
    }
}

fn caption(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.label(RichText::new(text).size(11.5).color(p.muted));
    ui.add_space(-2.0);
}

/// The favourites of one account's start menu and the one chosen (its
/// item), as FSPanelLogin::addFavoritesToStartLocation adds them after
/// Last, Home and the typed region.
pub(super) struct StartFavorites<'a> {
    pub list: &'a [crate::login_favorites::Favorite],
    pub chosen: Option<uuid::Uuid>,
}

impl<'a> StartFavorites<'a> {
    #[cfg(test)]
    pub fn none() -> Self {
        StartFavorites { list: &[], chosen: None }
    }

    /// The account `key`'s favourites, and its choice in `slot`.
    pub fn of(
        store: &'a crate::login_favorites::Store,
        slot: &Option<(crate::login_favorites::Key, uuid::Uuid)>,
        key: &crate::login_favorites::Key,
    ) -> Self {
        StartFavorites {
            list: store.favorites(key),
            chosen: slot.as_ref().filter(|(k, _)| k == key).map(|(_, id)| *id),
        }
    }

    /// Keep in `slot` a choice made in the account `key`'s menu; another
    /// account's choice stays until this one changes.
    pub fn keep(&self, slot: &mut Option<(crate::login_favorites::Key, uuid::Uuid)>, key: crate::login_favorites::Key) {
        let before = slot.as_ref().filter(|(k, _)| *k == key).map(|(_, id)| *id);
        if before != self.chosen {
            *slot = self.chosen.map(|id| (key, id));
        }
    }

    /// The chosen favourite, while the account still has it.
    pub fn chosen(&self) -> Option<&crate::login_favorites::Favorite> {
        self.chosen.and_then(|id| self.list.iter().find(|f| f.item == id))
    }
}

/// "Region, x, y, z" under a favourite of the start menu.
fn favorite_place(favorite: &crate::login_favorites::Favorite) -> String {
    let [x, y, z] = favorite.pos;
    format!("{} ({}, {}, {})", favorite.region, x.round(), y.round(), z.round())
}

/// AURORA_DEMO_LOGIN_FAVORITES=open: the first start menu with favourites
/// (the combo `salt` of `ui`) opens once, after the login screen's first
/// frames, for captures.
pub(super) fn demo_open_start_menu(ui: &egui::Ui, salt: &str, favorites: &StartFavorites) {
    static OPENED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !favorites.list.is_empty()
        && crate::login_favorites::demo() == Some(crate::login_favorites::Demo::Open)
        && ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT) >= 30
        && !OPENED.swap(true, std::sync::atomic::Ordering::Relaxed)
    {
        egui::Popup::open_id(ui.ctx(), ui.make_persistent_id(egui::IdSalt::new(salt)).with("popup"));
    }
}

/// An icon in place of a menu's label, on the account cards (the human's
/// choice, 2026-12-06): drawn before the chosen entry, the label itself told
/// on hover and to screen readers.
pub(crate) struct MenuLead {
    icon: Option<egui::Image<'static>>,
    name: &'static str,
}

impl MenuLead {
    /// The `icon` of `icons` at the height of the menu's text, muted like the
    /// card's other marks, for the menu called `name`.
    pub(crate) fn new(ui: &egui::Ui, p: &Palette, icons: &Icons, icon: &str, name: &'static str) -> Self {
        let side = ui.text_style_height(&egui::TextStyle::Button);
        let icon = icons
            .get(icon)
            .map(|texture| egui::Image::new((texture.id(), Vec2::splat(side))).tint(p.muted));
        Self { icon, name }
    }

    /// `combo` showing `selected` after the icon.
    pub(crate) fn selected_text<'a>(lead: Option<&Self>, combo: egui::ComboBox<'a>, selected: String) -> egui::ComboBox<'a> {
        match lead.and_then(|lead| lead.icon.clone()) {
            Some(icon) => combo.selected_text((icon, selected)),
            None => combo.selected_text(selected),
        }
    }

    /// Names the menu of `response` on hover, with `detail` (the entry its
    /// narrow button cuts short) under it, and for screen readers.
    pub(crate) fn name(&self, ui: &egui::Ui, response: egui::Response, detail: Option<String>) -> egui::Response {
        ui.ctx().accesskit_node_builder(response.id, |node| node.set_description(self.name));
        let hint = match detail {
            Some(detail) => format!("{}\n{detail}", self.name),
            None => self.name.to_owned(),
        };
        response.on_hover_text(hint)
    }
}

/// The start location menu: last location, home or a region, then the
/// account's favourite landmarks; a place given from outside (`slurl`)
/// comes first and stays chosen until another entry is, as the Legacy
/// Viewer's location combo shows the start SLURL
/// (FSPanelLogin::onUpdateStartSLURL). The account cards name it with an
/// icon (`lead`) instead of a label beside it.
pub(super) fn start_menu(
    ui: &mut egui::Ui,
    combo: egui::ComboBox,
    start: &mut String,
    slurl: &mut Option<crate::slurl::Location>,
    favorites: &mut StartFavorites,
    lead: Option<&MenuLead>,
) {
    let place = slurl.as_ref().map(crate::external_url::place_label);
    let chosen = favorites.chosen().cloned();
    let selected = match (&place, &chosen, start.as_str()) {
        (Some(place), ..) => place.clone(),
        (None, Some(favorite), _) => favorite.name.clone(),
        (None, None, "home") => aurora_i18n::tr!("common-home").to_owned(),
        (None, None, "region") => aurora_i18n::tr!("ui-login-region").to_owned(),
        _ => aurora_i18n::tr!("ui-login-last-location").to_owned(),
    };
    // the favourites unfold over up to half the screen before scrolling
    let mut height = ui.spacing().combo_height;
    if !favorites.list.is_empty() {
        height = height.max(ui.ctx().content_rect().height() * 0.5);
    }
    let shown = MenuLead::selected_text(lead, combo, selected).show_choices_within(ui, height, |ui| {
        if let Some(place) = &place {
            let _ = widgets::choice_label(ui, true, place);
        }
        let usual = place.is_none() && chosen.is_none();
        for (value, text) in [
            ("last", aurora_i18n::tr!("ui-login-last-location")),
            ("home", aurora_i18n::tr!("common-home")),
            ("region", aurora_i18n::tr!("ui-login-region")),
        ] {
            if widgets::choice_label(ui, usual && start == value, text).clicked() {
                *start = value.into();
                *slurl = None;
                favorites.chosen = None;
            }
        }
        if !favorites.list.is_empty() {
            ui.add_space(4.0);
            ui.label(egui::RichText::new(aurora_i18n::tr!("ui-login-favorites")).size(11.5).weak());
        }
        for favorite in favorites.list {
            let on = place.is_none() && chosen.as_ref().is_some_and(|c| c.item == favorite.item);
            if widgets::choice_label(ui, on, &favorite.name)
                .on_hover_text(favorite_place(favorite))
                .clicked()
            {
                favorites.chosen = Some(favorite.item);
                *slurl = None;
            }
        }
    });
    // a card's narrow menu cuts the place short
    let detail = place.or_else(|| {
        chosen
            .as_ref()
            .map(|favorite| format!("{}\n{}", favorite.name, favorite_place(favorite)))
    });
    match (lead, detail) {
        (Some(lead), detail) => {
            lead.name(ui, shown.response, detail);
        }
        (None, Some(detail)) => {
            shown.response.on_hover_text(detail);
        }
        (None, None) => {}
    }
}

/// Height of the buttons along the bottom of the screen.
const BAR_BUTTON: f32 = 30.0;
/// From the bottom of the screen to these buttons.
const BAR_MARGIN: f32 = 28.0;
/// Kept free between the cards and the line of these buttons, and between
/// the brand and the top of the window.
const BAR_GAP: f32 = 10.0;
/// The brand and the login card stand a little above the middle.
const CENTER_OFFSET: f32 = -10.0;
/// Side of the logo over the login card, and what is left of it in a window
/// too low for the whole block.
const LOGO: f32 = 150.0;
const LOGO_MIN: f32 = 64.0;

/// Community link with its icon and name; `url` empty = not configured.
fn link_button(ui: &mut egui::Ui, p: &Palette, icon: &str, name: &str, url: &str) {
    let enabled = !url.is_empty();
    let resp = ui
        .add_enabled_ui(enabled, |ui| {
            widgets::action_button(ui, p, icon, name, ActionKind::Flat, Vec2::new(0.0, BAR_BUTTON))
        })
        .inner;
    let resp = resp
        .on_hover_text(url)
        .on_disabled_hover_text(aurora_i18n::tr!("ui-login-pending-link", name = name.to_string()));
    if resp.clicked() && enabled {
        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
    }
}

/// A strip whose color runs through `stops` (position 0..1, color) from left
/// to right.
pub(crate) fn strip(r: egui::Rect, stops: &[(f32, Color32)]) -> egui::Shape {
    let mut mesh = egui::Mesh::default();
    for (at, color) in stops {
        let x = egui::lerp(r.left()..=r.right(), *at);
        mesh.colored_vertex(egui::pos2(x, r.top()), *color);
        mesh.colored_vertex(egui::pos2(x, r.bottom()), *color);
    }
    for i in 0..stops.len().saturating_sub(1) as u32 {
        let n = i * 2;
        mesh.add_triangle(n, n + 2, n + 1);
        mesh.add_triangle(n + 1, n + 2, n + 3);
    }
    egui::Shape::mesh(mesh)
}

/// Card of the login screen: a pane of frosted glass. Under the tint of the
/// in-world windows it shows the sky behind it out of focus
/// (`aurora_bg::frosted`) and two lights of the aurora, which also spill
/// around the card; its top edge catches the light, and the card the screen
/// is for (`accent`) wears the brand line. An opaque skin (panel_alpha =
/// 255) keeps its plain surface.
fn card<R>(ui: &mut egui::Ui, p: &Palette, margin: i8, accent: bool, body: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    card_hover(ui, p, margin, accent, 0.0, body)
}

fn card_hover<R>(
    ui: &mut egui::Ui,
    p: &Palette,
    margin: i8,
    accent: bool,
    hover: f32,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    glass_card(ui, p, margin, accent, hover, None, body)
}

/// A card edged in the caution colour: a warning about the machine itself
/// (`driver_notice.rs`).
fn card_caution<R>(ui: &mut egui::Ui, p: &Palette, margin: i8, body: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    glass_card(ui, p, margin, false, 0.0, Some(p.amber), body)
}

fn glass_card<R>(
    ui: &mut egui::Ui,
    p: &Palette,
    margin: i8,
    accent: bool,
    hover: f32,
    edge: Option<Color32>,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let behind = (ui.painter().clone(), ui.painter().add(egui::Shape::Noop));
    let mut pane = None;
    let mut frame = widgets::overlay_frame(ui.ctx(), p);
    frame.stroke.color = edge.unwrap_or_else(|| frame.stroke.color.lerp_to_gamma(p.violet_pale, hover * 0.7));
    let response = frame.inner_margin(Margin::same(margin)).show(ui, |ui| {
        pane = Some((ui.painter().clone(), ui.painter().add(egui::Shape::Noop)));
        body(ui)
    });
    if let Some((painter, slot)) = pane.filter(|_| p.panel_alpha < 255) {
        let ctx = ui.ctx();
        let outer = response.response.rect;
        // inside the border of the frame
        let rect = outer.shrink(1.0);
        let strength = if accent { 1.0 } else { 0.6 } + hover * 0.45;
        let lights = vec![
            super::aurora_bg::radial_glow_shape(
                outer.left_top() + Vec2::new(outer.width() * 0.18, outer.height() * 0.12),
                outer.width() * 0.95,
                p.violet,
                0.24 * strength,
            ),
            super::aurora_bg::radial_glow_shape(
                outer.right_bottom() - Vec2::new(outer.width() * 0.12, outer.height() * 0.14),
                outer.width() * 0.8,
                p.teal,
                0.13 * strength,
            ),
        ];
        // The spill fades out on its own: clipped to the card's area (the
        // sidebar's column), it ended in a straight edge above the cards.
        // `set_clip_rect`, not `with_clip_rect`, which only narrows the clip.
        let mut spill = behind.0;
        spill.set_clip_rect(ctx.content_rect());
        spill.set(behind.1, egui::Shape::Vec(lights.clone()));
        let mut shapes = super::aurora_bg::frosted_pane(
            p,
            ctx.content_rect(),
            ctx.input(|i| i.time) as f32,
            rect,
            lights,
            super::aurora_bg::snow::amount(ctx),
        );
        let top = |height: f32| egui::Rect::from_min_size(rect.min, Vec2::new(rect.width(), height));
        if accent {
            shapes.push(strip(top(2.0), &[(0.0, p.violet), (1.0, p.teal)]));
        } else {
            let lit = p.ink.gamma_multiply(0.30);
            shapes.push(strip(
                top(1.0),
                &[(0.0, Color32::TRANSPARENT), (0.3, lit), (1.0, Color32::TRANSPARENT)],
            ));
        }
        painter
            .with_clip_rect(rect.intersect(painter.clip_rect()))
            .set(slot, egui::Shape::Vec(shapes));
    }
    response
}

/// Side of the mark after the title of a news that opens a link.
const LINK_MARK: f32 = 13.0;

/// Most news the feed beside the cards shows: "All news" opens the rest.
const FEED_ITEMS: usize = 3;

/// A text of the news feed, wrapped to `width` on at most `rows` rows, the
/// last one cut with an ellipsis.
fn feed_text(ui: &egui::Ui, text: RichText, width: f32, rows: usize) -> std::sync::Arc<egui::Galley> {
    let job = egui::WidgetText::from(text).into_layout_job(ui.style(), egui::TextStyle::Body.into(), egui::Align::Min);
    let mut job = std::sync::Arc::unwrap_or_clone(job);
    job.wrap = egui::text::TextWrapping {
        max_width: width.max(1.0),
        max_rows: rows,
        break_anywhere: false,
        overflow_character: Some('…'),
    };
    ui.painter().layout_job(job)
}

/// The news beside the account cards, as a light feed standing on the sky
/// rather than a card (the human's choice, 2026-12-05): a header, then the
/// newest news, each behind a thin line (the newest in the brand colour)
/// with its date, its title and the start of its summary, as many as
/// `height` holds and at most `FEED_ITEMS`; then "All news", which opens
/// them all with their whole summaries (`news_panel`, in a dialog). Returns
/// true when "All news" was clicked.
fn news_feed(ui: &mut egui::Ui, p: &Palette, icons: &Icons, info: &LoginInfo, height: f32) -> bool {
    const INDENT: f32 = 12.0;
    const GAP: f32 = 14.0;
    const ALL_HEIGHT: f32 = 22.0;
    let top = ui.cursor().top();
    let width = ui.available_width();
    widgets::section_header(ui, p, "article-filled", aurora_i18n::tr!("ui-login-news"));
    let spacing = ui.spacing().item_spacing.y;
    let limit = top + height - ALL_HEIGHT - GAP;
    for (i, n) in info.news.iter().take(FEED_ITEMS).enumerate() {
        let has_url = !n.url.is_empty();
        let room = (width - INDENT - if has_url { LINK_MARK + 4.0 } else { 0.0 }).max(1.0);
        let date = (!n.date.is_empty()).then(|| feed_text(ui, RichText::new(&n.date).size(11.0).color(p.muted_dim), room, 1));
        let title = feed_text(ui, RichText::new(&n.title).size(14.0).strong().color(p.ink), room, 2);
        let summary =
            (!n.summary.is_empty()).then(|| feed_text(ui, RichText::new(&n.summary).size(12.5).color(p.muted), width - INDENT, 2));
        let item = date.as_ref().map_or(0.0, |g| g.size().y + 2.0) + title.size().y + summary.as_ref().map_or(0.0, |g| g.size().y + 2.0);
        // the first news always shows; the others only whole
        if i > 0 && ui.cursor().top() + item > limit {
            break;
        }
        let (rect, response) = ui.allocate_exact_size(Vec2::new(width, item), if has_url { Sense::click() } else { Sense::hover() });
        let hovered = has_url && response.hovered();
        let line = match (i, hovered) {
            (_, true) => p.violet_light,
            (0, false) => p.violet,
            _ => p.muted_dim.gamma_multiply(0.6),
        };
        ui.painter().vline(rect.left() + 1.0, rect.y_range(), egui::Stroke::new(2.0, line));
        let left = rect.left() + INDENT;
        let mut y = rect.top();
        if let Some(date) = date {
            y += date.size().y + 2.0;
            ui.painter().galley(egui::pos2(left, rect.top()), date, p.muted_dim);
        }
        if has_url {
            let first_row = title.rows.first().map_or(title.size().y, |row| row.rect().height());
            let mark = egui::Rect::from_min_size(
                egui::pos2(left + title.size().x + 4.0, y + (first_row - LINK_MARK) / 2.0),
                Vec2::splat(LINK_MARK),
            );
            img(ui, icons, "external-link-filled", mark, if hovered { p.ink } else { p.muted });
        }
        let title_height = title.size().y;
        ui.painter().galley(egui::pos2(left, y), title, p.ink);
        if let Some(summary) = summary {
            ui.painter().galley(egui::pos2(left, y + title_height + 2.0), summary, p.muted);
        }
        if hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if has_url && response.clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(&n.url));
        }
        ui.add_space((GAP - spacing).max(0.0));
    }
    if info.news.is_empty() {
        return false;
    }
    let text = feed_text(
        ui,
        RichText::new(aurora_i18n::tr!("login-news-all")).size(12.5).color(p.violet_pale),
        width - LINK_MARK - 4.0,
        1,
    );
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, ALL_HEIGHT), Sense::click());
    let color = if response.hovered() { p.ink } else { p.violet_pale };
    let at = widgets::row_text_origin(ui.painter(), &text, rect.left() + INDENT, rect.center().y);
    let text_width = text.size().x;
    ui.painter().galley(at, text, color);
    img(
        ui,
        icons,
        "chevron-right",
        egui::Rect::from_center_size(
            egui::pos2(rect.left() + INDENT + text_width + 4.0 + LINK_MARK / 2.0, rect.center().y),
            Vec2::splat(LINK_MARK),
        ),
        color,
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.clicked()
}

/// The news reader's widest, and the room it leaves around it.
const READER_MAX_WIDTH: f32 = 680.0;
const READER_MAX_HEIGHT: f32 = 640.0;
const READER_MARGIN: f32 = 64.0;
/// Under the news, in the reader's window: its frame (18 points and its
/// line, above and below), the header and the Close button.
const READER_CHROME: f32 = 2.0 * 19.0 + 40.0 + 48.0;

/// The size of the news reader's text column on this screen: as wide and as
/// tall as the screen leaves, at most `READER_MAX_WIDTH` by
/// `READER_MAX_HEIGHT`.
fn news_reader_size(ctx: &egui::Context) -> Vec2 {
    let screen = ctx.content_rect().size();
    Vec2::new(
        (screen.x - READER_MARGIN).clamp(300.0, READER_MAX_WIDTH),
        (screen.y - READER_MARGIN - READER_CHROME).clamp(160.0, READER_MAX_HEIGHT),
    )
}

/// Every news, to read at ease (the human's request, 2026-12-06): the
/// window "All news" opens, as wide and as tall as the screen leaves
/// (`news_reader_size`), the date, a large title and the whole summary of
/// each, then "Read the article" when it has a page; the list scrolls past
/// `size.y`.
fn news_reader(ui: &mut egui::Ui, p: &Palette, icons: &Icons, info: &LoginInfo, size: Vec2) {
    ui.set_width(size.x);
    widgets::section_header(ui, p, "article-filled", aurora_i18n::tr!("ui-login-news"));
    // A scroll area is never taller than the room its `Ui` offers, and a
    // modal offers the size it had the frame before: offered as is, the
    // reader could never grow to its news.
    let room = egui::Rect::from_min_size(ui.cursor().min, size);
    ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| {
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt("login_news_reader")
            .max_height(size.y)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                for (i, n) in info.news.iter().enumerate() {
                    if i > 0 {
                        ui.add_space(8.0);
                        widgets::divider(ui, p);
                        ui.add_space(8.0);
                    }
                    if !n.date.is_empty() {
                        ui.label(RichText::new(&n.date).size(12.5).color(p.muted_dim));
                    }
                    ui.add(egui::Label::new(RichText::new(&n.title).size(19.0).strong().color(p.ink)).wrap());
                    if !n.summary.is_empty() {
                        ui.add(egui::Label::new(RichText::new(&n.summary).size(14.5).color(p.ink)).wrap());
                    }
                    if !n.url.is_empty() && read_link(ui, p, icons) {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(&n.url));
                    }
                }
            });
    });
}

/// "Read the article ↗" under a news of the reader. True when clicked.
fn read_link(ui: &mut egui::Ui, p: &Palette, icons: &Icons) -> bool {
    let label = aurora_i18n::tr!("login-news-read");
    let font = widgets::control_font(ui, 13.5);
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, p.violet_pale);
    let text_width = galley.size().x;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(text_width + 5.0 + LINK_MARK, 24.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, label));
    let color = if response.hovered() { p.ink } else { p.violet_pale };
    let at = widgets::row_text_origin(ui.painter(), &galley, rect.left(), rect.center().y);
    ui.painter().galley(at, galley, color);
    let mark = egui::Rect::from_center_size(
        egui::pos2(rect.left() + text_width + 5.0 + LINK_MARK / 2.0, rect.center().y),
        Vec2::splat(LINK_MARK),
    );
    img(ui, icons, "external-link-filled", mark, color);
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.clicked()
}

#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    logo: Option<&egui::TextureHandle>,
    settings: &mut Settings,
    form: &mut LoginForm,
    info: &LoginInfo,
    progress: Option<(&str, f32)>,
) -> LoginAction {
    if form.accounts_loaded {
        return carousel::show(ui, p, icons, logo, settings, form, info, progress);
    }
    draw_background(ui, p);
    let mut action = LoginAction::None;
    let ctx = ui.ctx().clone();
    let screen = ctx.content_rect();
    let wide = screen.width() >= 1100.0;
    let card_w = 380.0f32.min(screen.width() - 32.0);

    // ---- brand + login card (center)
    let mut login_card = egui::Rect::NOTHING;
    let area = egui::Id::unique("login_area");
    // In a low window (1280 × 720) the centred block would reach the line of
    // buttons along the bottom: the news, as tall as the card, then stood
    // over the version and Quit. The block moves up by what it needs, and
    // the logo gives up the height still missing (the height of the block
    // is the one of the frame before).
    let buttons_top = screen.bottom() - BAR_MARGIN - BAR_BUTTON;
    let lowest = buttons_top - BAR_GAP;
    let logo_drawn = area.with("logo");
    let last = ctx
        .memory(|m| m.area_rect(area))
        .map(|rect| (rect.height(), ctx.data(|d| d.get_temp::<f32>(logo_drawn)).unwrap_or(0.0)));
    let logo_size = last.map_or(LOGO, |(height, before)| {
        (lowest - BAR_GAP - (height - before)).clamp(LOGO_MIN, LOGO).round()
    });
    let drawn = if logo.is_some() { logo_size } else { 0.0 };
    let lift = last.map_or(0.0, |(height, before)| {
        let height = height - before + drawn;
        let top = screen.center().y + CENTER_OFFSET - height / 2.0;
        (top + height - lowest).min(top - BAR_GAP).max(0.0)
    });
    ctx.data_mut(|d| d.insert_temp(logo_drawn, drawn));
    egui::Area::new(area)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::new(0.0, CENTER_OFFSET - lift))
        .show(&ctx, |ui| {
            ui.set_width(card_w);
            ui.vertical_centered(|ui| {
                if let Some(l) = logo {
                    let r = ui.add(egui::Image::new(l).fit_to_exact_size(Vec2::splat(logo_size))).rect;
                    // soft light behind the logo (additive)
                    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::unique("halo")));
                    super::aurora_bg::radial_glow(&painter, r.center(), 150.0, p.violet, 0.42);
                }
                ui.add_space(2.0);
                ui.label(RichText::new("Aurora Viewer").size(34.0).strong().color(p.ink));
                ui.label(RichText::new(client_tagline()).size(13.0).color(p.violet_pale));
                ui.add_space(18.0);
            });
            login_card = card(ui, p, 24, true, |ui| {
                ui.set_width(card_w - 48.0);
                ui.spacing_mut().item_spacing.y = 6.0;
                let enabled = !form.busy && !super::grids::is_open(&ctx);
                ui.add_enabled_ui(enabled, |ui| {
                    ui.label(RichText::new(aurora_i18n::tr!("ui-login-login")).size(18.0).strong().color(p.ink));
                    ui.add_space(6.0);
                    caption(ui, p, aurora_i18n::tr!("common-username"));
                    let user = field(
                        ui,
                        p,
                        icons,
                        "login_user",
                        "user-filled",
                        aurora_i18n::tr!("extra-first-last-or-username"),
                        &mut settings.username,
                        None,
                    );
                    ui.add_space(4.0);
                    caption(ui, p, aurora_i18n::tr!("ui-login-password"));
                    // LLPanelLogin::setFields (indra/newview/llpanellogin.cpp,
                    // originally LGPL 2.1): show 16 masked filler characters.
                    // Keep the marker out of the input so login still uses the
                    // saved hash, and typing replaces it without editing filler.
                    let hint = if form.stored.is_some() { REMEMBERED_PASSWORD_MASK } else { "" };
                    let pass = field(
                        ui,
                        p,
                        icons,
                        "login_pass",
                        "lock-filled",
                        hint,
                        &mut form.password,
                        Some(&mut form.show_password),
                    );
                    let key = (settings.login_uri(), settings.username.trim().to_lowercase());
                    store_notice(ui, p, form, settings.remember_password, &key);
                    let mut mfa = None;
                    if form.show_mfa {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(aurora_i18n::tr!("ui-login-authentication-code-2fa"))
                                .size(11.5)
                                .color(p.amber),
                        );
                        mfa = Some(field(
                            ui,
                            p,
                            icons,
                            "login_mfa",
                            "shield-lock-filled",
                            "000000",
                            &mut form.mfa_token,
                            None,
                        ));
                        if widgets::checkbox(ui, p, &mut form.remember_mfa, aurora_i18n::tr!("login-accounts-remember-mfa")).changed() {
                            form.remember_mfa_touched = true;
                        }
                    }

                    ui.add_space(6.0);
                    // grid and start location side by side
                    ui.columns(2, |cols| {
                        caption(&mut cols[0], p, aurora_i18n::tr!("ui-login-grid"));
                        let mut uri = settings.login_uri();
                        super::grids::selector(&mut cols[0], &settings.grids, &mut uri, None);
                        settings.grid = crate::login_accounts::grid(&uri);
                        if settings.grid == GridChoice::Custom && !uri.is_empty() {
                            settings.custom_login_uri = uri;
                        }
                        caption(&mut cols[1], p, aurora_i18n::tr!("ui-login-start"));
                        let width = cols[1].available_width();
                        let key = crate::login_favorites::key(&settings.login_uri(), &settings.username);
                        let mut favorites = StartFavorites::of(&form.favorites, &form.start_favorite, &key);
                        demo_open_start_menu(&cols[1], "start", &favorites);
                        start_menu(
                            &mut cols[1],
                            egui::ComboBox::from_id_salt("start").width(width),
                            &mut settings.start_location,
                            &mut form.start_slurl,
                            &mut favorites,
                            None,
                        );
                        favorites.keep(&mut form.start_favorite, key);
                    });
                    let key = crate::login_favorites::key(&settings.login_uri(), &settings.username);
                    let favorite_chosen = StartFavorites::of(&form.favorites, &form.start_favorite, &key).chosen().is_some();
                    if settings.grid == GridChoice::Custom {
                        field(
                            ui,
                            p,
                            icons,
                            "login_grid",
                            "world-filled",
                            "http://grille.exemple:8002/",
                            &mut settings.custom_login_uri,
                            None,
                        );
                    }
                    if settings.start_location == "region" && form.start_slurl.is_none() && !favorite_chosen {
                        field(
                            ui,
                            p,
                            icons,
                            "login_region",
                            "map-pin-filled",
                            aurora_i18n::tr!("ui-login-region-name"),
                            &mut settings.start_region,
                            None,
                        );
                    }
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        super::widgets::switch(ui, p, &mut settings.remember_username);
                        ui.label(RichText::new(aurora_i18n::tr!("ui-login-remember-me")).size(12.5).color(p.muted));
                        // "Create an account" at the end of the row: the card
                        // keeps its height in a low window
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            create_account_button(ui, p, settings, form, Vec2::new(0.0, 24.0));
                        });
                    });
                    ui.horizontal(|ui| {
                        super::widgets::switch(ui, p, &mut settings.remember_password);
                        ui.label(
                            RichText::new(aurora_i18n::tr!("ui-login-remember-password"))
                                .size(12.5)
                                .color(p.muted),
                        )
                        .on_hover_text(remember_password_hint());
                    });
                    ui.add_space(10.0);
                    let can = form.block_reason.is_none()
                        && !settings.username.trim().is_empty()
                        && (!form.password.is_empty() || form.stored.is_some())
                        && !form.mfa_waiting(&(settings.login_uri(), settings.username.trim().to_lowercase()));
                    let (r, resp) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), 38.0),
                        if can { Sense::click() } else { Sense::hover() },
                    );
                    // Requested UX: focus the first missing field, or Connect
                    // when credentials are ready. Firestorm giveFocus otherwise
                    // returns to the user-name field when both are present.
                    if !form.focused && enabled {
                        form.focused = true;
                        match mfa {
                            Some(m) if form.mfa_token.is_empty() => m.request_focus(),
                            _ if settings.username.trim().is_empty() => user.request_focus(),
                            _ if can => resp.request_focus(),
                            _ => pass.request_focus(),
                        }
                    }
                    let hot = can && resp.hovered();
                    let fill = if !can {
                        p.violet.gamma_multiply(0.35)
                    } else if hot {
                        p.violet_light
                    } else {
                        p.violet
                    };
                    ui.painter().rect_filled(r, ui.visuals().widgets.inactive.corner_radius, fill);
                    let txt_col = if can { p.on_accent } else { p.on_accent.gamma_multiply(0.5) };
                    let galley = ui.painter().layout_no_wrap(
                        aurora_i18n::tr!("ui-login-log-in").to_owned(),
                        egui::FontId::proportional(15.0),
                        txt_col,
                    );
                    let total = galley.size().x + 26.0;
                    let x0 = r.center().x - total * 0.5;
                    img(
                        ui,
                        icons,
                        if form.block_reason.is_some() { "lock-filled" } else { "login-2" },
                        egui::Rect::from_center_size(egui::pos2(x0 + 9.0, r.center().y), Vec2::splat(18.0)),
                        txt_col,
                    );
                    super::widgets::paint_ink_centered(
                        ui.painter(),
                        galley,
                        egui::pos2(x0 + 26.0 + (total - 26.0) * 0.5, r.center().y),
                        txt_col,
                    );
                    if hot {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    // the keys typed in the sign-up page reach egui too
                    let enter = !form.signup_open
                        && (user.lost_focus() || pass.lost_focus() || resp.has_focus())
                        && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (resp.clicked() || enter) && can && enabled {
                        action = LoginAction::Login;
                    }
                });
                if let Some(reason) = form.block_reason {
                    ui.add_space(8.0);
                    ui.label(RichText::new(reason).size(12.0).color(p.amber));
                }
                if let Some(msg) = form.tos_message.clone() {
                    ui.add_space(8.0);
                    widgets::divider(ui, p);
                    ui.label(RichText::new(aurora_i18n::tr!("ui-login-terms-of-service")).strong().color(p.amber));
                    crate::ui::scroll_area::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
                        ui.label(RichText::new(&msg).size(12.0).color(p.muted));
                    });
                    if let Some(url) = terms_url(&msg, &settings.login_uri()) {
                        terms_link(ui, p, &url);
                    }
                    if ui
                        .add_enabled(
                            form.block_reason.is_none() && !form.busy,
                            egui::Button::new(aurora_i18n::tr!("ui-login-i-accept-the-terms-and-want-to-log-in")),
                        )
                        .clicked()
                    {
                        form.agree_tos = true;
                        form.tos_message = None;
                        action = LoginAction::Login;
                    }
                }
                // a step of its own, as the Legacy Viewer's message_critical
                // floater: reading it acknowledges this message only
                if let Some(msg) = form.critical_message.clone() {
                    ui.add_space(8.0);
                    widgets::divider(ui, p);
                    ui.label(RichText::new(aurora_i18n::tr!("ui-login-critical-message")).strong().color(p.amber));
                    crate::ui::scroll_area::ScrollArea::vertical()
                        .id_salt("critical_message")
                        .max_height(120.0)
                        .show(ui, |ui| {
                            ui.label(RichText::new(msg).size(12.0).color(p.muted));
                        });
                    if ui
                        .add_enabled(
                            form.block_reason.is_none() && !form.busy,
                            egui::Button::new(aurora_i18n::tr!("ui-login-critical-message-read")),
                        )
                        .clicked()
                    {
                        form.read_critical = true;
                        form.critical_message = None;
                        action = LoginAction::Login;
                    }
                }
                // the login would go on to another server: the user decides
                if let Some(server) = form.next_server.clone() {
                    ui.add_space(8.0);
                    widgets::divider(ui, p);
                    ui.label(RichText::new(aurora_i18n::tr!("ui-login-next-server")).strong());
                    ui.label(
                        RichText::new(aurora_i18n::tr!("ui-login-next-server-body", server = server.as_str()))
                            .size(12.0)
                            .color(p.muted),
                    );
                    if ui
                        .add_enabled(
                            form.block_reason.is_none() && !form.busy,
                            egui::Button::new(aurora_i18n::tr!("ui-login-next-server-accept")),
                        )
                        .clicked()
                    {
                        form.accepted_next_servers.push(server);
                        form.next_server = None;
                        action = LoginAction::Login;
                    }
                }
                // the login would travel unencrypted: the user decides
                if let Some(server) = form.unencrypted_server.clone() {
                    ui.add_space(8.0);
                    widgets::divider(ui, p);
                    ui.label(RichText::new(aurora_i18n::tr!("ui-login-unencrypted")).strong().color(p.amber));
                    ui.label(
                        RichText::new(aurora_i18n::tr!("ui-login-unencrypted-body", server = server.as_str()))
                            .size(12.0)
                            .color(p.muted),
                    );
                    if ui
                        .add_enabled(
                            form.block_reason.is_none() && !form.busy,
                            egui::Button::new(aurora_i18n::tr!("ui-login-unencrypted-accept")),
                        )
                        .clicked()
                    {
                        form.accepted_unencrypted.push(server);
                        form.unencrypted_server = None;
                        action = LoginAction::Login;
                    }
                }
                if let Some((msg, frac)) = progress {
                    ui.add_space(10.0);
                    widgets::progress(ui, p, "login_progress", frac, ui.available_width(), "", None);
                    ui.horizontal(|ui| {
                        let width = ui.available_width() - credentials_form::CANCEL_SIDE - ui.spacing().item_spacing.x;
                        ui.add(widgets::elided_label(ui, RichText::new(msg).size(12.0).color(p.violet_pale), width));
                        if form.busy {
                            credentials_form::cancel_button(ui, p, form);
                        }
                    });
                }
                if let Some(err) = &form.error {
                    ui.add_space(8.0);
                    ui.label(RichText::new(err).size(12.5).color(p.danger));
                }
            })
            .response
            .rect;
        });

    // ---- news (right); the version and Check for updates are in the footer
    if wide && chrome::sidebar(&ctx, p, icons, info, login_card, 330.0, lowest) {
        form.show_info = true;
    }

    let chrome_action = chrome::footer(&ctx, p, icons, info, wide, form);
    if !matches!(chrome_action, LoginAction::None) {
        action = chrome_action;
    }
    action
}

#[cfg(test)]
pub(crate) fn test_output(mut output: egui::FullOutput) -> egui::FullOutput {
    // Headless interaction tests inspect shapes and actions without a GPU uploader.
    output.textures_delta.clear();
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_start_menu_opens_on_the_chosen_favorite() {
        use crate::ui::widgets::choice_tests::{assert_opens_on, opened};
        let list: Vec<crate::login_favorites::Favorite> = (0..40)
            .map(|n| crate::login_favorites::Favorite {
                item: uuid::Uuid::from_u128(n + 1),
                asset: uuid::Uuid::from_u128(n + 101),
                name: format!("Synthetic place {n}"),
                region: "Synthetic region".into(),
                pos: [128.0, 128.0, 25.0],
            })
            .collect();
        let mut favorites = StartFavorites {
            list: &list,
            chosen: Some(list[35].item),
        };
        let (mut start, mut slurl) = ("last".to_owned(), None);
        let texts = opened("Synthetic place 35", |ui| {
            let combo = egui::ComboBox::from_id_salt("start").width(240.0);
            start_menu(ui, combo, &mut start, &mut slurl, &mut favorites, None);
        });
        assert_opens_on(&texts, "Synthetic place 35", aurora_i18n::tr!("ui-login-last-location"));
        // up to half the window's height, not egui's six entries
        let shown = texts.iter().filter(|t| t.starts_with("Synthetic place")).count();
        assert!(shown > 8, "{shown} places shown");
        assert_eq!(favorites.chosen, Some(list[35].item));
    }

    #[test]
    fn required_update_disables_mouse_enter_and_terms_with_synthetic_credentials() {
        fn position(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos + egui::vec2(3.0, 5.0)),
                egui::Shape::Vec(shapes) => shapes.iter().rev().find_map(|s| position(s, label)),
                _ => None,
            }
        }
        let ctx = egui::Context::default();
        let mut settings = Settings {
            username: "Demo Resident".into(),
            ..Default::default()
        };
        let mut form = LoginForm {
            password: "synthetic".into(),
            block_reason: Some(aurora_i18n::tr!("update-login-required")),
            ..Default::default()
        };
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let info = LoginInfo::preview_release("0.3.0");
        let draw = |events, form: &mut LoginForm, settings: &mut Settings| {
            let mut action = LoginAction::None;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    action = show(ui, &p, &icons, None, settings, form, &info, None);
                },
            );
            output.textures_delta.clear();
            (action, output)
        };
        draw(vec![], &mut form, &mut settings);
        let (_, output) = draw(vec![], &mut form, &mut settings);
        assert!(
            output
                .shapes
                .iter()
                .any(|s| position(&s.shape, aurora_i18n::tr!("update-login-required")).is_some())
        );
        let pos = output
            .shapes
            .iter()
            .rev() // the button, painted after the heading (Japanese writes both ログイン)
            .find_map(|s| position(&s.shape, aurora_i18n::tr!("ui-login-log-in")))
            .expect("button");
        for pressed in [true, false] {
            let (action, _) = draw(
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
                &mut form,
                &mut settings,
            );
            assert!(matches!(action, LoginAction::None));
        }
        ctx.memory_mut(|m| m.request_focus(egui::Id::unique("login_pass")));
        let (action, _) = draw(
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
            &mut form,
            &mut settings,
        );
        assert!(matches!(action, LoginAction::None));
        form.tos_message = Some("Synthetic terms".into());
        let (_, output) = draw(vec![], &mut form, &mut settings);
        let pos = output
            .shapes
            .iter()
            .find_map(|s| position(&s.shape, aurora_i18n::tr!("ui-login-i-accept-the-terms-and-want-to-log-in")))
            .expect("terms");
        for pressed in [true, false] {
            let (action, _) = draw(
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
                &mut form,
                &mut settings,
            );
            assert!(matches!(action, LoginAction::None));
        }
        assert!(!form.agree_tos);
        // Verify the same fixture can log in once the policy permits it.
        form.tos_message = None;
        form.block_reason = None;
        draw(vec![], &mut form, &mut settings);
        let (_, output) = draw(vec![], &mut form, &mut settings);
        let pos = output
            .shapes
            .iter()
            .rev() // the button, painted after the heading (Japanese writes both ログイン)
            .find_map(|s| position(&s.shape, aurora_i18n::tr!("ui-login-log-in")))
            .expect("enabled button");
        draw(
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ],
            &mut form,
            &mut settings,
        );
        let (action, _) = draw(
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }],
            &mut form,
            &mut settings,
        );
        assert!(matches!(action, LoginAction::Login));
    }

    /// The Terms of Service link: the page the server's message names, else
    /// Linden Lab's on their grids, else none.
    #[test]
    fn the_terms_link_is_the_page_the_server_names_or_linden_lab_s() {
        let grid = "http://grid.example.org:8002/";
        assert_eq!(
            terms_url("Please accept the new terms.", aurora_net::login::SL_MAIN_GRID).as_deref(),
            Some(SECOND_LIFE_TERMS)
        );
        assert_eq!(
            terms_url("Read them (https://grid.example.org/tos.html).", grid).as_deref(),
            Some("https://grid.example.org/tos.html")
        );
        assert_eq!(terms_url("Accept the terms.", grid), None);
        assert_eq!(terms_url("ftp://grid.example.org/tos", grid), None);
    }

    /// The critical message is a step of its own: reading it sets
    /// `read_critical` alone, and both flags start false.
    #[test]
    fn separate_step_for_the_login_critical_message() {
        fn position(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos + egui::vec2(3.0, 5.0)),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| position(s, label)),
                _ => None,
            }
        }
        let ctx = egui::Context::default();
        let mut settings = Settings {
            username: "Demo Resident".into(),
            ..Default::default()
        };
        let mut form = LoginForm {
            password: "synthetic".into(),
            critical_message: Some("Synthetic message".into()),
            ..Default::default()
        };
        assert!(!form.agree_tos && !form.read_critical);
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let info = LoginInfo::preview_release("0.3.0");
        let mut draw = |events, form: &mut LoginForm| {
            let mut action = LoginAction::None;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    action = show(ui, &p, &icons, None, &mut settings, form, &info, None);
                },
            );
            output.textures_delta.clear();
            (action, output)
        };
        draw(vec![], &mut form);
        let (_, output) = draw(vec![], &mut form);
        let pos = output
            .shapes
            .iter()
            .find_map(|s| position(&s.shape, aurora_i18n::tr!("ui-login-critical-message-read")))
            .expect("the critical message's button");
        let mut last = LoginAction::None;
        for pressed in [true, false] {
            last = draw(
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
                &mut form,
            )
            .0;
        }
        assert!(matches!(last, LoginAction::Login));
        assert!(form.read_critical);
        assert!(!form.agree_tos);
        assert!(form.critical_message.is_none());
    }

    /// Another login server is a step of its own: agreeing names that
    /// server in the next attempt, and nothing else.
    #[test]
    fn another_login_server_is_agreed_to_in_its_own_step() {
        fn position(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos + egui::vec2(3.0, 5.0)),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| position(s, label)),
                _ => None,
            }
        }
        let ctx = egui::Context::default();
        let mut settings = Settings {
            username: "Demo Resident".into(),
            ..Default::default()
        };
        let mut form = LoginForm {
            password: "synthetic".into(),
            next_server: Some("login.other-grid.example".into()),
            ..Default::default()
        };
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let info = LoginInfo::preview_release("0.3.0");
        let mut draw = |events, form: &mut LoginForm| {
            let mut action = LoginAction::None;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    action = show(ui, &p, &icons, None, &mut settings, form, &info, None);
                },
            );
            output.textures_delta.clear();
            (action, output)
        };
        draw(vec![], &mut form);
        let (_, output) = draw(vec![], &mut form);
        let body = aurora_i18n::tr!("ui-login-next-server-body", server = "login.other-grid.example");
        assert!(
            output.shapes.iter().any(|s| position(&s.shape, &body).is_some()),
            "the server is named"
        );
        let pos = output
            .shapes
            .iter()
            .find_map(|s| position(&s.shape, aurora_i18n::tr!("ui-login-next-server-accept")))
            .expect("the other server's button");
        let mut last = LoginAction::None;
        for pressed in [true, false] {
            last = draw(
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
                &mut form,
            )
            .0;
        }
        assert!(matches!(last, LoginAction::Login));
        assert_eq!(form.accepted_next_servers, ["login.other-grid.example"]);
        assert!(form.next_server.is_none());
        assert!(!form.agree_tos && !form.read_critical);
        form.forget_next_server();
        assert!(form.accepted_next_servers.is_empty());
    }

    /// A plain http login address is a step of its own: agreeing names that
    /// server in the next attempt, and nothing else; another account keeps
    /// the agreement but not a pending step.
    #[test]
    fn an_unencrypted_login_is_agreed_to_in_its_own_step() {
        fn position(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos + egui::vec2(3.0, 5.0)),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| position(s, label)),
                _ => None,
            }
        }
        let ctx = egui::Context::default();
        let mut settings = Settings {
            username: "Demo Resident".into(),
            ..Default::default()
        };
        let mut form = LoginForm {
            password: "synthetic".into(),
            unencrypted_server: Some("grid.example:8002".into()),
            ..Default::default()
        };
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let info = LoginInfo::preview_release("0.3.0");
        let mut draw = |events, form: &mut LoginForm| {
            let mut action = LoginAction::None;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    action = show(ui, &p, &icons, None, &mut settings, form, &info, None);
                },
            );
            output.textures_delta.clear();
            (action, output)
        };
        draw(vec![], &mut form);
        let (_, output) = draw(vec![], &mut form);
        let body = aurora_i18n::tr!("ui-login-unencrypted-body", server = "grid.example:8002");
        assert!(
            output.shapes.iter().any(|s| position(&s.shape, &body).is_some()),
            "the server is named"
        );
        let pos = output
            .shapes
            .iter()
            .find_map(|s| position(&s.shape, aurora_i18n::tr!("ui-login-unencrypted-accept")))
            .expect("the unencrypted login's button");
        let mut last = LoginAction::None;
        for pressed in [true, false] {
            last = draw(
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
                &mut form,
            )
            .0;
        }
        assert!(matches!(last, LoginAction::Login));
        assert_eq!(form.accepted_unencrypted, ["grid.example:8002"]);
        assert!(form.unencrypted_server.is_none());
        assert!(form.accepted_next_servers.is_empty() && !form.agree_tos && !form.read_critical);
        form.unencrypted_server = Some("other.example".into());
        form.accept_unencrypted = true;
        form.forget_next_server();
        assert!(form.unencrypted_server.is_none() && !form.accept_unencrypted);
        assert_eq!(form.accepted_unencrypted, ["grid.example:8002"]);
    }

    /// At 1280 × 720 the news, as tall as the login card, stood over the
    /// version and the Quit button of the line along the bottom.
    #[test]
    fn the_cards_stay_above_the_line_of_buttons_in_a_low_window() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let info = LoginInfo::preview_release("0.3.0");
        let logo = ctx.load_texture("logo", egui::ColorImage::filled([4, 4], Color32::WHITE), Default::default());
        let rect = |name: &str| {
            ctx.memory(|m| m.area_rect(egui::Id::unique(name)))
                .expect("an area of the login screen")
        };
        // (the fonts of a test make the block some 60 px lower than in the
        // viewer: 680 here is what 740 is there, the block only moves up; at
        // 640 the logo shrinks too)
        for (size, room) in [
            (Vec2::new(1280.0, 680.0), false),
            (Vec2::new(1280.0, 640.0), false),
            (Vec2::new(1600.0, 900.0), true),
            (Vec2::new(1920.0, 1080.0), true),
        ] {
            let mut settings = Settings::default();
            let mut form = LoginForm::default();
            for _ in 0..3 {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                        ..Default::default()
                    },
                    |ui| {
                        show(ui, &p, &icons, Some(&logo), &mut settings, &mut form, &info, None);
                    },
                );
                output.textures_delta.clear();
            }
            let (block, news, quit) = (rect("login_area"), rect("login_news"), rect("login_quit"));
            assert!(block.top() >= BAR_GAP - 0.5, "{size:?}: the brand stays in the window ({block:?})");
            assert!(
                block.bottom() <= quit.top(),
                "{size:?}: login card {block:?} over the buttons {quit:?}"
            );
            assert!(news.bottom() <= quit.top(), "{size:?}: news {news:?} over the buttons {quit:?}");
            // the news feed ends with its news, never below the login card
            assert!(news.bottom() <= block.bottom() + 0.5, "{size:?}: {news:?} / {block:?}");
            if room {
                let middle = size.y / 2.0 + CENTER_OFFSET;
                assert!(
                    (block.center().y - middle).abs() < 1.0,
                    "{size:?}: the block is centred ({block:?})"
                );
            } else {
                assert!(
                    block.center().y < size.y / 2.0 + CENTER_OFFSET - 1.0,
                    "{size:?}: the block moved up"
                );
            }
        }
    }

    /// The cogwheel opens the preferences before login, from the top right
    /// corner, clear of the news and of the footer.
    #[test]
    fn the_cogwheel_asks_for_the_preferences_from_the_top_right_corner() {
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let info = LoginInfo::preview_release("0.3.0");
        for size in [Vec2::new(1000.0, 700.0), Vec2::new(1280.0, 600.0), Vec2::new(1600.0, 900.0)] {
            let ctx = egui::Context::default();
            let mut settings = Settings::default();
            let mut form = LoginForm::default();
            let mut frame = |events: Vec<egui::Event>| {
                let mut action = LoginAction::None;
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                        events,
                        ..Default::default()
                    },
                    |ui| action = show(ui, &p, &icons, None, &mut settings, &mut form, &info, None),
                );
                test_output(output);
                action
            };
            for _ in 0..3 {
                frame(vec![]);
            }
            let rect = |name: &str| ctx.memory(|m| m.area_rect(egui::Id::unique(name)));
            let cog = rect("login_settings").expect("the cogwheel");
            assert!(
                cog.right() <= size.x - 20.0 && cog.right() >= size.x - 30.0 && cog.top() <= 25.0,
                "{size:?}: top right corner ({cog:?})"
            );
            for other in ["login_news", "login_footer_version", "login_quit", "login_area"] {
                if let Some(r) = rect(other) {
                    assert!(!r.intersects(cog), "{size:?}: {other} {r:?} under the cogwheel {cog:?}");
                }
            }
            let pos = cog.center();
            frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ]);
            let action = frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }]);
            assert!(matches!(action, LoginAction::Preferences), "{size:?}");

            // the accessibility button, just left of it, opens their
            // Accessibility page
            let access = rect("login_accessibility").expect("the accessibility button");
            assert!(
                access.right() < cog.left() && cog.left() - access.right() <= 12.0 && (access.center().y - cog.center().y).abs() < 1.0,
                "{size:?}: left of the cogwheel ({access:?}, {cog:?})"
            );
            assert_eq!(access.size(), cog.size(), "{size:?}: the cogwheel's size");
            for other in ["login_news", "login_footer_version", "login_quit", "login_area"] {
                if let Some(r) = rect(other) {
                    assert!(
                        !r.intersects(access),
                        "{size:?}: {other} {r:?} under the accessibility button {access:?}"
                    );
                }
            }
            let pos = access.center();
            frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ]);
            let action = frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }]);
            assert!(matches!(action, LoginAction::Accessibility), "{size:?}");
        }
    }

    /// The news reader keeps its width whatever its news (a long title, a
    /// link), and its list stops at its height: it scrolls.
    #[test]
    fn the_news_reader_keeps_its_size_whatever_its_news() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let mut info = LoginInfo::preview_release("0.3.0");
        let plain = info.news.clone();
        info.news.insert(
            0,
            super::super::news::NewsItem {
                date: "2026-10-13".into(),
                title: "A title long enough to run over several lines of the news reader of the login screen".into(),
                summary: "Text. ".repeat(400),
                url: "https://example.org/news".into(),
            },
        );
        let size = Vec2::new(330.0, 400.0);
        let used = |info: &LoginInfo| {
            let mut used = Vec2::ZERO;
            for _ in 0..2 {
                let mut output = ctx.run_ui(Default::default(), |ui| {
                    used = ui.scope(|ui| news_reader(ui, &p, &icons, info, size)).response.rect.size();
                });
                output.textures_delta.clear();
            }
            used
        };
        let long = used(&info);
        assert_eq!(long.x, size.x, "the reader keeps its width with a long title and a link");
        assert!(
            long.y <= size.y + 40.0,
            "{long:?}: the list scrolls past its height (the header above it)"
        );
        info.news = plain;
        assert_eq!(used(&info).x, size.x, "the same width without them");
    }

    /// The reader takes the room the screen leaves, up to its largest.
    #[test]
    fn the_news_reader_grows_with_the_screen() {
        let size = |w: f32, h: f32| {
            let ctx = egui::Context::default();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(w, h))),
                    ..Default::default()
                },
                |_| {},
            );
            output.textures_delta.clear();
            news_reader_size(&ctx)
        };
        assert_eq!(size(1920.0, 1080.0), Vec2::new(READER_MAX_WIDTH, READER_MAX_HEIGHT));
        let small = size(800.0, 600.0);
        assert!(small.x > 600.0 && small.y + READER_CHROME + READER_MARGIN <= 600.0, "{small:?}");
    }

    #[test]
    fn saved_password_marker_survives_focus_without_becoming_input() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let mut password = String::new();
        let mut show_password = false;
        let mut draw = |hint: &str, events: Vec<egui::Event>| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(300.0);
                    field(
                        ui,
                        &p,
                        &icons,
                        "test_pass",
                        "lock-filled",
                        hint,
                        &mut password,
                        Some(&mut show_password),
                    );
                },
            );
            // This headless test has no renderer to consume texture updates.
            output.textures_delta.clear();
            output
        };
        let has_mask = |output: &egui::FullOutput| {
            output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text == REMEMBERED_PASSWORD_MASK))
        };
        assert!(!has_mask(&draw("", vec![])));
        ctx.memory_mut(|m| m.request_focus(egui::Id::unique("test_pass")));
        assert!(has_mask(&draw(REMEMBERED_PASSWORD_MASK, vec![])));
        assert!(ctx.memory(|m| m.has_focus(egui::Id::unique("test_pass"))));
        draw(REMEMBERED_PASSWORD_MASK, vec![egui::Event::Text("replacement".into())]);
        // egui paints the empty-field hint for the entry frame; the next frame
        // must show the newly typed value rather than the remembered marker.
        assert!(!has_mask(&draw(REMEMBERED_PASSWORD_MASK, vec![])));
        assert_eq!(password, "replacement");
        assert!(!show_password);
    }
    #[test]
    fn the_new_account_from_the_sign_up_page_fills_the_form() {
        // the first account: the form shown fills in place
        let mut settings = Settings::default();
        let mut form = LoginForm {
            accounts_loaded: true,
            error: Some("old".into()),
            mfa_token: "123456".into(),
            ..Default::default()
        };
        form.stored_for = Some((settings.login_uri(), "someone else".into()));
        fill_from_signup(&mut settings, &mut form, "synthetic.resident".into(), "synthetic-input".into());
        assert_eq!(settings.username, "synthetic.resident");
        assert_eq!(form.password, "synthetic-input");
        assert!(settings.remember_username && settings.remember_password);
        assert!(!form.adding);
        assert_eq!(form.error, None);
        assert!(form.mfa_token.is_empty());
        // the remembered password of another name no longer clears it
        assert_eq!(form.stored_for, Some((settings.login_uri(), "synthetic.resident".into())));
        assert_eq!(form.stored, None);
        // on the cards: the "Add an account" form opens for it
        let mut settings = Settings {
            username: "saved.resident".into(),
            ..Default::default()
        };
        let mut form = LoginForm {
            accounts_loaded: true,
            accounts: vec![crate::login_accounts::Account::from_settings(&settings, false, None)],
            ..Default::default()
        };
        fill_from_signup(&mut settings, &mut form, "synthetic.resident".into(), "synthetic-input".into());
        assert!(form.adding && form.editing);
        assert_eq!(form.add_return, Some((settings.login_uri(), "saved.resident".into())));
        assert_eq!(
            (settings.username.as_str(), form.password.as_str()),
            ("synthetic.resident", "synthetic-input")
        );
        assert!(settings.remember_password);
    }

    fn key(name: &str) -> (String, String) {
        ("https://login.test-grid.invalid/".into(), name.into())
    }

    fn requested(form: &mut LoginForm, key: &(String, String), password: bool, id: u64) -> Option<(bool, bool)> {
        let asked = form.store_read_needed(key, password)?;
        form.store_read = Some(StoreRead {
            id,
            key: key.clone(),
            password: asked.0,
            mfa: asked.1,
        });
        Some(asked)
    }

    #[test]
    fn a_waiting_store_read_is_not_asked_again_and_a_wider_one_takes_its_place() {
        let mut form = LoginForm::default();
        let alpha = key("synthetic.alpha");
        // the authorization alone (Remember password off)
        assert_eq!(requested(&mut form, &alpha, false, 1), Some((false, true)));
        assert!(!form.store_waiting());
        // still waiting: nothing new each frame
        assert_eq!(form.store_read_needed(&alpha, false), None);
        // Remember password switched on: one read for both replaces it
        assert_eq!(requested(&mut form, &alpha, true, 2), Some((true, true)));
        assert!(form.store_waiting());
        assert_eq!(form.store_read_needed(&alpha, true), None);
        // the first answer is dropped, the second one taken
        assert_eq!(form.take_store_read(1, &alpha), None);
        assert_eq!(form.take_store_read(2, &alpha).map(|read| read.id), Some(2));
        assert!(form.store_read.is_none());
        // nothing left to read once the authorization is known
        form.mfa_for = Some(alpha.clone());
        assert_eq!(form.store_read_needed(&alpha, false), None);
    }

    #[test]
    fn an_answer_for_another_account_is_dropped() {
        let mut form = LoginForm::default();
        let (alpha, beta) = (key("synthetic.alpha"), key("synthetic.beta"));
        assert_eq!(requested(&mut form, &alpha, true, 1), Some((true, true)));
        // another name typed: its own read, the first answer no longer wanted
        assert_eq!(requested(&mut form, &beta, true, 2), Some((true, true)));
        assert_eq!(form.take_store_read(1, &beta), None);
        // the shown account changed while the answer travelled
        assert_eq!(form.take_store_read(2, &alpha), None);
        assert!(form.store_read.is_none());
    }

    #[test]
    fn a_forgotten_authorization_is_not_brought_back_by_a_waiting_read() {
        let mut form = LoginForm::default();
        let alpha = key("synthetic.alpha");
        requested(&mut form, &alpha, true, 1);
        form.mfa_authorization = Some(crate::credentials::MfaAuthorization::renewed("synthetic-mfa".into(), None, 1_000));
        form.mfa_forgotten(alpha.clone());
        assert!(form.mfa_authorization.is_none());
        let read = form.take_store_read(1, &alpha).expect("the password part still wanted");
        assert!(read.password && !read.mfa);
        // and it is not read again for this account
        assert_eq!(form.store_read_needed(&alpha, false), None);
    }

    #[test]
    fn a_forgotten_password_is_read_anew_after_its_removal() {
        let mut form = LoginForm::default();
        let alpha = key("synthetic.alpha");
        requested(&mut form, &alpha, true, 1);
        // Remember password off while the read waits, then on again
        form.password_forgotten(&alpha);
        assert!(!form.store_waiting());
        assert_eq!(requested(&mut form, &alpha, true, 2), Some((true, true)));
        assert_eq!(form.take_store_read(1, &alpha), None);
        assert!(form.take_store_read(2, &alpha).is_some_and(|read| read.password));
    }

    #[test]
    fn an_account_shown_again_before_the_others_answer_reads_its_authorization_anew() {
        let mut form = LoginForm::default();
        let (alpha, beta) = (key("synthetic.alpha"), key("synthetic.beta"));
        form.mfa_authorization = Some(crate::credentials::MfaAuthorization::renewed("synthetic-mfa".into(), None, 1_000));
        form.mfa_for = Some(alpha.clone());
        // the name edited to another account: its read waits
        form.account_shown(&beta);
        assert!(form.mfa_authorization.is_none() && form.mfa_for.is_none());
        assert_eq!(requested(&mut form, &beta, false, 1), Some((false, true)));
        // and back before the answer: the first account's authorization is
        // read again, not taken as known and empty
        form.account_shown(&alpha);
        assert_eq!(form.store_read_needed(&alpha, false), Some((false, true)));
        // the account still shown keeps what it knows
        form.mfa_for = Some(alpha.clone());
        form.mfa_authorization = Some(crate::credentials::MfaAuthorization::renewed("synthetic-mfa".into(), None, 1_000));
        form.account_shown(&alpha);
        assert!(form.mfa_authorization.is_some() && form.mfa_for.is_some());
    }

    #[test]
    fn only_a_new_read_of_the_authorization_drops_the_typed_code() {
        let mut form = LoginForm::default();
        let alpha = key("synthetic.alpha");
        assert!(form.fresh_mfa_read(&alpha, true));
        assert!(!form.fresh_mfa_read(&alpha, false));
        requested(&mut form, &alpha, false, 1);
        // a wider read replacing the waiting one keeps the code typed since
        assert!(!form.fresh_mfa_read(&alpha, true));
        assert!(form.fresh_mfa_read(&key("synthetic.beta"), true));
    }

    #[test]
    fn a_command_line_login_waits_for_its_accounts_reads() {
        let mut form = LoginForm::default();
        let alpha = key("synthetic.alpha");
        assert_eq!(form.auto_login_step(&alpha), None, "none asked");
        form.auto_login = Some(alpha.clone());
        requested(&mut form, &alpha, true, 1);
        assert_eq!(form.auto_login_step(&alpha), None, "the store still reads");
        assert!(form.auto_login.is_some());
        // found: the login starts, once
        let answered = form.take_store_read(1, &alpha);
        assert!(answered.is_some());
        form.stored = Some("$1$00000000000000000000000000000000".into());
        assert_eq!(form.auto_login_step(&alpha), Some(AutoLoginStep::Start));
        assert_eq!(form.auto_login_step(&alpha), None);
        // held by the update check and asked again: it starts later
        form.auto_login = Some(alpha.clone());
        assert!(form.login_queued());
        assert_eq!(form.auto_login_step(&alpha), Some(AutoLoginStep::Start));
        // not found: the account waits for a typed password
        form.stored = None;
        form.auto_login = Some(alpha.clone());
        assert_eq!(form.auto_login_step(&alpha), Some(AutoLoginStep::TypePassword));
        // a password being typed: the user logs in, not the store's answer
        form.auto_login = Some(alpha.clone());
        form.stored = Some("$1$00000000000000000000000000000000".into());
        form.password = "par".into();
        assert_eq!(form.auto_login_step(&alpha), None);
        assert!(form.auto_login.is_none());
        form.password.clear();
        // another account shown meanwhile: dropped
        form.auto_login = Some(alpha.clone());
        assert_eq!(form.auto_login_step(&key("synthetic.beta")), None);
        assert!(form.auto_login.is_none());
    }

    /// The credential store as the login screen sees it in these tests:
    /// every read asked, and how it answers.
    #[derive(Default)]
    struct Store {
        asked: Vec<(bool, bool)>,
        /// Found or none kept (`Some(found)`), else refused.
        answers: Option<bool>,
    }

    /// One frame of `App::sync_remembered_password`'s store part, with the
    /// form's own code: what changed (`store_step`), then the read asked
    /// (`ask_store`), if any.
    fn sync_frame(form: &mut LoginForm, key: &(String, String), remember: &mut bool, store: &mut Store) -> Option<(bool, bool)> {
        let step = form.store_step(key, remember);
        let id = store.asked.len() as u64 + 1;
        form.ask_store(key, step.password, step.keep_code, |password, mfa| {
            store.asked.push((password, mfa));
            id
        })
    }

    /// The store answers the read waiting, and the form applies it as
    /// `App::apply_store_read` does (`store_answered`, then `mfa_read`).
    fn answer(form: &mut LoginForm, key: &(String, String), remember: bool, store: &Store) {
        use crate::credentials::{LoginRead, Read};
        let read = form.store_read.as_ref().expect("a read waiting");
        let (id, password, mfa) = (read.id, read.password, read.mfa);
        let read = match store.answers {
            None => crate::credentials::refused_read(id, password, mfa),
            Some(found) => LoginRead {
                id,
                password: password.then(|| {
                    if found {
                        Read::Found(format!("$1${}", "0".repeat(32)))
                    } else {
                        Read::Missing
                    }
                }),
                mfa: mfa.then(|| {
                    if found {
                        Read::Found(crate::credentials::MfaAuthorization::renewed("synthetic-mfa".into(), None, 1))
                    } else {
                        Read::Missing
                    }
                }),
            },
        };
        if let Some((authorization, answered)) = form.store_answered(read, key, remember) {
            form.mfa_authorization = authorization;
            form.mfa_read(key, answered);
        }
    }

    #[test]
    fn a_refused_read_is_asked_again_only_by_try_again_another_account_or_a_new_start() {
        // Remember password on (password and authorization), and off (the
        // authorization alone: the case of the locked wallet whose dialog
        // came back after each Cancel)
        for mut remember in [true, false] {
            let mut form = LoginForm::default();
            let mut store = Store::default();
            let alpha = key("synthetic.alpha");
            assert_eq!(sync_frame(&mut form, &alpha, &mut remember, &mut store), Some((remember, true)));
            answer(&mut form, &alpha, remember, &store);
            assert!(form.store_dismissed);
            // many frames, and the focus coming back from each dismissed
            // dialog: not one more request
            for frame in 0..200 {
                if frame % 7 == 0 {
                    assert!(!form.focus_returned(), "focus {frame}");
                }
                assert_eq!(sync_frame(&mut form, &alpha, &mut remember, &mut store), None, "frame {frame}");
            }
            assert_eq!(store.asked.len(), 1, "remember {remember}");
            assert!(
                !form.may_forget_mfa(&alpha),
                "a refused authorization is never removed because of it"
            );
            assert!(!form.may_forget_password(&alpha), "nor the password by the login that follows");
            assert!(form.may_forget_password(&key("synthetic.beta")));
            // a login, then the login screen again (logout): the screen
            // forgets the account it read, not that the store refused it
            form.stored = None;
            form.stored_for = None;
            form.store_read = None;
            for frame in 0..20 {
                assert_eq!(
                    sync_frame(&mut form, &alpha, &mut remember, &mut store),
                    None,
                    "after login {frame}"
                );
            }
            assert_eq!(store.asked.len(), 1);
            if !remember {
                // Remember password turned on after the refusal: still nothing
                let mut on = true;
                for frame in 0..20 {
                    assert_eq!(sync_frame(&mut form, &alpha, &mut on, &mut store), None, "frame {frame}");
                }
                assert_eq!(store.asked.len(), 1);
                // and off again: its explicit removal is the user's, not a read
                let step = form.store_step(&alpha, &mut remember);
                assert!(step.forget_password);
                assert!(
                    form.ask_store(&alpha, step.password, step.keep_code, |_, _| unreachable!())
                        .is_none()
                );
            }
            // Try again reads once more, and a second refusal stops again
            form.store_retry = true;
            assert_eq!(sync_frame(&mut form, &alpha, &mut remember, &mut store), Some((remember, true)));
            answer(&mut form, &alpha, remember, &store);
            assert!(!form.focus_returned());
            assert_eq!(sync_frame(&mut form, &alpha, &mut remember, &mut store), None);
            assert_eq!(store.asked.len(), 2);
            // another account reads its own, and coming back reads again,
            // both fresh
            let beta = key("synthetic.beta");
            let mut probe = LoginForm {
                shown: form.shown.clone(),
                ..LoginForm::default()
            };
            assert!(probe.store_step(&beta, &mut remember).fresh);
            assert_eq!(sync_frame(&mut form, &beta, &mut remember, &mut store), Some((remember, true)));
            answer(&mut form, &beta, remember, &store);
            assert_eq!(sync_frame(&mut form, &alpha, &mut remember, &mut store), Some((remember, true)));
            assert_eq!(store.asked.len(), 4);
            // a new start is a new form: it reads
            let mut fresh = Store::default();
            assert!(sync_frame(&mut LoginForm::default(), &alpha, &mut remember, &mut fresh).is_some());
        }
    }

    #[test]
    fn the_focus_reads_the_shown_account_again_only_after_an_answer_that_was_not_a_refusal() {
        for found in [true, false] {
            let mut form = LoginForm::default();
            let mut store = Store {
                answers: Some(found),
                ..Store::default()
            };
            let alpha = key("synthetic.alpha");
            let mut remember = true;
            assert!(sync_frame(&mut form, &alpha, &mut remember, &mut store).is_some());
            assert!(!form.focus_returned(), "still answering");
            answer(&mut form, &alpha, remember, &store);
            assert!(!form.store_dismissed);
            assert!(form.may_forget_mfa(&alpha), "the store answered");
            assert_eq!(sync_frame(&mut form, &alpha, &mut remember, &mut store), None);
            // found or none kept: the focus reads it again, once, and says why
            assert!(form.focus_returned());
            let step = form.store_step(&alpha, &mut remember);
            assert_eq!(step.why, "window focused again");
            assert!(!step.fresh, "the same account");
            assert!(form.ask_store(&alpha, step.password, step.keep_code, |_, _| 9).is_some());
            assert_eq!(sync_frame(&mut form, &alpha, &mut remember, &mut store), None, "the read waits");
        }
    }

    #[test]
    fn a_command_line_login_waits_through_a_refused_read_for_try_again() {
        let alpha = key("synthetic.alpha");
        let found = || Store {
            answers: Some(true),
            ..Store::default()
        };
        for retry_finds in [Some(true), Some(false), None] {
            let mut form = LoginForm::default();
            let mut store = Store::default();
            let mut remember = true;
            form.auto_login = Some(alpha.clone());
            sync_frame(&mut form, &alpha, &mut remember, &mut store);
            assert_eq!(form.auto_login_step(&alpha), None, "the store still reads");
            answer(&mut form, &alpha, remember, &store);
            // refused: said once, and the login stays asked for, without a
            // password to log in with
            assert_eq!(form.auto_login_step(&alpha), Some(AutoLoginStep::Refused));
            for frame in 0..20 {
                assert_eq!(sync_frame(&mut form, &alpha, &mut remember, &mut store), None, "frame {frame}");
                assert_eq!(form.auto_login_step(&alpha), None, "frame {frame}");
            }
            assert!(form.auto_login.is_some());
            // Remember password off and on again: no read, no login
            let mut off = false;
            sync_frame(&mut form, &alpha, &mut off, &mut store);
            assert_eq!(form.auto_login_step(&alpha), None);
            assert_eq!(sync_frame(&mut form, &alpha, &mut remember, &mut store), None);
            assert_eq!(form.auto_login_step(&alpha), None);
            assert_eq!(store.asked.len(), 1);
            // Try again: the login waits for its answer
            store.answers = retry_finds;
            form.store_retry = true;
            assert!(sync_frame(&mut form, &alpha, &mut remember, &mut store).is_some());
            assert_eq!(form.auto_login_step(&alpha), None, "Try again still reads");
            answer(&mut form, &alpha, remember, &store);
            let step = form.auto_login_step(&alpha);
            match retry_finds {
                Some(true) => assert_eq!(step, Some(AutoLoginStep::Start)),
                Some(false) => assert_eq!(step, Some(AutoLoginStep::TypePassword)),
                // refused again: still waiting, quietly
                None => {
                    assert_eq!(step, None);
                    assert!(form.auto_login.is_some());
                }
            }
        }
        // a password typed, or another account, after the refusal drops it
        for typed in [true, false] {
            let mut form = LoginForm::default();
            let mut store = Store::default();
            let mut remember = true;
            form.auto_login = Some(alpha.clone());
            sync_frame(&mut form, &alpha, &mut remember, &mut store);
            answer(&mut form, &alpha, remember, &store);
            assert_eq!(form.auto_login_step(&alpha), Some(AutoLoginStep::Refused));
            let shown = if typed {
                form.password = "par".into();
                alpha.clone()
            } else {
                key("synthetic.beta")
            };
            let mut beta_store = found();
            sync_frame(&mut form, &shown, &mut remember, &mut beta_store);
            assert_eq!(form.auto_login_step(&shown), None);
            assert!(form.auto_login.is_none());
            assert!(!form.auto_login_refused);
        }
    }

    #[test]
    fn try_again_comes_back_with_remember_password_after_a_refused_read() {
        let alpha = key("synthetic.alpha");
        let mut form = LoginForm::default();
        let mut store = Store::default();
        let mut remember = true;
        sync_frame(&mut form, &alpha, &mut remember, &mut store);
        answer(&mut form, &alpha, remember, &store);
        assert!(form.store_refused);
        // off: the refusal stays (its notice hides), and its password is
        // removed as the user asked
        let mut off = false;
        assert!(form.store_step(&alpha, &mut off).forget_password);
        assert!(form.store_refused);
        // on again: Try again is offered, and nothing reads before it
        for frame in 0..20 {
            assert_eq!(sync_frame(&mut form, &alpha, &mut remember, &mut store), None, "frame {frame}");
        }
        assert!(form.store_refused);
        assert_eq!(store.asked.len(), 1);
        form.store_retry = true;
        assert_eq!(sync_frame(&mut form, &alpha, &mut remember, &mut store), Some((true, true)));
        // another account clears it
        answer(&mut form, &alpha, remember, &store);
        assert!(form.store_refused);
        sync_frame(&mut form, &key("synthetic.beta"), &mut off, &mut store);
        assert!(!form.store_refused);
    }

    #[test]
    fn a_refusal_that_comes_after_remember_password_went_off_still_offers_try_again() {
        let alpha = key("synthetic.alpha");
        let mut form = LoginForm::default();
        let mut store = Store::default();
        let mut remember = true;
        assert_eq!(sync_frame(&mut form, &alpha, &mut remember, &mut store), Some((true, true)));
        let id = form.store_read.as_ref().expect("a read waiting").id;
        // switched off while the read waits on the unlock dialog
        let mut off = false;
        assert!(form.store_step(&alpha, &mut off).forget_password);
        assert!(!form.store_refused);
        // then the dialog is dismissed: the worker answers what it was asked
        let late = crate::credentials::refused_read(id, true, true);
        assert!(form.store_answered(late, &alpha, off).is_some());
        assert!(form.store_dismissed);
        assert!(form.store_refused, "recorded with the switch off");
        assert!(form.stored.is_none());
        // on again: Try again is offered, and nothing reads before it
        for frame in 0..20 {
            assert_eq!(sync_frame(&mut form, &alpha, &mut remember, &mut store), None, "frame {frame}");
            assert!(!form.focus_returned(), "focus {frame}");
        }
        assert!(form.store_refused);
        assert!(!form.store_waiting());
        assert_eq!(store.asked.len(), 1);
        form.store_retry = true;
        assert_eq!(sync_frame(&mut form, &alpha, &mut remember, &mut store), Some((true, true)));
        // a password found while the switch is off clears the refusal and
        // is not kept
        let mut form = LoginForm::default();
        let mut store = Store::default();
        let mut remember = true;
        sync_frame(&mut form, &alpha, &mut remember, &mut store);
        let id = form.store_read.as_ref().expect("a read waiting").id;
        form.store_refused = true;
        form.store_step(&alpha, &mut off);
        let found = crate::credentials::LoginRead {
            id,
            password: Some(crate::credentials::Read::Found(format!("$1${}", "0".repeat(32)))),
            mfa: Some(crate::credentials::Read::Missing),
        };
        form.store_answered(found, &alpha, off);
        assert!(!form.store_refused);
        assert!(form.stored.is_none(), "not kept with Remember password off");
        assert!(!form.store_dismissed);
    }

    #[test]
    fn a_password_refused_after_its_read_was_dropped_offers_try_again() {
        // the user logs in while the read waits on the dialog, then
        // dismisses it: back on the login screen, Try again is offered and
        // nothing reads before it
        let alpha = key("synthetic.alpha");
        let mut form = LoginForm::default();
        let mut store = Store::default();
        let mut remember = true;
        sync_frame(&mut form, &alpha, &mut remember, &mut store);
        let id = form.store_read.as_ref().expect("a read waiting").id;
        form.stored = None;
        form.stored_for = None;
        form.store_read = None;
        let late = crate::credentials::refused_read(id, true, true);
        assert!(form.store_answered(late, &alpha, remember).is_none(), "nothing applied");
        assert!(form.store_refused);
        for frame in 0..20 {
            assert_eq!(sync_frame(&mut form, &alpha, &mut remember, &mut store), None, "frame {frame}");
        }
        assert!(form.store_refused);
        assert_eq!(store.asked.len(), 1);
        form.store_retry = true;
        assert_eq!(sync_frame(&mut form, &alpha, &mut remember, &mut store), Some((true, true)));
        // a dropped refusal of another account offers nothing here
        let mut form = LoginForm::default();
        let mut store = Store::default();
        sync_frame(&mut form, &alpha, &mut remember, &mut store);
        let id = form.store_read.as_ref().expect("a read waiting").id;
        let beta = key("synthetic.beta");
        sync_frame(&mut form, &beta, &mut remember, &mut store);
        form.store_answered(crate::credentials::refused_read(id, true, true), &beta, remember);
        assert!(!form.store_refused);
    }

    #[test]
    fn remember_password_turned_off_by_a_refused_save_removes_nothing() {
        // `App::password_not_remembered`: the setting and the mark of the
        // switch go off together, so the next frame sees no switch
        let alpha = key("synthetic.alpha");
        let mut form = LoginForm::default();
        let mut store = Store::default();
        let mut remember = true;
        sync_frame(&mut form, &alpha, &mut remember, &mut store);
        answer(&mut form, &alpha, remember, &store);
        remember = false;
        form.remember_checked = false;
        let step = form.store_step(&alpha, &mut remember);
        assert!(!step.forget_password);
        // the user switching it off still removes it
        let mut on = true;
        form.store_step(&alpha, &mut on);
        assert!(form.store_step(&alpha, &mut remember).forget_password);
    }

    #[test]
    fn a_refusal_that_comes_after_its_read_was_dropped_still_keeps_the_account_from_the_store() {
        let alpha = key("synthetic.alpha");
        // the user logs in while the read waits on the dialog, then cancels it
        let mut form = LoginForm::default();
        let mut store = Store::default();
        let mut remember = false;
        sync_frame(&mut form, &alpha, &mut remember, &mut store);
        let id = form.store_read.as_ref().expect("waiting").id;
        form.stored = None;
        form.stored_for = None;
        form.store_read = None;
        // the screen again before the refusal comes: the same account read
        // again is not fresh, so the store's thread answers it as refused
        // if the first one was (`credentials::Latch`)
        let mut probe = LoginForm {
            shown: form.shown.clone(),
            ..LoginForm::default()
        };
        assert!(!probe.store_step(&alpha, &mut remember).fresh);
        let late = crate::credentials::refused_read(id, false, true);
        assert!(form.store_answered(late, &alpha, remember).is_none(), "nothing applied");
        // the login screen again: not read
        for frame in 0..20 {
            assert_eq!(sync_frame(&mut form, &alpha, &mut remember, &mut store), None, "frame {frame}");
        }
        assert_eq!(store.asked.len(), 1);
        // a read widened by Remember password: the first one's refusal counts
        let mut form = LoginForm::default();
        let mut store = Store::default();
        let mut remember = false;
        sync_frame(&mut form, &alpha, &mut remember, &mut store);
        let first = form.store_read.as_ref().expect("waiting").id;
        let mut on = true;
        assert_eq!(sync_frame(&mut form, &alpha, &mut on, &mut store), Some((true, true)));
        form.store_answered(crate::credentials::refused_read(first, false, true), &alpha, on);
        assert!(form.store_dismissed);
        // the worker answers the wider one as refused too (`Latch`)
        answer(&mut form, &alpha, on, &store);
        for frame in 0..20 {
            assert_eq!(sync_frame(&mut form, &alpha, &mut on, &mut store), None, "frame {frame}");
        }
        assert_eq!(store.asked.len(), 2);
        // a dropped refusal of another account does not mark the one shown
        let mut form = LoginForm::default();
        let mut store = Store::default();
        sync_frame(&mut form, &alpha, &mut remember, &mut store);
        let first = form.store_read.as_ref().expect("waiting").id;
        let beta = key("synthetic.beta");
        sync_frame(&mut form, &beta, &mut remember, &mut store);
        form.store_answered(crate::credentials::refused_read(first, false, true), &beta, remember);
        assert!(!form.store_dismissed);
        assert!(form.refused_for.is_none());
    }

    #[test]
    fn a_2fa_authorization_is_removed_after_a_login_only_when_its_read_was_answered_or_the_box_changed() {
        let alpha = key("synthetic.alpha");
        // never answered: the read still waits, and neither the
        // authorization nor the password is removed behind it
        let mut form = LoginForm::default();
        let mut store = Store::default();
        let mut remember = false;
        sync_frame(&mut form, &alpha, &mut remember, &mut store);
        assert!(!form.may_forget_mfa(&alpha));
        assert!(!form.may_forget_password(&alpha));
        // the user unticked Remember 2FA: their choice, once the read is
        // answered (not while it waits)
        form.remember_mfa_touched = true;
        assert!(!form.may_forget_mfa(&alpha));
        store.answers = Some(false);
        answer(&mut form, &alpha, remember, &store);
        assert!(form.may_forget_mfa(&alpha));
        store.answers = None;
        // answered, for this account only
        let mut form = LoginForm::default();
        store.answers = Some(false);
        sync_frame(&mut form, &alpha, &mut remember, &mut store);
        answer(&mut form, &alpha, remember, &store);
        assert!(form.may_forget_mfa(&alpha));
        assert!(form.may_forget_password(&alpha));
        assert!(!form.may_forget_mfa(&key("synthetic.beta")));
        // the wallet locked since, and the password read Remember password
        // asks refused: no removal of either now
        {
            let mut form = LoginForm::default();
            let mut store = Store {
                answers: Some(false),
                ..Store::default()
            };
            let mut off = false;
            sync_frame(&mut form, &alpha, &mut off, &mut store);
            answer(&mut form, &alpha, off, &store);
            assert!(form.may_forget_mfa(&alpha));
            store.answers = None;
            let mut on = true;
            assert_eq!(sync_frame(&mut form, &alpha, &mut on, &mut store), Some((true, false)));
            answer(&mut form, &alpha, on, &store);
            assert!(!form.may_forget_mfa(&alpha));
            assert!(!form.may_forget_password(&alpha));
        }
        // another account shown: its own read decides
        sync_frame(&mut form, &key("synthetic.beta"), &mut remember, &mut store);
        assert!(!form.may_forget_mfa(&key("synthetic.beta")));
    }

    #[test]
    fn remember_2fa_changed_while_the_store_reads_stays_for_its_account() {
        let mut form = LoginForm::default();
        let alpha = key("synthetic.alpha");
        form.account_shown(&alpha);
        form.remembered_mfa_choice(true);
        assert!(form.remember_mfa);
        form.remembered_mfa_choice(false);
        assert!(!form.remember_mfa, "untouched: the store's answer sets it");
        // ticked during a read: a later answer leaves it
        form.remember_mfa = true;
        form.remember_mfa_touched = true;
        form.remembered_mfa_choice(false);
        assert!(form.remember_mfa);
        // another account: its own default again
        form.account_shown(&key("synthetic.beta"));
        form.remembered_mfa_choice(false);
        assert!(!form.remember_mfa);
    }

    #[test]
    fn try_again_reads_a_refused_2fa_authorization_alone_keeping_what_was_typed() {
        let alpha = key("synthetic.alpha");
        let mut form = LoginForm {
            remember_mfa: true,
            ..LoginForm::default()
        };
        let mut store = Store::default();
        let mut remember = false;
        assert_eq!(sync_frame(&mut form, &alpha, &mut remember, &mut store), Some((false, true)));
        assert!(form.mfa_waiting(&alpha), "the login waits for it");
        answer(&mut form, &alpha, remember, &store);
        assert!(!form.mfa_waiting(&alpha));
        assert!(form.store_dismissed && !form.store_refused);
        // its own Try again, as the password's is not offered
        form.remember_mfa = true;
        assert!(form.mfa_refused(&alpha, false));
        assert!(!form.mfa_refused(&alpha, true), "not beside the password's");
        assert!(!form.mfa_refused(&key("synthetic.beta"), false));
        // nothing reads it again on its own: frames, the focus back
        form.password = "synthetic-typed".into();
        form.mfa_token = "123456".into();
        for frame in 0..50 {
            if frame % 10 == 0 {
                assert!(!form.focus_returned());
            }
            assert_eq!(sync_frame(&mut form, &alpha, &mut remember, &mut store), None, "frame {frame}");
        }
        // Try again: the authorization alone, Remember password still off,
        // the password and the code typed kept
        form.store_retry_mfa = true;
        assert_eq!(sync_frame(&mut form, &alpha, &mut remember, &mut store), Some((false, true)));
        assert!(!remember);
        assert_eq!((form.password.as_str(), form.mfa_token.as_str()), ("synthetic-typed", "123456"));
        assert!(!form.mfa_refused(&alpha, false), "waiting again");
        store.answers = Some(true);
        answer(&mut form, &alpha, remember, &store);
        assert!(form.mfa_authorization.is_some() && !form.store_dismissed);
        assert_eq!(store.asked.len(), 2);
        // Remember password on, both refused, then a password typed: the
        // 2FA Try again reads the authorization alone, not the password
        let mut both = LoginForm {
            remember_mfa: true,
            ..LoginForm::default()
        };
        let mut store = Store::default();
        let mut remember = true;
        assert_eq!(sync_frame(&mut both, &alpha, &mut remember, &mut store), Some((true, true)));
        answer(&mut both, &alpha, remember, &store);
        assert!(both.store_refused && both.store_dismissed);
        // the account's card keeps Remember 2FA on (none in this form)
        both.remember_mfa = true;
        both.password = "synthetic-typed".into();
        assert!(both.mfa_refused(&alpha, false), "the password's notice hides once one is typed");
        both.store_retry_mfa = true;
        assert_eq!(sync_frame(&mut both, &alpha, &mut remember, &mut store), Some((false, true)));
        assert_eq!(both.password, "synthetic-typed");
        // none kept: the 2FA notice goes, the password's refusal stays, and
        // nothing reads the account again on its own (the focus back)
        store.answers = Some(false);
        answer(&mut both, &alpha, remember, &store);
        assert!(!both.mfa_refused(&alpha, false), "answered");
        assert!(both.store_dismissed, "still kept from the store");
        for frame in 0..20 {
            if frame % 10 == 0 {
                assert!(!both.focus_returned());
            }
            assert_eq!(sync_frame(&mut both, &alpha, &mut remember, &mut store), None, "frame {frame}");
        }
        // the password was not read again: erased, its Try again is offered
        both.password.clear();
        assert!(both.store_refused, "the password's refusal stays");
        // the password's own Try again still reads both
        both.store_retry = true;
        assert_eq!(sync_frame(&mut both, &alpha, &mut remember, &mut store), Some((true, true)));
    }

    #[test]
    fn the_old_2fa_value_of_the_settings_goes_only_once_the_store_has_it() {
        let alpha = key("synthetic.alpha");
        let mut form = LoginForm::default();
        // the store keeps none: written, and kept until the write answers
        let mut written = None;
        assert!(!form.migrate_legacy_mfa(&alpha, "synthetic-legacy", 1_000, |authorization| {
            written = Some(authorization.hash.clone());
            Some(41)
        }));
        assert_eq!(written.as_deref(), Some("synthetic-legacy"));
        assert!(form.mfa_authorization.is_some(), "the login can send it meanwhile");
        assert!(!form.legacy_mfa_written(40, true), "another write");
        // not written: kept, for the next answered read, and through a
        // login that keeps 2FA
        assert!(!form.legacy_mfa_written(41, false));
        assert_eq!(form.mfa_migration, Some((41, alpha.clone())));
        // (`forgets` false: Remember 2FA on, or off only as the card said
        // while the read was refused)
        assert!(!form.legacy_mfa_done_at_login(&alpha, false));
        form.mfa_authorization = None;
        assert!(!form.migrate_legacy_mfa(&alpha, "synthetic-legacy", 1_000, |_| Some(42)));
        // a login keeping it while the write waits keeps the old value too
        assert!(!form.legacy_mfa_done_at_login(&alpha, false));
        // another account's login leaves it, whatever its 2FA choice
        assert!(
            !form.legacy_mfa_done_at_login(&key("synthetic.beta"), false),
            "another account's login"
        );
        assert!(!form.legacy_mfa_done_at_login(&key("synthetic.beta"), true));
        assert_eq!(form.mfa_migration, Some((42, alpha.clone())));
        assert!(form.legacy_mfa_done_at_login(&alpha, true), "a login that forgets 2FA");
        // a login that does not forget it, before any migration began (its
        // read refused), leaves it too
        assert!(!form.legacy_mfa_done_at_login(&alpha, false));
        // a server challenge to the old value sent: its migration stops
        form.mfa_migration = Some((43, alpha.clone()));
        form.legacy_mfa_invalidated(&key("synthetic.beta"));
        assert!(form.mfa_migration.is_some(), "another account's");
        form.legacy_mfa_invalidated(&alpha);
        assert!(form.mfa_migration.is_none());
        assert!(!form.legacy_mfa_written(43, true), "its answer no longer matters");
        form.mfa_migration = Some((42, alpha.clone()));
        // settled: the old value goes
        assert!(form.legacy_mfa_written(42, true));
        assert!(form.mfa_migration.is_none());
        // the store already keeps one: the old value goes at once, unwritten
        let mut kept = LoginForm {
            mfa_authorization: Some(crate::credentials::MfaAuthorization::renewed("synthetic-kept".into(), None, 1_000)),
            ..LoginForm::default()
        };
        assert!(kept.migrate_legacy_mfa(&alpha, "synthetic-legacy", 1_000, |_| unreachable!("not written")));
        assert_eq!(kept.mfa_authorization.as_ref().map(|a| a.hash.as_str()), Some("synthetic-kept"));
    }
}
