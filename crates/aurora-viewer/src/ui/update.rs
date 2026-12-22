// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llvelopack.cpp, newview/llvelopack.h
//     Copyright (C) 2025, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Update prompt preview. User choices follow PromptOptionalUpdate and
//! LLVelopack's optional download flow (indra/newview/llvelopack.cpp,
//! originally LGPL 2.1). Real installation follows the approved preview.

use super::icons::Icons;
use super::login::{LoginAction, LoginForm};
use super::news::{LoginInfo, NewsItem};
use super::widgets::{flat_button_sized, primary_button_sized};
use crate::settings::Settings;
use crate::theme::Palette;
use egui::{Frame, Margin, Rect, RichText, Sense, Vec2};
use std::time::Instant;

mod notes;

/// The notes of the demo's nightly, in the format GitHub writes (the
/// window reads them as it reads a real release's): merged pull requests of
/// this repository, under their real numbers.
const DEMO_NOTES: &str = "\
> This software is not provided or supported by Linden Lab, the makers of Second Life.

<!-- Release notes generated using configuration in .github/release.yml -->

## What's Changed
### ✨ New features
* feat(ui): separate scales for the windows and the bars by @contributor in https://github.com/Aurora-Viewer/Aurora-Viewer/pull/5631
* feat(ui): saved interfaces shared by the PC's accounts, with notecard import and export by @contributor in https://github.com/Aurora-Viewer/Aurora-Viewer/pull/5624
### 🐛 Fixes
* fix(render): the second camera stays sharp in a large window by @contributor in https://github.com/Aurora-Viewer/Aurora-Viewer/pull/5625
* fix(render): no soft fade of particles near surfaces, as in Firestorm by @contributor in https://github.com/Aurora-Viewer/Aurora-Viewer/pull/5629

**Full Changelog**: https://github.com/Aurora-Viewer/Aurora-Viewer/compare/v0.7.6...v0.7.7
";

enum Phase {
    Available,
    Downloading(f32),
    Ready,
}

/// A synthetic login screen owns its settings: preview buttons cannot change
/// saved credentials, update preferences, or files in the viewer directory.
pub struct UpdateDemo {
    settings: Settings,
    form: LoginForm,
    info: LoginInfo,
    phase: Phase,
    started: Option<Instant>,
    open: bool,
    maintenance: aurora_updater::Maintenance,
    /// The installed and offered versions the cards show.
    versions: (&'static str, &'static str),
    /// `grace`: the offer below a new minimum, still in its grace period.
    grace_hours: Option<u64>,
    /// `protected`: an installation that cannot replace itself (#4290).
    blocked: Option<aurora_updater::Failure>,
    /// `packaged`: one whose package manager installs the updates.
    packaged: bool,
    /// `back`: a beta whose tester chose Stable, offered the stable version
    /// below it (`Release::downgrade`).
    downgrade: bool,
}

impl UpdateDemo {
    pub fn from_env(settings: &Settings) -> Option<Self> {
        std::env::var_os("AURORA_DEMO")?;
        let mode = std::env::var("AURORA_DEMO_UPDATE").ok()?;
        let mut settings = settings.clone();
        settings.username.clear();
        settings.remember_username = false;
        settings.remember_password = false;
        // `beta`: the offer a viewer on the Beta channel gets for a nightly;
        // `back`: going back from that nightly to the stable version
        let versions = match mode.as_str() {
            "beta" => ("0.7.6", "0.7.7-beta.20261025.1"),
            "back" => ("0.7.7-beta.20261025.1", "0.7.6"),
            _ => ("0.2.0", "0.3.0"),
        };
        let phase = match mode.as_str() {
            "progress" => Phase::Downloading(0.42),
            "ready" => Phase::Ready,
            _ => Phase::Available,
        };
        Some(Self {
            settings,
            form: LoginForm::default(),
            info: LoginInfo::preview_release(versions.1),
            phase,
            started: None,
            open: mode != "ignored",
            maintenance: demo_maintenance(),
            versions,
            grace_hours: (mode == "grace").then_some(12),
            blocked: matches!(mode.as_str(), "protected" | "packaged").then_some(aurora_updater::Failure::Protected),
            packaged: mode == "packaged",
            downgrade: mode == "back",
        })
    }

    pub fn show(&mut self, ui: &mut egui::Ui, p: &Palette, icons: &Icons, logo: Option<&egui::TextureHandle>) -> LoginAction {
        self.form.block_reason = Some(aurora_i18n::tr!("update-login-test"));
        let action = super::login::show(ui, p, icons, logo, &mut self.settings, &mut self.form, &self.info, None);
        if matches!(action, LoginAction::CheckUpdates) {
            self.phase = Phase::Available;
            self.started = None;
            self.open = true;
        }
        if self.open {
            self.prompt(ui.ctx(), p, icons, logo);
        }
        // Only quit is actionable on this synthetic, offline login screen.
        match action {
            LoginAction::Quit => LoginAction::Quit,
            _ => LoginAction::None,
        }
    }

