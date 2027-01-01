// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/lllocationinputctrl.cpp, newview/lllocationinputctrl.h,
//   newview/llnavigationbar.cpp, newview/llnavigationbar.h,
//   newview/llslurl.cpp, newview/llslurl.h, newview/llstatusbar.cpp,
//   newview/llstatusbar.h, llui/llurlregistry.cpp, llui/llurlregistry.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The place island of the Aurora bars: back, forward, home, favourites,
//! then the place (rating, parcel, region and position, the parcel's
//! rights) and the landmark star. A click on the place opens its menu
//! (SLURL, About Land, history, home, Places, recent places). The next click
//! edits the address in place; the parcel rights have their own popup, like
//! a separate status control. The location editor follows Firestorm
//! (LLLocationInputCtrl, LLNavigationBar). The island stretches to the
//! account island, or takes the width of its content
//! (`Settings::place_bar_stretch`); what it shows follows the room it has
//! (`choose`).

use super::islands::{GAP, ICON, PAD, SLOT, demo_open, icon_slot, icon_slot_greyable, slot_face, slot_ink};
use super::{BarAction, StarAction, StatusInfo, paint_icon};
use crate::theme::Palette;
use crate::ui::Panels;
use crate::ui::icons::Icons;
use crate::ui::menu;
use crate::ui::parcel_icons::{GLYPH, SLOT_HEIGHT, SLOT_WIDTH};
use crate::world::tphistory::HistoryItem;
use egui::{Color32, FontId, Id, Pos2, Rect, Sense, Vec2};

/// Inside the place: room at its left and right ends, and between its parts.
const LOC_LEFT: f32 = 6.0;
const LOC_RIGHT: f32 = 8.0;
const LOC_GAP: f32 = 8.0;
/// Between the place's text and its rights. The shader notice's spinner
/// turns there (`ui/shader_notice.rs`), a slot in front of the first right:
/// the room is kept at all times, so that nothing moves when it comes and
/// goes.
const BEFORE_RIGHTS: f32 = 20.0;
const _: () = assert!(BEFORE_RIGHTS >= crate::ui::shader_notice::BAR_WIDTH + RIGHT_GAP);
/// The rating badge.
const BADGE: f32 = 15.0;
/// Between the rights icons, which are one compact button.
const RIGHT_GAP: f32 = 2.0;
const RIGHTS_PAD: f32 = 6.0;

/// How much the place island says, from the most to the least: every right
/// named, the forbidden ones named, the position, the parcel and the region
/// only. Each one drops what the previous one had when the room lacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail {
    AllNamed,
    ForbiddenNamed,
    Position,
    Bare,
}

/// The widths the choice needs, measured once per frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Widths {
    /// What every level shows: the buttons, the place's frame, the rating
    /// badge, the rights' icons.
    pub fixed: f32,
    pub parcel: f32,
    pub region: f32,
    /// The region with its position.
    pub region_position: f32,
    /// What the names add: the forbidden rights' alone, every right's.
    pub forbidden_names: f32,
    pub all_names: f32,
}

impl Widths {
    pub fn natural(&self, d: Detail) -> f32 {
        let region = if d == Detail::Bare { self.region } else { self.region_position };
        let names = match d {
            Detail::AllNamed => self.all_names,
            Detail::ForbiddenNamed => self.forbidden_names,
            _ => 0.0,
        };
        self.fixed + self.parcel + region + names
    }
}

/// The richest level that fits in `room`; with `names` off, the rights stay
/// icons whatever the room. The bare level when nothing fits (the parcel's
/// name is then cut).
pub fn choose(w: &Widths, room: f32, names: bool) -> Detail {
    let levels: &[Detail] = if names {
        &[Detail::AllNamed, Detail::ForbiddenNamed, Detail::Position, Detail::Bare]
    } else {
        &[Detail::Position, Detail::Bare]
    };
    levels.iter().copied().find(|d| w.natural(*d) <= room).unwrap_or(Detail::Bare)
}

/// Base width of the compact permission icon group, before the live health label.
fn rights_group_width(count: usize) -> f32 {
    if count == 0 {
        0.0
    } else {
        RIGHTS_PAD * 2.0 + SLOT_WIDTH * count as f32 + RIGHT_GAP * count.saturating_sub(1) as f32
    }
}
/// Only the live damage/health label stays on the bar; permission names live in the popup.
fn health_label(icon: &crate::ui::parcel_icons::ParcelIcon) -> Option<&str> {
    if icon.icon == "heart-filled" && !icon.ok {
        icon.label.as_deref()
    } else {
        None
    }
}

fn health_font() -> FontId {
    FontId::proportional(11.5)
}

fn rights_width(ui: &egui::Ui, items: &[crate::ui::parcel_icons::ParcelIcon]) -> f32 {
    rights_group_width(items.len())
        + items
            .iter()
            .filter_map(health_label)
            .map(|label| {
                RIGHT_GAP
                    + ui.painter()
                        .layout_no_wrap(label.to_owned(), health_font(), Color32::PLACEHOLDER)
                        .size()
                        .x
                        .ceil()
            })
            .sum::<f32>()
}

fn parcel_font(ctx: &egui::Context) -> FontId {
    FontId::new(13.0, crate::ui::fonts::semibold(ctx))
}

/// The SLURL of the place menu may be copied: under @showloc too, which
/// gives "(Hidden region)" (LLStatusBar::onContextMenuItemClicked "copy",
/// llstatusbar.cpp, copies LLSLURL::getSLURLString with no RLVa test).
pub(super) fn slurl_copy_enabled(st: &StatusInfo) -> bool {
    !st.slurl.is_empty()
}

/// The parcel's name (the region's when the parcel has none), the region,
/// the position.
fn texts(st: &StatusInfo) -> (String, String, String) {
    if st.location_hidden {
        return (st.parcel.to_owned(), st.region.to_owned(), String::new());
    }
    let position = format!("({:.0}, {:.0}, {:.0})", st.position.x, st.position.y, st.position.z);
    let (parcel, region) = (one_line(st.parcel), one_line(st.region));
    if parcel.is_empty() {
        (region, String::new(), position)
    } else {
        (parcel, region, position)
    }
}

