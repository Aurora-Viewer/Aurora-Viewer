// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloaterexperiences.cpp, newview/llfloaterexperiences.h,
//   newview/llpanelexperiencelog.cpp, newview/llpanelexperiencelog.h,
//   newview/llpanelexperiencepicker.cpp, newview/llpanelexperiencepicker.h,
//   newview/llpanelexperiences.cpp, newview/llpanelexperiences.h
//     Copyright (C) 2012-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! "Experiences" (Me menu): the lists of the agent's experiences, one tab
//! each for those it allowed, blocked, administers, contributes to and
//! owns, with the experience profile one click away. Port of
//! LLFloaterExperiences and LLPanelExperiences (indra/newview/
//! llfloaterexperiences.cpp, llpanelexperiences.cpp, originally LGPL 2.1):
//! opening the window asks every list again (onOpen / refreshContents), the
//! rows are sorted by name without regard to case (LLExperienceItemComparator)
//! and a permission changed in the profile moves the experience between the
//! Allowed and Blocked tabs (updatePermissions). The Search tab is
//! LLPanelExperiencePicker (llpanelexperiencepicker.cpp) and the Events tab
//! LLPanelExperienceLog (llpanelexperiencelog.cpp). The acquire button and
//! the search's next / previous page are not ported yet.
//!
//! Where the Legacy Viewer lists names, a row here is a card: the name, the
//! rating badge and the scope, and the experience's banner (`logo` of its
//! profile) fading in on the right; a right click copies its SLURL, like the
//! Legacy Viewer's links. A banner is fetched only once its card shows.

use super::widgets::{self, Floater};
use crate::theme::Palette;
use crate::world::World;
use crate::world::experience_log;
use crate::world::experiences::Experiences;
use aurora_net::experience::ExperienceListKind;
use egui::{Color32, Rect, RichText, Vec2};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

pub const WINDOW: &str = "experiences";

/// The tabs, in the order of LLFloaterExperiences::postBuild.
const TABS: [ExperienceListKind; 5] = [
    ExperienceListKind::Allowed,
    ExperienceListKind::Blocked,
    ExperienceListKind::Admin,
    ExperienceListKind::Contributor,
    ExperienceListKind::Owned,
];

/// Tab 0 is the search, 1..=5 the lists of `TABS`, 6 the event log.
const SEARCH_TAB: usize = 0;
const LOG_TAB: usize = TABS.len() + 1;

/// The search's content ratings, as the picker's combo (SIM_ACCESS_*).
const RATINGS: [u8; 3] = [13, 21, 42];

pub struct ExperiencesUi {
    tab: usize,
    /// The window was open on the previous frame (the lists are asked again
    /// each time it opens).
    shown: bool,
    query: String,
    /// The query the results on screen answer.
    searched: Option<String>,
    max_rating: u8,
    page: usize,
    /// The selected event: its index in the log.
    selected: Option<usize>,
    /// Banners to decode for the cards on screen.
    pub wanted_images: HashSet<Uuid>,
}

impl Default for ExperiencesUi {
    fn default() -> Self {
        ExperiencesUi {
            tab: 1,
            shown: false,
            query: String::new(),
            searched: None,
            max_rating: 42,
            page: 0,
            selected: None,
            wanted_images: HashSet::new(),
        }
    }
}