    fn prompt(&mut self, ctx: &egui::Context, p: &Palette, icons: &Icons, logo: Option<&egui::TextureHandle>) {
        if let Some(started) = self.started {
            let fraction = (started.elapsed().as_secs_f32() / 6.0).min(1.0);
            self.phase = if fraction >= 1.0 {
                Phase::Ready
            } else {
                Phase::Downloading(fraction)
            };
            if fraction >= 1.0 {
                self.started = None;
            }
            ctx.request_repaint();
        }
        let width = window_width(ctx);
        // the newest built-in news stands for the release's own; a nightly
        // has none, its notes show instead
        let news = (version_parts(self.versions.1).1.is_none() && !self.downgrade)
            .then(|| self.info.news.first())
            .flatten();
        let state = match self.phase {
            Phase::Available if self.downgrade => aurora_i18n::tr!("update-back-title"),
            Phase::Available if self.grace_hours.is_some() => aurora_i18n::tr!("update-required-title"),
            Phase::Available => aurora_i18n::tr!("update-title"),
            Phase::Downloading(_) => aurora_i18n::tr!("update-downloading-title"),
            Phase::Ready => aurora_i18n::tr!("update-ready-title"),
        };
        let text = match (self.grace_hours, news) {
            _ if self.downgrade => (aurora_i18n::tr!("update-back-intro", version = self.versions.1), p.ink),
            (Some(hours), _) => (aurora_i18n::tr!("update-grace", hours = hours), p.muted),
            (None, Some(news)) if !news.summary.is_empty() => (news.summary.clone(), p.ink),
            _ => (aurora_i18n::tr!("update-intro").to_owned(), p.muted),
        };
        let heading = Heading {
            badge: Some(aurora_i18n::tr!("update-demo-badge")),
            state,
            offered: Some(self.versions.1),
            installed: self.versions.0,
            text: Some(text),
            news,
        };
        aurora_render::blurred_backdrop(ctx, egui::Modal::default_area(egui::Id::unique("viewer_update")).layer());
        let response = super::widgets::Modal::new(egui::Id::unique("viewer_update"))
            .transparent_backdrop()
            .show(ctx, |ui| {
                layout(ui, p, logo, width, &heading, |ui, width| {
                    match self.phase {
                        Phase::Available => {
                            if news.is_none() && !self.downgrade {
                                notes_card(ui, p, width, DEMO_NOTES);
                            }
                            if self.packaged {
                                ui.label(RichText::new(aurora_i18n::tr!("update-packaged")).color(p.amber));
                            } else if let Some(problem) = self.blocked {
                                ui.label(RichText::new(failure_text(problem)).color(p.danger));
                            }
                            // offline preview: the real window opens the
                            // release's news or its page
                            if !self.downgrade {
                                let _ = whats_new(ui, p, icons);
                            }
                        }
                        Phase::Downloading(fraction) => {
                            ui.label(RichText::new(aurora_i18n::tr!("update-downloading")).size(13.0).color(p.ink));
                            super::widgets::progress(ui, p, "update_download_demo", fraction, width, "{}", None);
                            ui.label(
                                RichText::new(aurora_i18n::tr!(
                                    "update-transfer",
                                    downloaded = aurora_i18n::number(350.0 * f64::from(fraction), 1),
                                    total = "350"
                                ))
                                .size(12.0)
                                .color(p.muted),
                            );
                        }
                        Phase::Ready => {
                            ui.horizontal(|ui| {
                                let (rect, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                                icon(ui, icons, "circle-check-filled", rect, p.success);
                                ui.label(RichText::new(aurora_i18n::tr!("update-ready")).size(14.0).color(p.ink));
                            });
                            super::widgets::progress(ui, p, "update_ready", 1.0, width, "", Some(p.success));
                        }
                    }
                    ui.add_space(4.0);
                    // what Aurora's own install does: nothing of it happens
                    // where it cannot install
                    match (self.blocked, self.downgrade) {
                        (Some(_), _) => {}
                        (None, true) => back_summary(ui, p),
                        (None, false) => maintenance_summary(ui, p, self.maintenance),
                    }
                    ui.label(RichText::new(aurora_i18n::tr!("update-demo-safe")).size(11.0).color(p.muted_dim));
                    ui.add_space(BEFORE_BUTTONS);
                    let full = Vec2::new(width, BUTTON_HEIGHT);
                    match self.phase {
                        Phase::Available => {
                            let install = if self.downgrade {
                                aurora_i18n::tr!("update-back-install", version = self.versions.1)
                            } else {
                                aurora_i18n::tr!("update-install").to_owned()
                            };
                            if self.blocked.is_none() && primary_button_sized(ui, p, &install, full).clicked() {
                                self.phase = Phase::Downloading(0.0);
                                self.started = Some(Instant::now());
                            }
                            if self.blocked.is_some()
                                && !self.packaged
                                && self.grace_hours.is_none()
                                // offline preview: the real window opens the release page
                                && flat_button_sized(ui, p, aurora_i18n::tr!("update-open-release"), full).clicked()
                            {
                                self.open = false;
                            }
                            if self.downgrade {
                                if flat_button_sized(ui, p, aurora_i18n::tr!("update-back-keep"), full).clicked() {
                                    self.open = false;
                                }
                            } else if let Some(hours) = self.grace_hours {
                                if flat_button_sized(ui, p, &aurora_i18n::tr!("update-grace-later", hours = hours), full)
                                    .on_hover_text(aurora_i18n::tr!("update-grace-later-hint"))
                                    .clicked()
                                {
                                    self.open = false;
                                }
                            } else {
                                ui.horizontal(|ui| {
                                    let half = row_button(width, 2);
                                    let skip = flat_button_sized(ui, p, aurora_i18n::tr!("update-skip"), half)
                                        .on_hover_text(aurora_i18n::tr!("update-skip-hint"))
                                        .clicked();
                                    let later = flat_button_sized(ui, p, aurora_i18n::tr!("update-later"), half)
                                        .on_hover_text(aurora_i18n::tr!("update-later-hint"))
                                        .clicked();
                                    if skip || later {
                                        self.open = false;
                                    }
                                });
                            }
                        }
                        Phase::Downloading(_) => {
                            if flat_button_sized(ui, p, aurora_i18n::tr!("common-cancel"), full).clicked() {
                                self.phase = Phase::Available;
                                self.started = None;
                            }
                        }
                        Phase::Ready => {
                            if primary_button_sized(ui, p, aurora_i18n::tr!("update-demo-finish"), full).clicked() {
                                self.open = false;
                                self.started = None;
                            }
                        }
                    }
                });
            });
        if response.should_close() {
            self.open = false;
            self.started = None;
        }
    }
}

/// Space above the buttons: no line, their faces are enough.
const BEFORE_BUTTONS: f32 = 14.0;
/// Height of the window's buttons.
const BUTTON_HEIGHT: f32 = 34.0;
/// The window is at most this wide; from `WIDE` on, the sky stands beside
/// the text, below it the sky is a banner above the text.
const MAX_WIDTH: f32 = 760.0;
const WIDE: f32 = 600.0;
/// The sky's share of a wide window, its least height there, and the room
/// between it and the text.
const HERO_SHARE: f32 = 0.42;
const HERO_MIN_HEIGHT: f32 = 260.0;
const HERO_GAP: f32 = 22.0;
/// Height of the banner of a narrow window.
const BANNER_HEIGHT: f32 = 96.0;

/// The window's width: the room the screen leaves, at most `MAX_WIDTH`.
fn window_width(ctx: &egui::Context) -> f32 {
    (ctx.content_rect().width() - 64.0).clamp(280.0, MAX_WIDTH)
}

/// What the heading of the update window says.
struct Heading<'a> {
    /// A line above it all (the demo's badge).
    badge: Option<&'a str>,
    /// Where the update stands, above the title.
    state: &'a str,
    /// The version offered, when there is one: the title and the sky name
    /// it, else the installed one.
    offered: Option<&'a str>,
    installed: &'a str,
    /// Under the title: the summary of the release's news, or what the user
    /// must know (the minimum, the grace left), with its colour.
    text: Option<(String, egui::Color32)>,
    /// The release's own news, from the login's news feed: its date goes
    /// beside the installed version, its page behind "What's new".
    news: Option<&'a NewsItem>,
}

/// The update window as a release splash, like Blender's (the human's choice,
/// 2026-12-06): the login's aurora sky with the logo and the version on the
/// left, or as a banner above the text in a narrow window; then where the
/// update stands, the version, the release's summary and date, and the
/// window's own `content` (its state, the maintenance it brings, its
/// buttons), which gets the width of its column.
fn layout(
    ui: &mut egui::Ui,
    p: &Palette,
    logo: Option<&egui::TextureHandle>,
    width: f32,
    heading: &Heading,
    content: impl FnOnce(&mut egui::Ui, f32),
) {
    ui.set_width(width);
    ui.spacing_mut().item_spacing = Vec2::new(10.0, 8.0);
    let tallest = body_height(ui.ctx());
    if width >= WIDE {
        let sky = (width * HERO_SHARE).round();
        let column = width - sky - HERO_GAP;
        ui.horizontal_top(|ui| {
            let at = ui.cursor().min;
            // (a space adds no item spacing: the column starts right after it)
            ui.add_space(sky + HERO_GAP);
            let text = ui
                .vertical(|ui| {
                    ui.set_width(column);
                    ui.set_min_height(HERO_MIN_HEIGHT.min(tallest));
                    body(ui, p, heading, tallest, content);
                })
                .response
                .rect;
            hero(ui, p, logo, Rect::from_min_size(at, Vec2::new(sky, text.height())), heading, false);
        });
    } else {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, BANNER_HEIGHT), Sense::hover());
        hero(ui, p, logo, rect, heading, true);
        ui.add_space(4.0);
        // the banner, the space under it and the spacing after it stay above
        let below = tallest - BANNER_HEIGHT - 4.0 - ui.spacing().item_spacing.y;
        body(ui, p, heading, below, content);
    }
}

