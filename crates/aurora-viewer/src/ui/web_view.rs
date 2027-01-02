// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Second Life viewer] newview/llfloaterwebcontent.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] llui/llfloater.cpp, llui/llfloater.h,
//   llplugin/llpluginclassmedia.cpp, llplugin/llpluginclassmedia.h,
//   newview/llmediactrl.cpp, newview/llmediactrl.h,
//   newview/llurldispatcher.cpp, newview/llurldispatcher.h,
//   llui/llview.cpp, llui/llview.h, newview/llviewermedia.cpp,
//   newview/llviewermedia.h, newview/llviewermediaobserver.h,
//   newview/llviewerwindow.cpp, newview/llviewerwindow.h,
//   newview/llweb.cpp, newview/llweb.h, media_plugins/cef/media_plugin_cef.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llfloatermarketplace.cpp
//     Copyright (C) 2011, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/fsfloatersearch.cpp, newview/fsfloatersearch.h
//     Copyright (C) 2012, Cinder Roxley
//     originally LGPL 2.1 only
//   [Firestorm] newview/skins/default/xui/en/menu_media_ctrl.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! A web page inside a window, like LLMediaCtrl: a CEF plugin of its own
//! (`aurora-media`), its pixels in an egui texture, mouse, wheel and (once
//! clicked) keyboard sent to the page. Used by the "Feed" tab of the
//! profiles (LLPanelProfileWeb) and by the web tab of the search window
//! (FSPanelSearchWeb), which also follows the page's address and goes back
//! and forward in its history. The search tab's browser is a private one
//! (`WebView::private`): its cache, history and log go to a profile of its
//! own that is deleted with the browser (`media/private_profile.rs`).
//! A trusted browser (`WebView::trust`, LLMediaCtrl's `trusted_content`,
//! the Avatar Welcome Pack's) may also wear folders: the folder commands its
//! own page sends are handed to its window (`folder_commands`).
//! The sign-up window's browser (`WebView::accept_join_commands`) hands its
//! window the sign-up page's commands instead (`join_requests`).
//! A right click on the page opens its menu (`PageMenu`).

use crate::media::Failure;
use crate::media::pack::PackState;
use crate::media::private_profile::PrivateProfile;
use aurora_media::{BrowserSettings, Cookie, EditCommand, MediaEvent, MediaPlugin, Modifiers, MouseEvent, PluginPaths};
use egui::{Color32, Vec2};
use std::path::PathBuf;
use std::time::Instant;

const PLUGINS_STATUS: &str = "media_plugins_pack_state";

/// State of Aurora's media plugins pack, published once per frame by the app
/// for the pages opened before the pack is installed.
pub fn set_plugins_status(ctx: &egui::Context, state: PackState) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(PLUGINS_STATUS), state));
}

const PLUGINS_DOWNLOAD: &str = "media_plugins_pack_download";

/// What a place without plugins shows instead of the web or the media.
enum Waiting {
    /// The pack is on its way, or its download failed.
    Text(String),
    /// Not downloaded (never asked, or "Not now"): a Download button.
    Offer,
}

/// `None` when no pack is coming nor can be downloaded.
fn waiting_for_plugins(ctx: &egui::Context) -> Option<Waiting> {
    let text = match ctx.data(|d| d.get_temp::<PackState>(egui::Id::unique(PLUGINS_STATUS)))? {
        PackState::Idle => return Some(Waiting::Offer),
        PackState::Downloading(p) if p.preparing => aurora_i18n::tr!("media-plugins-installing").to_owned(),
        PackState::Downloading(p) => aurora_i18n::tr!(
            "media-plugins-page-waiting",
            percent = (p.received * 100 / p.total.max(1)).to_string()
        ),
        PackState::Failed(aurora_updater::Failure::Unsupported) | PackState::Ready => return None,
        PackState::Failed(_) => aurora_i18n::tr!("media-plugins-page-failed").to_owned(),
    };
    Some(Waiting::Text(text))
}

/// A Download button was pressed this frame (taken by the app, which
/// records the answer and starts the download).
pub fn take_plugins_download(ctx: &egui::Context) -> bool {
    ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::unique(PLUGINS_DOWNLOAD)))
        .unwrap_or(false)
}

/// The pack's size in whole megabytes, as the consent card says it.
pub fn pack_megabytes() -> String {
    aurora_i18n::integer(aurora_updater::media_pack::PACK.size.div_ceil(1024 * 1024) as i64)
}

/// "Web pages and media need …" and its Download button, where the web or a
/// media would show without plugins.
fn plugins_offer(ui: &mut egui::Ui, pal: &crate::theme::Palette) {
    ui.add(
        egui::Label::new(
            egui::RichText::new(aurora_i18n::tr!("media-plugins-page-offer", size = pack_megabytes()))
                .size(12.0)
                .color(pal.muted),
        )
        .wrap(),
    );
    let download = super::widgets::action_button(
        ui,
        pal,
        "download-filled",
        aurora_i18n::tr!("media-plugins-download"),
        super::widgets::ActionKind::Flat,
        Vec2::new(0.0, 26.0),
    );
    if download.clicked() {
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique(PLUGINS_DOWNLOAD), true));
    }
}

/// The line of the media controls (`ui/media.rs`) when no plugins are
/// found: where the pack stands, or its Download button.
pub fn plugins_notice(ui: &mut egui::Ui, pal: &crate::theme::Palette) {
    match waiting_for_plugins(ui.ctx()) {
        Some(Waiting::Offer) => {
            ui.horizontal(|ui| plugins_offer(ui, pal));
        }
        Some(Waiting::Text(text)) => {
            ui.label(egui::RichText::new(text).size(11.0).color(pal.muted));
        }
        None => {}
    }
}

fn unavailable(why: String) -> Failure {
    aurora_i18n::tr!("ui-web-view-web-page-unavailable", e = why).into()
}

/// Where a page without a browser would show: why, the guide that helps if
/// there is one, and the button that opens its address in the resident's own
/// browser.
fn failed_page(ui: &mut egui::Ui, pal: &crate::theme::Palette, rect: egui::Rect, failure: &Failure, url: &str) {
    let room = rect.shrink(16.0);
    let width = room.width().min(360.0);
    let block = egui::Rect::from_center_size(
        room.center(),
        Vec2::new(width, room.height().min(if failure.guide.is_some() { 128.0 } else { 96.0 })),
    );
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(block)
            .layout(egui::Layout::top_down(egui::Align::Center)),
        |ui| {
            ui.add(egui::Label::new(egui::RichText::new(&failure.why).size(12.0).color(pal.muted)).wrap());
            if let Some(guide) = failure.guide {
                guide_button(ui, pal, guide);
            }
            if crate::media::opens_outside(url) {
                open_outside_button(ui, pal, url);
            }
        },
    );
}

/// "How to turn them on", for web pages the system keeps off. The guide opens
/// in the resident's own browser: Aurora's shows nothing then.
pub fn guide_button(ui: &mut egui::Ui, pal: &crate::theme::Palette, guide: &'static str) {
    let open = super::widgets::action_button(
        ui,
        pal,
        "help-circle-filled",
        aurora_i18n::tr!("media-page-guide"),
        super::widgets::ActionKind::Flat,
        Vec2::new(0.0, 26.0),
    );
    if open.clicked() {
        super::context::request(ui.ctx(), super::context::CtxAction::OpenUrlExternal(guide.to_owned()));
    }
}

/// "Open in your own browser", for a page Aurora does not show.
pub fn open_outside_button(ui: &mut egui::Ui, pal: &crate::theme::Palette, url: &str) {
    let open = super::widgets::action_button(
        ui,
        pal,
        "external-link-filled",
        aurora_i18n::tr!("media-page-open-outside"),
        super::widgets::ActionKind::Flat,
        Vec2::new(0.0, 26.0),
    );
    if open.clicked() {
        super::context::request(ui.ctx(), super::context::CtxAction::OpenUrlExternal(url.to_owned()));
    }
}

#[derive(Default)]
pub struct WebView {
    // dropped first: the browser stops before its profile is removed
    plugin: Option<MediaPlugin>,
    /// Where this browser's private profiles are made; None for a browser
    /// on the shared cache.
    private_root: Option<PathBuf>,
    /// The profile of the running private browser.
    profile: Option<PrivateProfile>,
    texture: Option<egui::TextureHandle>,
    /// Page to show (loaded once the plugin runs).
    url: String,
    nav_pending: bool,
    size: (i32, i32),
    failed: Option<Failure>,
    /// The page has the keyboard (clicked; a click elsewhere releases it).
    pub focused: bool,
    /// The window of the viewer that had the system's focus at the last
    /// frame (`outside::focused_window`).
    focus_seen: Option<egui::ViewportId>,
    /// A press on the page holds the pointer until its release: the page
    /// gets the moves and the release wherever the pointer goes
    /// (`read_web_pointer`).
    captured: bool,
    /// The last pointer position sent to the page: where a release the
    /// viewer never saw (focus lost mid-drag) is sent.
    last_pos: Option<egui::Pos2>,
    /// This view among the window's pages, for the one capture they share
    /// (`CaptureOwner`); given at its first `show`.
    token: u64,
    /// The page's right-click menu while it is open.
    menu: Option<PageMenu>,
    /// The menus opened so far: each opening has an id of its own, so that
    /// a right click elsewhere on the page while one is open opens the new
    /// one instead of closing both (as `ui/text_menu.rs` does).
    menus_opened: u64,
    nav_started: Option<Instant>,
    /// The browser committed a page since it started: `location` names that
    /// page until the next one is committed (`asked_location`).
    committed: bool,
    /// "Load time: N seconds" (LLPanelProfileWeb::handleMediaEvent).
    pub load_secs: Option<f32>,
    cursor: String,
    scratch: Vec<Color32>,
    /// The sign-in cookie was handed to the running browser.
    cookie_set: bool,
    /// Address of the page shown, as the browser reports it (it follows the
    /// links clicked in the page).
    pub location: String,
    /// A page is loading (between NavigateBegin and NavigateComplete).
    pub loading: bool,
    /// The page's title (LLViewerMediaObserver MEDIA_EVENT_NAME_CHANGED).
    pub title: String,
    /// The browser's status line (MEDIA_EVENT_STATUS_TEXT_CHANGED: the link
    /// under the pointer).
    pub status: String,
    /// Load progress, 0 to 100 (MEDIA_EVENT_PROGRESS_UPDATED).
    pub progress: i32,
    /// The origin (scheme, host, port) of the trusted page, if any.
    trusted: Option<String>,
    /// The origin of the top document the browser has committed
    /// (NavigateComplete or LocationChanged), cleared while a navigation to
    /// another origin is under way: a command is trusted by the page that
    /// sends it, not by the address that was asked. A frame inside that
    /// document is not told apart from it.
    document: Option<String>,
    /// The folder commands the trusted page sent, for its window to take.
    pub folder_commands: Vec<crate::slapp::FolderCommand>,
    /// The sign-up commands are handed to the window (`join_requests`).
    accepts_join: bool,
    /// The sign-up commands the page sent, for its window to take.
    pub join_requests: Vec<JoinRequest>,
    /// The last press, key or Edit command of the menu the resident gave this
    /// page, while it may still open one new window (`take_gesture`).
    gesture: Option<Instant>,
    /// The keys whose press the page got and not yet the release, which it
    /// gets even once a dialog has the keyboard (`key_target`).
    held_keys: Vec<winit::keyboard::KeyCode>,
    /// Search's private browser: the session id is taken out of the
    /// addresses its new windows hand over (`redact_session`), as out of
    /// what its address field shows.
    redact_session: Option<Option<uuid::Uuid>>,
}

/// A sign-up command (`secondlife:///app/floaterjoin/…`) a page sent: the
/// window decides, from whether it was clicked and which document sent it
/// (`ui/signup.rs`).
#[derive(Debug)]
pub struct JoinRequest {
    pub command: crate::slapp::JoinCommand,
    /// Sent by a click (NAV_TYPE_CLICKED), not by the page's script alone.
    pub clicked: bool,
    /// The origin of the top document when it was sent (`origin`), None
    /// while a navigation to another origin is under way.
    pub document: Option<String>,
}

impl WebView {
    /// The system id of this page's browser process, while one runs.
    pub fn process_id(&self) -> Option<u32> {
        self.plugin.as_ref().and_then(|p| p.pid())
    }

    /// A browser that leaves nothing behind: each time it starts it gets a
    /// new profile under `root`, deleted when it stops.
    pub fn private(root: PathBuf) -> WebView {
        WebView {
            private_root: Some(root),
            ..Default::default()
        }
    }

    /// LLMediaCtrl `trusted_content`: the pages of `page`'s site may send
    /// the folder commands an untrusted page cannot (UNTRUSTED_BLOCK), clicked
    /// or not (LLViewerMediaImpl::handleMediaEvent dispatches them with the
    /// browser's trust and any nav type). Their other links follow the
    /// usual rules.
    pub fn trust(&mut self, page: &str) {
        let trusted = origin(page);
        if trusted != self.trusted {
            // commands of the previous trust must not outlive it
            self.folder_commands.clear();
            self.trusted = trusted;
        }
    }

    /// The sign-up window's browser: the page's `floaterjoin` commands,
    /// clicked or not, go to `join_requests` instead of the link rules
    /// (LLFloaterJoinHandler is UNTRUSTED_THROTTLE: the window throttles
    /// those that were not clicked).
    pub fn accept_join_commands(&mut self) {
        self.accepts_join = true;
    }

    /// Search's private browser (`ui/search.rs`): a link its page opens in a
    /// new window leaves it without the session id (`sid=` or the id itself,
    /// `world::search::without_session`), like its "Open in browser" button
    /// and its address field. Given every frame, with the session of the
    /// moment.
    pub fn redact_session(&mut self, session: Option<uuid::Uuid>) {
        self.redact_session = Some(session);
    }

    pub fn navigate(&mut self, url: &str) {
        if self.url != url {
            self.navigate_again(url);
        }
    }

    /// Stop the browser (window closed).
    pub fn close(&mut self) {
        self.plugin = None;
        self.failed = None;
        // after the browser: the profile is removed once it lets go
        self.profile = None;
        self.texture = None;
        self.focused = false;
        self.captured = false;
        self.last_pos = None;
        self.menu = None;
        self.cookie_set = false;
        self.document = None;
        self.committed = false;
        self.folder_commands.clear();
        self.join_requests.clear();
        self.gesture = None;
        self.held_keys.clear();
    }

    pub fn plugin_mut(&mut self) -> Option<&mut MediaPlugin> {
        self.plugin.as_mut()
    }

    /// Whether a page arrived: the lock is that of a page on screen.
    pub fn has_page(&self) -> bool {
        self.committed
    }

    /// The browser a key is sent to, by the app's key handler, when this
    /// page has the keyboard (the windows' `focused_web`); the handler then
    /// says what the page got (`key_sent`). `taken`: a field, a dialog or a
    /// menu of the interface reads the keyboard (`keyboard_taken`), so the
    /// key is not the page's and nothing is sent, except the release of a
    /// key whose press the page got: a dialog that opens while the key is
    /// down (Enter on a link that opens a window) must not leave it held in
    /// the page (`key_reaches_page`).
    pub fn key_target(&mut self, taken: bool, code: winit::keyboard::KeyCode, pressed: bool) -> Option<&mut MediaPlugin> {
        if !key_reaches_page(&self.held_keys, taken, code, pressed) {
            return None;
        }
        self.plugin.as_mut()
    }

    /// What the page got of a key given by `key_target`: `sent`, the press
    /// reached the browser (a key, or an Edit command: not a Cut or a Copy
    /// the page never gets, `media::keys::edit`). A new press sent (Enter on
    /// a link) is the resident's activation, like a click (`take_gesture`);
    /// a key meant for another control never is, even while `focused` is
    /// still set, nor a repeat or a release.
    pub fn key_sent(&mut self, code: winit::keyboard::KeyCode, pressed: bool, repeat: bool, sent: bool) {
        if !pressed {
            self.held_keys.retain(|&k| k != code);
        } else if sent && !repeat {
            self.gesture = Some(Instant::now());
            if !self.held_keys.contains(&code) {
                self.held_keys.push(code);
            }
        }
    }

    /// The browser runs (a page was asked and the plugin started).
    pub fn running(&self) -> bool {
        self.plugin.is_some()
    }

