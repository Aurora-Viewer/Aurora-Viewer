// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterpreference.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Preferences › Network and cache › Proxy: port of LLFloaterPreferenceProxy
//! (indra/newview/llfloaterpreference.cpp, floater_preferences_proxy.xml,
//! originally LGPL 2.1).
//!
//! - The settings take effect at the next start, as in the Legacy Viewer
//!   ("Proxy settings take effect after you restart"): the rule of every
//!   connection is installed once, before the first one (`crate::proxy`).
//! - The SOCKS 5 user name and password go to the OS credential store
//!   (`crate::credentials`), never to the settings. The password is never
//!   read back into the window; saving it is an explicit button.
//! - Stricter than the Legacy Viewer: voice (WebRTC) and the media plugins
//!   (the web browser without the HTTP proxy, the video plugin always) cannot
//!   go through these proxies and show the real address, so they are off while
//!   a proxy is on, unless the user turns them back on after a warning and a
//!   confirmation (`Direct`, `direct_modal`).

use super::super::cx::{Cx, Nothing, field};
use super::super::{OptionsUi, SLIDER_W};
use crate::settings::Settings;
use crate::theme::Palette;
use crate::ui::widgets::{self, ActionKind, action_button};
use aurora_net::{AnchorSubject, ExtraAnchors};
use aurora_proxy::{Endpoint, HttpProxyType, SocksAuth};
use egui::{RichText, Vec2};

/// The window's state for the credentials (the store is read once, for the
/// user name alone).
#[derive(Default)]
pub struct ProxyPage {
    loaded: bool,
    username: String,
    password: String,
    status: Status,
    /// The direct connection waiting for its confirmation.
    confirm: Option<Direct>,
    /// The authentication went back to None: the saved credentials are
    /// removed when the window closes (the Legacy Viewer removes them on OK).
    forget_on_close: bool,
    /// New credentials were saved: they apply at the next start.
    credentials_saved: bool,
    /// The extra trust anchors, read from the PEM they were described from:
    /// parsing and hashing the certificates is not free, so it is redone
    /// only when the value differs or a date has passed (`described`).
    extra_ca: Option<(String, ExtraAnchors)>,
    /// The same for the anchors this viewer installed at startup, while
    /// they are not the setting's (`still_in_use`).
    extra_ca_in_use: Option<(String, ExtraAnchors)>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Status {
    #[default]
    Unknown,
    Saved,
    Missing,
    Failed,
}

/// What may connect around the proxy once the user confirms it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Direct {
    Voice,
    Media,
}

impl Direct {
    fn get(self, s: &mut Settings) -> &mut bool {
        match self {
            Direct::Voice => &mut s.proxy.direct_voice,
            Direct::Media => &mut s.proxy.direct_media,
        }
    }

    /// The confirmation's title, text, button and icon.
    fn confirm(self) -> [&'static str; 4] {
        use aurora_i18n::tr;
        match self {
            Direct::Voice => [
                tr!("ui-options-proxy-direct-voice-confirm-title"),
                tr!("ui-options-proxy-direct-voice-confirm-text"),
                tr!("ui-options-proxy-direct-voice-confirm"),
                "microphone-filled",
            ],
            Direct::Media => [
                tr!("ui-options-proxy-direct-media-confirm-title"),
                tr!("ui-options-proxy-direct-media-confirm-text"),
                tr!("ui-options-proxy-direct-media-confirm"),
                "player-play-filled",
            ],
        }
    }
}

/// The longest host the rule takes (`Endpoint::new`).
const HOST_CHARS: usize = 253;

/// The width of a direct row's switch and warning.
const DIRECT_W: f32 = 260.0;