/// The tallest the window's text and buttons stand: the room the screen
/// leaves, with the margin `window_width` keeps and the frame's (its 18
/// points and its line) above and below. Past it they scroll, beside a sky
/// that stays.
fn body_height(ctx: &egui::Context) -> f32 {
    (ctx.content_rect().height() - 64.0 - 2.0 * 19.0).max(120.0)
}

/// The heading and the window's own `content`, in a scroll area that only
/// scrolls on a screen too short for them; `content` gets the width the
/// area leaves.
fn body(ui: &mut egui::Ui, p: &Palette, heading: &Heading, tallest: f32, content: impl FnOnce(&mut egui::Ui, f32)) {
    // A scroll area is never taller than the room its `Ui` offers, and a
    // modal offers the size it had the frame before (its first: the default
    // area size): offered as is, the window could never grow back to its
    // text. The room offered is the screen's, which the area then follows.
    let room = Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), tallest));
    ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| {
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt("viewer_update_body")
            .max_height(tallest)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                header(ui, p, heading);
                let width = ui.available_width();
                content(ui, width);
            });
    });
}

/// The login's aurora sky (`aurora_bg`) over `rect`, with the logo and the
/// name in its top left corner and the version in large type at its foot,
/// like the picture of a release splash; `banner`: the narrow window's
/// strip, in smaller type.
fn hero(ui: &egui::Ui, p: &Palette, logo: Option<&egui::TextureHandle>, rect: Rect, heading: &Heading, banner: bool) {
    let ctx = ui.ctx();
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let t = ctx.input(|i| i.time) as f32;
    super::aurora_bg::paint(&painter, p, rect, t, 1.0, super::aurora_bg::snow::amount(ctx));
    // slow animation: ~30 images/s are plenty, as on the login screen
    ctx.request_repaint_after(std::time::Duration::from_millis(33));
    let (pad, mark, name_size, version_size) = if banner {
        (12.0, 22.0, 13.0, 26.0)
    } else {
        (18.0, 30.0, 15.0, 40.0)
    };
    let room = (rect.width() - 2.0 * pad).max(1.0);
    let mut left = rect.left() + pad;
    if let Some(logo) = logo {
        let size = logo.size_vec2();
        let side = Vec2::new(mark * size.x / size.y.max(1.0), mark);
        let uv = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
        painter.image(
            logo.id(),
            Rect::from_min_size(egui::pos2(left, rect.top() + pad), side),
            uv,
            super::widgets::PICTURE_TINT,
        );
        left += side.x + 8.0;
    }
    let name = line(&painter, "Aurora Viewer".to_owned(), name_size, rect.right() - pad - left, p.ink);
    let at = egui::pos2(left, rect.top() + pad + (mark - name.size().y) / 2.0);
    painter.galley(at, name, p.ink);
    let (number, _) = version_parts(heading.offered.unwrap_or(heading.installed));
    let version = line(&painter, number, version_size, room, p.ink);
    let at = egui::pos2(rect.left() + pad, rect.bottom() - pad - version.size().y);
    painter.galley(at, version, p.ink);
}

/// `text` on one line at most `width` wide, cut with an ellipsis (a
/// development build's long version).
fn line(painter: &egui::Painter, text: String, size: f32, width: f32, color: egui::Color32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text, egui::FontId::proportional(size), color);
    job.wrap = egui::text::TextWrapping {
        max_width: width.max(1.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    painter.layout_job(job)
}

/// Where the update stands, the version's name (a beta's build day under
/// it), the text under it, and the release's date beside the installed
/// version.
fn header(ui: &mut egui::Ui, p: &Palette, heading: &Heading) {
    if let Some(badge) = heading.badge {
        ui.label(RichText::new(badge).size(10.0).color(p.amber));
    }
    ui.label(RichText::new(heading.state).size(12.5).strong().color(p.violet_light));
    let (number, build) = version_parts(heading.offered.unwrap_or(heading.installed));
    ui.label(
        RichText::new(aurora_i18n::tr!("ui-login-aurora-viewer-v", value0 = number))
            .size(24.0)
            .strong()
            .color(p.ink),
    );
    if let Some(build) = build {
        ui.label(RichText::new(build).size(11.0).color(p.muted));
    }
    if let Some((text, color)) = &heading.text {
        crate::ui::widgets::dialog_text(ui, RichText::new(text).size(13.5).color(*color));
    }
    if heading.offered.is_some() {
        let installed = version_parts(heading.installed).0;
        let meta = match heading.news.map(|news| news.date.clone()).filter(|date| !date.is_empty()) {
            Some(date) => aurora_i18n::tr!("update-released-installed", date = date, version = installed),
            None => aurora_i18n::tr!("update-installed-version", version = installed),
        };
        ui.label(RichText::new(meta).size(12.0).color(p.muted_dim));
    }
}

/// Text size of the notes card.
const NOTES_SIZE: f32 = 12.5;

/// The release notes, for a release with no news of its own: the Markdown
/// GitHub writes, read by `notes::parse` (categories as headings, the pull
/// requests' titles as a list, each with a link to its pull request), or
/// "see the release page" when nothing is left of them.
fn notes_card(ui: &mut egui::Ui, p: &Palette, width: f32, notes: &str) {
    let blocks = notes::parse(notes);
    card(ui, p).show(ui, |ui| {
        ui.set_width(width - 28.0);
        crate::ui::scroll_area::ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            if blocks.is_empty() {
                ui.label(RichText::new(aurora_i18n::tr!("update-no-notes")).size(NOTES_SIZE).color(p.muted));
            }
            for (at, block) in blocks.iter().enumerate() {
                match block {
                    notes::Block::Heading(heading) => {
                        if at > 0 {
                            ui.add_space(4.0);
                        }
                        crate::ui::widgets::dialog_text(ui, RichText::new(heading.text()).size(NOTES_SIZE).strong().color(p.ink));
                    }
                    notes::Block::Item(item) => notes_item(ui, p, item),
                    notes::Block::Text(text) => {
                        crate::ui::widgets::dialog_text(ui, RichText::new(text).size(NOTES_SIZE).color(p.muted));
                    }
                }
            }
        });
    });
}

/// A line of the notes: a bullet, its text wrapped beside it, and the
/// number of its pull request, a link to its page.
fn notes_item(ui: &mut egui::Ui, p: &Palette, item: &notes::Item) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        // rows as tall as the text, not as a button, from the wrapped row's
        // creation on: the text stays on the bullet's line
        ui.spacing_mut().interact_size.y = 0.0;
        ui.label(RichText::new("•").size(NOTES_SIZE).color(p.muted));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            crate::ui::widgets::dialog_text(ui, RichText::new(&item.text).size(NOTES_SIZE).color(p.muted));
            if let Some((number, page)) = &item.pull {
                let link = ui.link(RichText::new(format!("#{number}")).size(NOTES_SIZE).color(p.violet_pale));
                if link.on_hover_text(page).clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(page));
                }
            }
        });
    });
}