    /// LLMediaCtrl::navigateBack / navigateForward / reload.
    pub fn back(&mut self) {
        if let Some(p) = self.plugin.as_mut() {
            p.browse_back();
        }
    }

    pub fn forward(&mut self) {
        if let Some(p) = self.plugin.as_mut() {
            p.browse_forward();
        }
    }

    /// LLMediaCtrl::navigateStop.
    pub fn stop(&mut self) {
        if let Some(p) = self.plugin.as_mut() {
            p.browse_stop();
        }
    }

    pub fn reload(&mut self) {
        if let Some(p) = self.plugin.as_mut() {
            p.browse_reload(false);
        }
    }

    /// Load `url` even when it is the page asked last ("home" after links
    /// were followed inside the page).
    pub fn navigate_again(&mut self, url: &str) {
        self.url = url.to_owned();
        self.nav_pending = true;
        // a page asked after one that failed gets a browser of its own
        self.failed = None;
    }

    /// The viewer's media volume, for the page: LLViewerMedia::setVolume gives
    /// it to every media source, the pages of the interface included, with no
    /// fade with distance for these (LLViewerMediaImpl::updateVolume, the same
    /// in the three reference viewers). The browser starts muted
    /// (MediaPluginCEF::mCurVolume), and its page plays on in a rolled-up
    /// window or behind another tab: the app calls this every frame, for the
    /// pages that are not drawn too (`App::sync_web_volume`). It is sent only
    /// when it changes.
    pub fn set_volume(&mut self, volume: f32) {
        if let Some(plugin) = &mut self.plugin {
            plugin.set_volume_immediate(volume);
        }
    }

    /// Draw the page in `size` points (starting the browser if needed).
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        pal: &crate::theme::Palette,
        paths: Option<&PluginPaths>,
        browser: &BrowserSettings,
        cookie: Option<&Cookie>,
        size: Vec2,
    ) -> egui::Response {
        let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
        let ppp = ui.ctx().pixels_per_point();
        let px = ((size.x * ppp).round().max(16.0) as i32, (size.y * ppp).round().max(16.0) as i32);
        ui.painter().rect_filled(rect, 0.0, pal.field);
        if self.plugin.is_none()
            && self.failed.is_none()
            && paths.is_none()
            && let Some(waiting) = waiting_for_plugins(ui.ctx())
        {
            // the page starts by itself once the pack is installed
            match waiting {
                Waiting::Text(text) => {
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        text,
                        egui::FontId::proportional(12.0),
                        pal.muted,
                    );
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
                }
                Waiting::Offer => {
                    // the text and its button, in the middle of the page
                    let room = rect.shrink(16.0);
                    let width = room.width().min(360.0);
                    let block = egui::Rect::from_center_size(room.center(), Vec2::new(width, room.height().min(72.0)));
                    ui.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(block)
                            .layout(egui::Layout::top_down(egui::Align::Center)),
                        |ui| plugins_offer(ui, pal),
                    );
                }
            }
            return resp;
        }
        if self.plugin.is_none() && self.failed.is_none() && !self.url.is_empty() {
            // a private browser never falls back on the shared cache
            let private = match &self.private_root {
                Some(root) => match PrivateProfile::create(root) {
                    Ok(profile) => {
                        let settings = profile.settings(browser);
                        self.profile = Some(profile);
                        Ok(Some(settings))
                    }
                    Err(e) => Err(e),
                },
                None => Ok(None),
            };
            let launched = match (&private, paths) {
                (Err(e), _) => Some(Err(std::io::Error::new(e.kind(), e.to_string()))),
                (Ok(settings), Some(paths)) => Some(MediaPlugin::launch(
                    paths,
                    aurora_media::MediaHost::Browser,
                    px.0,
                    px.1,
                    settings.as_ref().unwrap_or(browser),
                    "",
                )),
                (Ok(_), None) => None,
            };
            match launched {
                Some(launched) => match launched {
                    Ok(mut p) => {
                        // LLViewerMedia::injectOpenIDCookie before the first page
                        // (Firestorm, llviewermedia.cpp): set the OpenID cookie on a
                        // new browser so the SSO redirect can complete.
                        // LLFloaterMarketplace::postBuild
                        // (newview/llfloatermarketplace.cpp) navigates then hands the
                        // cookie over.
                        if let Some(c) = cookie {
                            p.set_cookie(c);
                            self.cookie_set = true;
                        }
                        self.plugin = Some(p);
                        self.size = px;
                        self.nav_pending = true;
                    }
                    Err(e) => {
                        log::warn!("web view: cannot start the browser: {e}");
                        self.failed = Some(match crate::media::page_stop(&e) {
                            Some(stop) => stop.into(),
                            None => unavailable(e.to_string()),
                        });
                    }
                },
                None => {
                    self.failed = Some(unavailable(
                        aurora_i18n::tr!("extra-browser-unavailable-slplugin-cef-plugins").into(),
                    ))
                }
            }
            // no browser, no profile to keep
            if self.plugin.is_none() {
                self.profile = None;
                self.loading = false;
            }
        }
        let Some(p) = self.plugin.as_mut() else {
            if let Some(failure) = &self.failed {
                // the page shown last, or the one that could not even start
                let asked = if self.nav_pending || self.location.is_empty() {
                    &self.url
                } else {
                    &self.location
                };
                failed_page(ui, pal, rect, failure, &handed_over(asked, self.redact_session));
                return resp;
            }
            let text = aurora_i18n::tr!("common-loading-2").to_owned();
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                text,
                egui::FontId::proportional(12.0),
                pal.muted,
            );
            return resp;
        };
        if self.size != px {
            p.set_size(px.0, px.1);
            self.size = px;
        }
        // A cookie that arrived after the browser started (the OpenID
        // sign-in takes a moment): install it and navigate again so the SSO
        // redirect can run. Firestorm's getOpenIDCookieCoro only sets the
        // cookie and loads nothing (llviewermedia.cpp); this fresh navigation
        // is Aurora's own recovery so a page that already loaded signed out
        // can re-enter the SSO flow.
        let late_cookie = !self.cookie_set && cookie.is_some();
        if let Some(c) = cookie.filter(|_| late_cookie) {
            p.set_cookie(c);
            self.cookie_set = true;
            if !self.nav_pending && !self.url.is_empty() {
                // Re-navigate so the SSO redirect runs. Keep self.url unchanged:
                // navigate() compares against it to decide whether to load the
                // requested page. Use the in-flight destination while a
                // navigation is loading (location stays on the previously
                // committed page until the new one commits).
                let target = late_cookie_target(&self.url, &self.location, self.nav_started.is_some());
                p.load_uri(&target);
                self.nav_started = Some(Instant::now());
                self.load_secs = None;
                asked_location(self.committed, &mut self.location, &target);
                self.loading = true;
                self.document = None;
            }
        }
        if std::mem::take(&mut self.nav_pending) {
            p.load_uri(&self.url);
            self.nav_started = Some(Instant::now());
            self.load_secs = None;
            asked_location(self.committed, &mut self.location, &self.url);
            self.loading = true;
            // the old document is going away: nothing is trusted until the new one commits
            self.document = None;
        }
        p.idle();
        for ev in p.take_events() {
            if self.accepts_join
                && let MediaEvent::ClickLinkNoFollow { url, nav_type } = &ev
                && let Some(command) = crate::slapp::join_command(url)
            {
                self.join_requests.push(JoinRequest {
                    command,
                    clicked: nav_type == "clicked",
                    document: self.document.clone(),
                });
                continue;
            }
            if let Some(command) = trusted_folder_command(&ev, self.trusted.as_deref(), self.document.as_deref()) {
                self.folder_commands.push(command);
                continue;
            }
            if let Some(url) = ev.clicked_url() {
                super::context::request(
                    ui.ctx(),
                    page_action(url, if self.document.is_some() { &self.location } else { "" }),
                );
                continue;
            }
            if let MediaEvent::ClickLinkHref { url, target } = &ev {
                // only in the world, where the warnings and the windows it
                // opens are drawn (`set_new_windows_open`), and only once
                // per press on this page: the plugin drops CEF's user
                // gesture, so a page's script could open them unasked
                let open = new_windows_open(ui.ctx()) && take_gesture(&mut self.gesture, Instant::now());
                match new_window_action(url, target, self.redact_session) {
                    Some(action) if open => super::context::request(ui.ctx(), action),
                    Some(_) => log::info!("web view: a new window the resident did not ask for is not opened"),
                    None => {}
                }
                continue;
            }
            match ev {
                MediaEvent::NavigateComplete { uri, .. } => {
                    // the first page of a new browser may complete twice
                    if let Some(t) = self.nav_started.take() {
                        self.load_secs = Some(t.elapsed().as_secs_f32());
                    }
                    if !uri.is_empty() {
                        commit_document(&mut self.document, &mut self.gesture, &uri);
                        self.location = without_user_name(uri);
                        self.committed = true;
                    }
                    self.loading = false;
                }
                MediaEvent::NavigateBegin(uri) => {
                    begin_document(&mut self.document, &mut self.gesture, &mut self.menu, &mut self.location, uri);
                    self.loading = true;
                }
                MediaEvent::LocationChanged(uri) if !uri.is_empty() => {
                    // reported when the navigation commits
                    commit_document(&mut self.document, &mut self.gesture, &uri);
                    self.location = without_user_name(uri);
                    self.committed = true;
                }
                MediaEvent::CursorChanged(c) => self.cursor = c,
                MediaEvent::NameChanged(name) => self.title = name,
                MediaEvent::StatusText(text) => self.status = text,
                MediaEvent::Progress(percent) => self.progress = percent,
                MediaEvent::PluginFailed(e) => {
                    log::warn!("web view: browser stopped: {e}");
                    self.failed = Some(unavailable(e));
                }
                MediaEvent::PageStopped(stop) => {
                    log::warn!("web view: page ended: {stop}");
                    self.failed = Some(Failure::ended(p, stop));
                }
                _ => {}
            }
        }
        if self.failed.is_some() {
            self.plugin = None;
            self.profile = None;
            // nothing is on its way any more
            self.loading = false;
            return resp;
        }
        // pixels: whole page when it changed (small windows)
        if let Some(frame) = p.frame()
            && (p.dirty().is_some() || self.texture.is_none())
        {
            let (mw, mh) = (frame.media_width as usize, frame.media_height as usize);
            let stride = frame.texture_width as usize;
            self.scratch.clear();
            self.scratch.reserve(mw * mh);
            let mut ok = true;
            for y in 0..mh {
                let row = if frame.bottom_up {
                    frame.texture_height as usize - 1 - y
                } else {
                    y
                };
                let Some(src) = frame.data.get(row * stride * 4..(row * stride + mw) * 4) else {
                    ok = false;
                    break;
                };
                self.scratch
                    .extend(src.as_chunks::<4>().0.iter().map(|s| Color32::from_rgb(s[2], s[1], s[0])));
            }
            if ok && mw > 0 && mh > 0 {
                let img = egui::ColorImage::new([mw, mh], std::mem::take(&mut self.scratch));
                match &mut self.texture {
                    Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                    None => self.texture = Some(ui.ctx().load_texture("web-view", img, egui::TextureOptions::LINEAR)),
                }
            }
            p.reset_dirty();
        }
        if let Some(t) = &self.texture {
            ui.painter().image(
                t.id(),
                rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                super::widgets::PICTURE_TINT,
            );
        }
        // input, in media pixels from the top left
        let mods = ui.input(|i| Modifiers {
            control: i.modifiers.ctrl,
            alt: i.modifiers.alt,
            shift: i.modifiers.shift,
            // (egui sets it on macOS only)
            command: i.modifiers.mac_cmd,
        });
        let to_px = |pos: egui::Pos2| (((pos.x - rect.left()) * ppp) as i32, ((pos.y - rect.top()) * ppp) as i32);
        // a click in another window of the viewer is a click elsewhere too,
        // and this window's pointer does not show it: the keys typed there
        // would still go to the page
        let window = crate::outside::focused_window(ui.ctx());
        if crate::outside::focus_went_elsewhere(ui.ctx().viewport_id(), self.focus_seen, window) && self.focused {
            self.focused = false;
            p.focus(false);
        }
        self.focus_seen = window;
        // a pass that is not painted (the chat lays an unmeasured row out
        // once invisibly, at another rect, then again where it is drawn):
        // the painted pass gives the page its pointer, in its own rect
        if !ui.is_visible() {
            return resp;
        }
        // a disabled page (under another window, `ui/signup.rs`) is drawn
        // but gets no pointer; otherwise only the view under the pointer
        // gets it, or the one a press captured until its release
        if self.token == 0 {
            self.token = next_token();
        }
        let pointer = read_web_pointer(ui, &resp, rect, ui.is_enabled(), self.captured, self.token);
        // whether a press on this page was held before this frame: only its
        // own release starts the press's window again (`pointer_gesture`)
        let was_held = self.captured;
        self.captured = pointer.captured;
        // where the page last saw the pointer, before this frame's move
        let seen = self.last_pos;
        if let Some(pos) = pointer.moved {
            self.last_pos = Some(pos);
            let (x, y) = to_px(pos);
            p.mouse_event(MouseEvent::Move, 0, x, y, mods);
            if let Some(clicks) = pointer.wheel {
                p.scroll_event(x, y, 0, clicks, mods);
            }
            if pointer.hover {
                if self.cursor.contains("hand") {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                } else if self.cursor.contains("ibeam") {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
                }
            }
        }
        // the press that picks an entry of the page's menu is not a press
        // elsewhere: the page keeps the keyboard its entry is for
        let on_menu = self.menu.as_ref().is_some_and(|m| pointer_on_menu(ui.ctx(), m.id));
        if let Some(focused) = pointer.focus.filter(|&f| f || !on_menu) {
            self.focused = focused;
            p.focus(focused);
        }
        // a release the viewer never saw goes where the page last saw the
        // pointer, not where the pointer is now (a seek or a selection would
        // end there)
        if pointer.missed_release {
            if let Some(pos) = seen {
                let (x, y) = to_px(pos);
                p.mouse_event(MouseEvent::Up, 0, x, y, mods);
            }
        } else if let Some(pos) = ui.input(|i| i.pointer.interact_pos()).or(self.last_pos) {
            let (x, y) = to_px(pos);
            if pointer.press {
                self.last_pos = Some(pos);
                p.mouse_event(MouseEvent::Down, 0, x, y, mods);
            }
            if pointer.release {
                p.mouse_event(MouseEvent::Up, 0, x, y, mods);
            }
            pointer_gesture(&mut self.gesture, was_held, pointer.press, pointer.release, Instant::now());
            if pointer.double_click {
                p.mouse_event(MouseEvent::DoubleClick, 0, x, y, mods);
            }
        }
        // the right click itself is not sent: the plugin reads the left
        // button only (Firestorm sends it, and the plugin drops it)
        if pointer.menu
            && let Some(pos) = ui.input(|i| i.pointer.interact_pos())
        {
            self.menus_opened += 1;
            let id = egui::Id::unique(("web-view-menu", self.token, self.menus_opened));
            // the link under the pointer now, read once: the status line
            // follows the pointer as it moves onto the menu. A right click
            // opens the menu only over the page (`read_web_pointer`), which
            // has had the pointer's moves, so the link is this page's.
            self.menu = Some(PageMenu::new(id, pos, p.hovered_link(), self.redact_session));
            egui::Popup::open_id(ui.ctx(), id);
        }
        // a page disabled under another window drops its menu (egui closes a
        // menu that is not drawn)
        if !ui.is_enabled() {
            self.menu = None;
        }
        if let Some(menu) = self.menu.take() {
            let mut chosen = None;
            super::menu::context_menu_at(ui, menu.id, menu.pos, pal, |ui| chosen = page_menu(ui, pal, &menu));
            match chosen {
                Some(PageAction::CopyLink(url)) => ui.ctx().copy_text(url),
                Some(PageAction::OpenLink(url)) => {
                    super::context::request(ui.ctx(), super::context::CtxAction::OpenUrlExternal(url));
                }
                Some(PageAction::Edit(cmd)) => {
                    edit_chosen(&mut self.focused, &mut self.gesture, Instant::now());
                    p.focus(true);
                    p.edit(cmd);
                }
                None => {}
            }
            if egui::Popup::is_id_open(ui.ctx(), menu.id) {
                self.menu = Some(menu);
            }
        }
        if self.focused {
            ui.painter()
                .rect_stroke(rect, 0.0, egui::Stroke::new(1.0, pal.violet), egui::StrokeKind::Inside);
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
        resp
    }
}