pub fn group(cx: &mut Cx) {
    use aurora_i18n::tr;
    let p = cx.p;
    cx.group(tr!("ui-options-proxy"), |cx| {
        cx.note(tr!("ui-options-proxy-restart-note"));
        if crate::proxy::restart_needed(&cx.s.proxy) || cx.st.proxy.credentials_saved {
            cx.note(tr!("ui-options-proxy-restart-needed"));
        }
        // the HTTP proxy of the web pages (BrowserProxyEnabled)
        let web_on = cx.s.proxy.web_enabled;
        cx.keywords("proxy http");
        cx.toggle(
            tr!("ui-options-proxy-web"),
            tr!("ui-options-proxy-web-help"),
            &field!(proxy.web_enabled),
        );
        cx.subs(!web_on, |cx| {
            cx.row(
                tr!("ui-options-proxy-address"),
                tr!("ui-options-proxy-web-address-help"),
                &field!(proxy.web_host),
                |ui, s| host_field(ui, &p, &mut s.proxy.web_host, s.proxy.web_port, s.proxy.web_enabled),
            );
            cx.row(
                tr!("ui-options-proxy-port"),
                tr!("ui-options-proxy-port-help"),
                &field!(proxy.web_port),
                |ui, s| port_field(ui, &mut s.proxy.web_port),
            );
        });
        // the SOCKS 5 proxy of the circuits (Socks5ProxyEnabled)
        let socks_on = cx.s.proxy.socks_enabled;
        cx.keywords("proxy socks socks5");
        cx.toggle(
            tr!("ui-options-proxy-socks"),
            tr!("ui-options-proxy-socks-help"),
            &field!(proxy.socks_enabled),
        );
        cx.subs(!socks_on, |cx| {
            cx.row(
                tr!("ui-options-proxy-address"),
                tr!("ui-options-proxy-socks-address-help"),
                &field!(proxy.socks_host),
                |ui, s| host_field(ui, &p, &mut s.proxy.socks_host, s.proxy.socks_port, s.proxy.socks_enabled),
            );
            cx.row(
                tr!("ui-options-proxy-port"),
                tr!("ui-options-proxy-port-help"),
                &field!(proxy.socks_port),
                |ui, s| port_field(ui, &mut s.proxy.socks_port),
            );
            cx.row_with(
                tr!("ui-options-proxy-auth"),
                tr!("ui-options-proxy-auth-help"),
                &field!(proxy.socks_auth),
                |ui, s, st, _| {
                    let mut changed = false;
                    ui.vertical(|ui| {
                        for (auth, label) in [
                            (SocksAuth::None, tr!("ui-options-proxy-auth-none")),
                            (SocksAuth::UserPass, tr!("ui-options-proxy-auth-userpass")),
                        ] {
                            if widgets::radio(ui, &p, s.proxy.socks_auth == auth, label).clicked() && s.proxy.socks_auth != auth {
                                s.proxy.socks_auth = auth;
                                changed = true;
                            }
                        }
                    });
                    if changed {
                        // LLFloaterPreferenceProxy::saveSettings: credentials
                        // no longer used are removed from the store, once
                        // the window closes (a misclick loses nothing)
                        st.proxy.forget_on_close = s.proxy.socks_auth == SocksAuth::None;
                    }
                    changed
                },
            );
            if cx.s.proxy.socks_auth == SocksAuth::UserPass {
                cx.link_as("proxy.credentials").below().row_with(
                    tr!("ui-options-proxy-credentials"),
                    tr!("ui-options-proxy-credentials-help"),
                    &Nothing,
                    |ui, _, st, _| {
                        credentials(ui, &p, st);
                        false
                    },
                );
            }
        });
        // the viewer's other HTTP traffic (HttpProxyType); a choice whose
        // proxy is off is greyed, as the Legacy Viewer's radio buttons
        cx.keywords("proxy http socks");
        cx.row(
            tr!("ui-options-proxy-http-type"),
            tr!("ui-options-proxy-http-type-help"),
            &field!(proxy.http_type),
            |ui, s| {
                let mut changed = false;
                let current = s.proxy.effective_http_type();
                ui.vertical(|ui| {
                    for (kind, label, allowed) in [
                        (HttpProxyType::None, tr!("ui-options-proxy-http-none"), true),
                        (HttpProxyType::Web, tr!("ui-options-proxy-http-web"), s.proxy.web_enabled),
                        (HttpProxyType::Socks, tr!("ui-options-proxy-http-socks"), s.proxy.socks_enabled),
                    ] {
                        let clicked = ui
                            .add_enabled_ui(allowed, |ui| widgets::radio(ui, &p, current == kind, label).clicked())
                            .inner;
                        if clicked && s.proxy.http_type != kind {
                            s.proxy.http_type = kind;
                            changed = true;
                        }
                    }
                });
                changed
            },
        );
        // Aurora's own: voice and media do not go through the proxy
        cx.greyed(!cx.s.proxy.any_proxy());
        cx.keywords("proxy voice webrtc");
        direct_row(
            cx,
            Direct::Voice,
            [
                tr!("ui-options-proxy-direct-voice"),
                tr!("ui-options-proxy-direct-voice-help"),
                tr!("ui-options-proxy-direct-voice-warning"),
            ],
            &field!(proxy.direct_voice),
        );
        cx.keywords("proxy media video web browser");
        direct_row(
            cx,
            Direct::Media,
            [
                tr!("ui-options-proxy-direct-media"),
                tr!("ui-options-proxy-direct-media-help"),
                tr!("ui-options-proxy-direct-media-warning"),
            ],
            &field!(proxy.direct_media),
        );
        // not about a proxy: the greying above stops here
        cx.greyed(false);
        extra_anchors(cx);
    });
}

