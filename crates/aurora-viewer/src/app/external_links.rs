// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsgridhandler.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, arminweatherwax
//     Authors: James Cook, Richard Nelson
//     originally LGPL 2.1 only
//   newview/fsgridhandler.h
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, arminweatherwax
//     Authors: James Cook
//     originally LGPL 2.1 only
//   newview/llappviewer.cpp, newview/llappviewer.h,
//   newview/llloginhandler.cpp, newview/llloginhandler.h, newview/llslurl.cpp,
//   newview/llslurl.h, newview/llstartup.cpp, newview/llstartup.h,
//   newview/llurldispatcher.cpp, newview/llurldispatcher.h,
//   newview/llviewernetwork.cpp, newview/llviewernetwork.h,
//   newview/llviewerwindow.cpp, newview/llviewerwindow.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Links from outside the viewer (`external_url.rs`): the startup SLURL,
//! the ones later launches hand over (`slurl_handoff.rs`), and the
//! `--login` / `--grid` of the command line (LLAppViewer::initConfiguration,
//! LLURLDispatcherImpl::dispatchRegion, LLLoginHandler; indra/newview/
//! llappviewer.cpp, llurldispatcher.cpp, llloginhandler.cpp, originally
//! LGPL 2.1).
//!
//! Before login a place becomes the login screen's start location (for
//! this login only, as LLStartUp::setStartSLURL: the saved choice stays);
//! once in the world it opens the place's details. A command, or a place
//! received while logging in, waits for the world. Deliberate difference:
//! the Legacy Viewer drops a command given at startup (LLStartUp::dispatchURL
//! is no longer called); Aurora runs it once in the world.

use super::*;
use crate::external_url::{Request, Throttle};
use crate::ui::context::{CtxAction, GridLinkAnswer};
use crate::world::notifications::{Data, Kind};

#[derive(Default)]
pub(super) struct ExternalLinks {
    /// Links of later launches (`slurl_handoff::listen`).
    rx: Option<crossbeam_channel::Receiver<String>>,
    /// The command line's SLURL, read at the first loop.
    startup: Option<String>,
    /// `--login`, until the login screen takes it.
    login: Option<crate::cli::Login>,
    /// Requests waiting for the world.
    waiting: Vec<Request>,
    throttle: Throttle,
    /// A place link naming another grid than the login screen's, until the
    /// resident answers the question (`grid_link_question`).
    grid_ask: Option<GridAsk>,
}

/// The next action for a login requested by the CLI or an account card.
#[derive(Debug, PartialEq)]
enum StartupLoginAction {
    Select(crate::cli::Login),
    Step(ui::login::AutoLoginStep),
}

impl ExternalLinks {
    fn cancel_startup_auto_login(&mut self, form: &mut ui::login::LoginForm) {
        self.login = None;
        form.cancel_pending_auto_login();
    }

    fn set_start_location(&mut self, form: &mut ui::login::LoginForm, location: crate::slurl::Location, handed_over: bool) {
        // Any later place handoff supersedes automatic login, even if it
        // repeats the destination. Only the URL supplied at launch is part
        // of --login.
        if handed_over {
            self.cancel_startup_auto_login(form);
        }
        form.start_slurl = Some(location);
    }

    fn answer_grid_question(&mut self, form: &mut ui::login::LoginForm, answer: GridLinkAnswer) -> Option<GridAsk> {
        let ask = self.grid_ask.take()?;
        form.grid_question_open = false;
        if matches!(answer, GridLinkAnswer::Switch | GridLinkAnswer::Add) {
            self.cancel_startup_auto_login(form);
        }
        Some(ask)
    }