/// What this frame's pointer does to the page. `WebView::show` sends it to
/// the plugin; the tests drive the same decision.
#[derive(Debug, Default, PartialEq)]
struct WebPointer {
    /// Where the pointer moved for the page: over this view, or anywhere
    /// while a press on it holds the capture (a text selection, a scrollbar
    /// or a seek bar dragged out of the page keeps following).
    moved: Option<egui::Pos2>,
    /// The pointer is over this view (its cursor shows).
    hover: bool,
    /// Primary press on this view (`MouseEvent::Down`).
    press: bool,
    /// Primary release on this view, or anywhere ending a press on it.
    release: bool,
    /// The release is one the viewer never saw (`release` is set too): the
    /// focus lost mid-drag, the button let go outside the window, while the
    /// view was not drawn, or another page took the pointer meanwhile.
    missed_release: bool,
    /// Double click on this view.
    double_click: bool,
    /// Keyboard focus to take or give up, on a primary press or a right
    /// click (`menu`, here or on another page).
    focus: Option<bool>,
    /// Right click on this view: its menu opens at the pointer
    /// (LLMediaCtrl::handleRightMouseDown).
    menu: bool,
    /// Wheel clicks while the pointer is over this view (down positive).
    wheel: Option<i32>,
    /// The page holds the pointer after this frame: from a press on it to
    /// its release.
    captured: bool,
}

/// The page that holds the pointer in an egui context, and the frame it
/// last said so: one capture for all the pages of the window, as the Legacy
/// Viewer's `gFocusMgr.getMouseCapture()` is one for the whole viewer. A
/// holder not drawn since the frame before (closed, hidden) holds nothing.
#[derive(Clone, Copy, Debug)]
struct CaptureOwner {
    token: u64,
    frame: u64,
    /// Still held; false for the frame its release came in, so that a page
    /// drawn after the holder in that frame does not take the release for
    /// its own.
    held: bool,
}

/// The key of the `CaptureOwner` in the context's data.
fn owner_id() -> egui::Id {
    egui::Id::unique("web-view-capture-owner")
}

/// The page a right click gave the keyboard, and the frame it did: the
/// other pages let it go, as for a press (one keyboard focus), those drawn
/// before it at the next frame.
#[derive(Clone, Copy, Debug)]
struct MenuFocus {
    token: u64,
    frame: u64,
}

/// The key of the `MenuFocus` in the context's data.
fn menu_focus_id() -> egui::Id {
    egui::Id::unique("web-view-menu-focus")
}

/// While a page holds the pointer, nothing behind it scrolls: the captor
/// gets the wheel and no other view does (LLViewerWindow::handleScrollWheel).
/// Called at the start of the pass, before any window is drawn: a window
/// drawn before the page would take the wheel first, and egui spreads a
/// notch over the frames after it (`smooth_scroll_delta`), so the page's
/// own frame does not see all of it. The page reads the wheel's events,
/// which this leaves alone.
pub(crate) fn hold_wheel(ctx: &egui::Context) {
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    let held = ctx
        .data(|d| d.get_temp::<CaptureOwner>(owner_id()))
        .is_some_and(|o| o.held && o.frame + 1 >= frame);
    if held {
        ctx.input_mut(|i| i.smooth_scroll_delta = egui::Vec2::ZERO);
    }
}

/// A token for a web view's capture, never 0.
fn next_token() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Pointer events for one frame of a web view. `enabled`: the view takes
/// the pointer (a disabled page under another window does not);
/// `captured`: a press on it is still held from an earlier frame; `token`:
/// this view's (`CaptureOwner`).
///
/// Legacy Viewer: the topmost view under the pointer gets the press, and
/// `LLMediaCtrl::handleMouseDown` takes the mouse capture
/// (`gFocusMgr.setMouseCapture`, indra/newview/llmediactrl.cpp): the page
/// gets the moves, the wheel and the release wherever the pointer goes, and
/// no other view gets them, until `handleMouseUp` gives it back. A capture
/// whose release never comes ends: when the window loses the focus (as
/// `LLViewerWindow::handleFocusLost` drops the capture), when the page was
/// not drawn the frame before or another page took the pointer since (as
/// `LLFloater::setVisible` drops it), or at the first frame that sees the
/// button up. The page then gets a release where it last saw the pointer:
/// that mouseup is Aurora's own, the Legacy Viewer only drops the capture
/// and the page never hears the button go up.
fn read_web_pointer(ui: &egui::Ui, resp: &egui::Response, rect: egui::Rect, enabled: bool, captured: bool, token: u64) -> WebPointer {
    let owner_id = owner_id();
    // (the main viewport's count: a page in a window drawn outside the
    // viewer counts the same frames, outside.rs)
    let frame = ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT);
    let owner = ui.data(|d| d.get_temp::<CaptureOwner>(owner_id));
    let held_elsewhere = owner.is_some_and(|o| o.token != token && if o.held { o.frame + 1 >= frame } else { o.frame == frame });
    let (latest, interact, pressed, released, down, focus_lost, right_click) = ui.input(|i| {
        (
            i.pointer.latest_pos(),
            i.pointer.interact_pos(),
            i.pointer.primary_pressed(),
            i.pointer.primary_released(),
            i.pointer.primary_down(),
            // lost now, not merely absent: a press can reach a window that
            // has not got the system focus yet (LLViewerWindow::handleFocusLost)
            i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(false))),
            i.pointer.secondary_clicked(),
        )
    });
    let hit = |pos: egui::Pos2| enabled && pointer_hits_web_view(ui, resp, rect, pos);
    let on_view = interact.is_some_and(hit);
    // a right click on the page opens its menu, under the press's rules
    // (the topmost view, in its clip, enabled), and not while another page
    // holds the pointer. It opens on the click, as every menu of the
    // viewer, where Firestorm opens it on the button's press.
    let menu = right_click && on_view && !held_elsewhere;
    // it takes the keyboard too (LLMediaCtrl::handleRightMouseDown's
    // setFocus), from the other pages as well; a right click elsewhere
    // leaves the keyboard where it is (LLToolPie::handleRightMouseDown
    // claims not to handle it "so UI focus stays same")
    if menu {
        ui.data_mut(|d| d.insert_temp(menu_focus_id(), MenuFocus { token, frame }));
    }
    let taken = ui
        .data(|d| d.get_temp::<MenuFocus>(menu_focus_id()))
        .is_some_and(|m| m.token != token && m.frame + 1 >= frame);
    // a press anywhere decides the focus, even one another page takes: a
    // page drawn after it that had the keyboard loses it, as there is one
    // keyboard focus (LLMediaCtrl::handleMouseDown's setFocus takes it)
    let focus = if enabled && pressed {
        Some(on_view)
    } else if menu {
        Some(true)
    } else {
        taken.then_some(false)
    };
    // another page holds the pointer: this one gets none of it (a capture
    // of this one left from before ends with it)
    if held_elsewhere {
        return WebPointer {
            release: captured,
            missed_release: captured,
            focus,
            ..WebPointer::default()
        };
    }
    let hover = latest.filter(|&pos| hit(pos));
    let press = pressed && on_view;
    // (a press and its release in the same frame: a click)
    let held = captured || press;
    // the holder was not drawn last frame (closed, hidden, scrolled out of
    // view), or another page took the pointer since: it held nothing
    // meanwhile, as LLFloater::setVisible drops the capture, and the press
    // now down is not its own
    let gone = captured && !owner.is_some_and(|o| o.token == token && o.frame + 1 >= frame);
    // a capture whose release never came: the button is up, the window lost
    // the focus (the release of a button held then never arrives), or the
    // page was not drawn
    let lost = captured && !released && !press && (!down || focus_lost || gone);
    let release = (released && (held || on_view)) || lost;
    let still = held && !released && !lost;
    if held {
        ui.data_mut(|d| d.insert_temp(owner_id, CaptureOwner { token, frame, held: still }));
    }
    // the holder takes the wheel for the whole hold, and the scroll area
    // under it does not scroll too (LLViewerWindow::handleScrollWheel gives
    // it to the captor only)
    // (on every held frame, for what is drawn after the page; what is drawn
    // before it was kept still by `hold_wheel`)
    let wheel = if still {
        ui.ctx().input_mut(|i| i.smooth_scroll_delta = egui::Vec2::ZERO);
        wheel_clicks(ui)
    } else {
        hover.and_then(|_| wheel_clicks(ui))
    };
    WebPointer {
        // (a missed release goes where the page last saw the pointer, with
        // no move to the live pointer before it)
        moved: if lost {
            None
        } else if still || (held && released) {
            latest.or(interact)
        } else {
            hover
        },
        hover: hover.is_some(),
        press,
        release,
        missed_release: lost,
        double_click: resp.double_clicked() && on_view,
        focus,
        menu,
        wheel,
        captured: still,
    }
}

/// Whether `pos` is on this web view, and this view is the one that gets it.
///
/// Legacy Viewer: only the topmost view under the pointer gets the click.
/// `LLMediaCtrl::handleMouseDown` (indra/newview/llmediactrl.cpp) is reached
/// through `LLView::childrenHandleMouseEvent` (indra/llui/llview.cpp), which
/// walks children front-first and stops at the first one that handles the
/// event or blocks it (a floater does, over its whole rect). The drawn rect and its clip are not enough: the pointer must also
/// be on this response, and this layer must be the topmost one there. A
/// window that only partly covers the page can leave `contains_pointer` set
/// on the page, so the layer check is what refuses that click.
fn pointer_hits_web_view(ui: &egui::Ui, resp: &egui::Response, rect: egui::Rect, pos: egui::Pos2) -> bool {
    rect.intersect(ui.clip_rect()).contains(pos) && resp.contains_pointer() && ui.ctx().layer_id_at(pos) == Some(ui.layer_id())
}

/// Wheel clicks for the plugin (down positive, as `LLMediaCtrl::handleScrollWheel`
/// passes them). `None` when this frame did not scroll.
fn wheel_clicks(ui: &egui::Ui) -> Option<i32> {
    let clicks: f32 = ui.input(|i| {
        i.events
            .iter()
            .map(|e| match e {
                egui::Event::MouseWheel { unit, delta, .. } => match unit {
                    egui::MouseWheelUnit::Line => delta.y,
                    egui::MouseWheelUnit::Page => delta.y * 3.0,
                    egui::MouseWheelUnit::Point => delta.y / 40.0,
                },
                _ => 0.0,
            })
            .sum()
    });
    (clicks != 0.0).then_some((-clicks).round() as i32)
}

/// The page's right-click menu, as it was when it opened. Firestorm's
/// (LLMediaCtrl::handleRightMouseDown, indra/newview/llmediactrl.cpp, and
/// menu_media_ctrl.xml) is Cut, Copy and Paste for the page, plus Open Web
/// Inspector and Show Source with the MediaPluginDebugging setting, left
/// out here. Alchemy's adds Undo, Redo, Delete and Select All, not offered
/// here either. Aurora's own: over a link, "Copy link address" and "Open link
/// in external browser" come first, so that a link can be copied (#6492).
#[derive(Clone, Debug, PartialEq)]
struct PageMenu {
    id: egui::Id,
    /// Where the right click was: the menu stays there.
    pos: egui::Pos2,
    /// The link under the pointer at the right click, for "Copy link
    /// address".
    copy_link: Option<String>,
    /// That link when it is a web page, for "Open link in external
    /// browser": the system browser only takes those (`external_address`).
    open_link: Option<String>,
}

impl PageMenu {
    /// `link`: the link under the pointer (`MediaPlugin::hovered_link`).
    /// `redact`: Search's session, which neither entry gives away
    /// (`handed_over`).
    fn new(id: egui::Id, pos: egui::Pos2, link: Option<&str>, redact: Option<Option<uuid::Uuid>>) -> PageMenu {
        let link = link.map(str::trim).filter(|l| !l.is_empty()).map(|l| handed_over(l, redact));
        PageMenu {
            id,
            pos,
            open_link: link.as_deref().and_then(super::web_browser::external_address),
            copy_link: link.map(std::borrow::Cow::into_owned),
        }
    }
}

/// What an entry of the page's menu does.
#[derive(Clone, Debug, PartialEq)]
enum PageAction {
    CopyLink(String),
    /// In the system browser whatever the browser choice, after the checks
    /// of a clicked link, as the web browser's "Open in browser" button
    /// (LLWeb::loadURLExternal).
    OpenLink(String),
    /// Cut, Copy or Paste in the page (LLViewerMediaImpl::cut, copy, paste,
    /// indra/newview/llviewermedia.cpp).
    Edit(EditCommand),
}

/// The entries of the page's menu; the one chosen, if any. Cut and Copy are
/// greyed out where the page does not get them (`keys::page_runs`: Linux
/// under X11), as the shortcuts do nothing there; otherwise the three are
/// always enabled, as the shortcuts send them whatever the page holds: the
/// viewer does not know what the page can cut (Firestorm asks the plugin,
/// Edit.EnableCut).
fn page_menu(ui: &mut egui::Ui, pal: &crate::theme::Palette, menu: &PageMenu) -> Option<PageAction> {
    use super::menu;
    let mut chosen = None;
    if let Some(link) = &menu.copy_link
        && menu::item(ui, pal, "link-filled", aurora_i18n::tr!("web-view-copy-link-address"))
    {
        chosen = Some(PageAction::CopyLink(link.clone()));
    }
    if let Some(link) = &menu.open_link
        && menu::item(ui, pal, "external-link-filled", aurora_i18n::tr!("web-view-open-link-external"))
    {
        chosen = Some(PageAction::OpenLink(link.clone()));
    }
    if menu.copy_link.is_some() {
        menu::separator(ui, pal);
    }
    // the icons and labels of the text fields' menu (`ui/text_menu.rs`)
    for (cmd, icon, label) in [
        (EditCommand::Cut, "cut", aurora_i18n::tr!("common-cut")),
        (EditCommand::Copy, "copy-filled", aurora_i18n::tr!("common-copy-2")),
        (EditCommand::Paste, "clipboard-text-filled", aurora_i18n::tr!("common-paste")),
    ] {
        if menu::item_if(ui, pal, icon, label, crate::media::keys::page_runs(cmd)) {
            chosen = Some(PageAction::Edit(cmd));
        }
    }
    chosen
}

/// Whether this frame's pointer is on the menu `id` (`menu::context_menu_at`
/// draws it in a foreground area of that id).
fn pointer_on_menu(ctx: &egui::Context, id: egui::Id) -> bool {
    ctx.input(|i| i.pointer.interact_pos())
        .is_some_and(|pos| ctx.layer_id_at(pos) == Some(egui::LayerId::new(egui::Order::Foreground, id)))
}

/// `scheme://host:port` of a web address.
pub(crate) fn origin(url: &str) -> Option<String> {
    reqwest::Url::parse(url)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .map(|u| u.origin().ascii_serialization())
}

/// A folder command sent while the top document's origin (`document`) is the
/// trusted one, with or without a click: the welcome pack's script wears the
/// body, then adds the clothing a moment later, without a gesture. A frame
/// inside the trusted document is not told apart from it (still stricter than
/// the Legacy Viewer, which trusts the whole browser).
fn trusted_folder_command(event: &MediaEvent, trusted: Option<&str>, document: Option<&str>) -> Option<crate::slapp::FolderCommand> {
    let MediaEvent::ClickLinkNoFollow { url, .. } = event else {
        return None;
    };
    let trusted = trusted?;
    let command = crate::slapp::folder_command(url)?;
    (document == Some(trusted)).then_some(command)
}

/// Follow the same SLURL and app-link rules as a clicked link in chat
/// (also used for a link clicked in a page shown on a prim, `media/update.rs`).
/// What a web page may do of it is `page_action`'s to say.
pub(crate) fn clicked_link_action(url: &str) -> super::context::CtxAction {
    use super::context::CtxAction;
    if let Some(place) = crate::slurl::place_link(url) {
        let location = place.location;
        if place.teleport {
            CtxAction::TeleportToPlace(location.target(), location.pos)
        } else {
            CtxAction::ShowPlaceInfo(location.target(), location.pos)
        }
    } else if let Some(link) = crate::slapp::parse(url) {
        CtxAction::AppLink(link)
    } else {
        CtxAction::OpenUrl(url.to_owned())
    }
}