/// The extra simulator trust anchors a companion program added
/// (`proxy.extra_ca_pem`), read-only, with one button that removes them all.
/// The row exists only while there is something to show: the viewer never
/// adds an anchor itself, and the program can add them again. A value with
/// neither an anchor nor an ignored entry (only comment lines, such as the
/// fences a program left) has none. The setting stays declared when the row
/// is off, so the search, the reset and the coverage test still see it.
///
/// The anchors this viewer installed at startup stay in the row until it
/// closes, whatever the setting holds since (`in_use_row`): removed here,
/// they serve until then, and a settings file that could not be read after
/// the install leaves the setting empty while they serve. Also while one is
/// outside its dates: the verifier keeps it, trusts it again as soon as its
/// dates hold (a start date reached, a clock corrected), and does not close
/// the connections it secured, so the row says so instead of going
/// (`outside_notice`), under the setting's list too while the setting is
/// the value installed.
/// The row then says whether the next start installs them again
/// (`NextStart`).
fn extra_anchors(cx: &mut Cx) {
    use aurora_i18n::tr;
    let p = cx.p;
    let listed = !cx.s.proxy.extra_ca_pem.trim().is_empty() && worth_a_row(described(&mut cx.st.proxy.extra_ca, &cx.s.proxy.extra_ca_pem));
    let in_use = in_use_row(
        &mut cx.st.proxy.extra_ca_in_use,
        aurora_net::installed_extra_anchors(),
        &cx.s.proxy.extra_ca_pem,
    );
    if !listed && in_use.is_none() {
        cx.track(&field!(proxy.extra_ca_pem));
        return;
    }
    cx.below().keywords("proxy certificate authority tls ca trust").row_with(
        tr!("ui-options-proxy-extra-ca"),
        tr!("ui-options-proxy-extra-ca-help"),
        &field!(proxy.extra_ca_pem),
        |ui, s, st, _| {
            let mut remove = false;
            ui.vertical(|ui| {
                if listed {
                    let found = described(&mut st.proxy.extra_ca, &s.proxy.extra_ca_pem);
                    anchor_lines(ui, &p, found);
                    // the entries themselves, not the log's summary lines;
                    // without the anchors kept outside their dates, which
                    // are not ignored and have their own line
                    let ignored = found.ignored_entries();
                    if ignored > 0 {
                        ui.label(
                            RichText::new(tr!("ui-options-proxy-extra-ca-refused", count = ignored))
                                .size(11.5)
                                .color(p.warn),
                        );
                    }
                    let of_installed = s.proxy.extra_ca_pem == aurora_net::installed_extra_anchors();
                    outside_lines(ui, &p, found.outside_dates(), of_installed);
                    ui.add_space(2.0);
                    remove = action_button(
                        ui,
                        &p,
                        "trash-filled",
                        tr!("ui-options-proxy-extra-ca-remove"),
                        ActionKind::FlatDanger,
                        Vec2::new(0.0, 26.0),
                    )
                    .clicked();
                }
                if let Some(installed) = in_use {
                    if listed {
                        ui.add_space(4.0);
                    }
                    ui.label(RichText::new(tr!("ui-options-proxy-extra-ca-in-use")).size(11.5).color(p.warn));
                    let found = described(&mut st.proxy.extra_ca_in_use, installed);
                    anchor_lines(ui, &p, found);
                    // the lines list the anchors within their dates only
                    outside_lines(ui, &p, found.outside_dates(), true);
                    // the setting may hold other anchors, or some of these (it
                    // is read again after the install, and the file may have
                    // changed in between): then nothing was removed
                    let other = described(&mut st.proxy.extra_ca, &s.proxy.extra_ca_pem);
                    let replaced = kept(other.anchors.len(), other.outside_dates());
                    let next = NextStart::of(replaced, s.save_blocked, s.extra_ca_saved());
                    let color = if next == NextStart::Gone { p.muted } else { p.warn };
                    ui.add(egui::Label::new(RichText::new(next.text()).size(11.5).color(color)).wrap());
                }
            });
            // applies at the next start, like the rest of the page: the
            // note at the top says so once the value differs from the one in use
            if remove {
                s.proxy.extra_ca_pem.clear();
            }
            remove
        },
    );
}