impl ExperiencesUi {
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        world: &mut World,
        open: &mut bool,
        images: &HashMap<Uuid, egui::TextureHandle>,
    ) {
        if !*open {
            self.shown = false;
            return;
        }
        if !std::mem::replace(&mut self.shown, true) {
            world.experiences.request_lists();
            world.experiences.log.refresh(&experience_log::now().0);
        }
        let screen = ctx.content_rect();
        Floater::new(
            WINDOW,
            aurora_i18n::tr!("ui-experiences-title"),
            egui::pos2(screen.center().x - 260.0, screen.center().y - 200.0),
            Vec2::new(520.0, 400.0),
        )
        // its tabs' contents differ (lists, the search, the log): egui kept
        // the widest any of them measured, a fraction of a point more at
        // each switch, and the window grew for good, even while being
        // shrunk
        .steady_size()
        .show(ctx, p, open, |ui| {
            let names = [
                aurora_i18n::tr!("ui-experiences-allowed"),
                aurora_i18n::tr!("ui-experiences-blocked"),
                aurora_i18n::tr!("ui-experiences-admin"),
                aurora_i18n::tr!("ui-experiences-contributor"),
                aurora_i18n::tr!("ui-experiences-owned"),
            ];
            let mut titles = vec![aurora_i18n::tr!("ui-experiences-search").to_owned()];
            for (kind, name) in TABS.iter().zip(names) {
                titles.push(match world.experiences.lists.get(kind) {
                    Some(Some(ids)) if !ids.is_empty() => format!("{name} ({})", ids.len()),
                    _ => name.to_owned(),
                });
            }
            titles.push(aurora_i18n::tr!("ui-experiences-log").to_owned());
            let labels: Vec<(&str, bool)> = titles.iter().map(|t| (t.as_str(), true)).collect();
            widgets::tabs(ui, p, &mut self.tab, &labels);
            ui.add_space(8.0);
            match self.tab {
                SEARCH_TAB => return self.search(ui, p, world, images),
                LOG_TAB => return self.log(ui, p, world),
                _ => {}
            }
            let kind = TABS[(self.tab - 1).min(TABS.len() - 1)];
            let mut open_profile = None;
            crate::ui::scroll_area::ScrollArea::vertical()
                .id_salt("experiences_list")
                .auto_shrink([false, false])
                .show(ui, |ui| match world.experiences.lists.get(&kind).cloned() {
                    None => empty(ui, p, "flask-filled", aurora_i18n::tr!("ui-experiences-loading")),
                    Some(None) => empty(ui, p, "flask-filled", aurora_i18n::tr!("ui-experiences-unavailable")),
                    Some(Some(ids)) if ids.is_empty() => empty(ui, p, "flask-filled", aurora_i18n::tr!("ui-experiences-none")),
                    Some(Some(ids)) => {
                        for id in sorted(&ids, &world.experiences) {
                            if row(ui, p, world, images, &mut self.wanted_images, id) {
                                open_profile = Some(id);
                            }
                        }
                    }
                });
            if let Some(id) = open_profile {
                world.experiences.open_profile(id);
            }
        });
    }
}