/// A name as one line: line breaks, tabs and other control characters an
/// owner typed become spaces, runs of spaces one (a name ending with a line
/// break was laid out on two lines and stood off its row).
fn one_line(name: &str) -> String {
    name.split(|c: char| c.is_control() || c.is_whitespace())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The parcel name cut into plain text and web links, in order: the
/// location field of the Legacy Viewer linkifies an address an owner typed
/// in a parcel name (LLUrlRegistry, LLURLLineEditor), so a URL opens in the
/// browser instead of the place's menu.
pub(super) fn link_runs(parcel: &str) -> Vec<(&str, Option<&str>)> {
    let mut out = Vec::new();
    let mut at = 0;
    for (range, url) in crate::ui::chat::web_links(parcel) {
        if range.start > at {
            out.push((&parcel[at..range.start], None));
        }
        out.push((&parcel[range.clone()], Some(url)));
        at = range.end;
    }
    if at < parcel.len() {
        out.push((&parcel[at..], None));
    }
    out
}

/// One run of the parcel name, laid out on one line and cut at `room` with
/// an ellipsis. A web link keeps the chat links' colour, underlined as the
/// Legacy Viewer's HTMLLinkColor links.
fn run_galley(painter: &egui::Painter, text: &str, font: FontId, color: Color32, link: bool, room: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(room);
    if link {
        for section in &mut job.sections {
            section.format.underline = egui::Stroke::new(1.0, color);
        }
    }
    painter.layout_job(job)
}

/// The widths of the levels for this frame.
fn measure(ui: &egui::Ui, st: &StatusInfo) -> Widths {
    let (parcel, region, position) = texts(st);
    let width = |s: String, font: FontId| ui.painter().layout_no_wrap(s, font, Color32::PLACEHOLDER).size().x.ceil();
    // the position keeps the width of its widest digits: walking does not
    // make the island breathe
    let steady: String = position.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect();
    let region_w = width(region.clone(), FontId::proportional(12.0));
    let with_position = if region.is_empty() {
        width(steady, FontId::proportional(12.0))
    } else {
        width(format!("{region} {steady}"), FontId::proportional(12.0))
    };
    // the Favorites button, when the favourites live in the place island
    let favorites = if st.favorites.access == crate::settings::FavoritesAccess::Menu {
        super::favorites::PLACE_BUTTON_W + GAP
    } else {
        0.0
    };
    let buttons = PAD + SLOT * 3.0 + favorites + SLOT + GAP * 4.0 + PAD;
    let place = LOC_LEFT + BADGE + LOC_GAP + LOC_GAP + BEFORE_RIGHTS + LOC_RIGHT;
    let icons = rights_width(ui, &st.parcel_icons);
    let rights_gap = if st.parcel_icons.is_empty() { 0.0 } else { LOC_GAP };
    Widths {
        fixed: buttons + place + icons + rights_gap,
        parcel: width(parcel, parcel_font(ui.ctx())),
        region: region_w,
        region_position: with_position,
        forbidden_names: 0.0,
        all_names: 0.0,
    }
}

/// The place island's rectangle in `span` (the room between the menu and
/// the account islands) and what it shows there.
pub fn layout(ui: &egui::Ui, st: &StatusInfo, span: Rect) -> (Rect, Detail) {
    let widths = measure(ui, st);
    let detail = choose(&widths, span.width(), false);
    let natural = widths.natural(detail);
    let width = if st.islands.stretch {
        span.width()
    } else {
        natural.min(span.width())
    };
    (Rect::from_min_size(span.min, Vec2::new(width.max(0.0), span.height())), detail)
}

pub(super) fn minimum_width(ui: &egui::Ui, st: &StatusInfo) -> f32 {
    measure(ui, st).fixed + 40.0
}

/// What the place island needs to show everything it can (the richest
/// level the settings allow, the parcel's name whole): the width the
/// navigation block grows to before stretch spaces share the rest (#5338).
pub(super) fn natural_width(ui: &egui::Ui, st: &StatusInfo) -> f32 {
    let widths = measure(ui, st);
    widths.natural(choose(&widths, f32::INFINITY, false))
}

/// The place island at `rect`. Returns the action of a click.
pub fn island(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    panels: &mut Panels,
    st: &StatusInfo,
    rect: Rect,
    detail: Detail,
) -> Option<BarAction> {
    let mut action = None;
    let top = rect.center().y - SLOT / 2.0;

    // a right click anywhere on the island: its two settings
    let back = ui.interact(rect, Id::unique("bars_place_island"), Sense::click());
    place_options(&back, p, st, &mut action);
    // the demo cannot right-click: the same menu where the pointer would be
    if super::demo::get().open == Some(super::demo::Open::PlaceOptions) && ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT) >= 300 {
        let id = Id::unique("bars_place_demo_options");
        let mut open = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(true);
        let at = Pos2::new(rect.left() + rect.width() * 0.3, rect.center().y);
        menu::popup_at(ui.ctx(), id, at, &mut open, p, |ui| options_body(ui, p, st, &mut action));
        ui.ctx().data_mut(|d| d.insert_temp(id, open));
    }

    let mut x = rect.left() + PAD;
    let mut next = |w: f32| {
        let r = Rect::from_min_size(Pos2::new(x, top), Vec2::new(w, SLOT));
        x += w + GAP;
        r
    };
    // back / forward through the teleport history, home
    // (held down or right clicked: the session's places)
    for (left, dest) in [(true, st.tp_back.as_deref()), (false, st.tp_forward.as_deref())] {
        let id = Id::unique(("bars_place_arrow", left));
        let icon = if left { "arrow-left" } else { "arrow-right" };
        let resp = icon_slot(ui, p, icons, next(SLOT), id, icon, dest.is_some());
        let resp = resp.on_hover_text(super::arrow_tip(left, dest, st));
        if left {
            demo_open(ui.ctx(), &resp, super::demo::Open::TpList);
        }
        let (clicked, chosen) = super::tp_list::arrow(ui, p, &resp, st, Some((egui::RectAlign::BOTTOM_START, 10.0)));
        if clicked && dest.is_some() {
            action = Some(if left {
                BarAction::TeleportBack
            } else {
                BarAction::TeleportForward
            });
        }
        if chosen.is_some() {
            action = chosen;
        }
    }
    let (home, go) = icon_slot_greyable(
        ui,
        p,
        icons,
        next(SLOT),
        Id::unique("bars_place_home"),
        "home-filled",
        st.can_go_home,
    );
    let home = home.on_hover_text(aurora_i18n::tr!("common-go-home"));
    if go {
        action = Some(BarAction::TeleportHome);
    }
    if super::home_menu(&home, p, st.can_set_home) {
        action = Some(BarAction::SetHome);
    }
    if st.favorites.access == crate::settings::FavoritesAccess::Menu
        && let Some(a) = super::favorites::place_button(ui, p, icons, next(super::favorites::PLACE_BUTTON_W), st.favorites)
    {
        action = Some(a);
    }

    // the place, then the star at the right end
    let star = Rect::from_min_size(Pos2::new(rect.right() - PAD - SLOT, top), Vec2::splat(SLOT));
    let loc = Rect::from_min_max(Pos2::new(x, top), Pos2::new(star.left() - GAP, top + SLOT));
    if let Some(a) = place(ui, p, icons, panels, st, loc, detail) {
        action = Some(a);
    }
    // LLLocationInputCtrl::updateAddLandmarkButton: no star under @showloc
    if !st.location_hidden
        && let Some(a) = star_slot(ui, p, icons, star, st)
    {
        action = Some(BarAction::LandmarkStar(a));
    }
    action
}

/// Right-click menu of the place island: its two settings, also in
/// Preferences › Interface.
fn place_options(resp: &egui::Response, p: &Palette, st: &StatusInfo, action: &mut Option<BarAction>) {
    menu::context_menu_of_button(resp, p, |ui| options_body(ui, p, st, action));
}

fn options_body(ui: &mut egui::Ui, p: &Palette, st: &StatusInfo, action: &mut Option<BarAction>) {
    let p = &p.window();
    let look = st.islands;
    if menu::check(
        ui,
        p,
        "arrows-horizontal",
        aurora_i18n::tr!("ui-options-place-bar-stretch"),
        look.stretch,
        true,
    ) {
        *action = Some(BarAction::PlaceBar {
            stretch: !look.stretch,
            rights_text: look.rights_text,
        });
    }
    crate::ui::toolbar::native_context::fallback(ui, p);
}