/// One line per anchor: its subject, and its fingerprint in short.
fn anchor_lines(ui: &mut egui::Ui, p: &Palette, found: &ExtraAnchors) {
    use aurora_i18n::tr;
    for anchor in &found.anchors {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(subject_label(&anchor.subject)).size(12.5).color(p.ink));
            // the full SHA-256 is what a user compares with the
            // companion program's own display
            ui.label(
                RichText::new(short_fingerprint(&anchor.sha256))
                    .monospace()
                    .size(11.5)
                    .color(p.muted),
            )
            .on_hover_text(tr!("ui-options-proxy-extra-ca-fingerprint", fingerprint = anchor.sha256.as_str()));
        });
    }
}

/// Under a list, the anchors of its value that are outside their dates
/// (`outside` of them): they are not in the list, and not among the
/// ignored entries either, since they are trusted once their dates hold.
/// Under a list of the value installed (`of_installed`), also that the
/// connections one secured earlier are not closed ([`outside_notice`]).
fn outside_lines(ui: &mut egui::Ui, p: &Palette, outside: usize, of_installed: bool) {
    use aurora_i18n::tr;
    fn line(ui: &mut egui::Ui, p: &Palette, text: impl Into<String>) {
        ui.add(egui::Label::new(RichText::new(text).size(11.5).color(p.warn)).wrap());
    }
    if outside == 0 {
        return;
    }
    line(ui, p, tr!("ui-options-proxy-extra-ca-outside", count = outside));
    if outside_notice(of_installed, outside) {
        line(ui, p, tr!("ui-options-proxy-extra-ca-in-use-earlier"));
    }
}

/// The value this viewer installed its anchors from (`installed`,
/// aurora-net's `installed_extra_anchors`) while it is not the setting's
/// `value`: the verifier trusts them until the viewer closes, so the row
/// lists them from the verifier's side, not from a setting that no longer
/// holds them. None when nothing was installed, or the setting still is the
/// value installed (the row then lists it once).
fn still_in_use<'a>(installed: &'a str, value: &str) -> Option<&'a str> {
    (!installed.is_empty() && installed != value).then_some(installed)
}

/// [`still_in_use`], for a value the verifier keeps an anchor of
/// ([`kept`]).
fn in_use_row<'a>(slot: &mut Option<(String, ExtraAnchors)>, installed: &'a str, value: &str) -> Option<&'a str> {
    still_in_use(installed, value).filter(|installed| {
        let found = described(slot, installed);
        kept(found.anchors.len(), found.outside_dates())
    })
}