impl ExperiencesUi {
    /// LLPanelExperiencePicker: a name, Go, the highest rating, and the
    /// experiences found (rows of the same kind as the lists').
    fn search(&mut self, ui: &mut egui::Ui, p: &Palette, world: &mut World, images: &HashMap<Uuid, egui::TextureHandle>) {
        let mut go = false;
        ui.horizontal(|ui| {
            let field = widgets::search_field(ui, p, &mut self.query, aurora_i18n::tr!("ui-experiences-search-hint"), 260.0);
            go |= field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            go |= widgets::flat_button(ui, p, aurora_i18n::tr!("ui-experiences-search-go")).clicked();
        });
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(aurora_i18n::tr!("ui-experiences-search-rating"))
                    .size(12.0)
                    .color(p.muted),
            );
            for rating in RATINGS {
                widgets::radio_value(ui, p, &mut self.max_rating, rating, crate::world::worldmap::access_label(rating));
            }
        });
        if go {
            let query = self.query.trim().to_owned();
            world.land.search_experiences_for_window(&query);
            self.searched = Some(query);
        }
        ui.add_space(6.0);
        let Some(searched) = self.searched.clone() else {
            return;
        };
        let found = match world.land.window_experience_search.as_ref() {
            Some((q, found)) if *q == searched => found.clone(),
            _ => None,
        };
        let mut open_profile = None;
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt("experiences_search")
            .auto_shrink([false, false])
            .show(ui, |ui| match found {
                None => empty(ui, p, "search-filled", aurora_i18n::tr!("ui-experiences-searching")),
                Some(None) => empty(ui, p, "search-filled", aurora_i18n::tr!("ui-experiences-unavailable")),
                Some(Some(list)) => {
                    let list = filter_found(list, self.max_rating);
                    if list.is_empty() {
                        empty(
                            ui,
                            p,
                            "search-filled",
                            &aurora_i18n::tr!("ui-experiences-search-none", query = searched),
                        );
                    }
                    for e in list {
                        // the banner of an experience whose profile is known
                        // (the search does not give it)
                        let logo = world.experiences.details.get(&e.id).map_or(Uuid::nil(), |d| d.logo);
                        if found_row(ui, p, &e, images, &mut self.wanted_images, logo) {
                            open_profile = Some(e.id);
                        }
                    }
                }
            });
        if let Some(id) = open_profile {
            world.experiences.open_profile(id);
        }
    }

    /// LLPanelExperienceLog: the events newest first, a page at a time.
    fn log(&mut self, ui: &mut egui::Ui, p: &Palette, world: &mut World) {
        let total = world.experiences.log.events.len();
        let pages = world.experiences.log.pages();
        self.page = self.page.min(pages - 1);
        let size = world.experiences.log.page_size.max(1);
        let page: Vec<(usize, experience_log::LogEntry)> = world
            .experiences
            .log
            .events
            .iter()
            .enumerate()
            .rev()
            .skip(self.page * size)
            .take(size)
            .map(|(index, entry)| (index, entry.clone()))
            .collect();
        let mut open_profile = None;
        let (mut list, footer) = widgets::above_footer(ui);
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt("experiences_log")
            .auto_shrink([false, false])
            .show(&mut list, |ui| {
                if page.is_empty() {
                    empty(ui, p, "history", aurora_i18n::tr!("ui-experiences-log-none"));
                }
                for (index, entry) in &page {
                    world.experiences.want(entry.experience);
                    let name = label(&world.experiences, entry.experience);
                    let selected = self.selected == Some(*index);
                    let fill = if selected { p.violet.gamma_multiply(0.35) } else { p.bar };
                    let frame = egui::Frame::new()
                        .fill(fill)
                        .corner_radius(ui.visuals().window_corner_radius)
                        .inner_margin(egui::Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                tile(ui, p, permission_icon(entry.permission));
                                ui.vertical(|ui| {
                                    let count = if entry.count > 1 {
                                        format!(" ×{}", entry.count)
                                    } else {
                                        String::new()
                                    };
                                    ui.label(
                                        RichText::new(format!("{}{count}", experience_log::permission_short(entry.permission)))
                                            .size(13.0)
                                            .strong()
                                            .color(p.ink),
                                    );
                                    ui.label(
                                        RichText::new(format!("{name} · {}", crate::world::dialog_names::shown(&entry.object_name)))
                                            .size(11.5)
                                            .color(p.muted),
                                    );
                                });
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                                    ui.label(RichText::new(format!("{} {}", entry.day, entry.time)).size(11.5).color(p.muted));
                                });
                            });
                        });
                    hover_tint(ui, p, frame.response.rect, selected);
                    widgets::reveal_search_selection(ui, &frame.response, selected);
                    let click = ui.interact(
                        frame.response.rect,
                        ui.make_persistent_id(("xp_log_row", index)),
                        egui::Sense::click(),
                    );
                    if click.clicked() {
                        self.selected = Some(*index);
                    }
                    if click.double_clicked() {
                        open_profile = Some(entry.experience);
                    }
                    ui.add_space(3.0);
                }
            });
        let entry = self.selected.and_then(|i| world.experiences.log.events.get(i).cloned());
        footer.show(ui, |ui| {
            widgets::divider(ui, p);
            ui.horizontal_wrapped(|ui| {
                if widgets::flat_button(ui, p, "‹").clicked() && self.page > 0 {
                    self.page -= 1;
                }
                ui.label(RichText::new(format!("{} / {pages}", self.page + 1)).size(12.0).color(p.muted));
                if widgets::flat_button(ui, p, "›").clicked() && self.page + 1 < pages {
                    self.page += 1;
                }
                ui.add_enabled_ui(entry.is_some(), |ui| {
                    if widgets::flat_button(ui, p, aurora_i18n::tr!("ui-experiences-log-notify")).clicked()
                        && let Some(entry) = entry.as_ref()
                    {
                        world.notify_experience_event(entry);
                    }
                    if widgets::flat_button(ui, p, aurora_i18n::tr!("ui-group-experiences-profile")).clicked()
                        && let Some(entry) = entry.as_ref()
                    {
                        open_profile = Some(entry.experience);
                    }
                    if widgets::flat_button(ui, p, aurora_i18n::tr!("ui-experiences-log-report")).clicked()
                        && let Some(entry) = entry.as_ref()
                    {
                        crate::ui::context::request(
                            ui.ctx(),
                            crate::ui::context::CtxAction::ReportAbuse(crate::report_abuse::ReportTarget::Experience(entry.experience)),
                        );
                    }
                });
                ui.add_enabled_ui(total > 0, |ui| {
                    if widgets::flat_button(ui, p, aurora_i18n::tr!("ui-experiences-log-clear")).clicked() {
                        world.experiences.log.clear();
                        self.selected = None;
                        self.page = 0;
                    }
                });
            });
            ui.horizontal_wrapped(|ui| {
                let log = &mut world.experiences.log;
                if widgets::checkbox(ui, p, &mut log.notify, aurora_i18n::tr!("ui-experiences-log-notify-all")).changed() {
                    log.save();
                }
                ui.label(RichText::new(aurora_i18n::tr!("ui-experiences-log-days")).size(12.0).color(p.muted));
                // LLPanelExperienceLog::logSizeChanged: the list loses the
                // days that no longer fit; the worker writes once it is quiet
                let mut days = log.max_days;
                if ui
                    .add(egui::DragValue::new(&mut days).range(0..=experience_log::MAX_DAYS))
                    .changed()
                {
                    log.set_max_days(days, &experience_log::now().0);
                }
            });
        });
        if let Some(id) = open_profile {
            world.experiences.open_profile(id);
        }
    }
}