    fn poll_login(&mut self, form: &mut ui::login::LoginForm, shown: &(String, String)) -> Option<StartupLoginAction> {
        form.grid_question_open = self.grid_ask.is_some();
        if form.busy {
            // Don't interrupt an in-progress login. A launch request the form
            // hasn't taken yet can still be selected when it becomes idle.
            form.auto_login = None;
            return None;
        }
        // Neither select the CLI account nor consume the form's attempt
        // before the resident answers the grid question.
        if form.grid_question_open {
            return None;
        }
        match form.auto_login_step(shown) {
            Some(step) => Some(StartupLoginAction::Step(step)),
            None if form.auto_login.is_some() => None,
            None => self.login.take().map(StartupLoginAction::Select),
        }
    }
}

/// The question a place link from outside raises before it may change the
/// login grid.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct GridAsk {
    location: crate::slurl::Location,
    /// The login address the link leads to.
    login: String,
    /// The grid manager's name for it, when the grid is a saved one.
    name: Option<String>,
}

/// What a place link from outside does to the login screen's grid.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum GridSwitch {
    /// It names no grid, or the one already chosen: only the start location
    /// changes.
    Same,
    /// Another grid: the resident is asked first, since the password goes
    /// to the grid one logs in to.
    Ask { login: String, name: Option<String> },
}

/// Where `authority` (the `host:port` of a `hop://` or
/// `x-grid-location-info://` link) would take the login screen. A saved
/// grid keeps its own login address; an unknown one is reached over
/// https only, never plain http. Deliberate difference: the Legacy Viewer
/// switches the login grid of a hypergrid link without asking
/// (LLSLURL / LLGridManager); here a link from outside never changes it on
/// its own.
pub(super) fn grid_switch(settings: &Settings, authority: Option<&str>) -> GridSwitch {
    let Some(authority) = authority.map(str::trim).filter(|a| !a.is_empty()) else {
        return GridSwitch::Same;
    };
    let same = |uri: &str| crate::grids::authority(uri).is_some_and(|a| a.eq_ignore_ascii_case(authority));
    let saved = settings
        .grids
        .iter()
        .find(|grid| same(&grid.service) || same(&grid.login) || same(&grid.gatekeeper));
    let login = saved.map_or_else(|| format!("https://{authority}/"), |grid| grid.login.clone());
    let current = settings.login_uri();
    if same(&current) || current.trim_end_matches('/').eq_ignore_ascii_case(login.trim_end_matches('/')) {
        return GridSwitch::Same;
    }
    GridSwitch::Ask {
        login,
        name: saved.map(|grid| grid.name.clone()),
    }
}

impl ExternalLinks {
    /// A `--login` the login screen has not taken yet: it chooses the
    /// account, so the screen asks the store for none before.
    pub(super) fn login_pending(&self) -> bool {
        self.login.is_some()
    }

    pub(super) fn start() -> Self {
        crate::url_scheme::repair_at_start();
        ExternalLinks {
            rx: crate::slurl_handoff::listen(),
            startup: crate::cli::get().url.clone(),
            login: crate::cli::take_login(),
            ..Default::default()
        }
    }
}

/// `--grid` / `--loginuri` on the settings (the login screen's grid).
pub(super) fn apply_grid(settings: &mut Settings) {
    match &crate::cli::get().grid {
        Some(crate::cli::Grid::SecondLife) => settings.grid = crate::settings::GridChoice::SecondLife,
        Some(crate::cli::Grid::SecondLifeBeta) => settings.grid = crate::settings::GridChoice::SecondLifeBeta,
        Some(crate::cli::Grid::LoginUri(uri)) => {
            settings.grid = crate::settings::GridChoice::Custom;
            settings.custom_login_uri = uri.clone();
        }
        Some(crate::cli::Grid::Named(name)) => {
            if let Some(grid) = settings
                .grids
                .iter()
                .find(|grid| grid.name.eq_ignore_ascii_case(name) || grid.nickname.eq_ignore_ascii_case(name))
            {
                settings.custom_login_uri = grid.login.clone();
                settings.grid = crate::settings::GridChoice::Custom;
            } else {
                eprintln!("{}", aurora_i18n::tr!("cli-unknown-grid", grid = name.clone()));
            }
        }
        None => {}
    }
}

