// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloatermarketplace.cpp, newview/llfloatermarketplace.h,
//   newview/llmediactrl.cpp, newview/llmediactrl.h, newview/llviewermenu.cpp,
//   newview/llweb.cpp, newview/llweb.h
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Hecklezz (FS:TJ, SL Marketplace menu entry)
//   newview/skins/default/xui/en/floater_marketplace.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The Marketplace window, like LLFloaterMarketplace (indra/newview/
//! llfloatermarketplace.cpp, originally LGPL 2.1) opened by Firestorm's
//! World › SL Marketplace (FSLoadSLMarketplace in llviewermenu.cpp): the
//! grid's Marketplace web site in a browser of its own, signed in with the
//! session's OpenID cookie, under the navigation bar of floater_marketplace.xml
//! (`web_toolbar`, shared with the web browser): back, forward, stop,
//! reload, home, the padlock, an address field the user can edit with its
//! list of visited addresses, and "open in browser", with the status line
//! under the page. Marketplace links clicked anywhere open here too
//! (LLWeb::loadURLInternal / isMarketplaceURL). Aurora's own: the home
//! button (the Marketplace's first page), which floater_marketplace.xml
//! does not have.

use super::url_history::UrlHistory;
use super::web_toolbar::{AddressBar, status_line};
use super::web_view::WebView;
use super::widgets::{self, Floater};
use crate::theme::Palette;
use egui::{Rect, RichText, Vec2};

pub const WINDOW: &str = "marketplace";

/// floater_marketplace.xml opens at 980 x 700 (a web page needs the room).
const DEFAULT_SIZE: Vec2 = Vec2::new(980.0, 680.0);
const MIN_SIZE: Vec2 = Vec2::new(560.0, 400.0);

/// The `MarketplaceURL` setting of Firestorm (app_settings/settings.xml). Its
/// menu entry only shows on Second Life grids (GridCheck "secondlife"), and
/// opens this address on both of them.
const SECOND_LIFE: &str = "https://marketplace.secondlife.com/";

/// The Marketplace page of a grid, None on a grid without one.
pub fn home(grid: &crate::settings::GridChoice) -> Option<&'static str> {
    match grid {
        crate::settings::GridChoice::SecondLife | crate::settings::GridChoice::SecondLifeBeta => Some(SECOND_LIFE),
        crate::settings::GridChoice::Custom => None,
    }
}

/// LLFloaterMarketplace::isMarketplaceURL: the address starts with the
/// Marketplace's, scheme and trailing slashes left out.
pub fn is_marketplace_url(url: &str, home: &str) -> bool {
    fn trim(url: &str) -> &str {
        let url = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).unwrap_or(url);
        url.trim_end_matches('/')
    }
    let home = trim(home);
    !home.is_empty() && trim(url).starts_with(home)
}

/// Where the browser of the window looks and with what (the plugins, the
/// shared browser settings and the session's OpenID cookie).
pub struct MarketWeb<'a> {
    pub paths: Option<&'a aurora_media::PluginPaths>,
    pub browser: &'a aurora_media::BrowserSettings,
    pub cookie: Option<&'a aurora_media::Cookie>,
    /// The grid's Marketplace page, None on a grid without one.
    pub home: Option<&'a str>,
}

#[derive(Default)]
pub struct MarketplaceUi {
    pub open: bool,
    raise: bool,
    /// The browser keeps the shared profile, like Firestorm's: a sign-in on
    /// the site lasts from one opening to the next.
    web: WebView,
    /// An address to show instead of the home page (a Marketplace link).
    wanted: Option<String>,
    /// The home page the browser was last sent to.
    home_loaded: String,
    /// The navigation bar's address field (`web_toolbar`). Kept when the
    /// window closes: LLFloaterMarketplace::onClose keeps the floater, and
    /// its address list, where the web browser's is destroyed.
    bar: AddressBar,
}

impl MarketplaceUi {
    /// The clicked Marketplace page owns native keys, like LLMediaCtrl.
    pub fn web_has_focus(&self) -> bool {
        self.open && self.web.focused && self.web.running()
    }

    pub fn focused_web(&mut self) -> Option<&mut WebView> {
        (self.web_has_focus() && self.web.running()).then_some(&mut self.web)
    }

    /// The system id of the marketplace page's browser process, while one
    /// runs.
    pub fn web_process_id(&self) -> Option<u32> {
        self.web.process_id()
    }