/// LLPanelExperiencePicker::FilterOverRating, then the picker's sort by
/// name.
fn filter_found(mut list: Vec<aurora_net::land::FoundExperience>, max_rating: u8) -> Vec<aurora_net::land::FoundExperience> {
    list.retain(|e| e.maturity <= max_rating);
    list.sort_by_key(|e| e.name.to_uppercase());
    list
}

/// One experience found: name and rating; the card opens the profile. True
/// when it was clicked.
fn found_row(
    ui: &mut egui::Ui,
    p: &Palette,
    e: &aurora_net::land::FoundExperience,
    images: &HashMap<Uuid, egui::TextureHandle>,
    wanted: &mut HashSet<Uuid>,
    logo: Uuid,
) -> bool {
    let card = Card {
        id: e.id,
        salt: "xp_found",
        name: e.name.trim(),
        maturity: e.maturity,
        scope: None,
        logo,
    };
    card.show(ui, p, images, wanted)
}

fn muted(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.label(RichText::new(text).size(12.5).color(p.muted));
}

/// What the row shows for an experience: its name once known, else its id.
fn label(xp: &Experiences, id: Uuid) -> String {
    match xp.details.get(&id) {
        Some(d) if !d.invalid() && !d.name.trim().is_empty() => d.name.trim().to_owned(),
        Some(_) => id.to_string(),
        None => aurora_i18n::tr!("common-loading-2").to_owned(),
    }
}

/// LLExperienceItemComparator: by name, upper-cased.
fn sorted(ids: &[Uuid], xp: &Experiences) -> Vec<Uuid> {
    let mut keyed: Vec<(String, Uuid)> = ids.iter().map(|id| (label(xp, *id).to_uppercase(), *id)).collect();
    keyed.sort();
    keyed.into_iter().map(|(_, id)| id).collect()
}