impl App {
    /// Each loop: the startup link, the links handed over since, and the
    /// requests that waited for the world.
    pub(super) fn external_links(&mut self) {
        if let Some(url) = self.external.startup.take() {
            self.open_external_url(&url, false);
        }
        let received: Vec<String> = self.external.rx.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        for url in received {
            self.open_external_url(&url, true);
        }
        if matches!(self.screen, Screen::World) && !self.external.waiting.is_empty() {
            for request in std::mem::take(&mut self.external.waiting) {
                self.run_external(request);
            }
        }
    }

    /// A link from outside; `raise` when another launch handed it over: the
    /// window comes to the front (LLViewerWindow::handleDataCopy).
    fn open_external_url(&mut self, url: &str, raise: bool) {
        let request = crate::external_url::classify(url);
        if request == Request::Ignored {
            log::info!("startup links: not a SLURL, ignored");
            return;
        }
        if raise && let Some(g) = &self.gfx {
            g.window.set_minimized(false);
            g.window.focus_window();
        }
        match request {
            Request::Place(location) if matches!(self.screen, Screen::Login) && !self.login_form.busy => {
                match grid_switch(&self.settings, location.grid.as_deref()) {
                    GridSwitch::Same => {
                        log::info!("startup links: login start location set");
                        self.external.set_start_location(&mut self.login_form, location, raise);
                    }
                    GridSwitch::Ask { login, name } => {
                        log::info!("startup links: the link names another grid, asking before switching");
                        self.external.grid_ask = Some(GridAsk { location, login, name });
                    }
                }
            }
            request if matches!(self.screen, Screen::World) => self.run_external(request),
            request => {
                log::info!("startup links: waiting for the world");
                self.external.waiting.push(request);
            }
        }
    }

    /// LLURLDispatcher::dispatch with NAV_TYPE_EXTERNAL, once in the world.
    fn run_external(&mut self, request: Request) {
        match request {
            Request::Place(l) => {
                log::info!("startup links: place details");
                self.on_ctx_action(CtxAction::ShowPlaceInfo(l.target(), l.pos));
            }
            Request::Profile(_) | Request::App(_) => {
                if self.external.throttle.allow(Instant::now()) {
                    log::info!("startup links: command run");
                    match request {
                        Request::Profile(id) => crate::ui::profile::request_open(&self.egui_ctx, id),
                        Request::App(link) => self.run_app_link(link),
                        _ => {}
                    }
                } else {
                    log::info!("startup links: command throttled");
                    self.world
                        .notifications
                        .push(Kind::Info, aurora_i18n::tr!("external-link-throttled"), "", Data::None);
                }
            }
            Request::Blocked => {
                log::info!("startup links: command blocked");
                self.world
                    .notifications
                    .push(Kind::Info, aurora_i18n::tr!("external-link-blocked"), "", Data::None);
            }
            Request::Ignored => {}
        }
    }

    /// The login screen's question when a place link from outside names
    /// another grid: the grid and the start location change only on
    /// "Switch grid". Changing the grid empties the typed password, and a
    /// remembered one belongs to its own grid (`sync_remembered_password`).
    pub(super) fn grid_link_question(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(ask) = &self.external.grid_ask else {
            return;
        };
        if self.login_form.busy {
            // a login started meanwhile: the link no longer applies
            self.external.grid_ask = None;
            self.login_form.grid_question_open = false;
            return;
        }
        let Some(answer) = ui::context::grid_link_confirm(ctx, p, &ask.login, ask.name.as_deref()) else {
            return;
        };
        let Some(ask) = self.external.answer_grid_question(&mut self.login_form, answer) else {
            return;
        };
        if answer == GridLinkAnswer::Add {
            // the grid manager, its address typed: Retrieve reads its
            // get_grid_info, over plain http when no scheme is given
            log::info!("startup links: unknown grid opened in the grid manager");
            let address = crate::grids::authority(&ask.login).unwrap_or_default();
            self.grids_ui.open_new(&address);
            return;
        }
        if answer == GridLinkAnswer::Switch {
            log::info!("startup links: grid switched at the resident's request");
            self.settings.custom_login_uri = ask.login;
            self.settings.grid = crate::settings::GridChoice::Custom;
            self.login_form.start_slurl = Some(ask.location);
        } else {
            log::info!("startup links: grid switch declined");
        }
    }