/// The commands of `clicked_link_action` a web page has. Second Life's own
/// pages have them all: their buttons are made of these commands. On the
/// others:
///
/// * a line on a channel asks first (`App::page_chat_question`);
/// * the commands on a resident (block, conversation, teleport offer,
///   friendship, payment), Search, Inventory and Preferences are refused, as
///   `wear_folder` is;
/// * a teleport and the map show the place's profile, which has both buttons;
/// * the rest opens a window of the viewer, as from a text.
///
/// Stricter than the Second Life viewer, Firestorm and Alchemy, which run them
/// all after a click in the page (LLCommandHandlerRegistry::dispatch,
/// indra/newview/llcommandhandler.cpp).
///
/// `page`: the page's whole address.
pub(crate) fn page_action(url: &str, page: &str) -> super::context::CtxAction {
    use super::context::CtxAction;
    use crate::slapp::{AppLink, Blocked};
    let act = clicked_link_action(url);
    if crate::link_trust::second_life_host(page) && !crate::link_preview::leads_to_script(page) {
        return act;
    }
    match act {
        CtxAction::AppLink(AppLink::Chat { channel, text }) => CtxAction::PageChat { channel, text },
        CtxAction::AppLink(
            AppLink::Agent { .. }
            | AppLink::Search { .. }
            | AppLink::AreaSearch(_)
            | AppLink::Classified(_)
            | AppLink::Event(_)
            | AppLink::Inventory { .. }
            | AppLink::InventoryShow
            | AppLink::Preferences(_),
        ) => CtxAction::AppLink(AppLink::Blocked(Blocked::FromPage)),
        CtxAction::TeleportToPlace(region, pos) | CtxAction::AppLink(AppLink::WorldMap { region, pos }) => {
            CtxAction::ShowPlaceInfo(region, pos)
        }
        act => act,
    }
}

/// Whether a key goes to the page that has the keyboard: not while the
/// interface takes it (`taken`, `keyboard_taken`), but the release of a key
/// the page got the press of (`held`) always does.
fn key_reaches_page(held: &[winit::keyboard::KeyCode], taken: bool, code: winit::keyboard::KeyCode, pressed: bool) -> bool {
    !taken || (!pressed && held.contains(&code))
}

/// A field, a dialog's field or a menu of the interface reads the keyboard:
/// the keys are not sent to the page that has it (`WebView::key_target`).
pub fn keyboard_taken(ctx: &egui::Context) -> bool {
    // a modal dialog (a link warning, the question before the system
    // browser) takes the keyboard even with no field focused: the Escape
    // that closes it is not the page's, nor a press on it (`key_target`)
    ctx.egui_wants_keyboard_input() || egui::Popup::is_any_open(ctx) || ctx.memory(|m| m.top_modal_layer().is_some())
}

const NEW_WINDOWS_OPEN: &str = "web_view_new_windows_open";

/// Whether the built-in browsers may open the new windows their pages ask
/// for this frame: published by the app, true only in the world, where the
/// link warning and the windows those links open are drawn. A browser shown
/// before login (the sign-up window's, or any later one) leaves them
/// unopened without having to say so.
pub fn set_new_windows_open(ctx: &egui::Context, open: bool) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(NEW_WINDOWS_OPEN), open));
}

fn new_windows_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(egui::Id::unique(NEW_WINDOWS_OPEN)))
        .unwrap_or(false)
}

/// A new document starts loading in the page (navigate_begin:
/// MediaPluginCEF::onLoadStartCallback, which CEF calls once a navigation
/// has committed, and not for a navigation within the same document: a
/// hash, `pushState`). It does not inherit the press the last document was
/// given, even from the same origin: Chromium ends the transient activation
/// with the document, so the next page's `onload` `window.open` gets nothing
/// from the click that led there (`take_gesture`). The plugin sends no
/// address here (Firestorm, indra/media_plugins/cef/media_plugin_cef.cpp);
/// another plugin's address to another origin also ends the trust of the
/// page that is leaving. The right-click menu opened on the last document
/// goes with it: its link is that page's, and its Paste would put the
/// clipboard in the next one.
fn begin_document(
    document: &mut Option<String>,
    gesture: &mut Option<Instant>,
    menu: &mut Option<PageMenu>,
    location: &mut String,
    uri: String,
) {
    *gesture = None;
    *menu = None;
    if !uri.is_empty() {
        if origin(&uri) != *document {
            *document = None;
        }
        *location = without_user_name(uri);
    }
}

/// The viewer asked the browser for `url`. `location` is the address of the
/// page on screen, which stays until the browser commits the next one: it
/// changes then, as in LLFloaterWebContent (MEDIA_EVENT_LOCATION_CHANGED,
/// indra/newview/llfloaterwebcontent.cpp, the same in the Second Life viewer,
/// Firestorm and Alchemy). With no page yet, it is the address asked for.
fn asked_location(committed: bool, location: &mut String, url: &str) {
    if !committed {
        *location = url.to_owned();
    }
}

/// Where a late OpenID cookie recovery navigates: the in-flight destination
/// while a navigation is loading (location still names the previously
/// committed page), otherwise the current committed page.
fn late_cookie_target(url: &str, location: &str, nav_in_flight: bool) -> String {
    if location.is_empty() || nav_in_flight {
        url.to_owned()
    } else {
        location.to_owned()
    }
}

/// `uri` as the address field shows it: without the user name and password an
/// address may carry before its site, as the web browsers show it.
fn without_user_name(uri: String) -> String {
    match reqwest::Url::parse(&uri) {
        Ok(mut url) if !url.username().is_empty() || url.password().is_some() => {
            // both fail only for an address without a host
            let _ = url.set_username("");
            let _ = url.set_password(None);
            url.into()
        }
        _ => uri,
    }
}

/// The page committed `uri` (location_changed, navigate_complete): its origin
/// is the document that speaks for the browser from now on. A document of
/// another origin does not inherit the press the last one was given:
/// Chromium ends the transient activation when the frame commits another
/// document, so the next page's `onload` `window.open` gets nothing from the
/// click that led there (`take_gesture`). A new document of the same origin
/// ends it too, at its navigate_begin (`begin_document`).
fn commit_document(document: &mut Option<String>, gesture: &mut Option<Instant>, uri: &str) {
    let committed = origin(uri);
    if committed != *document {
        *gesture = None;
    }
    *document = committed;
}

/// A press on the page starts the time in which it may open one new window;
/// its own release starts it again, a link following the release, without
/// giving a second one. A release that ends a press made elsewhere (a drag
/// from Inventory, a window moved over the page) gives nothing, so it never
/// makes an old press fresh, and a spent press stays spent.
fn pointer_gesture(gesture: &mut Option<Instant>, was_held: bool, press: bool, release: bool, now: Instant) {
    if press {
        *gesture = Some(now);
    }
    if release && (was_held || press) {
        *gesture = gesture.map(|_| now);
    }
}

/// An Edit command chosen in the page's menu. It runs in the page's focused
/// frame, so the page has the keyboard, as the right click gave it. It is the
/// resident's activation, as the same command's shortcut is
/// (`WebView::key_sent`): a page that opens a window when it is pasted into
/// does so from the menu too.
fn edit_chosen(focused: &mut bool, gesture: &mut Option<Instant>, now: Instant) {
    *focused = true;
    *gesture = Some(now);
}

/// How long after a press (or a key) on a page a new window it opens counts
/// as asked for: the transient activation of the HTML standard, which
/// Chromium keeps for 5 seconds.
const GESTURE_WINDOW: std::time::Duration = std::time::Duration::from_secs(5);

/// Whether a new window the page asks for now follows a press on it, the
/// press then spent: one window per press, none from a script alone
/// (`setInterval(() => window.open(…))`) nor from a press too long ago.
fn take_gesture(gesture: &mut Option<Instant>, now: Instant) -> bool {
    match gesture.take() {
        Some(at) => now.saturating_duration_since(at) <= GESTURE_WINDOW,
        None => false,
    }
}

/// An address of the page as it may leave it, for another window, the
/// system browser or the clipboard: `redact`, Search's session
/// (`WebView::redact_session`), is taken out of it.
fn handed_over(url: &str, redact: Option<Option<uuid::Uuid>>) -> std::borrow::Cow<'_, str> {
    match redact {
        Some(session) => std::borrow::Cow::Owned(crate::world::search::without_session(url, session)),
        None => std::borrow::Cow::Borrowed(url),
    }
}