/// One experience: its name, rating and scope; the card opens the profile.
/// True when it was clicked.
fn row(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &mut World,
    images: &HashMap<Uuid, egui::TextureHandle>,
    wanted: &mut HashSet<Uuid>,
    id: Uuid,
) -> bool {
    world.experiences.want(id);
    let name = label(&world.experiences, id);
    let details = world.experiences.details.get(&id).filter(|d| !d.invalid());
    let scope = details.map(|d| {
        if d.grid_wide() {
            aurora_i18n::tr!("ui-group-experiences-grid")
        } else {
            aurora_i18n::tr!("ui-group-experiences-land")
        }
    });
    let card = Card {
        id,
        salt: "xp_row",
        name: &name,
        maturity: details.map_or(0, |d| d.maturity),
        scope,
        logo: details.map_or(Uuid::nil(), |d| d.logo),
    };
    card.show(ui, p, images, wanted)
}

/// A clickable experience card.
struct Card<'a> {
    id: Uuid,
    /// What tells its clicks from those of the same experience elsewhere.
    salt: &'static str,
    name: &'a str,
    /// SIM_ACCESS_*, 0 while unknown (no badge).
    maturity: u8,
    scope: Option<&'a str>,
    /// The experience's banner, nil when it has none.
    logo: Uuid,
}

/// The share of a card the banner takes on the right, at most this wide,
/// and the share of the banner the card's colour fades over.
const CARD_BANNER_SHARE: f32 = 0.55;
const CARD_BANNER_MAX: f32 = 260.0;
const CARD_BANNER_FADE: f32 = 0.65;

impl Card<'_> {
    /// The name, the rating badge (when known) and the scope, the banner
    /// on the right when the experience has one, and a chevron. True when
    /// clicked; a right click offers "Copy SLurl".
    fn show(&self, ui: &mut egui::Ui, p: &Palette, images: &HashMap<Uuid, egui::TextureHandle>, wanted: &mut HashSet<Uuid>) -> bool {
        // painted once the card's size is known, under its text
        let backdrop = ui.painter().add(egui::Shape::Noop);
        let frame = egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(self.name).size(13.0).strong().color(p.ink));
                    ui.horizontal(|ui| {
                        if self.maturity != 0 {
                            widgets::maturity_badge_of(ui, p, self.maturity, 14.0);
                        }
                        if let Some(scope) = self.scope {
                            ui.label(RichText::new(scope).size(11.5).color(p.muted));
                        }
                    });
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
                    let tint = if self.logo.is_nil() { p.muted } else { p.ink };
                    paint_icon(ui, "chevron-right", rect, tint);
                });
            });
        });
        let rect = frame.response.rect;
        let banner = if self.logo.is_nil() {
            None
        } else {
            if ui.is_rect_visible(rect) {
                wanted.insert(self.logo);
            }
            images.get(&self.logo)
        };
        ui.painter().set(backdrop, card_backdrop(ui, p, rect, banner));
        let click = ui.interact(rect, ui.make_persistent_id((self.salt, self.id)), egui::Sense::click());
        super::experience_profile::name_menu(&click, p, self.id);
        hover_tint(ui, p, rect, false);
        ui.add_space(4.0);
        click.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
    }
}

/// A card's face: the row colour, and the banner over its right part, cut
/// to the card's height around its middle, the row colour fading over its
/// left part.
fn card_backdrop(ui: &egui::Ui, p: &Palette, rect: Rect, banner: Option<&egui::TextureHandle>) -> egui::Shape {
    let radius = ui.visuals().window_corner_radius;
    let mut shapes = vec![egui::Shape::rect_filled(rect, radius, p.bar)];
    if let Some(t) = banner {
        let area = banner_area(rect);
        let corners = egui::CornerRadius { nw: 0, sw: 0, ..radius };
        let image = egui::epaint::RectShape::filled(area, corners, widgets::PICTURE_TINT).with_texture(t.id(), banner_uv(area.size()));
        shapes.push(image.into());
        let fade = Rect::from_min_max(area.min, egui::pos2(area.left() + area.width() * CARD_BANNER_FADE, area.bottom()));
        shapes.push(horizontal_fade(fade, p.bar, Color32::TRANSPARENT));
    }
    egui::Shape::Vec(shapes)
}

/// The part of a card the banner covers: its right side.
fn banner_area(card: Rect) -> Rect {
    let width = (card.width() * CARD_BANNER_SHARE).min(CARD_BANNER_MAX);
    Rect::from_min_max(egui::pos2(card.right() - width, card.top()), card.right_bottom())
}