    /// `--login <first> <last>`: selects the account and logs in as soon as
    /// the login screen allows it, on the `--grid` (AutoLogin). The Legacy
    /// Viewer takes the password from the command line too, where the process
    /// list, the shell history and launcher logs show it: Aurora uses only
    /// the password remembered for this account on this grid, once the
    /// store has given it (its read is off the frame: a locked store waits
    /// on its unlock dialog). Without one, the screen stays on the account,
    /// waiting for the password to be typed.
    pub(super) fn command_line_login(&mut self) {
        let shown = (self.settings.login_uri(), self.settings.username.trim().to_lowercase());
        // Select the CLI account before the first interactive frame, even
        // during an update, unless a grid question is open. From then on
        // the form owns the attempt and can cancel it normally.
        let login = match self.external.poll_login(&mut self.login_form, &shown) {
            Some(StartupLoginAction::Select(login)) => login,
            Some(StartupLoginAction::Step(step)) => return self.command_line_login_step(step),
            None => return,
        };
        log::info!("command line login");
        // a single user name is "Name Resident" on the command line
        self.settings.username = if login.last.eq_ignore_ascii_case("resident") {
            login.first
        } else {
            format!("{} {}", login.first, login.last)
        };
        apply_grid(&mut self.settings);
        self.login_form.editing = false;
        self.login_form.password.clear();
        let key = (self.settings.login_uri(), self.settings.username.trim().to_lowercase());
        // an account without a card waits in the Add form, which logs in
        // the identity it shows: the cards would select a saved one in its
        // place, and the editor of a card finds none to connect
        if !self.login_form.accounts.iter().any(|account| account.key() == key) {
            self.login_form.editing = true;
            self.login_form.adding = true;
        }
        // set before the store is asked, so that the cards' first selection
        // (`ui::login::first_selection`) keeps this account
        self.login_form.auto_login = Some(key.clone());
        self.login_form.auto_login_refused = false;
        self.sync_remembered_password();
        match self.login_form.auto_login_step(&key) {
            Some(step) => self.command_line_login_step(step),
            None => log::info!("command line login: waiting for the credential store"),
        }
    }

    /// The store answered the reads of the account `--login` or a card
    /// asked to log in: the login starts with the password found, or the
    /// form opens on the account.
    fn command_line_login_step(&mut self, step: ui::login::AutoLoginStep) {
        match step {
            ui::login::AutoLoginStep::Start => self.start_command_line_login(),
            ui::login::AutoLoginStep::TypePassword => {
                log::info!("login asked for: no remembered password, waiting for it to be typed");
                self.login_form.editing = true;
            }
            ui::login::AutoLoginStep::Refused => {
                log::info!("login asked for: the credential store refused the password, waiting for Try again or a typed password");
                self.login_form.editing = true;
            }
        }
    }