/// The landmark star of the island (LLLocationInputCtrl's add landmark
/// button): the outline star opens the quick menu, the amber one edits the
/// landmark of this parcel.
fn star_slot(ui: &mut egui::Ui, p: &Palette, icons: &Icons, rect: Rect, st: &StatusInfo) -> Option<StarAction> {
    let resp = ui.interact(rect, Id::unique("bars_place_star"), Sense::click());
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let hot = resp.hovered() || open;
    slot_face(ui, p, rect, hot, false);
    if hot {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if let Some(lm) = &st.parcel_landmark {
        paint_icon(ui, icons, "star-filled", rect, ICON, p.amber);
        let tip = if lm.favorite {
            aurora_i18n::tr!("landmark-star-in-favorites", name = lm.name.clone())
        } else {
            aurora_i18n::tr!("landmark-star-in-landmarks", name = lm.name.clone())
        };
        return resp.on_hover_text(tip).clicked().then_some(StarAction::Edit(lm.item));
    }
    paint_icon(ui, icons, "star", rect, ICON, slot_ink(p, hot, true));
    demo_open(ui.ctx(), &resp, super::demo::Open::Star);
    let mut out = None;
    menu::dropdown_placed(
        &resp,
        p,
        egui::PopupCloseBehavior::CloseOnClick,
        Some((egui::RectAlign::BOTTOM_END, 10.0)),
        |ui| {
            out = super::star_menu(ui, p);
        },
    );
    resp.on_hover_text(aurora_i18n::tr!("landmark-star-add"));
    out
}

/// The place: rating, parcel, region (and position), the rights. A click
/// on it opens its menu: no chevron says so (the human's request, the
/// mockup has one).
fn place(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    panels: &mut Panels,
    st: &StatusInfo,
    rect: Rect,
    detail: Detail,
) -> Option<BarAction> {
    if panels.nav_edit.is_some() {
        let mut field = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect.shrink2(Vec2::new(LOC_LEFT, 3.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        return super::location_field(&mut field, p, panels, st, &st.slurl, (rect.width() - LOC_LEFT * 2.0).max(1.0));
    }
    let mut action = None;
    let rights_w = rights_width(ui, &st.parcel_icons);
    let rights_left = rect.right() - LOC_RIGHT - rights_w;
    let location_rect = Rect::from_min_max(rect.min, Pos2::new((rights_left - BEFORE_RIGHTS).max(rect.left()), rect.bottom()));
    let resp = ui.interact(location_rect, Id::unique("bars_place_location"), Sense::click());
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let hot = resp.hovered() || open;
    slot_face(ui, p, rect, hot, false);

    let painter = ui.painter_at(rect);
    let cy = rect.center().y;

    // from the left: the badge, the parcel, the region
    let mut x = rect.left() + LOC_LEFT;
    let badge = Rect::from_center_size(Pos2::new(x + BADGE / 2.0, cy), Vec2::splat(BADGE));
    let has_badge =
        crate::ui::widgets::paint_maturity_badge(&painter, p, st.maturity, badge, crate::ui::widgets::inner_radius(ui.visuals()));
    x += BADGE + LOC_GAP;
    let (parcel, region, position) = texts(st);
    let full_location = [parcel.as_str(), region.as_str(), position.as_str()]
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let region = match (detail, region.is_empty()) {
        (Detail::Bare, _) => region,
        (_, true) => position,
        (_, false) => format!("{region} {position}"),
    };
    let room = (rights_left - BEFORE_RIGHTS - x).max(0.0);
    let region_g = painter.layout_no_wrap(region, FontId::proportional(12.0), p.muted);
    let parcel_room = (room - region_g.size().x - LOC_GAP).max(room.min(40.0));
    // both on one baseline, the parcel's capitals centred in the island
    let baseline = crate::ui::widgets::centered_baseline(&painter, parcel_font(ui.ctx()), cy);
    // a name longer than the room ends with "…"; a web address keeps the
    // chat links' colour and underline, and its visible part (the "…"
    // included) opens the whole address, shown whole or cut
    let link_color = p.written_on_bar(crate::ui::colors::text(crate::ui::colors::get().chat_urls));
    let font = parcel_font(ui.ctx());
    let mut links: Vec<(Rect, &str)> = Vec::new();
    let mut parcel_w = 0.0;
    let mut left = parcel_room;
    for (text, url) in link_runs(&parcel) {
        if left <= 0.5 {
            break;
        }
        let color = if url.is_some() { link_color } else { p.ink };
        let full = painter.layout_no_wrap(text.to_owned(), font.clone(), Color32::PLACEHOLDER).size().x;
        let fits = full <= left + 0.5;
        let galley = run_galley(&painter, text, font.clone(), color, url.is_some(), left);
        let w = galley.size().x;
        crate::ui::widgets::paint_on_baseline(&painter, galley, x + parcel_w, baseline, color);
        if let Some(url) = url {
            let hit = Rect::from_min_size(Pos2::new(x + parcel_w, cy - SLOT / 2.0), Vec2::new(w, SLOT));
            links.push((hit, url));
        }
        parcel_w += w;
        if !fits {
            break;
        }
        left -= w;
    }
    x += parcel_w + LOC_GAP;
    let region_room = (rights_left - BEFORE_RIGHTS - x).max(0.0);
    if region_g.size().x <= region_room + 0.5 {
        crate::ui::widgets::paint_on_baseline(&painter, region_g, x, baseline, p.muted);
    }

    // a web address in the name opens in the browser, as the Legacy
    // Viewer's location field does (LLUrlEntryHTTP::handleClick)
    for (i, (hit, url)) in links.iter().enumerate() {
        let r = ui.interact(*hit, Id::unique(("bars_place_link", i)), Sense::click());
        if r.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if r.on_hover_text(*url).clicked() {
            crate::ui::chat::open_web_link(ui.ctx(), url);
        }
    }

    // One target for the entire permission group, including gaps and padding.
    // Permission names live in the popup; live health stays on the bar.
    if let Some(work) = crate::ui::shader_notice::in_bar(ui.ctx()) {
        let size = Vec2::new(crate::ui::shader_notice::BAR_WIDTH, SLOT_HEIGHT);
        let slot = Rect::from_min_size(Pos2::new(rights_left - RIGHT_GAP - size.x, cy - SLOT_HEIGHT / 2.0), size);
        crate::ui::shader_notice::bar_slot(ui, p, slot, work);
    }
    if rights_w > 0.0 {
        let group_rect = Rect::from_min_size(Pos2::new(rights_left, cy - SLOT / 2.0), Vec2::new(rights_w, SLOT));
        let group = ui.interact(group_rect, Id::unique("bars_place_rights_group"), Sense::click());
        let opened = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&group));
        let hot = group.hovered() || group.has_focus() || opened;
        let fill = if hot { p.raised.lerp_to_gamma(p.ink, 0.12) } else { p.raised };
        crate::ui::widgets::paint_action_face(ui, p, group_rect, fill, hot, 1.0, true);
        if group.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let mut rx = rights_left + RIGHTS_PAD;
        for it in &st.parcel_icons {
            let slot = Rect::from_min_size(Pos2::new(rx, cy - SLOT_HEIGHT / 2.0), Vec2::new(SLOT_WIDTH, SLOT_HEIGHT));
            rx += SLOT_WIDTH;
            let col = if it.ok { p.muted_dim } else { p.danger };
            let glyph = crate::ui::parcel_icons::glyph_rect(slot);
            paint_icon(ui, icons, it.icon, glyph, GLYPH, col);
            if it.strike {
                crate::ui::parcel_icons::paint_strike(ui.painter(), glyph, fill, col);
            }
            if let Some(label) = health_label(it) {
                rx += RIGHT_GAP;
                let galley = ui.painter().layout_no_wrap(label.to_owned(), health_font(), col);
                let label_width = galley.size().x.ceil();
                let baseline = crate::ui::widgets::centered_baseline(ui.painter(), health_font(), cy);
                crate::ui::widgets::paint_on_baseline(ui.painter(), galley, rx, baseline, col);
                rx += label_width;
            }
            rx += RIGHT_GAP;
        }
        let label = aurora_i18n::tr!("ui-bars-parcel-rights");
        group.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, group.enabled(), label));
        let group = group.on_hover_text(label);
        menu::dropdown_placed(
            &group,
            p,
            egui::PopupCloseBehavior::CloseOnClickOutside,
            Some((egui::RectAlign::BOTTOM_END, 10.0)),
            |ui| parcel_rights_popup(ui, p, st),
        );
    }
    demo_open(ui.ctx(), &resp, super::demo::Open::Place);
    // A second click while the information menu is open edits the address
    // in the top bar. The existing editor retains suggestions and privacy.
    if (open && resp.clicked())
        || (super::demo::get().locations && ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT) == super::location_suggest::DEMO_FRAME)
    {
        egui::Popup::close_id(ui.ctx(), egui::Popup::default_response_id(&resp));
        panels.nav_edit = Some(
            if super::demo::get().locations
                && ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT) == super::location_suggest::DEMO_FRAME
            {
                super::location_suggest::DEMO_TYPED.to_owned()
            } else {
                st.slurl.clone()
            },
        );
        panels.nav_edit_new = true;
        ui.ctx().request_repaint();
        return action;
    }
    menu::dropdown_placed(
        &resp,
        p,
        egui::PopupCloseBehavior::CloseOnClickOutside,
        Some((egui::RectAlign::BOTTOM_START, 10.0)),
        |ui| {
            if let Some(a) = place_menu(ui, p, icons, panels, st) {
                action = Some(a);
                ui.close();
            }
        },
    );
    let badge_hovered = has_badge && resp.hovered() && resp.hover_pos().is_some_and(|pos| badge.contains(pos));
    if badge_hovered {
        // StatusInfo::maturity already comes from bars::maturity_name, which
        // selects the existing localized General, Moderate or Adult string.
        // Anchor to the badge without introducing a competing click target.
        let mut badge_response = resp.clone();
        badge_response.rect = badge;
        badge_response.interact_rect = badge.intersect(resp.interact_rect);
        let mut tooltip = egui::Tooltip::for_enabled(&badge_response);
        tooltip.popup = tooltip.popup.align(egui::RectAlign::BOTTOM);
        let width = ui
            .painter()
            .layout_no_wrap(st.maturity.to_owned(), egui::TextStyle::Body.resolve(ui.style()), p.ink)
            .size()
            .x
            .ceil();
        // The popup width includes its frame; reserve that margin as well as the label.
        let width = width + egui::Frame::popup(ui.style()).total_margin().sum().x;
        let _ = tooltip.width(width).show(|ui| {
            ui.add(egui::Label::new(st.maturity).extend().halign(egui::Align::Center));
        });
    } else {
        // The title is no longer duplicated in the popup; preserve access to
        // the complete, privacy-filtered location on hover.
        resp.clone().on_hover_text(format!(
            "{}\n{}",
            full_location,
            aurora_i18n::tr!("ui-bars-place-information-edit-tip")
        ));
    }
    place_options(&resp, p, st, &mut action);
    action
}