/// The part of the banner (in the Legacy Viewer's shape,
/// `experience_profile::BANNER_ASPECT`) that fills `area` without
/// stretching: its whole width and a band around its middle, or its whole
/// height and a band around its centre for an area taller than the banner.
fn banner_uv(area: Vec2) -> Rect {
    let aspect = super::experience_profile::BANNER_ASPECT;
    let wanted = area.x / area.y.max(1.0);
    if wanted >= aspect {
        let h = aspect / wanted;
        Rect::from_min_max(egui::pos2(0.0, 0.5 - h / 2.0), egui::pos2(1.0, 0.5 + h / 2.0))
    } else {
        let w = wanted / aspect;
        Rect::from_min_max(egui::pos2(0.5 - w / 2.0, 0.0), egui::pos2(0.5 + w / 2.0, 1.0))
    }
}

/// `rect` going from `left` to `right`, left to right.
fn horizontal_fade(rect: Rect, left: Color32, right: Color32) -> egui::Shape {
    use egui::epaint::{Mesh, Vertex, WHITE_UV};
    let mut m = Mesh::default();
    for (pos, color) in [
        (rect.left_top(), left),
        (rect.right_top(), right),
        (rect.right_bottom(), right),
        (rect.left_bottom(), left),
    ] {
        m.vertices.push(Vertex { pos, uv: WHITE_UV, color });
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    egui::Shape::mesh(m)
}

/// A rounded square holding an icon, the leading mark of a row.
fn tile(ui: &mut egui::Ui, p: &Palette, icon: &str) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(34.0), egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, ui.visuals().widgets.inactive.corner_radius, p.violet.gamma_multiply(0.22));
    paint_icon(ui, icon, rect.shrink(8.0), p.violet);
}

fn paint_icon(ui: &egui::Ui, icon: &str, rect: egui::Rect, tint: egui::Color32) {
    if let Some(t) = super::icons::global(icon) {
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        ui.painter().image(t.id(), rect, uv, tint);
    }
}

/// A light wash over a row the pointer is on.
fn hover_tint(ui: &egui::Ui, p: &Palette, rect: egui::Rect, selected: bool) {
    if !selected && ui.rect_contains_pointer(rect) {
        ui.painter()
            .rect_filled(rect, ui.visuals().window_corner_radius, p.violet.gamma_multiply(0.12));
    }
}

/// What a list says when it has nothing to show: a large icon and a line.
fn empty(ui: &mut egui::Ui, p: &Palette, icon: &str, text: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(36.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), egui::Sense::hover());
        paint_icon(ui, icon, rect, p.muted.gamma_multiply(0.6));
        ui.add_space(6.0);
        muted(ui, p, text);
    });
}