/// Whether the verifier keeps an anchor of a value installed: one within
/// its dates (`trusted`), or one outside them (`outside`, aurora-net's
/// `ExtraAnchors::outside_dates`), which it trusts again once its dates
/// hold and whose earlier connections are not closed. The dates alone do
/// not say whether such an anchor served (the clock may have been
/// corrected), so the row stays for any. An entry that is not kept (a
/// damaged block) gives no row.
fn kept(trusted: usize, outside: usize) -> bool {
    trusted > 0 || outside > 0
}

/// Whether a list says that a connection secured earlier by an anchor now
/// outside its dates can stay in use: `outside` of them, in a list of the
/// value installed (`of_installed`). Never under the setting's list while
/// it is another value: its anchors outside their dates may never have
/// been installed.
fn outside_notice(of_installed: bool, outside: usize) -> bool {
    of_installed && outside > 0
}

/// Whether the next start installs again the anchors still in use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NextStart {
    /// The setting holds anchors of its own, which may be some of those in
    /// use: nothing says they are gone. The next start installs what the
    /// file holds then, whichever they are.
    Replaced,
    /// settings.json holds the setting as it is here, without them
    /// (`Settings::extra_ca_saved`). The file is shared and written whole:
    /// the text says that another viewer running with them writes them back
    /// when it saves.
    Gone,
    /// The file does not hold it yet: no save since the change (Preferences
    /// save when they close), or a write refused or still under way.
    Unsaved,
    /// This session writes no settings (settings.json could not be read at
    /// the start, `Settings::save_blocked`): the file is as it was.
    NotSaving,
}

impl NextStart {
    fn of(replaced: bool, save_blocked: bool, saved: bool) -> NextStart {
        if replaced {
            NextStart::Replaced
        } else if save_blocked {
            NextStart::NotSaving
        } else if saved {
            NextStart::Gone
        } else {
            NextStart::Unsaved
        }
    }

    fn text(self) -> &'static str {
        use aurora_i18n::tr;
        match self {
            NextStart::Replaced => tr!("ui-options-proxy-extra-ca-replaced"),
            NextStart::Gone => tr!("ui-options-proxy-extra-ca-gone"),
            NextStart::Unsaved => tr!("ui-options-proxy-extra-ca-unsaved"),
            NextStart::NotSaving => tr!("ui-options-proxy-extra-ca-not-saving"),
        }
    }
}

/// The anchors of `pem`, described again only when it is not the value they
/// were last described from, or when an authority of it has entered or left
/// its dates since: the verifier checks them at each connection, and the row
/// says what it does now.
fn described<'a>(slot: &'a mut Option<(String, ExtraAnchors)>, pem: &str) -> &'a ExtraAnchors {
    if slot.as_ref().is_none_or(|(from, found)| from != pem || found.outdated()) {
        *slot = Some((pem.to_owned(), aurora_net::describe_extra_anchors(pem)));
    }
    &slot.get_or_insert_with(Default::default).1
}

/// Whether the value holds an anchor to show or an entry to report.
fn worth_a_row(found: &ExtraAnchors) -> bool {
    !found.anchors.is_empty() || found.refused_entries() > 0
}

/// An anchor's subject in the user's language: the reader's English
/// placeholders are for the log only.
fn subject_label(subject: &AnchorSubject) -> &str {
    use aurora_i18n::tr;
    match subject {
        AnchorSubject::Named(name) => name,
        AnchorSubject::NoName => tr!("ui-options-proxy-extra-ca-no-name"),
        AnchorSubject::Unreadable => tr!("ui-options-proxy-extra-ca-unreadable"),
    }
}

/// The first four pairs of a SHA-256 ("AB:CD:EF:01:…"): enough to tell the
/// anchors apart in a line, the whole value being on hover.
fn short_fingerprint(sha256: &str) -> String {
    const PAIRS: usize = 4;
    let mut pairs = sha256.split(':');
    let head: Vec<&str> = pairs.by_ref().take(PAIRS).collect();
    let cut = pairs.next().is_some();
    format!("{}{}", head.join(":"), if cut { "…" } else { "" })
}