/// "What's new ›", a link to the release's news or its page. True when
/// clicked.
fn whats_new(ui: &mut egui::Ui, p: &Palette, icons: &Icons) -> bool {
    const MARK: f32 = 13.0;
    let label = aurora_i18n::tr!("update-release-notes");
    let font = super::widgets::control_font(ui, 13.0);
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, p.violet_pale);
    let text_width = galley.size().x;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(text_width + 4.0 + MARK, 22.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, label));
    let color = if response.hovered() { p.ink } else { p.violet_pale };
    let at = super::widgets::row_text_origin(ui.painter(), &galley, rect.left(), rect.center().y);
    ui.painter().galley(at, galley, color);
    let mark = Rect::from_center_size(
        egui::pos2(rect.left() + text_width + 4.0 + MARK / 2.0, rect.center().y),
        Vec2::splat(MARK),
    );
    icon(ui, icons, "chevron-right", mark, color);
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.clicked()
}

/// The news of the login's feed that names `version` in its title, the
/// release's own.
fn release_news<'a>(news: &'a [NewsItem], version: &str) -> Option<&'a NewsItem> {
    news.iter().find(|item| names_version(&item.title, version))
}

/// Whether `text` names `version` as a whole number: "0.9.1" is not in
/// "Aurora 0.9.14", nor in "0.9.1.2".
fn names_version(text: &str, version: &str) -> bool {
    !version.is_empty()
        && text.match_indices(version).any(|(at, _)| {
            let before = text[..at].chars().next_back();
            let mut after = text[at + version.len()..].chars();
            let next = after.next();
            let longer =
                next.is_some_and(|c| c.is_ascii_digit()) || (next == Some('.') && after.next().is_some_and(|c| c.is_ascii_digit()));
            !before.is_some_and(|c| c.is_ascii_digit() || c == '.') && !longer
        })
}

/// Inset card of the update window (the release notes), with the corners of
/// the theme.
fn card(ui: &egui::Ui, p: &Palette) -> Frame {
    Frame::new()
        .fill(p.field)
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(Margin::same(14))
}

/// A nightly beta reads as its number and "beta", its build day under it:
/// `0.7.7-beta.20261025.1` is "0.7.7 beta", built on 2026-10-25, #1.
fn version_parts(version: &str) -> (String, Option<String>) {
    let beta = aurora_updater::feed::version(version).filter(|v| aurora_updater::feed::is_beta(v) && v.build.is_empty());
    let Some(v) = beta else { return (version.to_owned(), None) };
    let number = format!("{}.{}.{} {}", v.major, v.minor, v.patch, aurora_i18n::tr!("update-beta-label"));
    let mut ids = v.pre.as_str().split('.').skip(1);
    let build = match (ids.next(), ids.next()) {
        (Some(day), Some(n)) if day.len() == 8 && day.bytes().all(|b| b.is_ascii_digit()) => Some(aurora_i18n::tr!(
            "update-beta-build",
            date = format!("{}-{}-{}", &day[..4], &day[4..6], &day[6..]),
            number = n.to_owned()
        )),
        _ => None,
    };
    (number, build)
}

