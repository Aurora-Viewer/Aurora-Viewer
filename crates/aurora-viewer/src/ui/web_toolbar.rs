// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterwebcontent.cpp, newview/llfloaterwebcontent.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llfloatermarketplace.cpp, newview/llfloatermarketplace.h
//     Copyright (C) 2011, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/skins/default/xui/en/floater_web_content.xml,
//   newview/skins/default/xui/en/floater_marketplace.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The navigation bar and status line of the web windows: the `nav_controls`
//! and `status_bar` panels that LLFloaterWebContent (indra/newview/
//! llfloaterwebcontent.cpp, originally LGPL 2.1) gives the web browser
//! (floater_web_content.xml) and the Marketplace (floater_marketplace.xml,
//! LLFloaterMarketplace derives from it). Back, forward, stop (while a page
//! loads), reload, the window's home, the padlock of a secure page
//! (media_secure_lock_flag), the address field, its list of visited
//! addresses (the `address` combo box) and "open in the system browser"
//! (popexternal); under the page, the link under the pointer and the load
//! progress.
//!
//! The address field shows the page until it is edited; Enter goes to what
//! was typed (onEnterAddress), through `web_browser::normalize_address`, so
//! a script or another scheme typed there goes nowhere. A choice in the list
//! goes there at once, as the combo box's commit does. The list holds the
//! addresses this window showed, whole, then the account's visited ones
//! (`url_history`), as the combo box gets the history when the floater is
//! built and each new address as it is shown (set_current_url). Aurora
//! difference: the newest come first, where the combo box adds the window's
//! own at the end, and the window's own are kept to the same 10 as the
//! history.

use super::url_history::UrlHistory;
use super::web_browser::{external_address, is_secure, normalize_address};
use super::web_view::WebView;
use super::widgets::{self, ActionKind};
use crate::theme::Palette;
use egui::{Rect, RichText, Vec2};

/// A menu row longer than this is cut: a search address can run to
/// hundreds of characters.
const ROW_CHARS: usize = 90;

/// The address field of one window.
#[derive(Default)]
pub struct AddressBar {
    /// The address being typed, until Enter or leaving the field.
    edit: Option<String>,
    /// Give the field the keyboard on the next frame (the web browser's
    /// address bar has it when the floater opens).
    pub focus: bool,
    /// The page last recorded: set_current_url runs once per new address.
    seen: String,
    /// The pages this window showed, whole, newest first.
    visited: Vec<String>,
}

/// The rows of the address list: the window's own pages, then the account's
/// visited addresses it does not already list.
pub fn choices(visited: &[String], history: &[String]) -> Vec<String> {
    let mut list: Vec<String> = visited.to_vec();
    for url in history {
        if !list.contains(url) {
            list.push(url.clone());
        }
    }
    list
}

/// `url` as a menu row: cut at [`ROW_CHARS`] characters.
fn row_label(url: &str) -> String {
    if url.chars().count() <= ROW_CHARS {
        return url.to_owned();
    }
    let mut cut: String = url.chars().take(ROW_CHARS - 1).collect();
    cut.push('…');
    cut
}

impl AddressBar {
    /// set_current_url: a new address shown by the page goes in the window's
    /// list and the account's history.
    fn record(&mut self, location: &str, history: &mut UrlHistory) {
        if location.is_empty() || location == self.seen {
            return;
        }
        self.seen = location.to_owned();
        history.visit(location);
        if external_address(location).is_some() {
            self.visited.retain(|known| known != location);
            self.visited.insert(0, location.to_owned());
            self.visited.truncate(super::url_history::MAX);
        }
    }