/// A switch that lets `direct` connect around the proxy: turned off at once,
/// turned on only once its warning is confirmed (`direct_modal`); the warning
/// stays written beside it.
fn direct_row(cx: &mut Cx, direct: Direct, [label, hint, warning]: [&str; 3], f: &super::super::cx::F<bool>) {
    let p = cx.p;
    cx.wide().row_with(label, hint, f, |ui, s, st, _| {
        let mut on = *direct.get(s);
        let mut changed = false;
        // one width for both rows, the switch at its right end: the two
        // switches line up with each other and with the page's other ones
        ui.vertical(|ui| {
            ui.set_width(DIRECT_W);
            let switched = ui
                .with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    widgets::switch(ui, &p, &mut on).changed()
                })
                .inner;
            if switched {
                if on {
                    st.proxy.confirm = Some(direct);
                } else {
                    *direct.get(s) = false;
                    changed = true;
                }
            }
            ui.add(egui::Label::new(RichText::new(warning).size(11.5).color(p.warn)).wrap());
        });
        changed
    });
}

/// A proxy's host, and why the rule would refuse it while its proxy is on.
fn host_field(ui: &mut egui::Ui, p: &Palette, host: &mut String, port: u16, enabled: bool) -> bool {
    let mut changed = false;
    ui.vertical(|ui| {
        changed = ui
            .add(
                egui::TextEdit::singleline(host)
                    .desired_width(SLIDER_W + 60.0)
                    .char_limit(HOST_CHARS),
            )
            .changed();
        if enabled && Endpoint::new(host, port).is_none() {
            ui.label(
                RichText::new(aurora_i18n::tr!("ui-options-proxy-invalid-host"))
                    .size(11.5)
                    .color(p.danger),
            );
        }
    });
    changed
}

fn port_field(ui: &mut egui::Ui, port: &mut u16) -> bool {
    ui.add(
        egui::DragValue::new(port)
            .custom_parser(aurora_i18n::parse_number)
            .range(1..=u16::MAX)
            .speed(1.0),
    )
    .changed()
}

/// The user name and password of the SOCKS 5 proxy, kept in the credential
/// store by the Save button.
fn credentials(ui: &mut egui::Ui, p: &Palette, st: &mut OptionsUi) {
    use aurora_i18n::tr;
    let page = &mut st.proxy;
    if !page.loaded {
        page.loaded = true;
        match crate::credentials::proxy_username() {
            Some(username) => {
                page.username = username;
                page.status = Status::Saved;
            }
            None => page.status = Status::Missing,
        }
    }
    ui.vertical(|ui| {
        egui::Grid::new("proxy_credentials")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                ui.label(tr!("ui-options-proxy-username"));
                ui.add(
                    egui::TextEdit::singleline(&mut page.username)
                        .desired_width(SLIDER_W)
                        .char_limit(255),
                );
                ui.end_row();
                ui.label(tr!("ui-options-proxy-password"));
                ui.add(
                    egui::TextEdit::singleline(&mut page.password)
                        .password(true)
                        .desired_width(SLIDER_W)
                        .char_limit(255)
                        .hint_text(if page.status == Status::Saved {
                            tr!("ui-options-proxy-password-kept")
                        } else {
                            ""
                        }),
                );
                ui.end_row();
            });
        ui.horizontal(|ui| {
            let ready = !page.username.is_empty() && !page.password.is_empty();
            let save = ui
                .add_enabled_ui(ready, |ui| {
                    action_button(
                        ui,
                        p,
                        "device-floppy-filled",
                        tr!("ui-options-proxy-save"),
                        ActionKind::Flat,
                        Vec2::new(0.0, 26.0),
                    )
                    .clicked()
                })
                .inner;
            if save {
                page.status = if crate::credentials::store_proxy(&page.username, &page.password) {
                    page.credentials_saved = true;
                    Status::Saved
                } else {
                    Status::Failed
                };
                // not kept in the window once saved
                page.password.clear();
            }
            let (text, color) = match page.status {
                Status::Saved => (tr!("ui-options-proxy-credentials-saved"), p.muted),
                Status::Missing => (tr!("ui-options-proxy-credentials-missing"), p.warn),
                Status::Failed => (tr!("ui-options-proxy-credentials-failed"), p.danger),
                Status::Unknown => ("", p.muted),
            };
            ui.label(RichText::new(text).size(11.5).color(color));
        });
    });
}