/// The update window, fed by the live update controller; `news` is the
/// login's news feed, where the release's own news is looked for.
#[allow(clippy::too_many_arguments)]
pub fn show_real(
    ctx: &egui::Context,
    p: &Palette,
    icons: &Icons,
    logo: Option<&egui::TextureHandle>,
    news: &[NewsItem],
    updater: &mut crate::updater::Updater,
    settings: &mut Settings,
    runtime: &tokio::runtime::Handle,
) -> bool {
    use crate::updater::State;
    if !updater.open {
        return false;
    }
    let mut quit = false;
    let width = window_width(ctx);
    let required = updater.required();
    // below the minimum, still in its grace period: signing in stays
    // possible, in whole hours rounded up (#3014)
    let grace_hours = updater.grace_left().map(|left| left.as_secs().div_ceil(3600).max(1));
    // going back from a beta to the stable version (`Release::downgrade`):
    // its own words and buttons, no notes, never skipped
    let back = updater.release.as_ref().filter(|r| r.downgrade).map(|r| r.version.clone());
    let own_news = updater
        .release
        .as_ref()
        .filter(|r| !r.downgrade)
        .and_then(|r| release_news(news, &r.version));
    let state = match updater.state {
        State::Checking => aurora_i18n::tr!("ui-login-checking"),
        State::Downloading(_) | State::Handoff => aurora_i18n::tr!("update-downloading-title"),
        State::Ready => aurora_i18n::tr!("update-ready-title"),
        State::Error(_) | State::Rollback => aurora_i18n::tr!("update-error-title"),
        State::Current => aurora_i18n::tr!("ui-login-up-to-date"),
        State::Offer if back.is_some() => aurora_i18n::tr!("update-back-title"),
        _ if required || grace_hours.is_some() => aurora_i18n::tr!("update-required-title"),
        _ => aurora_i18n::tr!("update-title"),
    };
    let text = updater.release.as_ref().map(|_| {
        if let Some(version) = &back {
            (aurora_i18n::tr!("update-back-intro", version = version.clone()), p.ink)
        } else if let Some(hours) = grace_hours {
            (aurora_i18n::tr!("update-grace", hours = hours), p.muted)
        } else if required {
            (aurora_i18n::tr!("update-required").to_owned(), p.muted)
        } else if let Some(summary) = own_news.map(|news| news.summary.clone()).filter(|s| !s.is_empty()) {
            (summary, p.ink)
        } else {
            (aurora_i18n::tr!("update-intro").to_owned(), p.muted)
        }
    });
    let offered = updater.release.as_ref().map(|r| r.version.clone());
    let heading = Heading {
        badge: None,
        state,
        offered: offered.as_deref(),
        installed: aurora_version::version(),
        text,
        news: own_news,
    };
    aurora_render::blurred_backdrop(ctx, egui::Modal::default_area(egui::Id::unique("viewer_update")).layer());
    let response = super::widgets::Modal::new(egui::Id::unique("viewer_update"))
        .transparent_backdrop()
        .show(ctx, |ui| {
            layout(ui, p, logo, width, &heading, |ui, width| {
                let release_page = updater
                    .release
                    .as_ref()
                    .map_or(aurora_updater::feed::RELEASE_PAGE, |r| r.url.as_str())
                    .to_owned();
                match updater.state {
                    State::Offer => {
                        if own_news.is_none() && back.is_none() {
                            let notes = updater.release.as_ref().map_or("", |r| r.notes.as_str());
                            notes_card(ui, p, width, notes);
                        }
                        // known before the click: no Update that can only fail (#4290)
                        if updater.packaged {
                            ui.label(RichText::new(aurora_i18n::tr!("update-packaged")).color(p.amber));
                        } else if let Some(problem) = updater.blocked {
                            ui.label(RichText::new(failure_text(problem)).color(p.danger));
                        }
                        // the news in the user's language when the release
                        // has some, else its page; an installation that
                        // cannot update itself has the page on a button
                        if back.is_none() && !(updater.blocked.is_some() && !updater.packaged) && whats_new(ui, p, icons) {
                            let page = own_news
                                .map(|news| news.url.as_str())
                                .filter(|url| !url.is_empty())
                                .unwrap_or(&release_page);
                            ctx.open_url(egui::OpenUrl::new_tab(page));
                        }
                    }
                    State::Downloading(progress) => {
                        ui.label(if progress.preparing {
                            aurora_i18n::tr!("update-preparing")
                        } else {
                            aurora_i18n::tr!("update-downloading")
                        });
                        let fraction = progress.received as f32 / progress.total.max(1) as f32;
                        super::widgets::progress(ui, p, "update_download", fraction, width, "{}", None);
                        ui.label(
                            RichText::new(aurora_i18n::tr!(
                                "update-transfer",
                                downloaded = aurora_i18n::number(progress.received as f64 / 1_048_576.0, 1),
                                total = aurora_i18n::number(progress.total as f64 / 1_048_576.0, 1)
                            ))
                            .size(12.0)
                            .color(p.muted),
                        );
                    }
                    State::Ready => {
                        ui.label(aurora_i18n::tr!("update-ready"));
                    }
                    State::Handoff => {
                        ui.spinner();
                        ui.label(aurora_i18n::tr!("update-restarting"));
                    }
                    State::Checking => {
                        ui.spinner();
                    }
                    State::Error(kind) => {
                        ui.label(RichText::new(failure_text(kind)).color(p.danger));
                    }
                    State::Rollback => {
                        // an older helper does not say when it failed: the
                        // message of a failed start, as before
                        let installing = updater.rollback_reason.as_ref().is_some_and(|f| !f.launched);
                        let message = if installing {
                            aurora_i18n::tr!("update-rollback-install")
                        } else {
                            aurora_i18n::tr!("update-rollback")
                        };
                        ui.label(RichText::new(message).color(p.danger));
                        // the helper's own words: what to tell, or to look at
                        if let Some(failed) = &updater.rollback_reason {
                            ui.label(
                                RichText::new(aurora_i18n::tr!("update-rollback-reason", reason = failed.reason.as_str()))
                                    .size(12.0)
                                    .color(p.muted),
                            );
                        }
                    }
                    _ => {}
                }
                ui.add_space(4.0);
                // what Aurora's own install does (cache, settings, restart):
                // none of it happens on an installation that cannot update
                // itself
                if let Some(release) = updater.release.as_ref() {
                    if release.downgrade {
                        // after a failed download only the release page is
                        // left: what the viewer's own install does no
                        // longer applies
                        let by_hand = updater.blocked.is_some() || matches!(updater.state, State::Error(_));
                        if !by_hand {
                            back_summary(ui, p);
                        }
                        // the release page offered instead: the older
                        // version installed by hand gets no copy and no clear
                        if by_hand {
                            ui.label(RichText::new(aurora_i18n::tr!("update-back-manual")).size(12.0).color(p.amber));
                        }
                    } else if updater.blocked.is_none() {
                        maintenance_summary(ui, p, release.maintenance);
                    }
                }
                ui.add_space(BEFORE_BUTTONS);
                let full = Vec2::new(width, BUTTON_HEIGHT);
                match updater.state {
                    State::Offer => {
                        let install = match &back {
                            Some(version) => aurora_i18n::tr!("update-back-install", version = version.clone()),
                            None => aurora_i18n::tr!("update-install").to_owned(),
                        };
                        if updater.blocked.is_none() && primary_button_sized(ui, p, &install, full).clicked() {
                            updater.download(runtime);
                        }
                        // an installation that cannot update itself: the
                        // release page instead, none for the package
                        // manager's
                        if updater.blocked.is_some()
                            && !updater.packaged
                            && flat_button_sized(ui, p, aurora_i18n::tr!("update-open-release"), full).clicked()
                        {
                            ctx.open_url(egui::OpenUrl::new_tab(&release_page));
                        }
                        if back.is_some() {
                            // no "Skip this version": the offer comes only
                            // when the tester asks for it
                            if flat_button_sized(ui, p, aurora_i18n::tr!("update-back-keep"), full).clicked() {
                                updater.keep_beta();
                            }
                        } else if required {
                            if flat_button_sized(ui, p, aurora_i18n::tr!("common-quit"), full).clicked() {
                                quit = true;
                            }
                        } else if let Some(hours) = grace_hours {
                            // no "Skip this version": it is offered again at each launch
                            if flat_button_sized(ui, p, &aurora_i18n::tr!("update-grace-later", hours = hours), full)
                                .on_hover_text(aurora_i18n::tr!("update-grace-later-hint"))
                                .clicked()
                            {
                                updater.open = false;
                            }
                        } else {
                            ui.horizontal(|ui| {
                                let half = row_button(width, 2);
                                if flat_button_sized(ui, p, aurora_i18n::tr!("update-skip"), half)
                                    .on_hover_text(aurora_i18n::tr!("update-skip-hint"))
                                    .clicked()
                                {
                                    if let Some(r) = &updater.release {
                                        settings.ignored_update = r.tag.clone();
                                        settings.save();
                                    }
                                    updater.open = false;
                                }
                                if flat_button_sized(ui, p, aurora_i18n::tr!("update-later"), half).clicked() {
                                    updater.open = false;
                                }
                            });
                        }
                    }
                    State::Downloading(_) => {
                        if flat_button_sized(ui, p, aurora_i18n::tr!("common-cancel"), full).clicked() {
                            updater.cancel();
                        }
                    }
                    State::Ready => {
                        if primary_button_sized(ui, p, aurora_i18n::tr!("update-restart"), full).clicked() {
                            updater.restart();
                        }
                    }
                    State::Error(_) | State::Rollback => {
                        // the package manager's installation links no download
                        if !updater.packaged && flat_button_sized(ui, p, aurora_i18n::tr!("update-open-release"), full).clicked() {
                            ctx.open_url(egui::OpenUrl::new_tab(&release_page));
                        }
                        let close = if required {
                            aurora_i18n::tr!("common-quit")
                        } else {
                            aurora_i18n::tr!("common-close")
                        };
                        if flat_button_sized(ui, p, close, full).clicked() {
                            if required {
                                quit = true;
                            } else {
                                // a failed offer to go back goes with it
                                updater.keep_beta();
                            }
                        }
                    }
                    State::Checking | State::Current | State::Idle => {
                        if flat_button_sized(ui, p, aurora_i18n::tr!("common-close"), full).clicked() {
                            updater.open = false;
                        }
                    }
                    State::Handoff => {}
                }
            });
        });
    if response.should_close() && !required && !updater.busy() {
        // closing the offer to go back keeps the beta, as its button does
        updater.keep_beta();
    }
    quit
}

fn demo_maintenance() -> aurora_updater::Maintenance {
    let choice = std::env::var("AURORA_DEMO_UPDATE_MAINTENANCE").unwrap_or_default();
    aurora_updater::Maintenance {
        clear_cache: matches!(choice.as_str(), "cache" | "both"),
        reset_settings: matches!(choice.as_str(), "settings" | "both"),
    }
}

/// One of `count` buttons side by side filling `width`, with the window's
/// 10 px between them, so a row lines up with a full-width button above it.
fn row_button(width: f32, count: usize) -> Vec2 {
    let count = count.max(1) as f32;
    Vec2::new((width - 10.0 * (count - 1.0)) / count, 34.0)
}

fn maintenance_summary(ui: &mut egui::Ui, p: &Palette, effects: aurora_updater::Maintenance) {
    ui.label(
        RichText::new(aurora_i18n::tr!("update-effects-title"))
            .size(12.0)
            .strong()
            .color(p.ink),
    );
    ui.label(
        RichText::new(if effects.clear_cache {
            aurora_i18n::tr!("update-cache-clear")
        } else {
            aurora_i18n::tr!("update-cache-keep")
        })
        .size(12.0)
        .color(if effects.clear_cache { p.amber } else { p.muted }),
    );
    ui.label(
        RichText::new(if effects.reset_settings {
            aurora_i18n::tr!("update-settings-reset")
        } else {
            aurora_i18n::tr!("update-settings-migrate")
        })
        .size(12.0)
        .color(if effects.reset_settings { p.amber } else { p.muted }),
    );
    ui.label(
        RichText::new(aurora_i18n::tr!("update-effects-restart"))
            .size(11.0)
            .color(p.muted_dim),
    );
}