    /// The `--login` account's password was found: the login starts,
    /// unless something blocks it since (an update, a test build).
    fn start_command_line_login(&mut self) {
        if let Some(reason) = self.login_form.block_reason {
            log::warn!("command line login: not possible ({reason})");
            return;
        }
        self.start_login();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings_on(grid: crate::settings::GridChoice, custom: &str, saved: &[&str]) -> Settings {
        Settings {
            grid,
            custom_login_uri: custom.to_owned(),
            grids: saved
                .iter()
                .map(|address| crate::grids::Grid::manual(address).expect("valid test grid"))
                .collect(),
            ..Default::default()
        }
    }

    fn grid_question() -> GridAsk {
        GridAsk {
            location: crate::slurl::Location {
                region: "Test region".into(),
                pos: glam::Vec3::ZERO,
                grid: Some("grid.example:8002".into()),
            },
            login: "https://grid.example:8002/".into(),
            name: None,
        }
    }

    #[test]
    fn a_startup_grid_question_holds_the_cli_request_until_answered() {
        for answer in [GridLinkAnswer::Cancel, GridLinkAnswer::Switch, GridLinkAnswer::Add] {
            let login = crate::cli::Login {
                first: "synthetic".into(),
                last: "resident".into(),
            };
            let mut external = ExternalLinks {
                login: Some(login.clone()),
                grid_ask: Some(grid_question()),
                ..Default::default()
            };
            let shown = ("https://login.example/".into(), "synthetic".into());
            let mut form = ui::login::LoginForm {
                block_reason: Some("startup update"),
                ..Default::default()
            };
            assert_eq!(external.poll_login(&mut form, &shown), None);
            form.block_reason = None;
            assert_eq!(external.poll_login(&mut form, &shown), None);
            assert!(external.login.is_some());
            assert!(external.answer_grid_question(&mut form, answer).is_some());
            let expected = (answer == GridLinkAnswer::Cancel).then_some(StartupLoginAction::Select(login));
            assert_eq!(external.poll_login(&mut form, &shown), expected);
            assert_eq!(external.poll_login(&mut form, &shown), None);
        }
    }

    #[test]
    fn an_external_grid_question_holds_the_selected_account_until_answered() {
        for answer in [GridLinkAnswer::Cancel, GridLinkAnswer::Switch, GridLinkAnswer::Add] {
            let mut external = ExternalLinks {
                grid_ask: Some(grid_question()),
                ..Default::default()
            };
            let shown = ("https://login.example/".into(), "synthetic".into());
            let mut form = ui::login::LoginForm {
                auto_login: Some(shown.clone()),
                stored: Some("synthetic".into()),
                block_reason: Some("startup update"),
                ..Default::default()
            };
            assert_eq!(external.poll_login(&mut form, &shown), None);
            form.block_reason = None;
            assert_eq!(external.poll_login(&mut form, &shown), None);
            assert_eq!(form.auto_login.as_ref(), Some(&shown));
            assert!(external.answer_grid_question(&mut form, answer).is_some());
            let expected = (answer == GridLinkAnswer::Cancel).then_some(StartupLoginAction::Step(ui::login::AutoLoginStep::Start));
            assert_eq!(external.poll_login(&mut form, &shown), expected);
            assert_eq!(external.poll_login(&mut form, &shown), None);
            assert!(form.auto_login.is_none());
        }
    }

    #[test]
    fn a_later_place_handoff_cancels_a_queued_card_click() {
        let mut external = ExternalLinks {
            login: Some(crate::cli::Login {
                first: "synthetic".into(),
                last: "resident".into(),
            }),
            ..Default::default()
        };
        let shown = ("https://login.example/".into(), "synthetic".into());
        let mut form = ui::login::LoginForm {
            pending_connect: Some(0),
            pending_since: Some(1.0),
            auto_login: Some(shown.clone()),
            auto_login_refused: true,
            ..Default::default()
        };
        let location = grid_question().location;
        external.set_start_location(&mut form, location.clone(), false);
        assert!(external.login.is_some(), "the URL supplied at launch belongs to the login");
        assert_eq!(form.pending_connect, Some(0));
        assert_eq!(form.auto_login.as_ref(), Some(&shown));
        external.set_start_location(&mut form, location.clone(), true);
        assert_eq!(form.start_slurl.as_ref(), Some(&location));
        assert!(external.login.is_none(), "even a repeated destination supersedes the login");
        assert!(form.pending_connect.is_none());
        assert!(form.pending_since.is_none());
        assert!(form.auto_login.is_none());
        assert!(!form.auto_login_refused);
        form.stored = Some("synthetic".into());
        assert_eq!(external.poll_login(&mut form, &shown), None);
    }

    #[test]
    fn a_grid_question_holds_a_queued_card_click_and_only_declining_keeps_it() {
        for answer in [GridLinkAnswer::Cancel, GridLinkAnswer::Switch, GridLinkAnswer::Add] {
            let mut external = ExternalLinks {
                grid_ask: Some(grid_question()),
                ..Default::default()
            };
            let shown = ("https://login.example/".into(), "synthetic".into());
            let mut form = ui::login::LoginForm {
                pending_connect: Some(0),
                pending_since: Some(1.0),
                ..Default::default()
            };
            assert_eq!(external.poll_login(&mut form, &shown), None);
            assert!(form.grid_question_open);
            assert_eq!(form.pending_connect, Some(0));
            assert_eq!(form.pending_since, Some(1.0));
            assert!(external.answer_grid_question(&mut form, answer).is_some());
            assert!(!form.grid_question_open);
            assert_eq!(form.pending_connect, (answer == GridLinkAnswer::Cancel).then_some(0));
            assert_eq!(form.pending_since, (answer == GridLinkAnswer::Cancel).then_some(1.0));
        }
    }

    #[test]
    fn a_cli_request_without_a_grid_question_is_selected_during_an_update() {
        let login = crate::cli::Login {
            first: "synthetic".into(),
            last: "resident".into(),
        };
        let mut external = ExternalLinks {
            login: Some(login.clone()),
            ..Default::default()
        };
        let shown = ("https://login.example/".into(), "synthetic".into());
        let mut form = ui::login::LoginForm {
            block_reason: Some("startup update"),
            ..Default::default()
        };
        assert_eq!(external.poll_login(&mut form, &shown), Some(StartupLoginAction::Select(login)));
        // Selecting the CLI account transfers the attempt to the form.
        form.auto_login = Some(shown.clone());
        form.stored = Some("synthetic".into());
        assert_eq!(external.poll_login(&mut form, &shown), None);
        assert!(form.auto_login.is_some());
        form.block_reason = None;
        assert_eq!(
            external.poll_login(&mut form, &shown),
            Some(StartupLoginAction::Step(ui::login::AutoLoginStep::Start))
        );
        assert_eq!(external.poll_login(&mut form, &shown), None);
    }

    #[test]
    fn a_link_without_a_grid_changes_only_the_start_location() {
        let settings = settings_on(crate::settings::GridChoice::SecondLife, "", &[]);
        assert_eq!(grid_switch(&settings, None), GridSwitch::Same);
        assert_eq!(grid_switch(&settings, Some("  ")), GridSwitch::Same);
    }

    #[test]
    fn an_unknown_grid_is_asked_for_and_reached_over_https_only() {
        let settings = settings_on(crate::settings::GridChoice::SecondLife, "", &[]);
        assert_eq!(
            grid_switch(&settings, Some("grid.example:8002")),
            GridSwitch::Ask {
                login: "https://grid.example:8002/".into(),
                name: None
            }
        );
    }

    #[test]
    fn a_saved_grid_keeps_its_login_address_and_is_still_asked_for() {
        let settings = settings_on(crate::settings::GridChoice::SecondLife, "", &["http://grid.example:8002"]);
        let GridSwitch::Ask { login, name } = grid_switch(&settings, Some("GRID.example:8002")) else {
            panic!("switching from Second Life to a saved grid must ask");
        };
        assert_eq!(login, settings.grids[0].login);
        assert_eq!(name.as_deref(), Some(settings.grids[0].name.as_str()));
    }

    #[test]
    fn the_grid_already_chosen_is_not_asked_for_again() {
        let settings = settings_on(
            crate::settings::GridChoice::Custom,
            "http://grid.example:8002/",
            &["http://grid.example:8002"],
        );
        assert_eq!(grid_switch(&settings, Some("grid.example:8002")), GridSwitch::Same);
        // the same grid typed by hand, not saved
        let settings = settings_on(crate::settings::GridChoice::Custom, "https://other.example/", &[]);
        assert_eq!(grid_switch(&settings, Some("other.example")), GridSwitch::Same);
    }
}