    /// The bar over the page. `home` is where the home button goes (the
    /// window's own page), `home_tip` its tooltip.
    pub fn toolbar(&mut self, ui: &mut egui::Ui, p: &Palette, web: &mut WebView, home: &str, home_tip: &str, history: &mut UrlHistory) {
        self.record(&web.location.clone(), history);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let running = web.running();
            if widgets::icon_button(ui, p, "arrow-left", aurora_i18n::tr!("search-web-back"), running) {
                web.back();
            }
            if widgets::icon_button(ui, p, "arrow-right", aurora_i18n::tr!("search-web-forward"), running) {
                web.forward();
            }
            if widgets::icon_button(
                ui,
                p,
                "player-stop-filled",
                aurora_i18n::tr!("web-browser-stop"),
                running && web.loading,
            ) {
                web.stop();
                // onClickStop: the stop button goes even when the browser
                // sends no NavigateComplete
                web.loading = false;
            }
            if widgets::icon_button(ui, p, "reload", aurora_i18n::tr!("search-web-reload"), running) {
                web.reload();
            }
            if widgets::icon_button(ui, p, "home-filled", home_tip, true) {
                self.edit = None;
                web.navigate_again(home);
            }
            let external = Vec2::new(0.0, 22.0);
            let label = aurora_i18n::tr!("search-web-open-external");
            // the open-in-browser button and the list's arrow
            let reserve = ui
                .painter()
                .layout_no_wrap(label.to_owned(), egui::FontId::proportional(12.5), p.ink)
                .size()
                .x
                + 86.0;
            let shown = if web.location.is_empty() {
                home.to_owned()
            } else {
                web.location.clone()
            };
            // the lock of an https page (media_secure_lock_flag)
            let secure = is_secure(&shown);
            let (lock, lock_resp) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
            let icon = if secure { "lock-filled" } else { "lock-open" };
            let tip = if secure {
                aurora_i18n::tr!("web-browser-secure")
            } else {
                aurora_i18n::tr!("web-browser-not-secure")
            };
            if let Some(t) = super::icons::global(icon) {
                ui.painter().image(
                    t.id(),
                    lock,
                    Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    if secure { p.success } else { p.muted },
                );
            }
            lock_resp.on_hover_text(tip);
            // the address follows the page until it is edited
            let mut address = self.edit.clone().unwrap_or_else(|| shown.clone());
            let field = ui
                .add(
                    egui::TextEdit::singleline(&mut address)
                        .desired_width((ui.available_width() - reserve).max(120.0))
                        .font(egui::FontId::proportional(12.0)),
                )
                .on_hover_text(aurora_i18n::tr!("web-browser-address"));
            if std::mem::take(&mut self.focus) {
                field.request_focus();
            }
            if field.changed() {
                self.edit = Some(address.clone());
            }
            if field.lost_focus() {
                if ui.input(|i| i.key_pressed(egui::Key::Enter))
                    && let Some(url) = normalize_address(&address)
                {
                    web.navigate_again(&url);
                }
                self.edit = None;
            }
            // the combo box's list: a choice goes there at once
            let rows = choices(&self.visited, history.entries());
            let mut picked = None;
            widgets::icon_menu(ui, p, "chevron-down", aurora_i18n::tr!("web-browser-history"), |ui| {
                if rows.is_empty() {
                    super::menu::item_if(ui, p, "history", aurora_i18n::tr!("web-browser-history-empty"), false);
                }
                for url in &rows {
                    if super::menu::item(ui, p, "history", &row_label(url)) {
                        picked = Some(url.clone());
                    }
                }
            });
            if let Some(url) = picked.as_deref().and_then(normalize_address) {
                self.edit = None;
                web.navigate_again(&url);
            }
            // the page itself, in the system browser (loadURLExternal): a web
            // page only, then the checks of a clicked link (a dangerous or
            // unknown site asks first, as in Search's web tab)
            let outside = external_address(&shown);
            if widgets::action_button_if(ui, p, "external-link-filled", label, ActionKind::Flat, external, outside.is_some()).clicked()
                && let Some(url) = outside
            {
                super::context::request(ui.ctx(), super::context::CtxAction::OpenUrlExternal(url));
            }
        });
    }
}

/// The `status_bar` panel: the load bar while a page loads and the status
/// text (the link under the pointer). `id` names the window's load bar.
pub fn status_line(ui: &mut egui::Ui, p: &Palette, web: &WebView, id: &str) {
    let loading = web.loading;
    let text = if web.status.is_empty() {
        if loading {
            aurora_i18n::tr!("web-browser-loading").to_string()
        } else {
            String::new()
        }
    } else {
        web.status.clone()
    };
    if loading {
        widgets::progress(ui, p, id, web.progress as f32 / 100.0, 120.0, "", None);
    }
    ui.add(egui::Label::new(RichText::new(text).size(11.5).color(p.muted)).truncate());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_shows_the_windows_pages_whole_then_the_history() {
        let visited = vec!["https://a.example/s?q=hair".to_owned(), "https://b.example/".to_owned()];
        let history = vec![
            "https://a.example/s".to_owned(),
            "https://b.example/".to_owned(),
            "https://c.example/".to_owned(),
        ];
        assert_eq!(
            choices(&visited, &history),
            [
                "https://a.example/s?q=hair",
                "https://b.example/",
                "https://a.example/s",
                "https://c.example/"
            ]
        );
        assert!(choices(&[], &[]).is_empty());
    }

    #[test]
    fn each_new_page_is_recorded_once_web_pages_only_in_the_window() {
        let mut bar = AddressBar::default();
        let mut history = UrlHistory::default();
        bar.record("https://a.example/s?q=1", &mut history);
        bar.record("https://a.example/s?q=1", &mut history);
        bar.record("about:blank", &mut history);
        bar.record("https://b.example/", &mut history);
        bar.record("https://a.example/s?q=1", &mut history);
        assert_eq!(bar.visited, ["https://a.example/s?q=1", "https://b.example/"]);
        assert_eq!(history.entries(), ["https://a.example/s", "https://b.example/"]);
    }

    #[test]
    fn a_long_address_is_cut_in_its_row() {
        let long = format!("https://example.org/{}", "x".repeat(200));
        let label = row_label(&long);
        assert_eq!(label.chars().count(), ROW_CHARS);
        assert!(label.ends_with('…'));
        assert_eq!(row_label("https://example.org/"), "https://example.org/");
    }
}