/// What going back from a beta to the stable version does
/// (`aurora_updater::Downgrade`): the settings stay, with a copy of the
/// folder as the beta left it; the cache is emptied; the other windows must
/// close, since they share the settings.
fn back_summary(ui: &mut egui::Ui, p: &Palette) {
    ui.label(
        RichText::new(aurora_i18n::tr!("update-effects-title"))
            .size(12.0)
            .strong()
            .color(p.ink),
    );
    for (key, color) in [
        (aurora_i18n::tr!("update-back-settings"), p.muted),
        (aurora_i18n::tr!("update-back-lost"), p.amber),
        (aurora_i18n::tr!("update-cache-clear"), p.amber),
        (aurora_i18n::tr!("update-back-close"), p.amber),
    ] {
        ui.label(RichText::new(key).size(12.0).color(color));
    }
    ui.label(
        RichText::new(aurora_i18n::tr!("update-effects-restart"))
            .size(11.0)
            .color(p.muted_dim),
    );
}

fn failure_text(kind: aurora_updater::Failure) -> &'static str {
    use aurora_updater::Failure;
    match kind {
        Failure::Network => aurora_i18n::tr!("update-error-network"),
        Failure::Integrity => aurora_i18n::tr!("update-error-integrity"),
        Failure::Filesystem | Failure::Busy => aurora_i18n::tr!("update-error-filesystem"),
        Failure::Package => aurora_i18n::tr!("update-error-package"),
        // macOS: an application to replace, not a folder to extract
        Failure::Unsupported if cfg!(target_os = "macos") => aurora_i18n::tr!("update-error-unsupported-macos"),
        Failure::Unsupported => aurora_i18n::tr!("update-error-unsupported"),
        Failure::DriveRoot => aurora_i18n::tr!("update-error-drive-root"),
        Failure::Protected => aurora_i18n::tr!("update-error-protected"),
        Failure::Startup => aurora_i18n::tr!("update-error-startup"),
    }
}