/// The place menu shows actions rather than repeating the location bar's title.
const MENU_GAP: f32 = 4.0;
const MENU_ROW_H: f32 = 28.0;
const MIN_ADDRESS_WIDTH: f32 = 210.0;
const PREFERRED_MENU_WIDTH: f32 = 370.0;

#[derive(Clone, Copy, Debug)]
struct PlaceMenuColumns {
    about: f32,
    places: f32,
    history: f32,
    address: f32,
    copy: f32,
    width: f32,
    stacked: bool,
}

impl PlaceMenuColumns {
    fn new(available: f32, about: f32, places: f32, history: f32, copy: f32) -> Self {
        let actions = about + places + history + 2.0 * MENU_GAP;
        let required = actions.max(MIN_ADDRESS_WIDTH + copy + MENU_GAP);
        let width = required.max(PREFERRED_MENU_WIDTH).min((available - 24.0).max(1.0));
        // Share only the remaining space so longer translations get wider buttons.
        let extra = (width - actions).max(0.0) / 3.0;
        Self {
            about: about + extra,
            places: places + extra,
            history: history + extra,
            address: (width - copy - MENU_GAP).max(1.0),
            copy,
            width,
            stacked: width < required,
        }
    }
}

struct PlaceMenuLabels<'a> {
    about: &'a str,
    history: &'a str,
    places: &'a str,
    copy: &'a str,
}

impl PlaceMenuLabels<'_> {
    fn columns(&self, ui: &egui::Ui, available: f32) -> PlaceMenuColumns {
        let button = |icon: &str, label: &str| {
            crate::ui::widgets::action_button_keyed_content(ui, icon, label, None) + crate::ui::widgets::KEYED_PAD
        };
        PlaceMenuColumns::new(
            available,
            button("info-circle-filled", self.about),
            button("map-pin-filled", self.places),
            button("history", self.history),
            button("copy-filled", self.copy),
        )
    }
}

fn place_menu(ui: &mut egui::Ui, p: &Palette, _icons: &Icons, panels: &mut Panels, st: &StatusInfo) -> Option<BarAction> {
    let labels = PlaceMenuLabels {
        about: aurora_i18n::tr!("common-about-land"),
        history: aurora_i18n::tr!("common-teleport-history"),
        places: aurora_i18n::tr!("common-places"),
        copy: aurora_i18n::tr!("ui-bars-copy"),
    };
    let p = &p.window();
    let available = crate::ui::bar_scale::screen(ui.ctx()).width();
    let columns = labels.columns(ui, available);
    let room = menu::list_room(ui);
    if place_menu_content_height(ui, columns.stacked, st.recent.len()) > room {
        // Reserve the scroll strip only for a menu that needs it. Both rows
        // still use the same measured column widths.
        let strip = crate::ui::widgets::reserved_scroll_style().allocated_width();
        let columns = labels.columns(ui, (available - strip).max(1.0));
        menu::fixed_width(ui, columns.width + strip, |ui| {
            crate::ui::scroll_area::ScrollArea::vertical()
                .max_height(room)
                .auto_shrink([true, true])
                .show(ui, |ui| {
                    menu::fixed_width(ui, columns.width, |ui| place_menu_content(ui, p, panels, st, &labels, columns))
                })
                .inner
        })
    } else {
        menu::fixed_width(ui, columns.width, |ui| place_menu_content(ui, p, panels, st, &labels, columns))
    }
}

/// The address and action faces share a height that fits the actual scaled fonts.
fn place_menu_row_height(ui: &egui::Ui) -> f32 {
    let control = crate::ui::widgets::control_font(ui, 12.5);
    let control_height = ui.fonts_mut(|fonts| fonts.row_height(&control));
    MENU_ROW_H.max(menu::row_height(ui)).max((control_height + 6.0).ceil())
}

/// Conservative height of the action rows and the optional recent section.
fn place_menu_content_height(ui: &egui::Ui, stacked: bool, recent: usize) -> f32 {
    let rows = if stacked { 5.0 } else { 2.0 };
    let actions = rows * (place_menu_row_height(ui) + MENU_GAP);
    if recent == 0 {
        actions
    } else {
        actions + (recent + 2) as f32 * (menu::row_height(ui).max(MENU_ROW_H) + MENU_GAP)
    }
}