/// LLMediaCtrl::handleMediaEvent, MEDIA_EVENT_CLICK_LINK_HREF (Firestorm,
/// indra/newview/llmediactrl.cpp; Alchemy's is the same): a link the page
/// opens in another window (`target="_blank"`, `window.open`), like the
/// Marketplace's "See in Second Life". A SLURL first (LLURLDispatcher::
/// dispatch), else LLWeb::loadURL with the target: "_external" in the system
/// browser, any other in the browser of the user's choice, after the usual
/// link checks (`CtxAction::OpenNewWindowUrl`).
///
/// Stricter than Firestorm, which dispatches every one as "clicked": the
/// plugin drops CEF's user gesture of a new window (onOpenPopupCallback,
/// indra/media_plugins/cef/media_plugin_cef.cpp), so a page's script can
/// open one without a click. `WebView::show` therefore takes only one per
/// press on the page (`take_gesture`); a teleport link only shows the place
/// (its window teleports), and an app link (`secondlife:///app/…`: chat,
/// profiles…) is not run, as a link of the page that was not clicked
/// (`MediaEvent::clicked_url`). Firestorm's "_internal" (its built-in
/// browser whatever the choice) follows the browser choice here.
///
/// `redact`: Search's session, taken out of the address before anything is
/// decided or handed over (`handed_over`).
fn new_window_action(url: &str, target: &str, redact: Option<Option<uuid::Uuid>>) -> Option<super::context::CtxAction> {
    use super::context::CtxAction;
    if url.is_empty() {
        return None;
    }
    match clicked_link_action(&handed_over(url, redact)) {
        CtxAction::TeleportToPlace(region, pos) => Some(CtxAction::ShowPlaceInfo(region, pos)),
        CtxAction::AppLink(_) => {
            log::info!("web view: an app link opened as a new window is not run");
            None
        }
        CtxAction::OpenUrl(url) => Some(CtxAction::OpenNewWindowUrl {
            url,
            external: target == "_external",
        }),
        action => Some(action),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn href(url: &str, target: &str) -> Option<super::super::context::CtxAction> {
        new_window_action(url, target, None)
    }

    /// The pages kept in the fields of `source` that its `web_pages` does not
    /// list.
    fn pages_without_volume(source: &str) -> Vec<&str> {
        let listed = source
            .split_once("fn web_pages(&mut self)")
            .and_then(|(_, rest)| rest.split("\n    }").next())
            .unwrap_or_default();
        source
            .lines()
            .filter_map(|line| line.trim().strip_suffix(": WebView,")?.rsplit(' ').next())
            .filter(|page| !listed.split(|c: char| !c.is_alphanumeric() && c != '_').any(|word| word == *page))
            .collect()
    }

    #[test]
    fn a_page_left_out_of_the_volume_list_is_found() {
        let window = |listed: &str| {
            format!(
                "struct Ui {{\n    web: WebView,\n    pub legal_web: WebView,\n}}\n\
                 impl Ui {{\n    pub fn web_pages(&mut self) -> Pages {{\n        {listed}\n    }}\n\n    \
                 fn close(&mut self) {{\n        self.web.stop();\n        self.legal_web.stop();\n    }}\n}}\n"
            )
        };
        assert!(pages_without_volume(&window("[&mut self.web, &mut self.legal_web].into_iter()")).is_empty());
        assert_eq!(pages_without_volume(&window("once(&mut self.web)")), ["legal_web"]);
        // the end of another name is not the page
        assert_eq!(pages_without_volume(&window("once(&mut self.legal_web)")), ["web"]);
        assert_eq!(pages_without_volume("struct Ui {\n    web: WebView,\n}\n"), ["web"]);
    }

    /// The browser starts muted on Windows, and at the volume of another page
    /// on Linux: a page the app does not reach (`App::sync_web_volume`) stays
    /// so, and nothing shows it. Each file that keeps pages lists them all in
    /// `web_pages`, and one that the app does not call is dead code, which
    /// clippy refuses.
    #[test]
    fn every_window_with_a_page_gives_it_to_the_app_for_its_volume() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        crate::ui::theme_guard::sources(&src, &mut files);
        let mut windows = 0;
        for file in files.iter().filter(|file| !file.ends_with("web_view.rs")) {
            let source = std::fs::read_to_string(file).expect("a source of the viewer is readable");
            if source.lines().any(|line| line.trim_end().ends_with(": WebView,")) {
                windows += 1;
                let forgotten = pages_without_volume(&source);
                assert!(
                    forgotten.is_empty(),
                    "{}: {forgotten:?} gets no volume: list it in `web_pages`, called by App::sync_web_volume",
                    file.display()
                );
            }
        }
        assert!(windows >= 8, "the scan finds the windows with a page: {windows}");
    }

    #[test]
    fn the_address_names_the_page_on_screen_until_the_next_one_commits() {
        let (page, asked) = ("http://example.org/page", "https://example.com/other");
        let mut location = String::new();
        // nothing on screen yet: the address asked for
        asked_location(false, &mut location, page);
        assert_eq!(location, page);
        // another address asked for, twice
        asked_location(true, &mut location, asked);
        asked_location(true, &mut location, asked);
        assert_eq!(location, page);
    }

    #[test]
    fn the_address_is_shown_without_its_user_name() {
        for (uri, shown) in [
            ("http://user:8443@example.org:12046/x?a=1", "http://example.org:12046/x?a=1"),
            ("https://user.name@example.org/", "https://example.org/"),
            ("https://example.org/a@b", "https://example.org/a@b"),
            ("about:blank", "about:blank"),
        ] {
            assert_eq!(without_user_name(uri.to_owned()), shown);
        }
    }

    #[test]
    fn a_web_page_has_the_commands_of_its_site() {
        use crate::slapp::{AppLink, Blocked};
        use crate::ui::context::CtxAction;
        const OTHER_PAGES: [&str; 5] = [
            "https://example.org",
            // a trusted link, not Second Life's
            "https://www.youtube.com/watch?v=abc",
            "http://simhost-0123456789abcdef0.agni.secondlife.io:12046",
            "https://secondlife.com/cap/3d6181b0-6a4b-97ef-18d8-722652995cf1",
            "",
        ];
        let command = |c: &str| format!("secondlife:///app/{c}");
        for page in OTHER_PAGES {
            let act = page_action(&command("chat/7/unlock"), page);
            assert!(matches!(act, CtxAction::PageChat { channel: 7, .. }), "{page}: {act:?}");
            for verb in [
                "mute",
                "unmute",
                "block/Orb",
                "im",
                "pay",
                "offerteleport",
                "requestfriend",
                "removefriend",
                "reportAbuse",
            ] {
                let act = page_action(&command(&format!("agent/0e346d8b-4433-4d66-a6b0-fd37083abc4c/{verb}")), page);
                assert!(
                    matches!(act, CtxAction::AppLink(AppLink::Blocked(Blocked::FromPage))),
                    "{page} {verb}: {act:?}"
                );
            }
            // the windows with a search field
            for window in [
                "search/people/x",
                "inventory/show",
                "preferences/warn_external_links",
                "event/1/details",
                "classified/0e346d8b-4433-4d66-a6b0-fd37083abc4c/about",
            ] {
                let act = page_action(&command(window), page);
                assert!(
                    matches!(act, CtxAction::AppLink(AppLink::Blocked(Blocked::FromPage))),
                    "{page} {window}: {act:?}"
                );
            }
            // a teleport and the map: the place's profile
            for place in ["teleport/Ahern/1/2/3", "worldmap/Ahern/1/2/3"] {
                let act = page_action(&command(place), page);
                assert!(
                    matches!(&act, CtxAction::ShowPlaceInfo(region, _) if region == "Ahern"),
                    "{page} {place}: {act:?}"
                );
            }
            let act = page_action(&command("group/0e346d8b-4433-4d66-a6b0-fd37083abc4c/about"), page);
            assert!(matches!(act, CtxAction::AppLink(AppLink::Group(_))), "{page}: {act:?}");
        }
        // Second Life's own pages keep theirs
        let act = page_action(&command("teleport/Ahern/1/2/3"), "https://my.secondlife.com");
        assert!(matches!(act, CtxAction::TeleportToPlace(..)), "{act:?}");
        // Second Life's own pages keep their buttons
        let act = page_action(
            &command("agent/0e346d8b-4433-4d66-a6b0-fd37083abc4c/im"),
            "https://my.secondlife.com",
        );
        assert!(matches!(act, CtxAction::AppLink(AppLink::Agent { .. })), "{act:?}");
    }

    #[test]
    fn new_window_links_follow_the_clicked_link_rules() {
        use super::super::context::CtxAction;
        // the Marketplace's "See in Second Life": a map SLURL in a new window
        let place = href("https://maps.secondlife.com/secondlife/Aurora%20Plaza/12/34/56", "_blank");
        assert!(matches!(place, Some(CtxAction::ShowPlaceInfo(region, pos))
            if region == "Aurora Plaza" && pos == glam::Vec3::new(12.0, 34.0, 56.0)));
        // a SLURL is dispatched before the target is looked at; with no
        // proof of a click, a teleport only shows the place
        let teleport = href("secondlife:///app/teleport/Aurora%20Plaza/12/34/56", "_external");
        assert!(matches!(teleport, Some(CtxAction::ShowPlaceInfo(region, pos))
            if region == "Aurora Plaza" && pos == glam::Vec3::new(12.0, 34.0, 56.0)));
        // and an app command is not run
        assert!(href("secondlife:///app/chat/42/hello", "_blank").is_none());
        assert!(href("secondlife:///app/agent/00000000-0000-0000-0000-000000000001/about", "_blank").is_none());
        // a web page: the browser of the user's choice, or the system one,
        // through the new windows' own checks (`App::open_new_window_link`)
        assert!(matches!(href("https://example.org/", "_blank"),
            Some(CtxAction::OpenNewWindowUrl { url, external: false }) if url == "https://example.org/"));
        assert!(matches!(
            href("https://example.org/", ""),
            Some(CtxAction::OpenNewWindowUrl { external: false, .. })
        ));
        assert!(matches!(href("https://example.org/", "_external"),
            Some(CtxAction::OpenNewWindowUrl { url, external: true }) if url == "https://example.org/"));
        // nothing to open
        assert!(href("", "_blank").is_none());
    }

    /// Review of PR #5705: Search's popups leave without the session, as its
    /// "Open in browser" button does (`world::search::without_session`).
    #[test]
    fn search_new_windows_leave_without_the_session() {
        use super::super::context::CtxAction;
        let session = uuid::Uuid::from_u128(0x1234_5678_9abc_def0_1234_5678_9abc_def0);
        let url = format!("https://search.example/results?q=hats&sid={session}&other={}", session.simple());
        let action = new_window_action(&url, "_blank", Some(Some(session)));
        assert!(
            matches!(&action, Some(CtxAction::OpenNewWindowUrl { url, .. })
            if !url.contains("sid") && !url.contains(&session.simple().to_string()) && url.contains("q=hats")),
            "{action:?}"
        );
        // a `sid=` is taken out even when the session is not known yet
        let action = new_window_action("https://search.example/?sid=abc&q=1", "_external", Some(None));
        assert!(
            matches!(&action, Some(CtxAction::OpenNewWindowUrl { url, external: true }) if url == "https://search.example/?q=1"),
            "{action:?}"
        );
        // the other browsers hand the address over as the page gave it
        let action = new_window_action("https://example.org/?sid=abc", "_blank", None);
        assert!(matches!(&action, Some(CtxAction::OpenNewWindowUrl { url, .. }) if url == "https://example.org/?sid=abc"));
    }

    /// Review of PR #5705: a page's script cannot open windows by itself.
    /// One new window per press on the page, and only shortly after it.
    #[test]
    fn a_new_window_needs_a_press_and_takes_it() {
        let now = Instant::now();
        // a script alone, with no press
        let mut gesture = None;
        assert!(!take_gesture(&mut gesture, now));
        // the Marketplace's "See in Second Life", just clicked
        let mut gesture = Some(now);
        assert!(take_gesture(&mut gesture, now + std::time::Duration::from_millis(300)));
        // a second window (a `setInterval` of `window.open`) needs another press
        assert!(!take_gesture(&mut gesture, now + std::time::Duration::from_millis(350)));
        assert_eq!(gesture, None);
        // a press long ago does not open one
        let mut gesture = Some(now);
        assert!(!take_gesture(
            &mut gesture,
            now + GESTURE_WINDOW + std::time::Duration::from_millis(1)
        ));
        assert_eq!(gesture, None, "spent even when too late");
    }

    /// Review of PR #5705: a key typed in another control (a text field took
    /// the keyboard while the page still says it is focused) is neither sent
    /// to the page nor counted as a press on it, so a page's `window.open`
    /// loop gets nothing from it; a key the page does get counts once.
    /// Review of PR #5705: only the release of this page's own press starts
    /// the press's window again; a release that ends a drag from elsewhere
    /// never makes an old press fresh, nor gives back a spent one.
    #[test]
    fn only_the_pages_own_release_refreshes_its_press() {
        let t0 = Instant::now();
        let later = t0 + GESTURE_WINDOW + std::time::Duration::from_secs(1);
        // a press, then its release a frame later
        let mut gesture = None;
        pointer_gesture(&mut gesture, false, true, false, t0);
        assert_eq!(gesture, Some(t0));
        pointer_gesture(&mut gesture, true, false, true, later);
        assert_eq!(gesture, Some(later), "its own release starts the window again");
        // a press and its release in the same frame
        let mut gesture = None;
        pointer_gesture(&mut gesture, false, true, true, t0);
        assert_eq!(gesture, Some(t0));
        // an old, unspent press, then a drag from elsewhere ending over the page
        let mut gesture = Some(t0);
        pointer_gesture(&mut gesture, false, false, true, later);
        assert_eq!(gesture, Some(t0), "not refreshed by another press's release");
        assert!(!take_gesture(&mut gesture, later), "too old to open a window");
        // a spent press stays spent, even on its own release: a popup on the
        // press takes it, and a second popup after the release gets nothing
        let mut gesture = None;
        pointer_gesture(&mut gesture, false, true, false, t0);
        assert!(take_gesture(&mut gesture, t0));
        pointer_gesture(&mut gesture, true, false, true, t0);
        assert_eq!(gesture, None);
        assert!(!take_gesture(&mut gesture, t0));
    }

    /// Review of PR #5705: a click that leads to another origin does not
    /// lend its press to the next page; a page of the same origin keeps it.
    /// The plugin's navigate_begin has no address, so the commit decides.
    #[test]
    fn a_press_does_not_pass_to_a_page_of_another_origin() {
        let mut document = origin("https://marketplace.secondlife.com/p/1");
        let mut gesture = Some(Instant::now());
        commit_document(&mut document, &mut gesture, "https://marketplace.secondlife.com/p/2#reviews");
        assert!(gesture.is_some(), "same origin: the press stays");
        commit_document(&mut document, &mut gesture, "https://example.com/");
        assert_eq!(gesture, None, "another origin: the press is gone");
        assert_eq!(document, origin("https://example.com/"));
        // the first page of a browser (no document yet) starts without a press
        let (mut document, mut gesture) = (None, Some(Instant::now()));
        commit_document(&mut document, &mut gesture, "https://example.com/");
        assert_eq!(gesture, None);
        assert_eq!(document, origin("https://example.com/"));
        // a new document of the same origin: navigate_begin, which the CEF
        // plugin sends without an address, ends the press; the document's
        // trust stays until the commit says otherwise
        let mut document = origin("https://example.com/a");
        let (mut gesture, mut location) = (Some(Instant::now()), "https://example.com/a".to_owned());
        begin_document(&mut document, &mut gesture, &mut None, &mut location, String::new());
        assert_eq!(gesture, None);
        assert_eq!(document, origin("https://example.com/a"));
        assert_eq!(location, "https://example.com/a");
        // with an address to another origin, the leaving page is no longer trusted
        begin_document(
            &mut document,
            &mut gesture,
            &mut None,
            &mut location,
            "https://other.example/".into(),
        );
        assert_eq!(document, None);
        assert_eq!(location, "https://other.example/");
    }

    /// The app's key handler (`App::window_event`) for a page that has the
    /// keyboard, with a browser that takes what it is given: `sent` is
    /// false for a Cut or a Copy the page never gets (`media::keys::edit`).
    /// The test view has no browser, so `key_target` would give none.
    fn key(page: &mut WebView, taken: bool, code: winit::keyboard::KeyCode, pressed: bool, repeat: bool, sent: bool) -> bool {
        let reaches = key_reaches_page(&page.held_keys, taken, code, pressed);
        if reaches {
            page.key_sent(code, pressed, repeat, sent);
        }
        reaches
    }

    /// Where a refused page would show, every address its buttons open.
    fn refused_page_opens(failure: &Failure, size: Vec2) -> Vec<String> {
        use crate::ui::context::{CtxAction, take_requests};
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let mut opened = Vec::new();
        // a click every few points down the middle, where the buttons are
        for y in (0..size.y as i32).step_by(8) {
            let pos = egui::pos2(size.x / 2.0, y as f32);
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            for events in [vec![egui::Event::PointerMoved(pos)], vec![button(true)], vec![button(false)]] {
                let input = egui::RawInput {
                    screen_rect: Some(rect),
                    events,
                    ..Default::default()
                };
                crate::ui::login::test_output(ctx.run_ui(input, |ui| failed_page(ui, &p, rect, failure, "https://example.org/page")));
            }
            for action in take_requests(&ctx) {
                let CtxAction::OpenUrlExternal(url) = action else {
                    panic!("only the resident's own browser: {action:?}");
                };
                if opened.last() != Some(&url) {
                    opened.push(url);
                }
            }
        }
        opened
    }

    #[test]
    fn a_refused_page_offers_its_guide_and_the_residents_own_browser() {
        // the smallest page of the windows, and a large one
        for size in [Vec2::new(260.0, 200.0), Vec2::new(900.0, 700.0)] {
            let refused = Failure {
                why: aurora_i18n::tr!("media-video-no-protection").to_string(),
                guide: Some(crate::links::LINUX_WEB_PAGES),
            };
            assert_eq!(
                refused_page_opens(&refused, size),
                [crate::links::LINUX_WEB_PAGES, "https://example.org/page"],
                "{size}"
            );
            let other = Failure { guide: None, ..refused };
            assert_eq!(refused_page_opens(&other, size), ["https://example.org/page"], "{size}");
        }
    }

    /// Review of PR #5705: a modal dialog takes the keyboard even with no
    /// field focused, so the Escape that closes the question before the
    /// system browser is not sent to the page, nor counted as a press on it.
    #[test]
    fn a_modal_dialog_takes_the_keyboard_from_the_page() {
        let ctx = egui::Context::default();
        let frame = |ctx: &egui::Context, modal: bool| {
            crate::ui::login::test_output(ctx.run_ui(egui::RawInput::default(), |ui| {
                if modal {
                    egui::Modal::new(egui::Id::unique("question")).show(ui.ctx(), |ui| ui.label("Open?"));
                }
            }));
        };
        frame(&ctx, true);
        assert!(keyboard_taken(&ctx), "the dialog of the last frame has the keyboard");
        let mut page = WebView {
            focused: true,
            ..Default::default()
        };
        let escape = winit::keyboard::KeyCode::Escape;
        assert!(!key(&mut page, keyboard_taken(&ctx), escape, true, false, true));
        assert_eq!(page.gesture, None, "Escape on the dialog is not a press on the page");
        assert!(!key(&mut page, keyboard_taken(&ctx), escape, false, false, true), "nor its release");
        frame(&ctx, false);
        frame(&ctx, false);
        assert!(!keyboard_taken(&ctx), "the dialog closed");
    }

    #[test]
    fn a_key_for_another_widget_is_not_a_press_on_the_page() {
        let ctx = egui::Context::default();
        let field = egui::Id::unique("another widget");
        let frame = |ctx: &egui::Context| {
            crate::ui::login::test_output(ctx.run_ui(egui::RawInput::default(), |ui| {
                let mut text = String::new();
                ui.add(egui::TextEdit::singleline(&mut text).id(field));
            }));
        };
        frame(&ctx);
        assert!(!keyboard_taken(&ctx), "nothing reads the keyboard yet");
        let mut page = WebView {
            focused: true,
            ..Default::default()
        };
        let enter = winit::keyboard::KeyCode::Enter;
        assert!(key(&mut page, keyboard_taken(&ctx), enter, true, false, true));
        assert!(page.gesture.is_some(), "a key the page gets is a press on it");
        assert!(key(&mut page, keyboard_taken(&ctx), enter, false, false, true));
        assert!(take_gesture(&mut page.gesture, Instant::now()));
        // the text field takes the keyboard; the page keeps its `focused`
        ctx.memory_mut(|m| m.request_focus(field));
        frame(&ctx);
        assert!(keyboard_taken(&ctx), "the field reads the keyboard");
        assert!(page.focused);
        assert!(!key(&mut page, keyboard_taken(&ctx), enter, true, false, true));
        assert_eq!(page.gesture, None, "the field's key is not the page's");
        // nor does a held key's repeat count, or a release
        ctx.memory_mut(|m| m.surrender_focus(field));
        frame(&ctx);
        assert!(!keyboard_taken(&ctx));
        key(&mut page, false, enter, true, true, true);
        key(&mut page, false, enter, false, false, true);
        assert_eq!(page.gesture, None);
    }

    /// Review of PR #5705: a dialog that opens while a key is down on the
    /// page (Enter on a link that opens a window) still lets its release
    /// through, so the page never keeps the key held; its other keys stay
    /// the dialog's.
    #[test]
    fn a_dialog_lets_the_page_release_its_key() {
        use winit::keyboard::KeyCode;
        let mut page = WebView {
            focused: true,
            ..Default::default()
        };
        assert!(key(&mut page, false, KeyCode::Enter, true, false, true));
        assert!(take_gesture(&mut page.gesture, Instant::now()));
        // the dialog opens: its own keys are not the page's
        assert!(!key(&mut page, true, KeyCode::Enter, true, true, true), "a repeat is the dialog's");
        assert!(!key(&mut page, true, KeyCode::Tab, true, false, true));
        assert!(!key(&mut page, true, KeyCode::Tab, false, false, true));
        assert_eq!(page.gesture, None, "nothing the dialog takes is a press on the page");
        // the release of the page's key goes to the page, once
        assert!(key(&mut page, true, KeyCode::Enter, false, false, true));
        assert_eq!(page.gesture, None, "a release is no press");
        assert!(!key(&mut page, true, KeyCode::Enter, false, false, true));
        // a closed browser forgets its keys
        assert!(key(&mut page, false, KeyCode::KeyA, true, false, true));
        page.close();
        assert!(!key(&mut page, true, KeyCode::KeyA, false, false, true));
    }

    /// Review of PR #5705: a Cut or a Copy the page never gets (Linux under
    /// X11, `media::keys::page_cuts`) is no press on it, while one it gets
    /// (an Edit command sent, or any other key) is.
    #[test]
    fn a_shortcut_the_page_never_gets_is_no_press() {
        use winit::keyboard::KeyCode;
        let mut page = WebView {
            focused: true,
            ..Default::default()
        };
        assert!(key(&mut page, false, KeyCode::KeyC, true, false, false));
        assert_eq!(page.gesture, None, "an unsent Copy");
        assert!(key(&mut page, false, KeyCode::KeyC, false, false, true));
        assert!(key(&mut page, false, KeyCode::KeyV, true, false, true));
        assert!(page.gesture.is_some(), "a Paste sent to the page");
    }

    /// Review of PR #5705: before login (the sign-up window), and until the
    /// app says it is in the world, the new windows stay unopened.
    #[test]
    fn new_windows_open_only_once_the_app_says_so() {
        let ctx = egui::Context::default();
        assert!(!new_windows_open(&ctx));
        set_new_windows_open(&ctx, true);
        assert!(new_windows_open(&ctx));
        set_new_windows_open(&ctx, false);
        assert!(!new_windows_open(&ctx));
    }

    #[test]
    fn custom_scheme_links_require_a_click_gesture() {
        assert_eq!(
            MediaEvent::clicked_url(&MediaEvent::ClickLinkNoFollow {
                url: "secondlife:///app/teleport/Aurora/12/34/56".into(),
                nav_type: "clicked".into(),
            }),
            Some("secondlife:///app/teleport/Aurora/12/34/56")
        );
        assert_eq!(
            MediaEvent::clicked_url(&MediaEvent::ClickLinkNoFollow {
                url: "secondlife:///app/teleport/Aurora/12/34/56".into(),
                nav_type: "navigated".into(),
            }),
            None
        );
        assert_eq!(
            MediaEvent::clicked_url(&MediaEvent::ClickLinkNoFollow {
                url: String::new(),
                nav_type: "clicked".into(),
            }),
            None
        );
    }

    #[test]
    fn only_the_trusted_page_sends_folder_commands() {
        let wear = |nav: &str| MediaEvent::ClickLinkNoFollow {
            url: "secondlife://app/wear_folder/?folder_name=Female%20body%20-%20A".into(),
            nav_type: nav.into(),
        };
        let page = "https://pages.example/v3.0/agni/vawp/index.html";
        let trusted = origin(page);
        let trusted = trusted.as_deref();
        let doc = |url: &str| origin(url);
        // clicked or run by the page's script, from the trusted site
        for nav in ["clicked", "navigated"] {
            let command = trusted_folder_command(&wear(nav), trusted, doc(page).as_deref()).expect("trusted page");
            assert_eq!(command.name.as_deref(), Some("Female body - A"));
        }
        // another site, or an untrusted browser: nothing worn
        assert_eq!(
            trusted_folder_command(&wear("clicked"), trusted, doc("https://other.example/").as_deref()),
            None
        );
        assert_eq!(
            trusted_folder_command(&wear("clicked"), trusted, doc("http://pages.example/").as_deref()),
            None
        );
        assert_eq!(trusted_folder_command(&wear("clicked"), None, doc(page).as_deref()), None);
        // no committed document (navigation under way): nothing is trusted
        assert_eq!(trusted_folder_command(&wear("navigated"), trusted, None), None);
        // any other link takes the usual path
        let teleport = MediaEvent::ClickLinkNoFollow {
            url: "secondlife:///app/teleport/Aurora/12/34/56".into(),
            nav_type: "clicked".into(),
        };
        assert_eq!(trusted_folder_command(&teleport, trusted, doc(page).as_deref()), None);
        assert_eq!(origin("file:///c:/page.html"), None);
    }

    #[test]
    fn clicked_teleport_slurl_uses_the_viewers_teleport_flow() {
        let action = clicked_link_action("secondlife:///app/teleport/Aurora%20Plaza/12/34/56");
        assert!(matches!(action, super::super::context::CtxAction::TeleportToPlace(region, pos)
            if region == "Aurora Plaza" && pos == glam::Vec3::new(12.0, 34.0, 56.0)));
    }

    #[test]
    fn clicked_map_slurl_opens_place_details() {
        let action = clicked_link_action("https://maps.secondlife.com/secondlife/Aurora%20Plaza/12/34/56");
        assert!(matches!(action, super::super::context::CtxAction::ShowPlaceInfo(region, pos)
            if region == "Aurora Plaza" && pos == glam::Vec3::new(12.0, 34.0, 56.0)));
    }

    #[test]
    fn clicked_http_links_keep_the_external_link_policy() {
        let action = clicked_link_action("https://example.org/");
        assert!(matches!(action, super::super::context::CtxAction::OpenUrl(url) if url == "https://example.org/"));
    }

    /// One frame of a page with a window over part of it. The page uses the
    /// same `read_web_pointer` that `WebView::show` sends to the plugin.
    struct PageFrame {
        page: egui::Rect,
        cover: egui::Rect,
        press: bool,
        release: bool,
        focus: Option<bool>,
        menu: bool,
        wheel: Option<i32>,
        /// Where the page saw the pointer move this frame.
        moved: Option<egui::Pos2>,
        contains_pointer: bool,
        layer_ok: bool,
    }

    fn show_page_and_cover(ui: &mut egui::Ui, cover_pos: egui::Pos2) -> PageFrame {
        let mut frame = PageFrame {
            page: egui::Rect::NOTHING,
            cover: egui::Rect::NOTHING,
            press: false,
            release: false,
            focus: None,
            menu: false,
            wheel: None,
            moved: None,
            contains_pointer: false,
            layer_ok: false,
        };
        let page = egui::Window::new("Chat")
            .id(egui::Id::unique("covered-web-view-page"))
            .fixed_pos(egui::pos2(24.0, 24.0))
            .collapsible(false)
            .show(ui.ctx(), |ui| {
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(360.0, 220.0), egui::Sense::click_and_drag());
                // the page's capture from one frame to the next, as `WebView` keeps it
                let capture = egui::Id::unique("covered-web-view-capture");
                let captured = ui.data(|d| d.get_temp::<bool>(capture).unwrap_or(false));
                let pointer = read_web_pointer(ui, &resp, rect, true, captured, 1);
                ui.data_mut(|d| d.insert_temp(capture, pointer.captured));
                let (contains_pointer, layer_ok) = ui.input(|i| i.pointer.interact_pos()).map_or((false, false), |pos| {
                    (resp.contains_pointer(), ui.ctx().layer_id_at(pos) == Some(ui.layer_id()))
                });
                (rect, pointer, contains_pointer, layer_ok)
            });
        if let Some((rect, pointer, contains_pointer, layer_ok)) = page.and_then(|page| page.inner) {
            frame.page = rect;
            frame.press = pointer.press;
            frame.release = pointer.release;
            frame.focus = pointer.focus;
            frame.menu = pointer.menu;
            frame.wheel = pointer.wheel;
            frame.moved = pointer.moved;
            frame.contains_pointer = contains_pointer;
            frame.layer_ok = layer_ok;
        }
        if let Some(cover) = egui::Window::new("Inventory")
            .id(egui::Id::unique("covered-web-view-window"))
            .fixed_pos(cover_pos)
            .fixed_size(egui::vec2(180.0, 120.0))
            .collapsible(false)
            .resizable(false)
            .show(ui.ctx(), |ui| {
                ui.label("Inventory");
            })
        {
            frame.cover = cover.response.rect;
        }
        frame
    }

    fn page_frame(frames: &mut crate::ui::widgets::elide_tests::Frames, events: Vec<egui::Event>, cover_pos: egui::Pos2) -> PageFrame {
        let mut shown = None;
        frames.run(events, |ui| {
            shown = Some(show_page_and_cover(ui, cover_pos));
        });
        shown.expect("the frame ran")
    }

    fn wheel_event() -> egui::Event {
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 1.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::default(),
        }
    }

    fn pointer_button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        }
    }

    fn secondary_button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::default(),
        }
    }

    /// A point of `page` that `cover` does not contain.
    fn uncovered_point(page: egui::Rect, cover: egui::Rect) -> Option<egui::Pos2> {
        let xs = [page.left() + 8.0, page.center().x, page.right() - 8.0];
        let ys = [page.top() + 8.0, page.center().y, page.bottom() - 8.0];
        ys.into_iter()
            .flat_map(|y| xs.map(|x| egui::pos2(x, y)))
            .find(|pos| page.contains(*pos) && !cover.contains(*pos))
    }

    #[test]
    fn covered_web_view_ignores_a_click_on_the_window_above() {
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        crate::theme::Theme::default().apply(&frames.ctx, 1.0);
        let mut cover_pos = egui::pos2(900.0, 640.0);
        let mut laid = page_frame(&mut frames, Vec::new(), cover_pos);
        assert!(laid.page.is_positive(), "the web view is drawn, got {:?}", laid.page);
        // Lay Inventory over the middle of the page and let that rect settle.
        cover_pos = laid.page.center() - egui::vec2(30.0, 24.0);
        for _ in 0..3 {
            laid = page_frame(&mut frames, Vec::new(), cover_pos);
        }
        let covered = laid.page.center();
        assert!(
            laid.page.contains(covered) && laid.cover.contains(covered),
            "Inventory must cover the page: page {:?} cover {:?} at {covered:?}",
            laid.page,
            laid.cover
        );
        let Some(open) = uncovered_point(laid.page, laid.cover) else {
            panic!(
                "the page must keep a point Inventory does not cover: page {:?} cover {:?}",
                laid.page, laid.cover
            );
        };

        page_frame(&mut frames, vec![egui::Event::PointerMoved(covered)], cover_pos);
        let press = page_frame(
            &mut frames,
            vec![egui::Event::PointerMoved(covered), pointer_button(covered, true)],
            cover_pos,
        );
        let release = page_frame(
            &mut frames,
            vec![egui::Event::PointerMoved(covered), pointer_button(covered, false)],
            cover_pos,
        );
        assert!(
            !press.press && !release.release && press.focus != Some(true),
            "a click on the window over the web view sent Down={down} Up={up} focus={focus:?} (contains_pointer={contains_pointer} layer_ok={layer_ok} page {page:?} cover {cover:?})",
            down = press.press,
            up = release.release,
            focus = press.focus,
            contains_pointer = press.contains_pointer,
            layer_ok = press.layer_ok,
            page = press.page,
            cover = press.cover,
        );
        let wheeled = page_frame(&mut frames, vec![egui::Event::PointerMoved(covered), wheel_event()], cover_pos);
        assert!(
            wheeled.wheel.is_none(),
            "a wheel over the covering window scrolled the page by {:?}",
            wheeled.wheel
        );

        page_frame(&mut frames, vec![egui::Event::PointerMoved(open)], cover_pos);
        let press = page_frame(
            &mut frames,
            vec![egui::Event::PointerMoved(open), pointer_button(open, true)],
            cover_pos,
        );
        let release = page_frame(
            &mut frames,
            vec![egui::Event::PointerMoved(open), pointer_button(open, false)],
            cover_pos,
        );
        assert!(
            press.press && release.release && press.focus == Some(true),
            "a click on the uncovered web view must send Down and Up and take focus, got Down={down} Up={up} focus={focus:?} (contains_pointer={contains_pointer} layer_ok={layer_ok})",
            down = press.press,
            up = release.release,
            focus = press.focus,
            contains_pointer = press.contains_pointer,
            layer_ok = press.layer_ok,
        );
        page_frame(&mut frames, vec![egui::Event::PointerMoved(open)], cover_pos);
        let wheeled = page_frame(&mut frames, vec![egui::Event::PointerMoved(open), wheel_event()], cover_pos);
        assert_eq!(
            wheeled.wheel,
            Some(-1),
            "a wheel on the uncovered web view must reach the page (contains_pointer={contains_pointer} layer_ok={layer_ok})",
            contains_pointer = wheeled.contains_pointer,
            layer_ok = wheeled.layer_ok,
        );
    }

    /// One frame of a page whose lower half is clipped away when `clip`
    /// (scrolled out of view): the point in that half, whether the page gets
    /// it, and the page's pointer decision.
    fn clipped_page_hit(
        frames: &mut crate::ui::widgets::elide_tests::Frames,
        events: Vec<egui::Event>,
        clip: bool,
    ) -> (egui::Pos2, bool, WebPointer) {
        let mut out = (egui::Pos2::ZERO, false, WebPointer::default());
        frames.run(events, |ui| {
            egui::Window::new("Chat")
                .id(egui::Id::unique("clipped-web-view"))
                .fixed_pos(egui::pos2(24.0, 24.0))
                .collapsible(false)
                .show(ui.ctx(), |ui| {
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(360.0, 220.0), egui::Sense::click_and_drag());
                    let below = egui::pos2(rect.center().x, rect.center().y + rect.height() * 0.25);
                    if clip {
                        ui.set_clip_rect(egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), rect.center().y)));
                    }
                    let pointer = read_web_pointer(ui, &resp, rect, true, false, 31);
                    out = (below, pointer_hits_web_view(ui, &resp, rect, below), pointer);
                });
        });
        out
    }

    #[test]
    fn covered_web_view_ignores_a_click_outside_its_clip() {
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        crate::theme::Theme::default().apply(&frames.ctx, 1.0);
        let (below, ..) = clipped_page_hit(&mut frames, Vec::new(), false);
        clipped_page_hit(&mut frames, vec![egui::Event::PointerMoved(below)], false);
        // the pointer on that point: the page gets it while it is in view…
        let (_, open, _) = clipped_page_hit(&mut frames, vec![egui::Event::PointerMoved(below)], false);
        assert!(open, "the point at {below:?} has to be on the page while nothing clips it");
        // …and not once the clip hides it
        let (_, clipped, _) = clipped_page_hit(&mut frames, vec![egui::Event::PointerMoved(below)], true);
        assert!(!clipped, "a click in the clipped-away part of a web view must not reach the page");
    }

    /// A right click in the clipped-away part of a page opens no menu; in
    /// view, it does.
    #[test]
    fn a_right_click_outside_the_clip_opens_no_menu() {
        let right_click = |clip: bool| {
            let mut frames = crate::ui::widgets::elide_tests::Frames::new();
            crate::theme::Theme::default().apply(&frames.ctx, 1.0);
            let (below, ..) = clipped_page_hit(&mut frames, Vec::new(), clip);
            clipped_page_hit(&mut frames, vec![egui::Event::PointerMoved(below)], clip);
            let (.., press) = clipped_page_hit(
                &mut frames,
                vec![egui::Event::PointerMoved(below), secondary_button(below, true)],
                clip,
            );
            let (.., release) = clipped_page_hit(
                &mut frames,
                vec![egui::Event::PointerMoved(below), secondary_button(below, false)],
                clip,
            );
            (press, release)
        };
        let (press, release) = right_click(false);
        assert!(!press.menu && release.menu, "the menu opens on the click, in view");
        assert_eq!(release.focus, Some(true));
        let (press, release) = right_click(true);
        assert!(!press.menu && !release.menu, "no menu for the clipped-away part");
        assert_eq!(release.focus, None);
    }

    /// One frame of two pages side by side, `a` and `b`, each a `WebView`'s
    /// pointer decision with its own token and capture, and optionally a
    /// window kept in front of everything (`Order::Foreground`) over `a`.
    struct TwoPages {
        a: egui::Rect,
        b: egui::Rect,
        a_pointer: WebPointer,
        b_pointer: WebPointer,
    }

    fn two_pages(frames: &mut crate::ui::widgets::elide_tests::Frames, events: Vec<egui::Event>, cover: Option<egui::Rect>) -> TwoPages {
        let mut out = TwoPages {
            a: egui::Rect::NOTHING,
            b: egui::Rect::NOTHING,
            a_pointer: WebPointer::default(),
            b_pointer: WebPointer::default(),
        };
        frames.run(events, |ui| {
            for (name, pos, token) in [
                ("Page A", egui::pos2(24.0, 24.0), 11u64),
                ("Page B", egui::pos2(460.0, 24.0), 12u64),
            ] {
                let shown = egui::Window::new(name)
                    .id(egui::Id::unique(name))
                    .fixed_pos(pos)
                    .collapsible(false)
                    .show(ui.ctx(), |ui| {
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(360.0, 220.0), egui::Sense::click_and_drag());
                        let key = egui::Id::unique(("two-pages-capture", token));
                        let captured = ui.data(|d| d.get_temp::<bool>(key).unwrap_or(false));
                        let pointer = read_web_pointer(ui, &resp, rect, true, captured, token);
                        ui.data_mut(|d| d.insert_temp(key, pointer.captured));
                        (rect, pointer)
                    });
                if let Some((rect, pointer)) = shown.and_then(|w| w.inner) {
                    if token == 11 {
                        (out.a, out.a_pointer) = (rect, pointer);
                    } else {
                        (out.b, out.b_pointer) = (rect, pointer);
                    }
                }
            }
            if let Some(cover) = cover {
                egui::Area::new(egui::Id::unique("two-pages-cover"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(cover.min)
                    .show(ui.ctx(), |ui| {
                        ui.allocate_exact_size(cover.size(), egui::Sense::click());
                    });
            }
        });
        out
    }

    /// The drag crosses a window that stays in front of the page (the press
    /// raises the page's own window, so a floater over it would no longer
    /// cover it): the page still follows, as with the Legacy Viewer's capture.
    #[test]
    fn a_drag_over_a_window_in_front_keeps_reaching_the_page() {
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        crate::theme::Theme::default().apply(&frames.ctx, 1.0);
        let laid = two_pages(&mut frames, Vec::new(), None);
        let cover = egui::Rect::from_center_size(laid.a.center(), egui::vec2(120.0, 80.0));
        two_pages(&mut frames, Vec::new(), Some(cover));
        let laid = two_pages(&mut frames, Vec::new(), Some(cover));
        let open = egui::pos2(laid.a.left() + 12.0, laid.a.top() + 12.0);
        let covered = laid.a.center();
        assert!(!cover.contains(open) && cover.contains(covered));
        // over the cover, before any press: not the page's
        let before = two_pages(&mut frames, vec![egui::Event::PointerMoved(covered)], Some(cover));
        assert_eq!(before.a_pointer.moved, None, "the window in front keeps the pointer");
        two_pages(&mut frames, vec![egui::Event::PointerMoved(open)], Some(cover));
        let press = two_pages(
            &mut frames,
            vec![egui::Event::PointerMoved(open), pointer_button(open, true)],
            Some(cover),
        );
        assert!(press.a_pointer.press);
        let over = two_pages(&mut frames, vec![egui::Event::PointerMoved(covered)], Some(cover));
        assert_eq!(
            over.a_pointer.moved,
            Some(covered),
            "the drag keeps moving the page under the window in front"
        );
        assert!(!over.a_pointer.hover, "(it is the capture, not a hover)");
        let release = two_pages(
            &mut frames,
            vec![egui::Event::PointerMoved(covered), pointer_button(covered, false)],
            Some(cover),
        );
        assert!(release.a_pointer.release && !release.a_pointer.captured);
    }

    /// A capture whose release never comes (the window lost the focus
    /// mid-drag: the button's release then never arrives) ends at once, with
    /// a release for the page, and the pointer is no longer the page's.
    #[test]
    fn a_capture_whose_release_never_comes_ends() {
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        crate::theme::Theme::default().apply(&frames.ctx, 1.0);
        two_pages(&mut frames, Vec::new(), None);
        let laid = two_pages(&mut frames, Vec::new(), None);
        let on_a = laid.a.center();
        let away = egui::pos2(laid.a.right() + 40.0, laid.a.bottom() + 120.0);
        two_pages(&mut frames, vec![egui::Event::PointerMoved(on_a)], None);
        let press = two_pages(&mut frames, vec![egui::Event::PointerMoved(on_a), pointer_button(on_a, true)], None);
        assert!(press.a_pointer.press && press.a_pointer.captured);
        frames.focused = false;
        let lost = two_pages(&mut frames, vec![egui::Event::WindowFocused(false)], None);
        assert!(lost.a_pointer.release, "the page gets the release it would never get");
        assert!(lost.a_pointer.missed_release, "at the place it last saw, not the live pointer");
        assert!(!lost.a_pointer.captured);
        frames.focused = true;
        let after = two_pages(
            &mut frames,
            vec![egui::Event::WindowFocused(true), egui::Event::PointerMoved(away)],
            None,
        );
        assert_eq!(after.a_pointer.moved, None, "the pointer is no longer the page's");
    }

    /// Review of PR #3599: a press on one page takes the keyboard from a page
    /// drawn after it, which the held-elsewhere return used to skip, so both
    /// kept the focus outline and the keys could go to the wrong page.
    #[test]
    fn a_press_on_one_page_takes_the_focus_from_the_other() {
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        crate::theme::Theme::default().apply(&frames.ctx, 1.0);
        two_pages(&mut frames, Vec::new(), None);
        let laid = two_pages(&mut frames, Vec::new(), None);
        let (on_a, on_b) = (laid.a.center(), laid.b.center());
        two_pages(&mut frames, vec![egui::Event::PointerMoved(on_b)], None);
        let on_page_b = two_pages(&mut frames, vec![egui::Event::PointerMoved(on_b), pointer_button(on_b, true)], None);
        assert_eq!(on_page_b.b_pointer.focus, Some(true));
        two_pages(
            &mut frames,
            vec![egui::Event::PointerMoved(on_b), pointer_button(on_b, false)],
            None,
        );
        two_pages(&mut frames, vec![egui::Event::PointerMoved(on_a)], None);
        // page A is drawn first and takes the press; page B, drawn after it,
        // is told it lost the focus
        let on_page_a = two_pages(&mut frames, vec![egui::Event::PointerMoved(on_a), pointer_button(on_a, true)], None);
        assert_eq!(on_page_a.a_pointer.focus, Some(true));
        assert_eq!(on_page_a.b_pointer.focus, Some(false), "the other page lets the keyboard go");
    }

    /// Review of PR #3599: a press that reaches a window without the system
    /// focus keeps its capture; only losing the focus ends it.
    #[test]
    fn a_capture_lasts_in_a_window_without_the_focus_until_the_focus_is_lost() {
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        crate::theme::Theme::default().apply(&frames.ctx, 1.0);
        frames.focused = false;
        two_pages(&mut frames, Vec::new(), None);
        let laid = two_pages(&mut frames, Vec::new(), None);
        let on_a = laid.a.center();
        two_pages(&mut frames, vec![egui::Event::PointerMoved(on_a)], None);
        let press = two_pages(&mut frames, vec![egui::Event::PointerMoved(on_a), pointer_button(on_a, true)], None);
        assert!(press.a_pointer.captured);
        let held = two_pages(&mut frames, vec![egui::Event::PointerMoved(on_a + egui::vec2(10.0, 0.0))], None);
        assert!(held.a_pointer.captured && !held.a_pointer.release, "still held, no early mouseup");
        let release = two_pages(&mut frames, vec![pointer_button(on_a + egui::vec2(10.0, 0.0), false)], None);
        assert!(
            release.a_pointer.release && !release.a_pointer.missed_release,
            "one release, the real one"
        );
    }

    /// Review of PR #3599: a capture whose page stops being drawn (closed,
    /// hidden, scrolled away) holds nothing meanwhile: drawn again with the
    /// button down for something else, it ends as a missed release, with no
    /// move to the live pointer before it.
    #[test]
    fn a_capture_ends_when_its_page_was_not_drawn() {
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        crate::theme::Theme::default().apply(&frames.ctx, 1.0);
        two_pages(&mut frames, Vec::new(), None);
        let laid = two_pages(&mut frames, Vec::new(), None);
        let on_a = laid.a.center();
        two_pages(&mut frames, vec![egui::Event::PointerMoved(on_a)], None);
        let press = two_pages(&mut frames, vec![egui::Event::PointerMoved(on_a), pointer_button(on_a, true)], None);
        assert!(press.a_pointer.captured);
        // two frames where the pages are not drawn, the button still down
        frames.run(Vec::new(), |_| {});
        frames.run(Vec::new(), |_| {});
        let back = two_pages(&mut frames, vec![egui::Event::PointerMoved(on_a + egui::vec2(5.0, 5.0))], None);
        assert!(back.a_pointer.release && back.a_pointer.missed_release, "the old capture ends");
        assert_eq!(back.a_pointer.moved, None, "no move before the missed release");
        assert!(!back.a_pointer.captured);
    }

    /// Review of PR #3599, round 3: page A held, then hidden; the button goes
    /// up meanwhile and page B is clicked. A drawn again while the button is
    /// down for something else does not take back its old capture.
    #[test]
    fn a_hidden_page_does_not_take_back_its_capture_after_another_page_was_clicked() {
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        crate::theme::Theme::default().apply(&frames.ctx, 1.0);
        two_pages(&mut frames, Vec::new(), None);
        let laid = two_pages(&mut frames, Vec::new(), None);
        let (on_a, on_b) = (laid.a.center(), laid.b.center());
        let away = egui::pos2(laid.a.left() + 10.0, laid.a.bottom() + 150.0);
        two_pages(&mut frames, vec![egui::Event::PointerMoved(on_a)], None);
        let press = two_pages(&mut frames, vec![egui::Event::PointerMoved(on_a), pointer_button(on_a, true)], None);
        assert!(press.a_pointer.captured);
        // A hidden: the button goes up, then a click on B alone
        let only_b = |frames: &mut crate::ui::widgets::elide_tests::Frames, events: Vec<egui::Event>| {
            let mut got = WebPointer::default();
            frames.run(events, |ui| {
                egui::Window::new("Page B")
                    .id(egui::Id::unique("Page B"))
                    .fixed_pos(egui::pos2(460.0, 24.0))
                    .collapsible(false)
                    .show(ui.ctx(), |ui| {
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(360.0, 220.0), egui::Sense::click_and_drag());
                        let key = egui::Id::unique(("two-pages-capture", 12u64));
                        let captured = ui.data(|d| d.get_temp::<bool>(key).unwrap_or(false));
                        got = read_web_pointer(ui, &resp, rect, true, captured, 12);
                        ui.data_mut(|d| d.insert_temp(key, got.captured));
                    });
            });
            got
        };
        only_b(&mut frames, vec![pointer_button(on_a, false)]);
        only_b(&mut frames, vec![egui::Event::PointerMoved(on_b)]);
        let click = only_b(&mut frames, vec![egui::Event::PointerMoved(on_b), pointer_button(on_b, true)]);
        assert!(click.press);
        only_b(&mut frames, vec![pointer_button(on_b, false)]);
        // a press in the world, held while A is drawn again
        let back = two_pages(&mut frames, vec![egui::Event::PointerMoved(away), pointer_button(away, true)], None);
        assert!(back.a_pointer.release && back.a_pointer.missed_release, "the old capture ends");
        assert_eq!(back.a_pointer.moved, None, "no move toward the world press");
        assert!(!back.a_pointer.captured);
        let after = two_pages(&mut frames, vec![egui::Event::PointerMoved(away + egui::vec2(30.0, 0.0))], None);
        assert_eq!(after.a_pointer, WebPointer::default(), "nothing of that press reaches A");
    }

    /// Review of PR #3599, round 3: during a hold, a list drawn before the
    /// page does not scroll under the wheel, even with egui spreading each
    /// notch over the next frames; without a hold it does.
    #[test]
    fn a_held_page_keeps_the_wheel_from_a_list_drawn_before_it() {
        let scrolled = |hold: bool| {
            let mut frames = crate::ui::widgets::elide_tests::Frames::new();
            crate::theme::Theme::default().apply(&frames.ctx, 1.0);
            let mut offset = 0.0;
            let mut page = egui::Rect::NOTHING;
            let mut pointer = WebPointer::default();
            // the list first, then the page, in one frame, as Inventory is
            // drawn before the Web browser
            let mut run = |frames: &mut crate::ui::widgets::elide_tests::Frames, events: Vec<egui::Event>| {
                frames.run(events, |ui| {
                    hold_wheel(ui.ctx());
                    egui::Window::new("List")
                        .id(egui::Id::unique("List"))
                        .fixed_pos(egui::pos2(24.0, 320.0))
                        .fixed_size(egui::vec2(200.0, 120.0))
                        .collapsible(false)
                        .show(ui.ctx(), |ui| {
                            let out = crate::ui::scroll_area::ScrollArea::vertical().show(ui, |ui| {
                                for n in 0..200 {
                                    ui.label(format!("Row {n}"));
                                }
                            });
                            offset = out.state.clamped_offset().y;
                        });
                    egui::Window::new("Page A")
                        .id(egui::Id::unique("Page A"))
                        .fixed_pos(egui::pos2(24.0, 24.0))
                        .collapsible(false)
                        .show(ui.ctx(), |ui| {
                            let (rect, resp) = ui.allocate_exact_size(egui::vec2(360.0, 220.0), egui::Sense::click_and_drag());
                            let key = egui::Id::unique(("wheel-page", 11u64));
                            let captured = ui.data(|d| d.get_temp::<bool>(key).unwrap_or(false));
                            pointer = read_web_pointer(ui, &resp, rect, true, captured, 11);
                            ui.data_mut(|d| d.insert_temp(key, pointer.captured));
                            page = rect;
                        });
                });
                (page, pointer.captured)
            };
            run(&mut frames, Vec::new());
            let (laid, _) = run(&mut frames, Vec::new());
            let over_list = egui::pos2(84.0, 400.0);
            if hold {
                let on_page = laid.center();
                run(&mut frames, vec![egui::Event::PointerMoved(on_page)]);
                let (_, held) = run(&mut frames, vec![egui::Event::PointerMoved(on_page), pointer_button(on_page, true)]);
                assert!(held, "the page holds the pointer");
            }
            run(&mut frames, vec![egui::Event::PointerMoved(over_list)]);
            // (a notch down: the list starts at its top)
            let down = egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: egui::vec2(0.0, -1.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: egui::Modifiers::default(),
            };
            for _ in 0..4 {
                run(&mut frames, vec![egui::Event::PointerMoved(over_list), down.clone()]);
            }
            for _ in 0..30 {
                run(&mut frames, vec![egui::Event::PointerMoved(over_list)]);
            }
            if hold {
                let (_, held) = run(&mut frames, Vec::new());
                assert!(held, "still held at the end");
            }
            offset
        };
        assert!(scrolled(false) > 1.0, "the wheel scrolls the list when no page is held");
        assert_eq!(scrolled(true), 0.0, "and not while a page holds the pointer");
    }

    /// While one page holds the pointer, another page gets none of it: no
    /// move, no wheel, no release it never had the press of.
    #[test]
    fn only_the_page_holding_the_pointer_gets_it() {
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        crate::theme::Theme::default().apply(&frames.ctx, 1.0);
        two_pages(&mut frames, Vec::new(), None);
        let laid = two_pages(&mut frames, Vec::new(), None);
        let (on_a, on_b) = (laid.a.center(), laid.b.center());
        assert!(!laid.a.intersects(laid.b), "the two pages side by side: {:?} {:?}", laid.a, laid.b);
        two_pages(&mut frames, vec![egui::Event::PointerMoved(on_a)], None);
        two_pages(&mut frames, vec![egui::Event::PointerMoved(on_a), pointer_button(on_a, true)], None);
        let over_b = two_pages(&mut frames, vec![egui::Event::PointerMoved(on_b), wheel_event()], None);
        assert_eq!(over_b.a_pointer.moved, Some(on_b), "the holder follows the pointer");
        assert!(over_b.a_pointer.wheel.is_some(), "and takes the wheel");
        assert_eq!(over_b.b_pointer, WebPointer::default(), "the other page gets nothing");
        let release = two_pages(
            &mut frames,
            vec![egui::Event::PointerMoved(on_b), pointer_button(on_b, false)],
            None,
        );
        assert!(release.a_pointer.release, "the release is the holder's");
        assert!(!release.a_pointer.missed_release, "a release seen goes where the pointer is");
        assert!(!release.b_pointer.release, "the other page had no press");
        // the hold over: the other page gets its pointer again
        let after = two_pages(&mut frames, vec![egui::Event::PointerMoved(on_b + egui::vec2(4.0, 0.0))], None);
        assert!(after.b_pointer.hover && after.a_pointer.moved.is_none());
    }

    /// A press on the page holds the pointer until its release, as the
    /// Legacy Viewer's mouse capture does: the moves of a drag that crosses
    /// a window over the page or leaves it still reach the page, and so does
    /// the release; after it, a move outside the page is not the page's.
    #[test]
    fn a_drag_from_the_page_keeps_reaching_it_until_released() {
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        crate::theme::Theme::default().apply(&frames.ctx, 1.0);
        let mut cover_pos = egui::pos2(900.0, 640.0);
        let mut laid = page_frame(&mut frames, Vec::new(), cover_pos);
        cover_pos = laid.page.center() - egui::vec2(30.0, 24.0);
        for _ in 0..3 {
            laid = page_frame(&mut frames, Vec::new(), cover_pos);
        }
        let covered = laid.page.center();
        let open = uncovered_point(laid.page, laid.cover).expect("a point of the page the window leaves");
        let away = egui::pos2(laid.page.right() + 40.0, open.y);
        page_frame(&mut frames, vec![egui::Event::PointerMoved(open)], cover_pos);
        let press = page_frame(
            &mut frames,
            vec![egui::Event::PointerMoved(open), pointer_button(open, true)],
            cover_pos,
        );
        assert!(press.press, "the press on the page reaches it");
        // the drag crosses the place the other window covered (the press
        // raised the page's window above it, so that is plain hover; a
        // window that stays in front is `a_drag_over_a_window_in_front_…`),
        // then leaves the page
        let over = page_frame(&mut frames, vec![egui::Event::PointerMoved(covered)], cover_pos);
        assert_eq!(over.moved, Some(covered));
        let out = page_frame(&mut frames, vec![egui::Event::PointerMoved(away)], cover_pos);
        assert_eq!(out.moved, Some(away), "a drag out of the page keeps moving it");
        // released outside the page: the page still gets its mouseup
        let release = page_frame(
            &mut frames,
            vec![egui::Event::PointerMoved(away), pointer_button(away, false)],
            cover_pos,
        );
        assert!(release.release, "the release of a drag that left the page reaches it");
        // the capture is over: a move out of the page is no longer the
        // page's (the press raised its window, so the point the other
        // window covered is now on the page)
        let after = page_frame(&mut frames, vec![egui::Event::PointerMoved(away + egui::vec2(8.0, 0.0))], cover_pos);
        assert_eq!(after.moved, None, "after the release, a move out of the page is not the page's");
    }

    /// A right click on the page opens its menu and gives it the keyboard;
    /// one on the window over the page opens nothing; a left click still
    /// sends Down and Up and opens no menu, and a right click sends neither.
    #[test]
    fn a_right_click_opens_the_menu_on_the_page_not_on_the_window_above() {
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        crate::theme::Theme::default().apply(&frames.ctx, 1.0);
        let mut cover_pos = egui::pos2(900.0, 640.0);
        let mut laid = page_frame(&mut frames, Vec::new(), cover_pos);
        cover_pos = laid.page.center() - egui::vec2(30.0, 24.0);
        for _ in 0..3 {
            laid = page_frame(&mut frames, Vec::new(), cover_pos);
        }
        let covered = laid.page.center();
        assert!(laid.cover.contains(covered), "Inventory covers the middle of the page");
        let open = uncovered_point(laid.page, laid.cover).expect("a point of the page the window leaves");
        let right_click = |frames: &mut crate::ui::widgets::elide_tests::Frames, at: egui::Pos2| {
            page_frame(frames, vec![egui::Event::PointerMoved(at)], cover_pos);
            let press = page_frame(frames, vec![egui::Event::PointerMoved(at), secondary_button(at, true)], cover_pos);
            let release = page_frame(frames, vec![egui::Event::PointerMoved(at), secondary_button(at, false)], cover_pos);
            (press, release)
        };

        let (press, release) = right_click(&mut frames, covered);
        assert!(
            !press.menu && !release.menu && release.focus.is_none(),
            "a right click on the window over the page opened its menu={} or took the keyboard {:?}",
            release.menu,
            release.focus
        );

        let (press, release) = right_click(&mut frames, open);
        assert!(release.menu, "a right click on the uncovered page opens its menu");
        assert!(!press.menu, "on the click, not on the press");
        assert_eq!(release.focus, Some(true), "and gives the page the keyboard");
        assert!(
            !press.press && !press.release && !release.press && !release.release,
            "the right button sends the page no Down nor Up"
        );

        page_frame(&mut frames, vec![egui::Event::PointerMoved(open)], cover_pos);
        let press = page_frame(
            &mut frames,
            vec![egui::Event::PointerMoved(open), pointer_button(open, true)],
            cover_pos,
        );
        let release = page_frame(
            &mut frames,
            vec![egui::Event::PointerMoved(open), pointer_button(open, false)],
            cover_pos,
        );
        assert!(
            press.press && release.release && press.focus == Some(true),
            "a left click is unchanged"
        );
        assert!(!press.menu && !release.menu, "and opens no menu");
    }

    /// A disabled page (under another window, `ui/signup.rs`) opens no menu.
    #[test]
    fn a_disabled_page_opens_no_menu() {
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        crate::theme::Theme::default().apply(&frames.ctx, 1.0);
        let run = |frames: &mut crate::ui::widgets::elide_tests::Frames, events: Vec<egui::Event>, enabled: bool| {
            let mut out = (egui::Rect::NOTHING, WebPointer::default());
            frames.run(events, |ui| {
                egui::Window::new("Sign up")
                    .id(egui::Id::unique("disabled-web-view"))
                    .fixed_pos(egui::pos2(24.0, 24.0))
                    .collapsible(false)
                    .show(ui.ctx(), |ui| {
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(360.0, 220.0), egui::Sense::click_and_drag());
                        out = (rect, read_web_pointer(ui, &resp, rect, enabled, false, 41));
                    });
            });
            out
        };
        run(&mut frames, Vec::new(), true);
        let (page, _) = run(&mut frames, Vec::new(), true);
        let at = page.center();
        for enabled in [false, true] {
            run(&mut frames, vec![egui::Event::PointerMoved(at)], enabled);
            run(
                &mut frames,
                vec![egui::Event::PointerMoved(at), secondary_button(at, true)],
                enabled,
            );
            let (_, release) = run(
                &mut frames,
                vec![egui::Event::PointerMoved(at), secondary_button(at, false)],
                enabled,
            );
            assert_eq!(release.menu, enabled, "enabled={enabled}");
        }
    }

    /// A right click on one page takes the keyboard from the other, drawn
    /// after it (the same frame) or before it (the next one); while one
    /// page holds the pointer, a right click on the other opens nothing.
    #[test]
    fn a_right_click_on_one_page_takes_the_keyboard_from_the_other() {
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        crate::theme::Theme::default().apply(&frames.ctx, 1.0);
        two_pages(&mut frames, Vec::new(), None);
        let laid = two_pages(&mut frames, Vec::new(), None);
        let (on_a, on_b) = (laid.a.center(), laid.b.center());
        // on A, drawn first: B lets the keyboard go in the same frame
        two_pages(&mut frames, vec![egui::Event::PointerMoved(on_a)], None);
        two_pages(
            &mut frames,
            vec![egui::Event::PointerMoved(on_a), secondary_button(on_a, true)],
            None,
        );
        let on_page_a = two_pages(
            &mut frames,
            vec![egui::Event::PointerMoved(on_a), secondary_button(on_a, false)],
            None,
        );
        assert!(on_page_a.a_pointer.menu && !on_page_a.b_pointer.menu);
        assert_eq!(on_page_a.a_pointer.focus, Some(true));
        assert_eq!(on_page_a.b_pointer.focus, Some(false), "the other page lets the keyboard go");
        // on B, drawn after it: A lets it go at the next frame
        two_pages(&mut frames, vec![egui::Event::PointerMoved(on_b)], None);
        two_pages(
            &mut frames,
            vec![egui::Event::PointerMoved(on_b), secondary_button(on_b, true)],
            None,
        );
        let on_page_b = two_pages(
            &mut frames,
            vec![egui::Event::PointerMoved(on_b), secondary_button(on_b, false)],
            None,
        );
        assert!(on_page_b.b_pointer.menu && !on_page_b.a_pointer.menu);
        assert_eq!(on_page_b.b_pointer.focus, Some(true));
        let next = two_pages(&mut frames, vec![egui::Event::PointerMoved(on_b)], None);
        assert_eq!(next.a_pointer.focus, Some(false), "page A, drawn before, lets it go a frame later");
        assert_eq!(next.b_pointer.focus, None, "page B keeps it");
        for _ in 0..2 {
            let later = two_pages(&mut frames, vec![egui::Event::PointerMoved(on_b)], None);
            assert_eq!((later.a_pointer.focus, later.b_pointer.focus), (None, None), "once only");
        }
        // A holds the pointer: a right click on B is not B's
        two_pages(&mut frames, vec![egui::Event::PointerMoved(on_a)], None);
        two_pages(&mut frames, vec![egui::Event::PointerMoved(on_a), pointer_button(on_a, true)], None);
        two_pages(
            &mut frames,
            vec![egui::Event::PointerMoved(on_b), secondary_button(on_b, true)],
            None,
        );
        let held = two_pages(
            &mut frames,
            vec![egui::Event::PointerMoved(on_b), secondary_button(on_b, false)],
            None,
        );
        assert!(
            !held.b_pointer.menu && !held.a_pointer.menu,
            "no menu while page A holds the pointer"
        );
    }

    #[test]
    fn the_menu_offers_the_link_under_the_pointer() {
        let id = egui::Id::unique("page-menu");
        let pos = egui::pos2(10.0, 20.0);
        let none = PageMenu::new(id, pos, None, None);
        assert_eq!((none.copy_link, none.open_link), (None, None), "no link: Cut, Copy and Paste only");
        let blank = PageMenu::new(id, pos, Some("  "), None);
        assert_eq!((blank.copy_link, blank.open_link), (None, None));
        let web = PageMenu::new(id, pos, Some("https://example.org/a?b=c#d"), None);
        assert_eq!(web.copy_link.as_deref(), Some("https://example.org/a?b=c#d"));
        assert_eq!(web.open_link.as_deref(), Some("https://example.org/a?b=c#d"));
        let http = PageMenu::new(id, pos, Some("http://example.org/"), None);
        assert_eq!(http.open_link.as_deref(), Some("http://example.org/"));
        // copied, but only a web page goes to the system browser
        for link in [
            "secondlife:///app/agent/3d6181b0-6a4b-97ef-18d8-722652995cf1/about",
            "mailto:someone@example.org",
            "file:///c:/page.html",
            "javascript:alert(1)",
        ] {
            let menu = PageMenu::new(id, pos, Some(link), None);
            assert_eq!(menu.copy_link.as_deref(), Some(link));
            assert_eq!(menu.open_link, None, "{link} is not opened outside");
        }
    }

    /// One frame of the page's menu, open at `pos`: the texts painted and
    /// where, the entry chosen, and whether this frame's pointer is on the
    /// menu.
    fn menu_frame(
        frames: &mut crate::ui::widgets::elide_tests::Frames,
        events: Vec<egui::Event>,
        menu: &PageMenu,
    ) -> (Vec<(String, egui::Rect)>, Option<PageAction>, bool) {
        let p = crate::theme::Theme::default().palette();
        let mut chosen = None;
        let texts = frames.run(events, |ui| {
            crate::ui::menu::context_menu_at(ui, menu.id, menu.pos, &p, |ui| chosen = page_menu(ui, &p, menu));
        });
        let on_menu = pointer_on_menu(&frames.ctx, menu.id);
        (texts.into_iter().map(|t| (t.source, t.rect)).collect(), chosen, on_menu)
    }

    /// Search's page writes the session id in its links: neither entry gives
    /// it to the clipboard or to the system browser, as its new windows do
    /// not (`handed_over`).
    #[test]
    fn the_menu_gives_no_session_id_away() {
        let session = uuid::Uuid::from_u128(0x3d6181b0_6a4b_97ef_18d8_722652995cf1);
        let link = format!("https://search.example.org/?q=shop&sid={session}&back={}", session.simple());
        let menu = |redact| PageMenu::new(egui::Id::unique("page-menu-session"), egui::Pos2::ZERO, Some(&link), redact);
        let search = menu(Some(Some(session)));
        assert_eq!(search.copy_link.as_deref(), Some("https://search.example.org/?q=shop&back="));
        assert_eq!(search.open_link, search.copy_link);
        // the session not known yet: `sid` goes all the same
        let early = menu(Some(None)).copy_link.expect("still a link");
        assert!(!early.contains("sid="), "{early}");
        // another browser's links are left as they are
        assert_eq!(menu(None).copy_link.as_deref(), Some(link.as_str()));
    }

    /// A menu left open while the page loads another document closes: its
    /// Paste would go to the next page, and its link is the last one's.
    #[test]
    fn a_new_document_closes_the_menu() {
        let link = Some("https://example.org/a");
        let mut menu = Some(PageMenu::new(egui::Id::unique("page-menu-document"), egui::Pos2::ZERO, link, None));
        let (mut document, mut location) = (origin("https://example.org/"), "https://example.org/".to_owned());
        begin_document(&mut document, &mut None, &mut menu, &mut location, String::new());
        assert_eq!(menu, None);
    }

    /// Cut, Copy and Paste of the menu count as a press on the page, as their
    /// shortcuts do (`WebView::key_sent`): once, and however old the last
    /// press is.
    #[test]
    fn an_edit_of_the_menu_is_a_press_on_the_page() {
        let t0 = Instant::now();
        let later = t0 + GESTURE_WINDOW + std::time::Duration::from_secs(1);
        let mut old = Some(t0);
        assert!(!take_gesture(&mut old, later), "the last press is too old");
        let (mut focused, mut gesture) = (false, Some(t0));
        edit_chosen(&mut focused, &mut gesture, later);
        assert!(focused, "the page has the keyboard");
        assert!(take_gesture(&mut gesture, later), "the page may open a window");
        assert!(!take_gesture(&mut gesture, later), "one only");
    }

    #[test]
    fn the_menu_shows_the_link_entries_over_a_link_only() {
        let labels = |link: Option<&str>| {
            let mut frames = crate::ui::widgets::elide_tests::Frames::new();
            crate::theme::Theme::default().apply(&frames.ctx, 1.0);
            let menu = PageMenu::new(egui::Id::unique("page-menu-labels"), egui::pos2(200.0, 200.0), link, None);
            egui::Popup::open_id(&frames.ctx, menu.id);
            let mut texts = Vec::new();
            for _ in 0..3 {
                (texts, ..) = menu_frame(&mut frames, Vec::new(), &menu);
            }
            texts.into_iter().map(|(text, _)| text).collect::<Vec<_>>()
        };
        let edit = [
            aurora_i18n::tr!("common-cut"),
            aurora_i18n::tr!("common-copy-2"),
            aurora_i18n::tr!("common-paste"),
        ];
        let copy_link = aurora_i18n::tr!("web-view-copy-link-address");
        let open_link = aurora_i18n::tr!("web-view-open-link-external");
        let plain = labels(None);
        assert!(edit.iter().all(|l| plain.iter().any(|t| t == l)), "Cut, Copy and Paste: {plain:?}");
        assert!(!plain.iter().any(|t| t == copy_link || t == open_link), "no link entry: {plain:?}");
        let web = labels(Some("https://example.org/"));
        let at = |label: &str| web.iter().position(|t| t == label);
        assert!(
            at(copy_link) < at(open_link) && at(open_link) < at(edit[0]),
            "link entries first: {web:?}"
        );
        assert!(edit.iter().all(|l| at(l).is_some()));
        let app = labels(Some("secondlife:///app/agent/3d6181b0-6a4b-97ef-18d8-722652995cf1/about"));
        assert!(app.iter().any(|t| t == copy_link) && !app.iter().any(|t| t == open_link), "{app:?}");
    }

    /// The press that picks an entry is on the menu (the page keeps the
    /// keyboard, `pointer_on_menu`), and the entry under the click is the
    /// one chosen.
    #[test]
    fn a_click_on_the_menu_picks_its_entry() {
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        crate::theme::Theme::default().apply(&frames.ctx, 1.0);
        let link = "https://example.org/page";
        let menu = PageMenu::new(egui::Id::unique("page-menu-click"), egui::pos2(200.0, 200.0), Some(link), None);
        egui::Popup::open_id(&frames.ctx, menu.id);
        let mut texts = Vec::new();
        for _ in 0..3 {
            (texts, ..) = menu_frame(&mut frames, Vec::new(), &menu);
        }
        let area = frames.ctx.read_response(menu.id).expect("the menu is drawn").rect;
        let copy_link = aurora_i18n::tr!("web-view-copy-link-address");
        let first = texts
            .iter()
            .find(|(text, _)| text == copy_link)
            .map(|(_, rect)| rect.center())
            .expect("Copy link address is drawn");
        assert!(area.contains(first));
        let (_, _, beside) = menu_frame(
            &mut frames,
            vec![egui::Event::PointerMoved(area.max + egui::vec2(20.0, 20.0))],
            &menu,
        );
        assert!(!beside, "a point beside the menu is not on it");
        // the first entry, "Copy link address"
        menu_frame(&mut frames, vec![egui::Event::PointerMoved(first)], &menu);
        let (_, chosen, on_menu) = menu_frame(
            &mut frames,
            vec![egui::Event::PointerMoved(first), pointer_button(first, true)],
            &menu,
        );
        assert!(on_menu, "the press is on the menu");
        assert_eq!(chosen, None);
        let (_, chosen, _) = menu_frame(
            &mut frames,
            vec![egui::Event::PointerMoved(first), pointer_button(first, false)],
            &menu,
        );
        assert_eq!(chosen, Some(PageAction::CopyLink(link.to_owned())));
    }

    #[test]
    fn late_cookie_recovery_keeps_the_in_flight_destination() {
        // A committed page (location) while a new navigation is loading (url).
        let url = "https://marketplace.secondlife.com/p/item/42";
        let location = "https://marketplace.secondlife.com/";
        assert_eq!(
            late_cookie_target(url, location, true),
            url,
            "in-flight navigation: reload the destination, not the stale committed page"
        );
        // A settled page: keep the page the resident is on.
        assert_eq!(
            late_cookie_target(url, location, false),
            location,
            "settled page: reload the current committed page"
        );
        // Before any page commits, fall back to the requested URL.
        assert_eq!(late_cookie_target(url, "", false), url);
    }
}