fn icon(ui: &egui::Ui, icons: &Icons, name: &str, rect: egui::Rect, color: egui::Color32) {
    if let Some(texture) = icons.get(name) {
        ui.painter().image(
            texture.id(),
            rect,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            color,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(ctx: &egui::Context, demo: &mut UpdateDemo, width: f32, events: Vec<egui::Event>) -> egui::FullOutput {
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, 900.0))),
                events,
                ..Default::default()
            },
            |ui| {
                demo.show(ui, &p, &icons, None);
            },
        );
        output.textures_delta.clear();
        output
    }

    fn label_position(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Text(text) if text.galley.text() == label => Some(text.pos + egui::vec2(3.0, 5.0)),
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| label_position(shape, label)),
            _ => None,
        }
    }

    fn click(ctx: &egui::Context, demo: &mut UpdateDemo, width: f32, label: &str) {
        let output = draw(ctx, demo, width, vec![]);
        let pos = output
            .shapes
            .iter()
            .find_map(|shape| label_position(&shape.shape, label))
            .expect(label);
        for pressed in [true, false] {
            draw(
                ctx,
                demo,
                width,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
    }

    #[test]
    fn a_beta_version_reads_as_its_number_with_its_build_day_under_it() {
        let (number, build) = version_parts("0.7.7-beta.20261025.12");
        assert!(number.starts_with("0.7.7 ") && !number.contains("2026"), "{number}");
        let build = build.expect("build line");
        assert!(build.contains("2026-10-25") && build.contains("12"), "{build}");
        for plain in ["0.7.6", "0.7.7-rc.1", "0.7.6+3.gabcdef123", "0.7.7-beta.1+2.gabc"] {
            assert_eq!(version_parts(plain), (plain.to_owned(), None), "{plain}");
        }
    }

    #[test]
    fn required_offer_has_no_skip_or_later_and_escape_cannot_close_it() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let mut updater = crate::updater::Updater::new(runtime.handle(), aurora_updater::feed::Channel::Stable);
        updater.release = Some(aurora_updater::feed::Release {
            tag: "v0.3.0".into(),
            version: "0.3.0".into(),
            notes: "Synthetic notes".into(),
            url: aurora_updater::feed::RELEASE_PAGE.into(),
            archive: None,
            sha256: None,
            required: true,
            minimum: Some("0.3.0".into()),
            grace: std::time::Duration::ZERO,
            maintenance: Default::default(),
            downgrade: false,
        });
        updater.state = crate::updater::State::Offer;
        updater.open = true;
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let mut settings = Settings::default();
        // Modal areas size themselves on the first frame before painting.
        let mut warmup = ctx.run_ui(egui::RawInput::default(), |ui| {
            show_real(ui.ctx(), &p, &icons, None, &[], &mut updater, &mut settings, runtime.handle());
        });
        warmup.textures_delta.clear();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                show_real(ui.ctx(), &p, &icons, None, &[], &mut updater, &mut settings, runtime.handle());
            },
        );
        output.textures_delta.clear();
        for label in [aurora_i18n::tr!("update-skip"), aurora_i18n::tr!("update-later")] {
            assert!(
                !output.shapes.iter().any(|s| label_position(&s.shape, label).is_some()),
                "forbidden choice: {label}"
            );
        }
        for label in [aurora_i18n::tr!("common-quit"), aurora_i18n::tr!("update-install")] {
            assert!(
                output.shapes.iter().any(|s| label_position(&s.shape, label).is_some()),
                "expected choice: {label}"
            );
        }
        let mut escape = ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                }],
                ..Default::default()
            },
            |ui| {
                show_real(ui.ctx(), &p, &icons, None, &[], &mut updater, &mut settings, runtime.handle());
            },
        );
        escape.textures_delta.clear();
        assert!(updater.open && updater.blocks_login());
    }

    #[test]
    fn an_installation_that_cannot_replace_itself_is_offered_no_update_button() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        for (required, packaged) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut updater = crate::updater::Updater::new(runtime.handle(), aurora_updater::feed::Channel::Stable);
            updater.release = Some(aurora_updater::feed::Release {
                tag: "v0.3.0".into(),
                version: "0.3.0".into(),
                notes: "Synthetic notes".into(),
                url: aurora_updater::feed::RELEASE_PAGE.into(),
                archive: None,
                sha256: None,
                required,
                minimum: required.then(|| "0.3.0".into()),
                grace: std::time::Duration::ZERO,
                maintenance: Default::default(),
                downgrade: false,
            });
            updater.blocked = Some(aurora_updater::Failure::Protected);
            updater.packaged = packaged;
            updater.state = crate::updater::State::Offer;
            updater.open = true;
            let ctx = egui::Context::default();
            let p = crate::theme::Theme::default().palette();
            let icons = Icons::default();
            let mut settings = Settings::default();
            let mut warmup = ctx.run_ui(egui::RawInput::default(), |ui| {
                show_real(ui.ctx(), &p, &icons, None, &[], &mut updater, &mut settings, runtime.handle());
            });
            warmup.textures_delta.clear();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                    ..Default::default()
                },
                |ui| {
                    show_real(ui.ctx(), &p, &icons, None, &[], &mut updater, &mut settings, runtime.handle());
                },
            );
            output.textures_delta.clear();
            let shown = |label: &str| output.shapes.iter().any(|s| label_position(&s.shape, label).is_some());
            assert!(!shown(aurora_i18n::tr!("update-install")), "an Update that can only fail");
            // a package manager's installation links no download
            assert_eq!(shown(aurora_i18n::tr!("update-open-release")), !packaged, "required: {required}");
            assert_eq!(shown(aurora_i18n::tr!("update-packaged")), packaged, "required: {required}");
            let (expected, absent) = if required {
                (aurora_i18n::tr!("common-quit"), aurora_i18n::tr!("update-later"))
            } else {
                (aurora_i18n::tr!("update-later"), aurora_i18n::tr!("common-quit"))
            };
            assert!(shown(expected) && !shown(absent), "required: {required}");
        }
    }

    #[test]
    fn a_packaged_installation_may_still_sign_in_during_a_required_updates_grace() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let mut updater = crate::updater::Updater::new(runtime.handle(), aurora_updater::feed::Channel::Stable);
        updater.release = Some(aurora_updater::feed::Release {
            tag: "v0.3.0".into(),
            version: "0.3.0".into(),
            notes: "Synthetic notes".into(),
            url: aurora_updater::feed::RELEASE_PAGE.into(),
            archive: None,
            sha256: None,
            required: true,
            minimum: Some("0.3.0".into()),
            grace: std::time::Duration::from_secs(12 * 3600),
            maintenance: Default::default(),
            downgrade: false,
        });
        updater.start_grace_for_test(std::time::Duration::from_secs(12 * 3600));
        updater.blocked = Some(aurora_updater::Failure::Protected);
        updater.packaged = true;
        updater.state = crate::updater::State::Offer;
        updater.open = true;
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let mut settings = Settings::default();
        let mut warmup = ctx.run_ui(egui::RawInput::default(), |ui| {
            show_real(ui.ctx(), &p, &icons, None, &[], &mut updater, &mut settings, runtime.handle());
        });
        warmup.textures_delta.clear();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                show_real(ui.ctx(), &p, &icons, None, &[], &mut updater, &mut settings, runtime.handle());
            },
        );
        output.textures_delta.clear();
        let shown = |label: &str| output.shapes.iter().any(|s| label_position(&s.shape, label).is_some());
        assert!(
            shown(&aurora_i18n::tr!("update-grace-later", hours = 12)),
            "sign in anyway, while the grace lasts"
        );
        assert!(!shown(aurora_i18n::tr!("common-quit")));
        assert!(!shown(aurora_i18n::tr!("update-install")) && !shown(aurora_i18n::tr!("update-open-release")));
        assert!(shown(aurora_i18n::tr!("update-packaged")));
    }

    #[test]
    fn the_offer_to_go_back_says_what_it_does_and_cannot_be_skipped() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let mut updater = crate::updater::Updater::new(runtime.handle(), aurora_updater::feed::Channel::Stable);
        updater.release = Some(aurora_updater::feed::Release {
            tag: "v0.9.14".into(),
            version: "0.9.14".into(),
            notes: "Synthetic notes".into(),
            url: aurora_updater::feed::RELEASE_PAGE.into(),
            archive: None,
            sha256: None,
            required: false,
            minimum: None,
            grace: std::time::Duration::ZERO,
            maintenance: Default::default(),
            downgrade: true,
        });
        updater.state = crate::updater::State::Offer;
        updater.open = true;
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let mut settings = Settings::default();
        let mut warmup = ctx.run_ui(egui::RawInput::default(), |ui| {
            show_real(ui.ctx(), &p, &icons, None, &[], &mut updater, &mut settings, runtime.handle());
        });
        warmup.textures_delta.clear();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                show_real(ui.ctx(), &p, &icons, None, &[], &mut updater, &mut settings, runtime.handle());
            },
        );
        output.textures_delta.clear();
        let shown = |label: &str| output.shapes.iter().any(|s| label_position(&s.shape, label).is_some());
        let install = aurora_i18n::tr!("update-back-install", version = "0.9.14");
        for label in [
            install.as_str(),
            aurora_i18n::tr!("update-back-keep"),
            aurora_i18n::tr!("update-back-title"),
            aurora_i18n::tr!("update-back-close"),
        ] {
            assert!(shown(label), "expected: {label}");
        }
        // no notes, no skipping, no other version's wording
        for label in [
            aurora_i18n::tr!("update-skip"),
            aurora_i18n::tr!("update-later"),
            aurora_i18n::tr!("update-install"),
            aurora_i18n::tr!("update-settings-migrate"),
        ] {
            assert!(!shown(label), "forbidden: {label}");
        }
        assert!(!shown(aurora_i18n::tr!("update-back-manual")));
        assert!(!settings.ignored_update.contains("0.9.14"));
        // an installation that cannot update itself: the release page, and
        // what installing by hand leaves to the tester
        updater.blocked = Some(aurora_updater::Failure::Protected);
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                show_real(ui.ctx(), &p, &icons, None, &[], &mut updater, &mut settings, runtime.handle());
            },
        );
        output.textures_delta.clear();
        let shown = |label: &str| output.shapes.iter().any(|s| label_position(&s.shape, label).is_some());
        assert!(shown(aurora_i18n::tr!("update-back-manual")));
        assert!(shown(aurora_i18n::tr!("update-open-release")));
        assert!(!shown(aurora_i18n::tr!("update-back-close")) && !shown(install.as_str()));
        // a failed download leaves only the release page: the window says
        // what installing by hand does, never what the viewer's install does
        updater.blocked = None;
        updater.state = crate::updater::State::Error(aurora_updater::Failure::Network);
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                show_real(ui.ctx(), &p, &icons, None, &[], &mut updater, &mut settings, runtime.handle());
            },
        );
        output.textures_delta.clear();
        let shown = |label: &str| output.shapes.iter().any(|s| label_position(&s.shape, label).is_some());
        assert!(shown(aurora_i18n::tr!("update-back-manual")));
        assert!(shown(aurora_i18n::tr!("update-open-release")));
        assert!(!shown(aurora_i18n::tr!("update-back-settings")) && !shown(aurora_i18n::tr!("update-cache-clear")));
    }

    #[test]
    fn a_required_offer_in_its_grace_period_lets_the_user_sign_in() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let mut updater = crate::updater::Updater::new(runtime.handle(), aurora_updater::feed::Channel::Stable);
        updater.release = Some(aurora_updater::feed::Release {
            tag: "v0.3.0".into(),
            version: "0.3.0".into(),
            notes: "Synthetic notes".into(),
            url: aurora_updater::feed::RELEASE_PAGE.into(),
            archive: None,
            sha256: None,
            required: true,
            minimum: Some("0.3.0".into()),
            grace: std::time::Duration::from_secs(12 * 3600),
            maintenance: Default::default(),
            downgrade: false,
        });
        updater.start_grace_for_test(std::time::Duration::from_secs(11 * 3600 + 60));
        updater.state = crate::updater::State::Offer;
        updater.open = true;
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let mut settings = Settings::default();
        let mut warmup = ctx.run_ui(egui::RawInput::default(), |ui| {
            show_real(ui.ctx(), &p, &icons, None, &[], &mut updater, &mut settings, runtime.handle());
        });
        warmup.textures_delta.clear();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                show_real(ui.ctx(), &p, &icons, None, &[], &mut updater, &mut settings, runtime.handle());
            },
        );
        output.textures_delta.clear();
        // 11 h 01 left shows as 12 h: the hours are rounded up
        let later = aurora_i18n::tr!("update-grace-later", hours = 12);
        for label in [aurora_i18n::tr!("update-skip"), aurora_i18n::tr!("common-quit")] {
            assert!(
                !output.shapes.iter().any(|s| label_position(&s.shape, label).is_some()),
                "forbidden choice: {label}"
            );
        }
        for label in [later.as_str(), aurora_i18n::tr!("update-install")] {
            assert!(
                output.shapes.iter().any(|s| label_position(&s.shape, label).is_some()),
                "expected choice: {label}"
            );
        }
        assert!(!updater.blocks_login());
    }

    #[test]
    fn manual_check_reopens_skipped_release_on_wide_and_narrow_login() {
        for width in [1600.0, 860.0] {
            let ctx = egui::Context::default();
            let mut demo = UpdateDemo {
                settings: Settings::default(),
                form: LoginForm::default(),
                info: LoginInfo::preview_release("0.3.0"),
                versions: ("0.2.0", "0.3.0"),
                phase: Phase::Available,
                started: None,
                open: true,
                maintenance: Default::default(),
                downgrade: false,
                grace_hours: None,
                blocked: None,
                packaged: false,
            };
            draw(&ctx, &mut demo, width, vec![]);
            click(&ctx, &mut demo, width, aurora_i18n::tr!("update-skip"));
            assert!(!demo.open, "the skipped proposal must close");
            click(&ctx, &mut demo, width, aurora_i18n::tr!("update-check"));
            let output = draw(&ctx, &mut demo, width, vec![]);
            assert!(demo.open, "the manual check must reopen the skipped release");
            assert!(
                output
                    .shapes
                    .iter()
                    .any(|shape| label_position(&shape.shape, aurora_i18n::tr!("update-title")).is_some()),
                "the proposal must be visible again"
            );
        }
    }

    #[test]
    fn a_release_finds_its_news_by_its_whole_version() {
        assert!(names_version("Aurora 0.9.14: your interface", "0.9.14"));
        assert!(names_version("Aurora v0.10.0 is out", "0.10.0"));
        assert!(names_version("Aurora 0.9.1.", "0.9.1"), "the end of a sentence");
        assert!(!names_version("Aurora 0.9.14: your interface", "0.9.1"));
        assert!(!names_version("Aurora 10.9.1", "0.9.1"));
        assert!(!names_version("Aurora 0.9.1.2", "0.9.1"));
        assert!(!names_version("Aurora 0.9.14", ""));
    }

    /// Two releases' news, the offered 0.3.0's second.
    fn synthetic_news() -> Vec<NewsItem> {
        let item = |date: &str, version: &str, summary: &str| NewsItem {
            date: date.into(),
            title: format!("Aurora {version}: a synthetic release"),
            summary: summary.into(),
            url: format!("https://example.invalid/{version}"),
        };
        vec![
            item("2026-12-01", "0.3.1", "Another release"),
            item("2026-11-29", "0.3.0", "A synthetic summary"),
        ]
    }

    /// The offer of 0.3.0, with `news`, on a screen of `size`: the context
    /// and the output of its second frame (modal areas size themselves on
    /// the first).
    fn offer_frame(size: Vec2, news: &[NewsItem]) -> (egui::Context, egui::FullOutput) {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let mut updater = crate::updater::Updater::new(runtime.handle(), aurora_updater::feed::Channel::Stable);
        updater.release = Some(aurora_updater::feed::Release {
            tag: "v0.3.0".into(),
            version: "0.3.0".into(),
            notes: "Synthetic notes".into(),
            url: aurora_updater::feed::RELEASE_PAGE.into(),
            archive: None,
            sha256: None,
            required: false,
            minimum: None,
            grace: std::time::Duration::ZERO,
            maintenance: Default::default(),
            downgrade: false,
        });
        updater.state = crate::updater::State::Offer;
        updater.open = true;
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let mut settings = Settings::default();
        let mut output = None;
        for _ in 0..2 {
            let mut frame = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    ..Default::default()
                },
                |ui| {
                    show_real(ui.ctx(), &p, &icons, None, news, &mut updater, &mut settings, runtime.handle());
                },
            );
            frame.textures_delta.clear();
            output = Some(frame);
        }
        (ctx, output.expect("two frames"))
    }

    /// The offer of a release with news of its own: its summary and date
    /// beside the sky in a wide window, under its banner in a narrow one,
    /// and not the raw notes.
    #[test]
    fn the_offer_shows_its_release_news_beside_or_under_the_sky() {
        let news = synthetic_news();
        for (width, wide) in [(1600.0, true), (560.0, false)] {
            let (ctx, output) = offer_frame(Vec2::new(width, 900.0), &news);
            let at = |label: &str| output.shapes.iter().find_map(|s| label_position(&s.shape, label));
            assert!(at("A synthetic summary").is_some(), "{width}: the release's own summary");
            assert!(at("Another release").is_none(), "{width}: another release's news");
            assert!(at("Synthetic notes").is_none(), "{width}: the raw notes, when there is news");
            let meta = aurora_i18n::tr!(
                "update-released-installed",
                date = "2026-11-29",
                version = version_parts(aurora_version::version()).0
            );
            assert!(at(&meta).is_some(), "{width}: the release's date");
            let title = at(&aurora_i18n::tr!("ui-login-aurora-viewer-v", value0 = "0.3.0")).expect("the title");
            let install = at(aurora_i18n::tr!("update-install")).expect("the Update button");
            let window = window_width(&ctx);
            let left = (width - window) / 2.0;
            if wide {
                // the sky takes the left of the window, the text its right
                assert!(title.x > left + window * HERO_SHARE, "{width}: {title:?} beside the sky");
                assert!(install.x > left + window * HERO_SHARE, "{width}: {install:?} in the text's column");
            } else {
                assert!(title.x < left + 40.0, "{width}: {title:?} under the banner");
                assert!(title.y > BANNER_HEIGHT, "{width}: {title:?} under the banner");
            }
        }
    }

    /// On a screen too short for it (a small window, a large interface
    /// scale), the window stays inside the screen and its text scrolls,
    /// instead of running off its top and bottom.
    #[test]
    fn a_short_screen_scrolls_the_update_window_instead_of_cutting_it() {
        let news = synthetic_news();
        for size in [Vec2::new(1000.0, 420.0), Vec2::new(500.0, 420.0)] {
            let (ctx, output) = offer_frame(size, &news);
            let area = egui::Modal::default_area(egui::Id::unique("viewer_update")).layer().id;
            let window = ctx.memory(|m| m.area_rect(area)).expect("the update window");
            assert!(
                window.top() >= 0.0 && window.bottom() <= size.y,
                "{size:?}: {window:?} runs off the screen"
            );
            let title = aurora_i18n::tr!("ui-login-aurora-viewer-v", value0 = "0.3.0");
            assert!(
                output.shapes.iter().any(|s| label_position(&s.shape, &title).is_some()),
                "{size:?}: the title, at the top of the scroll"
            );
        }
    }
}