/// Use the existing action face and centering. On exceptionally narrow
/// viewports retain the icon and the full localized accessible label.
fn place_menu_button(ui: &mut egui::Ui, p: &Palette, icon: &str, label: &str, width: f32, enabled: bool) -> egui::Response {
    let content = crate::ui::widgets::action_button_keyed_content(ui, icon, label, None);
    let shown = if width >= content + 12.0 { label } else { "" };
    let height = place_menu_row_height(ui);
    let resp = crate::ui::widgets::action_button_if(
        ui,
        p,
        icon,
        shown,
        crate::ui::widgets::ActionKind::Flat,
        Vec2::new(width, height),
        enabled,
    );
    if shown.is_empty() {
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
        resp.on_hover_text(label)
    } else {
        resp
    }
}

fn place_menu_address(ui: &mut egui::Ui, p: &Palette, st: &StatusInfo, width: f32) {
    // The full address remains on hover; Copy uses the unmodified value,
    // including the sanitized SLURL when location restrictions are active.
    let height = place_menu_row_height(ui);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    crate::ui::widgets::pills::paint_field_face(ui, p, rect);
    if width >= 46.0 {
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect.shrink2(Vec2::new(9.0, 0.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        child.spacing_mut().item_spacing.x = 7.0;
        crate::ui::widgets::glyph(&mut child, "link", p.muted, 14.0);
        let remaining = child.available_width().max(1.0);
        child.add_sized(
            Vec2::new(remaining, height),
            egui::Label::new(egui::RichText::new(&st.slurl).size(12.5).color(p.ink)).truncate(),
        );
    }
    response.on_hover_text(&st.slurl);
}

fn place_menu_content(
    ui: &mut egui::Ui,
    p: &Palette,
    panels: &mut Panels,
    st: &StatusInfo,
    labels: &PlaceMenuLabels<'_>,
    columns: PlaceMenuColumns,
) -> Option<BarAction> {
    let mut action = None;
    ui.spacing_mut().item_spacing = Vec2::splat(MENU_GAP);
    let about = |ui: &mut egui::Ui, panels: &mut Panels, width: f32| {
        if place_menu_button(ui, p, "info-circle-filled", labels.about, width, true).clicked() {
            let id = crate::ui::land::window_id(panels.about_land_classic);
            crate::ui::widgets::toggle_floater(ui.ctx(), id, &mut panels.about_land);
            ui.close();
        }
    };
    let copy = |ui: &mut egui::Ui, width: f32| {
        if place_menu_button(ui, p, "copy-filled", labels.copy, width, slurl_copy_enabled(st)).clicked() {
            ui.ctx().copy_text(st.slurl.clone());
        }
    };
    let places = |ui: &mut egui::Ui, panels: &mut Panels, width: f32| {
        if place_menu_button(ui, p, "map-pin-filled", labels.places, width, true).clicked() {
            crate::ui::widgets::toggle_floater(ui.ctx(), "places", &mut panels.places);
            ui.close();
        }
    };
    let mut history = |ui: &mut egui::Ui, width: f32| {
        if place_menu_button(ui, p, "history", labels.history, width, true).clicked() {
            action = Some(BarAction::TeleportHistory);
        }
    };
    // Address and Copy on the first row; the three existing actions on the second.
    // Use the vertical fallback when translated labels cannot fit the viewport.
    if columns.stacked {
        place_menu_address(ui, p, st, columns.width);
        copy(ui, columns.width);
        about(ui, panels, columns.width);
        places(ui, panels, columns.width);
        history(ui, columns.width);
    } else {
        ui.horizontal(|ui| {
            place_menu_address(ui, p, st, columns.address);
            copy(ui, columns.copy);
        });
        ui.horizontal(|ui| {
            about(ui, panels, columns.about);
            places(ui, panels, columns.places);
            history(ui, columns.history);
        });
    }
    if !st.recent.is_empty() {
        menu::separator(ui, p);
        menu::heading(ui, p, aurora_i18n::tr!("ui-bars-recent-places"));
        for item in &st.recent {
            let (name, region) = recent_label(&item.title);
            if menu::item_keys(ui, p, "arrow-back-up", name, region) {
                action = Some(BarAction::TeleportSavedPlace(item.clone()));
            }
        }
    }
    action
}

/// Keep the existing permission popup compact, and scroll only when its rows do not fit.
fn parcel_rights_popup(ui: &mut egui::Ui, p: &Palette, st: &StatusInfo) {
    let width = 260.0_f32.min((crate::ui::bar_scale::screen(ui.ctx()).width() - 24.0).max(1.0));
    let room = menu::list_room(ui);
    let height = (st.parcel_icons.len() + 1) as f32 * (menu::row_height(ui) + ui.spacing().item_spacing.y);
    if height > room {
        let strip = crate::ui::widgets::reserved_scroll_style().allocated_width();
        menu::fixed_width(ui, width, |ui| {
            crate::ui::scroll_area::ScrollArea::vertical()
                .max_height(room)
                .auto_shrink([true, true])
                .show(ui, |ui| {
                    menu::fixed_width(ui, (width - strip).max(1.0), |ui| parcel_rights(ui, p, st));
                });
        });
    } else {
        menu::fixed_width(ui, width, |ui| parcel_rights(ui, p, st));
    }
}

/// Parcel permissions have their own popup, independent of the address.
fn parcel_rights(ui: &mut egui::Ui, p: &Palette, st: &StatusInfo) {
    let p = &p.window();
    menu::heading(ui, p, aurora_i18n::tr!("ui-bars-parcel-rights"));
    for it in &st.parcel_icons {
        let color = if it.ok { p.ink } else { p.danger };
        let icon_color = if it.ok { p.muted } else { p.danger };
        let headline = crate::ui::parcel_icons::headline(&it.tip);
        let headline = if headline.is_empty() { it.name } else { headline };
        let text = match &it.label {
            Some(label) if !headline.contains(label.as_str()) => format!("{headline} · {label}"),
            _ => headline.to_owned(),
        };
        menu::info_colored(ui, it.icon, &text, icon_color, color).on_hover_text(&it.tip);
    }
}
/// The last places of the saved teleport history for the place menu,
/// newest first, without the one we stand in (its last entry): two, as in
/// the mockup. Keep each visit's destination even when two positions coincide.
pub fn recent(items: &[HistoryItem]) -> Vec<HistoryItem> {
    items.iter().rev().skip(1).take(2).cloned().collect()
}

fn recent_label(title: &str) -> (&str, &str) {
    title.rsplit_once(", ").unwrap_or((title, ""))
}

#[cfg(test)]
mod address_tests {
    use super::*;

    #[test]
    fn first_click_shows_info_second_click_edits_and_escape_restores() {
        let theme = crate::theme::Theme::default();
        let p = theme.palette();
        let mut frames = super::super::super::widgets::elide_tests::Frames::new();
        theme.apply(&frames.ctx, 1.0);
        let ctx = frames.ctx.clone();
        let mut st = super::super::islands::tests::status(true, false);
        st.slurl = "secondlife://Aurora%20Demo/132/126/33".into();
        let mut panels = Panels::from_settings(&crate::settings::Settings::default());
        let rect = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(800.0, SLOT));
        let mut frame = |events| {
            frames.run(events, |ui| {
                place(ui, &p, &Icons::default(), &mut panels, &st, rect, Detail::Bare);
            });
            panels.nav_edit.clone()
        };
        let pos = pos_at(rect);
        let press = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for _ in 0..4 {
            frame(vec![]);
        }
        frame(vec![egui::Event::PointerMoved(pos)]);
        frame(vec![press(true)]);
        assert!(frame(vec![press(false)]).is_none());
        let response = ctx.read_response(Id::unique("bars_place_location")).expect("location");
        let popup = egui::Popup::default_response_id(&response);
        frame(vec![]);
        assert!(egui::Popup::is_id_open(&ctx, popup));
        frame(vec![press(true)]);
        assert_eq!(frame(vec![press(false)]).as_deref(), Some(st.slurl.as_str()));
        frame(vec![]);
        frame(vec![]);
        assert!(ctx.read_response(Id::unique("nav_location_edit")).is_some());
        assert!(!egui::Popup::is_id_open(&ctx, popup));
        assert!(
            frame(vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }])
            .is_none()
        );
    }

    #[test]
    fn damage_health_reserves_space_but_optional_permission_names_do_not() {
        let mut frames = super::super::super::widgets::elide_tests::Frames::new();
        frames.run(vec![], |ui| {
            let mut item = crate::ui::parcel_icons::ParcelIcon {
                icon: "heart-filled",
                ok: false,
                strike: false,
                label: Some("72%".into()),
                tip: "Damage allowed".into(),
                name: "Damage",
            };
            let base = rights_group_width(1);
            let damage = rights_width(ui, std::slice::from_ref(&item));
            assert!(damage > base + RIGHT_GAP);
            assert_eq!(health_label(&item), Some("72%"));
            item.ok = true;
            assert_eq!(rights_width(ui, std::slice::from_ref(&item)), base);
            item.ok = false;
            item.icon = "plane";
            assert_eq!(rights_width(ui, std::slice::from_ref(&item)), base);
        });
    }

    #[test]
    fn scaled_menu_fits_in_a_narrow_viewport() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 700.0))),
                ..Default::default()
            },
            |_| {
                crate::ui::bar_scale::set_ratio(&ctx, 1.5);
                crate::ui::bar_scale::scope(&ctx, || {
                    let local = crate::ui::bar_scale::screen(&ctx).width();
                    assert!((local - 1000.0 / 1.5).abs() < 1.0);
                    let columns = PlaceMenuColumns::new(local, 160.0, 180.0, 340.0, 90.0);
                    assert!((columns.width + 24.0) * 1.5 <= 1000.1);
                    assert!(columns.stacked);
                });
            },
        );
        output.textures_delta.clear();
    }

    #[test]
    fn rights_are_one_button_even_with_the_old_text_preference() {
        let theme = crate::theme::Theme::default();
        let p = theme.palette();
        let mut frames = super::super::super::widgets::elide_tests::Frames::new();
        frames.ctx.enable_accesskit();
        theme.apply(&frames.ctx, 1.0);
        let ctx = frames.ctx.clone();
        let mut st = super::super::islands::tests::status(true, false);
        st.islands.rights_text = true;
        for _ in 0..7 {
            st.parcel_icons.push(crate::ui::parcel_icons::ParcelIcon {
                icon: "plane",
                ok: true,
                strike: false,
                label: Some("55".into()),
                tip: "Flight allowed".into(),
                name: "Flight",
            });
        }
        let mut panels = Panels::from_settings(&crate::settings::Settings::default());
        let rect = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(1100.0, SLOT));
        let mut frame = |events| {
            let (_, platform) = frames.run_with_output(events, |ui| {
                assert_eq!(layout(ui, &st, rect).1, Detail::Position);
                place(ui, &p, &Icons::default(), &mut panels, &st, rect, Detail::Position);
            });
            assert!(panels.nav_edit.is_none());
            platform.accesskit_update.is_some_and(|update| {
                update.nodes.iter().any(|(_, node)| {
                    node.role() == egui::accesskit::Role::Button && node.label() == Some(aurora_i18n::tr!("ui-bars-parcel-rights"))
                })
            })
        };
        let mut named = false;
        for _ in 0..4 {
            named |= frame(vec![]);
        }
        assert!(named, "the permission group should be named for accessibility");
        let r = ctx
            .read_response(Id::unique("bars_place_rights_group"))
            .expect("one permission button");
        assert!((r.rect.width() - rights_group_width(7)).abs() < 0.5);
        assert!(ctx.read_response(Id::unique(("bars_place_right", 0usize))).is_none());
        assert_eq!(rights_group_width(8) - rights_group_width(7), SLOT_WIDTH + RIGHT_GAP);
        let pos = r.rect.left_center() + egui::vec2(2.0, 0.0);
        frame(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        assert!(egui::Popup::is_id_open(&ctx, egui::Popup::default_response_id(&r)));
    }
    fn pos_at(rect: Rect) -> Pos2 {
        rect.left_center() + egui::vec2(80.0, 0.0)
    }
    #[test]
    fn the_island_renders_and_focuses_the_requested_slurl_and_keeps_it_under_showloc() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let mut st = super::super::islands::tests::status(true, false);
        st.slurl = "secondlife://Aurora%20Demo/132/126/33".into();
        let mut panels = Panels::from_settings(&crate::settings::Settings::default());
        panels.nav_edit = Some(st.slurl.clone());
        panels.nav_edit_new = true;
        let rect = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(600.0, SLOT));
        for frame in 0..5 {
            ctx.run_ui(
                egui::RawInput {
                    time: Some(f64::from(frame) * 0.1),
                    ..Default::default()
                },
                |ui| {
                    place(ui, &p, &Icons::default(), &mut panels, &st, rect, Detail::Bare);
                },
            )
            .textures_delta
            .clear();
        }
        let id = Id::unique("nav_location_edit");
        assert!(ctx.read_response(id).is_some(), "the SLURL is an actual editable field");
        assert!(ctx.memory(|memory| memory.has_focus(id)));
        assert_eq!(panels.nav_edit.as_deref(), Some(st.slurl.as_str()));
        assert!(!panels.nav_edit_new);
        st.location_hidden = true;
        ctx.run_ui(Default::default(), |ui| {
            place(ui, &p, &Icons::default(), &mut panels, &st, rect, Detail::Bare);
        })
        .textures_delta
        .clear();
        // like the navigation bar (LLLocationInputCtrl): the field stays open
        assert!(panels.nav_edit.is_some(), "@showloc keeps the field open");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visit(title: &str, x: f64) -> crate::world::tphistory::HistoryItem {
        crate::world::tphistory::HistoryItem {
            title: title.into(),
            global: glam::DVec3::new(x, 256_000.0, 25.0),
            date: x,
            slurl: String::new(),
        }
    }

    /// #4370: the Recent rows are the two places before the one we stand
    /// in, newest first, and teleport by their saved position, since a
    /// Second Life history item has no SLURL.
    #[test]
    fn recent_places_keep_their_position_for_the_teleport() {
        let items = [
            visit("Old Garden, Ahern", 1.0),
            visit("Moon Garden, Lunaria", 2.0),
            visit("Bare Region", 3.0),
            visit("Here, Home", 4.0),
        ];
        let rows = recent(&items);
        assert_eq!(rows.len(), 2);
        assert_eq!(recent_label(&rows[0].title), ("Bare Region", ""));
        assert_eq!(rows[0].global, items[2].global);
        assert_eq!(recent_label(&rows[1].title), ("Moon Garden", "Lunaria"));
        assert_eq!(rows[1].global, items[1].global);
        assert!(recent(&items[..1]).is_empty());
    }

    /// The place menu keeps the width of its cards whatever the names: a
    /// recent place's long name is cut in its row and a long parcel name
    /// wraps before the star, where both widened the frame past About Land
    /// and the two fields.
    #[test]
    fn the_place_menu_keeps_its_width_under_long_names() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let mut panels = Panels::from_settings(&crate::settings::Settings::default());
        let mut st = super::super::islands::tests::status(true, false);
        let width = |st: &StatusInfo, panels: &mut Panels| {
            let mut width = 0.0;
            for _ in 0..3 {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 700.0))),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    width = ui
                        .scope(|ui| {
                            place_menu(ui, &p, &Icons::default(), panels, st);
                        })
                        .response
                        .rect
                        .width();
                });
                out.textures_delta.clear();
            }
            width
        };
        let short = width(&st, &mut panels);
        assert!(short < 680.0, "compact short names: {short}");
        st.recent = vec![visit(
            "Northern Outfitters - Main Store / Seasonal Collection & Gifts / Gallery, Boreal Lagoon",
            1.0,
        )];
        let recent = width(&st, &mut panels);
        assert!((recent - short).abs() < 0.5, "a long recent place: {recent}");
        st.recent.clear();
        // (a name without a space fills its line to the last letter, where
        // one of words may leave the star's room at the end of its lines)
        st.parcel = "AuroraPlazaWelcomeAreaInformationDeskAndCommunityGalleryOfTheNorthernLights";
        let parcel = width(&st, &mut panels);
        assert!((parcel - short).abs() < 0.5, "a long parcel name: {parcel}");
    }

    #[test]
    fn place_menu_columns_use_the_larger_localized_label_and_fit_the_screen() {
        let en = PlaceMenuColumns::new(1280.0, 100.0, 70.0, 140.0, 60.0);
        assert!(!en.stacked);
        assert_eq!(en.width, PREFERRED_MENU_WIDTH);
        assert!(en.address >= MIN_ADDRESS_WIDTH);
        assert!(en.places < en.about && en.about < en.history);
        assert!((en.width - en.about - en.places - en.history - 2.0 * MENU_GAP).abs() < 0.1);
        assert_eq!(en.width, en.address + en.copy + MENU_GAP);

        let long = PlaceMenuColumns::new(1280.0, 165.0, 130.0, 280.0, 100.0);
        assert!(!long.stacked);
        assert!(long.width > en.width);
        assert_eq!(long.history, 280.0);
        let narrow = PlaceMenuColumns::new(320.0, long.about, long.places, long.history, long.copy);
        assert!(narrow.stacked);
        assert_eq!(narrow.width, 296.0);
    }

    #[test]
    fn location_rows_fit_combined_skin_and_preference_font_scales() {
        for (skin, preference) in [(1.0, 1.0), (1.0, 2.0), (2.0, 2.0)] {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme {
                font_scale: skin,
                ..Default::default()
            };
            theme.apply(&ctx, preference);
            let p = theme.palette();
            let mut st = super::super::islands::tests::status(true, false);
            st.slurl = "http://maps.secondlife.com/secondlife/Aurora/1/2/3".into();
            let mut buttons = Vec::new();
            let mut address = Rect::NOTHING;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                    ..Default::default()
                },
                |ui| {
                    let height = place_menu_row_height(ui);
                    if skin * preference == 1.0 {
                        assert_eq!(height, MENU_ROW_H);
                    }
                    if skin * preference == 4.0 {
                        assert!(height > MENU_ROW_H, "maximum combined scale must grow the face");
                    }
                    assert_eq!(place_menu_content_height(ui, false, 0), 2.0 * (height + MENU_GAP));
                    assert_eq!(place_menu_content_height(ui, true, 0), 5.0 * (height + MENU_GAP));
                    for (icon, label) in [
                        ("info-circle-filled", "About Land"),
                        ("map-pin-filled", "Places"),
                        ("history", "Teleport history"),
                        ("copy-filled", "Copy"),
                    ] {
                        let width = crate::ui::widgets::action_button_keyed_content(ui, icon, label, None) + crate::ui::widgets::KEYED_PAD;
                        let rect = place_menu_button(ui, &p, icon, label, width, true).rect;
                        assert!((rect.height() - height).abs() < 0.1);
                        buttons.push((label, rect));
                    }
                    address = ui.scope(|ui| place_menu_address(ui, &p, &st, 600.0)).response.rect;
                    assert!(address.height() >= height - 0.1);
                },
            );
            output.textures_delta.clear();
            for (label, rect) in buttons {
                let text = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == label => Some(Rect::from_min_size(text.pos, text.galley.size())),
                        _ => None,
                    })
                    .expect("visible button text");
                assert!(
                    rect.contains_rect(text),
                    "{label}: {text:?} outside {rect:?}, scale {}",
                    skin * preference
                );
            }
            let address_text = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text().starts_with("http://") => {
                        Some(Rect::from_min_size(text.pos, text.galley.size()))
                    }
                    _ => None,
                })
                .expect("visible address text");
            assert!(
                address.contains_rect(address_text),
                "address text {address_text:?} outside {address:?}"
            );
        }
    }

    #[test]
    fn parcel_permissions_scroll_when_scaled_rows_exceed_viewport() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme {
            font_scale: 2.0,
            ..Default::default()
        };
        theme.apply(&ctx, 2.0);
        let mut st = super::super::islands::tests::status(true, false);
        for i in 0..7 {
            st.parcel_icons.push(crate::ui::parcel_icons::ParcelIcon {
                icon: "plane",
                ok: true,
                strike: false,
                label: None,
                tip: format!("Permission {i}"),
                name: "Flight",
            });
        }
        let p = theme.palette();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(320.0, 240.0))),
                ..Default::default()
            },
            |ui| {
                assert!((st.parcel_icons.len() + 1) as f32 * menu::row_height(ui) > menu::list_room(ui));
                let used = ui.scope(|ui| parcel_rights_popup(ui, &p, &st)).response.rect;
                assert!(used.height() <= 240.0, "permission popup exceeds viewport: {used:?}");
                assert!(used.width() <= 320.0, "permission popup exceeds viewport: {used:?}");
            },
        );
        output.textures_delta.clear();
    }

    #[test]
    fn short_viewport_reserves_scrolling_for_stacked_menu() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(320.0, 240.0))),
                ..Default::default()
            },
            |ui| {
                let columns = PlaceMenuColumns::new(320.0, 125.0, 100.0, 220.0, 60.0);
                assert!(columns.stacked);
                let height = place_menu_content_height(ui, columns.stacked, 2);
                assert!(height > menu::list_room(ui));
                let theme = crate::theme::Theme::default();
                let mut st = super::super::islands::tests::status(true, false);
                st.recent = vec![
                    visit("Old Garden, Test Region Alpha", 1.0),
                    visit("Moon Garden, Test Region Beta", 2.0),
                ];
                let mut panels = Panels::from_settings(&crate::settings::Settings::default());
                let used = ui
                    .scope(|ui| {
                        place_menu(ui, &theme.palette(), &Icons::default(), &mut panels, &st);
                    })
                    .response
                    .rect;
                assert!(used.height() <= 240.0, "menu should be constrained to the viewport: {used:?}");
            },
        );
        output.textures_delta.clear();
    }

    #[test]
    fn recent_visits_at_the_same_position_keep_the_selected_destination() {
        let mut first = visit("Garden, North", 10.0);
        let mut second = visit("Plaza, South", 10.0);
        first.slurl = "hop://north.example/North/10/20/25".into();
        second.slurl = "hop://south.example/South/10/20/25".into();
        let items = [first, second, visit("Current", 12.0)];
        let rows = recent(&items);
        assert_eq!(rows, [items[1].clone(), items[0].clone()]);
    }

    fn widths() -> Widths {
        Widths {
            fixed: 400.0,
            parcel: 220.0,
            region: 70.0,
            region_position: 160.0,
            forbidden_names: 110.0,
            all_names: 460.0,
        }
    }

    /// The three widths of the mockup: 1280 shows the parcel and the region,
    /// 1536 adds the position and names the forbidden rights, 1920 names
    /// them all (with the names on).
    #[test]
    fn the_place_says_more_as_the_room_grows() {
        let w = widths();
        assert_eq!(choose(&w, 715.0, true), Detail::Bare);
        assert_eq!(choose(&w, 900.0, true), Detail::ForbiddenNamed);
        assert_eq!(choose(&w, 1300.0, true), Detail::AllNamed);
        assert_eq!(choose(&w, 800.0, true), Detail::Position);
    }

    /// Off by default: the rights stay icons, whatever the room.
    #[test]
    fn without_names_the_rights_stay_icons() {
        let w = widths();
        assert_eq!(choose(&w, 5000.0, false), Detail::Position);
        assert_eq!(choose(&w, 700.0, false), Detail::Bare);
        assert_eq!(choose(&w, 10.0, false), Detail::Bare);
    }

    /// Names are drawn on one line: line breaks, tabs and runs of spaces an
    /// owner typed become single spaces.
    #[test]
    fn a_name_is_one_line() {
        assert_eq!(one_line("Moon\nGarden "), "Moon Garden");
        assert_eq!(one_line("  Moon \t\r\n  Garden"), "Moon Garden");
        assert_eq!(one_line("Lunaria Commons"), "Lunaria Commons");
        assert_eq!(one_line("\n"), "");
    }

    /// A URL an owner typed in a parcel name is a link, the rest the name.
    #[test]
    fn a_web_address_in_a_parcel_name_is_a_link() {
        assert_eq!(
            link_runs("Aurora Plaza - https://example.org"),
            vec![("Aurora Plaza - ", None), ("https://example.org", Some("https://example.org")),]
        );
        assert_eq!(
            link_runs("Shop www.example.org now"),
            vec![("Shop ", None), ("www.example.org", Some("www.example.org")), (" now", None)]
        );
    }

    /// The sentence's punctuation is not part of the address.
    #[test]
    fn trailing_punctuation_stays_out_of_the_link() {
        assert_eq!(
            link_runs("See https://example.org, then"),
            vec![
                ("See ", None),
                ("https://example.org", Some("https://example.org")),
                (", then", None),
            ]
        );
    }

    /// Place and agent links are not web addresses: they stay text in the
    /// location field, and a web address after one is still found.
    #[test]
    fn only_web_addresses_are_links() {
        assert_eq!(
            link_runs("Land secondlife://Region/1/2/3"),
            vec![("Land secondlife://Region/1/2/3", None)]
        );
        assert_eq!(
            link_runs("Land secondlife://Region/1/2/3 https://example.org now"),
            vec![
                ("Land secondlife://Region/1/2/3 ", None),
                ("https://example.org", Some("https://example.org")),
                (" now", None),
            ]
        );
    }

    #[test]
    fn labelled_links_stay_plain_and_a_literal_url_keeps_its_utf8_byte_range() {
        for label in ["café", "www.a.test"] {
            let prefix = format!("Île [https://b.test {label}] 茶 ");
            let url = "https://c.test/été";
            let name = format!("{prefix}{url}!");
            assert_eq!(link_runs(&name), vec![(prefix.as_str(), None), (url, Some(url)), ("!", None)]);
        }
    }

    /// A name without an address is one plain run.
    #[test]
    fn a_name_without_a_link_is_one_run() {
        assert_eq!(link_runs("Lunaria Commons"), vec![("Lunaria Commons", None)]);
        assert!(link_runs("").is_empty());
    }

    /// The Legacy bars make a link clickable from its char rects; a link cut
    /// by the field keeps a positive rect for the part still shown, so that
    /// part (and the "…") still opens it. The name is the grid's longest
    /// (63 bytes), the worst a real parcel can give.
    #[test]
    fn a_cut_link_keeps_a_rect_for_its_visible_part() {
        let name = "Aurora Plaza - https://example.org/really/really/really/more";
        assert!(name.len() <= 63, "a parcel name the grid accepts");
        let field = 220.0;
        let ctx = egui::Context::default();
        let mut out = None;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.allocate_ui_with_layout(Vec2::new(field, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_max_width(field);
                let mut job = egui::text::LayoutJob::default();
                let format = egui::TextFormat {
                    font_id: FontId::proportional(12.0),
                    ..Default::default()
                };
                job.append("Aurora Plaza - ", 0.0, format.clone());
                let start = job.text.chars().count();
                job.append("https://example.org/really/really/really/more", 0.0, format);
                let end = job.text.chars().count();
                let (origin, galley, _) = egui::Label::new(job).truncate().layout_in_ui(ui);
                let rects = crate::ui::chat::range_rects(&galley, origin, start..end);
                out = Some((origin, galley, rects));
            });
        });
        output.textures_delta.clear();
        let (origin, galley, rects) = out.expect("a frame ran");
        assert!(galley.elided, "the name is cut at the field's width");
        assert!(galley.size().x <= field + 0.5, "the field keeps its width: {}", galley.size().x);
        let rect = rects
            .iter()
            .find(|r| r.width() > 0.5)
            .unwrap_or_else(|| panic!("the visible part of the link has a rect: {rects:?}"));
        assert!(
            (rect.right() - (origin.x + galley.size().x)).abs() < 1.0,
            "the cut link covers the …: {rect:?} in {}",
            galley.size().x
        );
    }

    /// The parcel's name and the region beside it share one baseline,
    /// whatever their letters: a name with accents, or one starting with a
    /// glyph from a fallback face, sits where a plain one does. Centring
    /// each text on its own ink put them up to 3 px apart.
    #[test]
    fn the_parcel_and_the_region_share_a_baseline() {
        let ctx = egui::Context::default();
        let mut out = None;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter().clone();
            let layout = |text: &str, size: f32| painter.layout_no_wrap(text.into(), FontId::proportional(size), Color32::WHITE);
            let baseline = crate::ui::widgets::centered_baseline(&painter, FontId::proportional(13.0), 20.0);
            let names = [
                "Lunaria Commons",
                "\u{c9}\u{c2}\u{ce} Tower",
                "\u{2b50} Moon Garden",
                "Glyph Bay jpq",
            ];
            let drawn: Vec<f32> = names
                .iter()
                .map(|n| layout(n, 13.0))
                .chain([layout("Demo Region (132, 126, 33)", 12.0)])
                .map(|g| {
                    crate::ui::widgets::baseline_origin(&painter, &g, 0.0, baseline).y + crate::ui::widgets::galley_baseline(&painter, &g)
                })
                .collect();
            // the old placement: each text centred on its own ink at y 20
            let inked: Vec<f32> = [layout("Lunaria Commons", 13.0), layout("\u{c9}\u{c2}\u{ce} Tower", 13.0)]
                .iter()
                .map(|g| (20.0 - crate::ui::widgets::ink_rect(g).center().y).round() + crate::ui::widgets::galley_baseline(&painter, g))
                .collect();
            out = Some((baseline, drawn, inked));
        });
        output.textures_delta.clear();
        let (baseline, drawn, inked) = out.expect("a frame ran");
        for (i, b) in drawn.iter().enumerate() {
            assert!((b - baseline).abs() <= 0.5, "text {i} on {b}, not on {baseline}");
        }
        assert!(
            (inked[0] - inked[1]).abs() >= 1.0,
            "the ink-centred names were already aligned: {inked:?}"
        );
    }

    #[test]
    fn a_level_is_never_wider_than_the_room_it_was_chosen_for() {
        let w = widths();
        for room in (600..1600).step_by(10) {
            let room = room as f32;
            let d = choose(&w, room, true);
            assert!(d == Detail::Bare || w.natural(d) <= room, "{room}: {d:?}");
        }
    }
}