/// Each frame of the window: the direct connection's confirmation, and the
/// credentials removed once the window closes with no authentication.
pub fn frame(ctx: &egui::Context, p: &Palette, s: &mut Settings, st: &mut OptionsUi, open: bool) {
    if !open && std::mem::take(&mut st.proxy.forget_on_close) && s.proxy.socks_auth == SocksAuth::None {
        crate::credentials::forget_proxy();
        st.proxy.loaded = false;
    }
    direct_modal(ctx, p, s, st, open);
}

/// Asked before voice or media may connect directly while a proxy is on.
fn direct_modal(ctx: &egui::Context, p: &Palette, s: &mut Settings, st: &mut OptionsUi, open: bool) {
    let Some(direct) = st.proxy.confirm.filter(|_| open) else {
        st.proxy.confirm = None;
        return;
    };
    let [title, text, button, icon] = direct.confirm();
    let modal = widgets::Modal::new(egui::Id::unique("options_proxy_direct")).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.label(RichText::new(title).size(15.0).strong().color(p.ink));
        ui.add_space(6.0);
        crate::ui::widgets::dialog_text(ui, RichText::new(text).size(12.5).color(p.muted));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let size = Vec2::new(0.0, 26.0);
            if action_button(ui, p, icon, button, ActionKind::Danger, size).clicked() {
                *direct.get(s) = true;
                st.proxy.confirm = None;
            }
            if action_button(ui, p, "x", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, size).clicked() {
                st.proxy.confirm = None;
            }
        });
    });
    if modal.should_close() {
        st.proxy.confirm = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fingerprint_is_cut_after_four_pairs() {
        let full = (0..32).map(|i| format!("{:02X}", i * 7)).collect::<Vec<_>>().join(":");
        assert_eq!(short_fingerprint(&full), "00:07:0E:15…");
        assert_eq!(short_fingerprint("AB:CD:EF:01"), "AB:CD:EF:01");
        assert_eq!(short_fingerprint(""), "");
    }

    #[test]
    fn the_anchors_are_described_again_only_when_the_value_changes() {
        let mut slot = None;
        assert!(described(&mut slot, "no certificate here").anchors.is_empty());
        // the same value: the stored description, not a new one
        let kept = aurora_net::Refusal {
            reason: "kept".to_owned(),
            entries: 1,
        };
        slot.as_mut().expect("described").1.refused.push(kept.clone());
        assert!(described(&mut slot, "no certificate here").refused.contains(&kept));
        // another value: described again
        let broken = "-----BEGIN CERTIFICATE-----
AAAA
-----END CERTIFICATE-----
";
        assert!(!described(&mut slot, broken).refused.is_empty());
        assert!(!described(&mut slot, broken).refused.contains(&kept));
        assert_eq!(slot.as_ref().map(|(from, _)| from.as_str()), Some(broken));
    }

    #[test]
    fn extra_ca_row_only_for_an_anchor_or_an_ignored_entry() {
        // the fences a companion program left once its block was removed
        let fences = "# ---- companion proxy: added automatically ----\n# ---- end companion proxy ----\n";
        assert!(!worth_a_row(&aurora_net::describe_extra_anchors(fences)));
        assert!(!worth_a_row(&aurora_net::describe_extra_anchors("")));
        // something to report
        assert!(worth_a_row(&aurora_net::describe_extra_anchors("not a certificate")));
        let broken = "-----BEGIN CERTIFICATE-----\n!\n-----END CERTIFICATE-----\n".repeat(100);
        let found = aurora_net::describe_extra_anchors(&broken);
        assert!(worth_a_row(&found));
        // the count shown is the entries, not the log's summary lines
        assert_eq!(found.refused_entries(), 100);
        assert!(found.refused.len() < 100);
    }

    #[test]
    fn extra_ca_installed_anchors_stay_listed_while_they_are_not_the_settings() {
        let installed = "-----BEGIN CERTIFICATE-----\nMIIBinstalled\n-----END CERTIFICATE-----\n";
        // the usual case: the setting is the value installed, listed once
        assert_eq!(still_in_use(installed, installed), None);
        // nothing installed: nothing in use, whatever the setting holds
        assert_eq!(still_in_use("", ""), None);
        assert_eq!(still_in_use("", installed), None);
        // removed here (Remove all), or a settings file that could not be
        // read after the install (the defaults, an empty value): still in use
        assert_eq!(still_in_use(installed, ""), Some(installed));
        // another value in the setting: both are shown
        assert_eq!(still_in_use(installed, "# another value\n"), Some(installed));
        // this process installed nothing: the row of an empty setting is off
        assert_eq!(aurora_net::installed_extra_anchors(), "");
    }

    #[test]
    fn extra_ca_installed_row_follows_what_the_verifier_keeps() {
        // an anchor within its dates, or one outside them (expired, or not
        // valid yet; counted by aurora-net, tested there with dated
        // certificates): the row of the value installed stays
        assert!(kept(1, 0));
        assert!(kept(0, 1));
        assert!(!kept(0, 0));
        // an entry refused for its format is not kept: no row for it
        let damaged = "not a certificate";
        let found = aurora_net::describe_extra_anchors(damaged);
        assert!(found.anchors.is_empty() && found.refused_entries() > 0);
        assert_eq!(found.outside_dates(), 0);
        let mut slot = None;
        assert_eq!(in_use_row(&mut slot, damaged, ""), None);
        assert_eq!(in_use_row(&mut slot, "# nothing\n", ""), None);
        // the line about dates: under the installed list, and under the
        // setting's only while the setting is the value installed
        assert!(outside_notice(true, 1));
        assert!(!outside_notice(true, 0));
        assert!(!outside_notice(false, 1));
        for text in [
            aurora_i18n::tr!("ui-options-proxy-extra-ca-outside", count = 1).to_string(),
            aurora_i18n::tr!("ui-options-proxy-extra-ca-outside", count = 2).to_string(),
            aurora_i18n::tr!("ui-options-proxy-extra-ca-in-use-earlier").to_string(),
        ] {
            assert!(!text.is_empty() && !text.contains("ui-options"), "{text}");
        }
    }

    #[test]
    fn extra_ca_row_says_whether_the_next_start_installs_them_again() {
        // the file holds the setting without them: gone at the next start
        assert_eq!(NextStart::of(false, false, true), NextStart::Gone);
        // not in the file yet (Preferences still open, a write refused or
        // under way): the file still holds them
        assert_eq!(NextStart::of(false, false, false), NextStart::Unsaved);
        // a session that writes no settings
        assert_eq!(NextStart::of(false, true, false), NextStart::NotSaving);
        assert_eq!(NextStart::of(false, true, true), NextStart::NotSaving);
        // the setting holds anchors of its own, perhaps some of those in
        // use: never "removed" nor "gone", whatever was saved
        for (save_blocked, saved) in [(false, false), (false, true), (true, false), (true, true)] {
            assert_eq!(NextStart::of(true, save_blocked, saved), NextStart::Replaced);
        }
        let texts = [NextStart::Replaced, NextStart::Gone, NextStart::Unsaved, NextStart::NotSaving].map(NextStart::text);
        assert!(texts.iter().all(|text| !text.is_empty() && !text.starts_with("ui-options")));
        let distinct: std::collections::HashSet<_> = texts.iter().collect();
        assert_eq!(distinct.len(), texts.len());
    }

    #[test]
    fn extra_ca_placeholder_subjects_are_translated() {
        assert_eq!(subject_label(&AnchorSubject::Named("CN=Proxy".into())), "CN=Proxy");
        assert_eq!(
            subject_label(&AnchorSubject::NoName),
            aurora_i18n::tr!("ui-options-proxy-extra-ca-no-name")
        );
        assert_eq!(
            subject_label(&AnchorSubject::Unreadable),
            aurora_i18n::tr!("ui-options-proxy-extra-ca-unreadable")
        );
        assert_ne!(subject_label(&AnchorSubject::NoName), subject_label(&AnchorSubject::Unreadable));
    }
}