/// The icon of an event, by the permission it records.
fn permission_icon(permission: i32) -> &'static str {
    match permission {
        1 => "hand-move",
        3 => "run",
        4 => "paperclip",
        9 => "video-filled",
        10 => "camera-filled",
        11 => "door-enter",
        12 => "shield-filled",
        16 => "armchair",
        17 => "sunset-2-filled",
        _ => "help-circle-filled",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_net::experience::ExperienceDetails;

    #[test]
    fn found_experiences_are_capped_by_rating_and_sorted_by_name() {
        let found = |name: &str, maturity| aurora_net::land::FoundExperience {
            id: Uuid::nil(),
            name: name.into(),
            owner: Uuid::nil(),
            maturity,
            properties: 0,
        };
        let list = filter_found(
            vec![found("zed", 13), found("Adult club", 42), found("beta", 21), found("Alpha", 13)],
            21,
        );
        let names: Vec<_> = list.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Alpha", "beta", "zed"]);
    }

    /// The Events tab keeps the window's size: its list sits above the
    /// footer (`widgets::above_footer`), the Days setting drawn inside.
    #[test]
    fn the_events_tab_keeps_the_window_size() {
        let world = || {
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            for n in 0..40 {
                let event = aurora_net::ExperienceLogEvent {
                    experience: Uuid::from_u128(1),
                    permission: [3, 4, 11, 16][n % 4],
                    owner: Uuid::from_u128(2),
                    object_name: format!("Object {n}"),
                    parcel_name: "Plaza".into(),
                    attachment: false,
                };
                world.experiences.log.record(&event, "2026-05-01", "10:00:00");
            }
            world
        };
        crate::ui::widgets::steady_tests::assert_window_steady(
            WINDOW,
            &[Vec2::new(520.0, 400.0), Vec2::new(360.0, 300.0)],
            aurora_i18n::tr!("ui-experiences-log-days"),
            || {
                let ui = ExperiencesUi {
                    tab: LOG_TAB,
                    shown: true,
                    ..ExperiencesUi::default()
                };
                (ui, world())
            },
            |(ui, world), ctx, p| ui.show(ctx, p, world, &mut true, &HashMap::new()),
        );
    }

    #[test]
    fn the_banner_fills_its_area_without_stretching() {
        let aspect = crate::ui::experience_profile::BANNER_ASPECT;
        // a wide card: the whole width, a band around the middle
        let uv = banner_uv(Vec2::new(260.0, 52.0));
        assert_eq!((uv.left(), uv.right()), (0.0, 1.0));
        assert!((uv.center().y - 0.5).abs() < 1e-6);
        assert!((aspect / uv.height() - 260.0 / 52.0).abs() < 1e-3);
        // an area taller than the banner: the whole height
        let uv = banner_uv(Vec2::new(50.0, 100.0));
        assert_eq!((uv.top(), uv.bottom()), (0.0, 1.0));
        assert!((uv.center().x - 0.5).abs() < 1e-6);
        // the right side of the card, capped
        let card = Rect::from_min_size(egui::pos2(10.0, 0.0), Vec2::new(800.0, 56.0));
        let area = banner_area(card);
        assert_eq!((area.right(), area.width(), area.height()), (810.0, CARD_BANNER_MAX, 56.0));
        let small = Rect::from_min_size(egui::pos2(0.0, 0.0), Vec2::new(200.0, 56.0));
        assert_eq!(banner_area(small).width(), 200.0 * CARD_BANNER_SHARE);
    }

    /// A list tab keeps the window's size too: its cards are as wide as the
    /// list, and the tabs row may be wider than a narrow window.
    #[test]
    fn a_list_tab_keeps_the_window_size() {
        let world = || {
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            let ids: Vec<Uuid> = (1..=12).map(Uuid::from_u128).collect();
            for (n, id) in ids.iter().enumerate() {
                world.experiences.details.insert(
                    *id,
                    ExperienceDetails {
                        id: *id,
                        name: format!("Experience number {n} with a rather long name, Environment Experience - Landscapes Unlimited"),
                        maturity: [13, 21, 42][n % 3],
                        ..Default::default()
                    },
                );
            }
            for kind in TABS {
                world.experiences.lists.insert(kind, Some(ids.clone()));
            }
            world
        };
        crate::ui::widgets::steady_tests::assert_window_steady(
            WINDOW,
            &[Vec2::new(520.0, 400.0), Vec2::new(360.0, 300.0)],
            "Experience number 0 with a rather long name, Environment Experience - Landscapes Unlimited",
            || {
                let ui = ExperiencesUi {
                    tab: 1,
                    shown: true,
                    ..ExperiencesUi::default()
                };
                (ui, world(), 0usize)
            },
            |(ui, world, frame), ctx, p| {
                // every tab in turn, the search and the events included
                ui.tab = (*frame / 3) % (LOG_TAB + 1);
                *frame += 1;
                ui.show(ctx, p, world, &mut true, &HashMap::new())
            },
        );
    }

    #[test]
    fn rows_are_sorted_by_name_without_regard_to_case() {
        let mut xp = Experiences::default();
        let (a, b, c) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        for (id, name) in [(a, "zebra"), (b, "Apple"), (c, "mango")] {
            xp.details.insert(
                id,
                ExperienceDetails {
                    id,
                    name: name.into(),
                    ..Default::default()
                },
            );
        }
        assert_eq!(sorted(&[a, b, c], &xp), vec![b, c, a]);
    }
}