    /// LLFloaterMarketplace::onOpen: the home page, or `url` when a link
    /// asked for one (openMarketplaceURL).
    pub fn open(&mut self, url: Option<String>) {
        log::info!("marketplace window opened ({})", if url.is_some() { "link" } else { "home" });
        self.open = true;
        self.raise = true;
        self.wanted = url;
        if self.wanted.is_none() {
            // openMarketplace: back home only when elsewhere
            self.home_loaded.clear();
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, p: &Palette, env: &MarketWeb, history: &mut UrlHistory) {
        if !self.open {
            // the browser does not run behind a closed window
            if self.web.running() {
                self.web.close();
                self.home_loaded.clear();
            }
            return;
        }
        let work = super::layout::work_area(ctx);
        if std::mem::take(&mut self.raise) {
            widgets::expand_floater(ctx, WINDOW);
        }
        let size = DEFAULT_SIZE.min(work.size() - Vec2::splat(2.0 * super::layout::GAP)).max(MIN_SIZE);
        let default = Rect::from_min_size((work.center() - size * 0.5).round(), size);
        let mut floater = Floater::new(WINDOW, aurora_i18n::tr!("marketplace-title"), default.min, default.size());
        floater.min_size = MIN_SIZE;
        let mut open = self.open;
        floater.show(ctx, p, &mut open, |ui| self.contents(ui, p, env, history));
        self.open = open;
        if (!open || widgets::floater_minimized(ctx, WINDOW)) && self.web.focused {
            self.web.focused = false;
            if let Some(plugin) = self.web.plugin_mut() {
                plugin.focus(false);
            }
        }
    }

    fn contents(&mut self, ui: &mut egui::Ui, p: &Palette, env: &MarketWeb, history: &mut UrlHistory) {
        let Some(home) = env.home else {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(aurora_i18n::tr!("marketplace-unavailable")).size(12.5).color(p.muted));
            });
            return;
        };
        if let Some(url) = self.wanted.take() {
            self.web.navigate_again(&url);
            self.home_loaded = home.to_owned();
        } else if self.home_loaded != home {
            self.home_loaded = home.to_owned();
            self.web.navigate_again(home);
        }
        self.bar
            .toolbar(ui, p, &mut self.web, home, aurora_i18n::tr!("marketplace-home"), history);
        ui.add_space(4.0);
        // the status line under the page (the `status_bar` panel of
        // floater_marketplace.xml), measured like the web browser's
        let (mut page, foot) = widgets::above_footer(ui);
        let size = Vec2::new(page.available_width(), page.available_height().max(60.0));
        self.web.show(&mut page, p, env.paths, env.browser, env.cookie, size);
        foot.show(ui, |ui| {
            ui.horizontal(|ui| status_line(ui, p, &self.web, "marketplace_load"));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marketplace_urls_are_recognised_like_firestorm() {
        let home = SECOND_LIFE;
        for url in [
            "https://marketplace.secondlife.com/",
            "https://marketplace.secondlife.com",
            "http://marketplace.secondlife.com/p/Some-Item/12345",
            "https://marketplace.secondlife.com/stores/42",
        ] {
            assert!(is_marketplace_url(url, home), "{url}");
        }
        for url in [
            "https://secondlife.com/",
            "https://my.secondlife.com/someone",
            "https://example.com/marketplace.secondlife.com",
            "marketplace.secondlife.co",
        ] {
            assert!(!is_marketplace_url(url, home), "{url}");
        }
        // no home, no Marketplace
        assert!(!is_marketplace_url("https://marketplace.secondlife.com/", ""));
    }

    #[test]
    fn the_marketplace_belongs_to_the_second_life_grids() {
        use crate::settings::GridChoice;
        assert_eq!(home(&GridChoice::SecondLife), Some(SECOND_LIFE));
        assert_eq!(home(&GridChoice::SecondLifeBeta), Some(SECOND_LIFE));
        assert_eq!(home(&GridChoice::Custom), None);
    }

    #[test]
    fn a_link_opens_its_page_and_the_menu_goes_home() {
        let mut m = MarketplaceUi {
            home_loaded: SECOND_LIFE.into(),
            ..Default::default()
        };
        m.open(Some("https://marketplace.secondlife.com/p/x".into()));
        assert!(m.open);
        assert_eq!(m.wanted.as_deref(), Some("https://marketplace.secondlife.com/p/x"));
        m.wanted = None;
        // World › SL Marketplace: back to the home page (openMarketplace)
        m.open(None);
        assert!(m.home_loaded.is_empty());
    }
}
