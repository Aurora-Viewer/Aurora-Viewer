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
// The place menu's one place search (sections, typos, Enter on a name opens
// Discover): ported from MCD Next (MCDUnreal/Source/MCDNext/MCDPlaceSuggest.cpp),
// Copyright (C) 2026 novamcdowell (McDowells), contributed by the author under
// GPL-3.0-or-later.
// See NOTICE.md.

//! The place island of the Aurora bars: back, forward, home, favourites,
//! then the place (rating, parcel, region and position, the parcel's
//! rights) and the landmark star. A click on the place opens its menu
//! (SLURL, destination, rights, About Land, history, home, Places, recent
//! places), the destination field ready to type or paste into, replacing
//! the location field Firestorm edits in place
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
use crate::ui::parcel_icons::{GLYPH, ParcelIcon, SLOT_HEIGHT, SLOT_WIDTH};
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
/// Between two rights; after the name of a right.
const RIGHT_GAP: f32 = 2.0;
const NAME_AFTER: f32 = 6.0;
const NAME_SIZE: f32 = 11.5;
/// Set once the destination field of the open place menu took the focus.
const DEST_FOCUSED: &str = "bars_place_destination_focused";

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

/// Whether a right is named at `detail`.
fn named(it: &ParcelIcon, detail: Detail) -> bool {
    match detail {
        Detail::AllNamed => true,
        Detail::ForbiddenNamed => !it.ok,
        _ => false,
    }
}

fn name_font() -> FontId {
    FontId::proportional(NAME_SIZE)
}

/// The text after a right's icon: its name, the health when damage is on.
fn right_text(it: &ParcelIcon, detail: Detail) -> Option<String> {
    match (named(it, detail), &it.label) {
        (true, Some(l)) => Some(format!("{} {l}", it.name)),
        (true, None) => Some(it.name.to_owned()),
        (false, Some(l)) => Some(l.clone()),
        (false, None) => None,
    }
}

fn right_width(ui: &egui::Ui, it: &ParcelIcon, detail: Detail) -> f32 {
    SLOT_WIDTH
        + right_text(it, detail).map_or(0.0, |t| {
            RIGHT_GAP + ui.painter().layout_no_wrap(t, name_font(), Color32::PLACEHOLDER).size().x.ceil() + NAME_AFTER
        })
}

fn rights_width(ui: &egui::Ui, items: &[ParcelIcon], detail: Detail) -> f32 {
    let n = items.len() as f32;
    items.iter().map(|it| right_width(ui, it, detail)).sum::<f32>() + RIGHT_GAP * (n - 1.0).max(0.0)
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
    let icons = rights_width(ui, &st.parcel_icons, Detail::Bare);
    let rights_gap = if st.parcel_icons.is_empty() { 0.0 } else { LOC_GAP };
    Widths {
        fixed: buttons + place + icons + rights_gap,
        parcel: width(parcel, parcel_font(ui.ctx())),
        region: region_w,
        region_position: with_position,
        forbidden_names: rights_width(ui, &st.parcel_icons, Detail::ForbiddenNamed) - icons,
        all_names: rights_width(ui, &st.parcel_icons, Detail::AllNamed) - icons,
    }
}

/// The place island's rectangle in `span` (the room between the menu and
/// the account islands) and what it shows there.
pub fn layout(ui: &egui::Ui, st: &StatusInfo, span: Rect) -> (Rect, Detail) {
    let widths = measure(ui, st);
    let detail = choose(&widths, span.width(), st.islands.rights_text);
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
    widths.natural(choose(&widths, f32::INFINITY, st.islands.rights_text))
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
    if menu::check(
        ui,
        p,
        "text-size",
        aurora_i18n::tr!("ui-options-place-bar-rights-text"),
        look.rights_text,
        true,
    ) {
        *action = Some(BarAction::PlaceBar {
            stretch: look.stretch,
            rights_text: !look.rights_text,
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
    let resp = ui.interact(rect, Id::unique("bars_place_location"), Sense::click());
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let hot = resp.hovered() || open;
    slot_face(ui, p, rect, hot, false);
    let under = if hot { p.raised } else { p.bar };
    let painter = ui.painter_at(rect);
    let cy = rect.center().y;

    // from the right: the rights
    let rights_w = rights_width(ui, &st.parcel_icons, detail);
    let rights_left = rect.right() - LOC_RIGHT - rights_w;

    // from the left: the badge, the parcel, the region
    let mut x = rect.left() + LOC_LEFT;
    let badge = Rect::from_center_size(Pos2::new(x + BADGE / 2.0, cy), Vec2::splat(BADGE));
    crate::ui::widgets::paint_maturity_badge(&painter, p, st.maturity, badge, crate::ui::widgets::inner_radius(ui.visuals()));
    x += BADGE + LOC_GAP;
    let (parcel, region, position) = texts(st);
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
    let link_color = crate::ui::colors::text(crate::ui::colors::get().chat_urls);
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

    // the rights: each one says what it is; a click opens About Land
    let mut rx = rights_left;
    // (in front of them, in the room the text leaves: the shader notice)
    if let Some(work) = crate::ui::shader_notice::in_bar(ui.ctx()) {
        let size = Vec2::new(crate::ui::shader_notice::BAR_WIDTH, SLOT_HEIGHT);
        let slot = Rect::from_min_size(Pos2::new(rx - RIGHT_GAP - size.x, cy - SLOT_HEIGHT / 2.0), size);
        crate::ui::shader_notice::bar_slot(ui, p, slot, work);
    }
    for (i, it) in st.parcel_icons.iter().enumerate() {
        let w = right_width(ui, it, detail);
        let slot = Rect::from_min_size(Pos2::new(rx, cy - SLOT_HEIGHT / 2.0), Vec2::new(w, SLOT_HEIGHT));
        rx += w + RIGHT_GAP;
        let r = ui.interact(slot, Id::unique(("bars_place_right", i)), Sense::click());
        if r.hovered() {
            ui.painter()
                .rect_filled(slot.expand(1.0), ui.visuals().window_corner_radius, p.raised);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let col = if it.ok { p.muted_dim } else { p.danger };
        let glyph = crate::ui::parcel_icons::glyph_rect(slot);
        paint_icon(ui, icons, it.icon, glyph, GLYPH, col);
        if it.strike {
            let bg = if r.hovered() { p.raised } else { under };
            crate::ui::parcel_icons::paint_strike(ui.painter(), glyph, bg, col);
        }
        if let Some(t) = right_text(it, detail) {
            let g = ui.painter().layout_no_wrap(t, name_font(), col);
            crate::ui::widgets::paint_ink_left(ui.painter(), g, Pos2::new(glyph.right() + RIGHT_GAP, cy), col);
        }
        if r.on_hover_text(aurora_i18n::tr!("ui-parcel-icons-click-about-land", value0 = it.tip.to_string()))
            .clicked()
        {
            let id = crate::ui::land::window_id(panels.about_land_classic);
            crate::ui::widgets::toggle_floater(ui.ctx(), id, &mut panels.about_land);
        }
    }

    // MCD Next's location field (Preferences › Aurora › Place search): a
    // click turns the place into the search field itself, its list under
    // it; the place's menu stays on the right click's options. The classic
    // bars keep the place menu, with the same search in its field.
    if st.place_search_inline && !st.classic_bars {
        if resp.clicked() {
            panels.nav_edit = Some(st.slurl.clone());
            panels.nav_edit_new = true;
        }
        if let Some(typed) = crate::demo::place_search::typed_in_bar(ui.ctx()) {
            panels.nav_edit = Some(typed);
            panels.nav_edit_new = true;
        }
        let resp = resp.on_hover_text(aurora_i18n::tr!("place-search-bar-tip"));
        place_options(&resp, p, st, &mut action);
        return action;
    }
    demo_open(ui.ctx(), &resp, super::demo::Open::Place);
    if !open {
        // the next opening gives the destination field the keyboard again
        ui.ctx().data_mut(|d| d.remove::<bool>(Id::unique(DEST_FOCUSED)));
    }
    menu::dropdown_placed(
        &resp,
        p,
        egui::PopupCloseBehavior::CloseOnClickOutside,
        Some((egui::RectAlign::BOTTOM_START, 10.0)),
        |ui| {
            if let Some(a) = place_menu(ui, p, icons, panels, st) {
                // "Find regions named …" keeps the menu for the answers
                if !matches!(a, BarAction::FindRegions(_)) {
                    ui.close();
                }
                action = Some(a);
            }
        },
    );
    let resp = resp.on_hover_text(aurora_i18n::tr!("ui-bars-place-menu-tip"));
    place_options(&resp, p, st, &mut action);
    action
}

/// The place's menu: its head (rating, parcel, region, position and
/// rating's name), About Land, the SLURL to copy, a destination to type,
/// the rights in words, then the teleport history, home, Places and the
/// places seen last.
fn place_menu(ui: &mut egui::Ui, p: &Palette, icons: &Icons, panels: &mut Panels, st: &StatusInfo) -> Option<BarAction> {
    // the menu keeps the width of its cards: a recent place's or a
    // landmark's long name is cut in its row, which widened the frame past
    // them (an empty band at the right of About Land and the two fields)
    menu::fixed_width(ui, MENU_WIDTH, |ui| place_menu_content(ui, p, icons, panels, st))
}

/// The place menu's width, that of its cards: About Land, the SLURL and the
/// destination field.
const MENU_WIDTH: f32 = 400.0;
/// The head's star, with the room at its right.
const HEAD_STAR: f32 = SLOT + 4.0;
/// The list of the places found: its most and its least height.
const LIST_H: std::ops::RangeInclusive<f32> = 120.0..=380.0;
/// Under the menu's last row: its frame, and a gap to the screen's edge.
const MENU_FOOT: f32 = 16.0;

fn place_menu_content(ui: &mut egui::Ui, p: &Palette, icons: &Icons, panels: &mut Panels, st: &StatusInfo) -> Option<BarAction> {
    let mut action = None;
    let (parcel, region, _) = texts(st);
    // the head
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.add_space(6.0);
        crate::ui::widgets::maturity_badge(ui, p, st.maturity, BADGE);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            // a long parcel name wraps before the star, which keeps its
            // place at the right end (the name took the whole line and
            // pushed the star out of the menu, widening it)
            if !st.location_hidden {
                ui.set_max_width((ui.available_width() - 10.0 - HEAD_STAR).max(0.0));
            }
            ui.label(
                egui::RichText::new(&parcel)
                    .font(FontId::new(14.0, crate::ui::fonts::semibold(ui.ctx())))
                    .color(p.ink),
            );
            let mut sub = vec![];
            if !region.is_empty() {
                sub.push(region.clone());
            }
            if !st.location_hidden {
                sub.push(format!("{:.0}, {:.0}, {:.0}", st.position.x, st.position.y, st.position.z));
            }
            if !st.maturity.is_empty() {
                sub.push(st.maturity.to_owned());
            }
            ui.label(egui::RichText::new(sub.join(" · ")).size(12.0).color(p.muted));
        });
        // the star: edits this parcel's landmark, or creates one (none
        // under @showloc, as the island's)
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if st.location_hidden {
                return;
            }
            ui.add_space(HEAD_STAR - SLOT);
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(SLOT), Sense::click());
            ui.painter().rect_filled(
                rect,
                ui.visuals().window_corner_radius,
                if resp.hovered() {
                    p.raised.lerp_to_gamma(p.ink, 0.16)
                } else {
                    p.raised
                },
            );
            let lit = st.parcel_landmark.as_ref();
            let (icon, tint) = if lit.is_some() { ("star-filled", p.amber) } else { ("star", p.ink) };
            paint_icon(ui, icons, icon, rect, ICON, tint);
            let tip = match lit {
                Some(lm) if lm.favorite => aurora_i18n::tr!("landmark-star-in-favorites", name = lm.name.clone()),
                Some(lm) => aurora_i18n::tr!("landmark-star-in-landmarks", name = lm.name.clone()),
                None => aurora_i18n::tr!("landmark-star-add").to_owned(),
            };
            if resp.on_hover_text(tip).clicked() {
                action = Some(BarAction::LandmarkStar(match lit {
                    Some(lm) => StarAction::Edit(lm.item),
                    None => StarAction::MoreOptions,
                }));
            }
        });
    });
    ui.add_space(6.0);
    // About Land first, the width of the menu: what this menu is opened for
    // most (it was a row among the others, below the rights)
    if crate::ui::widgets::action_button(
        ui,
        p,
        "info-circle-filled",
        aurora_i18n::tr!("common-about-land"),
        crate::ui::widgets::ActionKind::Flat,
        Vec2::new(MENU_WIDTH, 28.0),
    )
    .clicked()
    {
        let id = crate::ui::land::window_id(panels.about_land_classic);
        crate::ui::widgets::toggle_floater(ui.ctx(), id, &mut panels.about_land);
        ui.close();
    }
    ui.add_space(6.0);
    // the SLURL, to copy
    crate::ui::widgets::pills::field_frame(ui, p).show(ui, |ui| {
        ui.set_width(MENU_WIDTH - 18.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            crate::ui::widgets::glyph(ui, "link", p.muted, 14.0);
            let copy = aurora_i18n::tr!("ui-bars-copy");
            let button_w = 80.0;
            let text_w = ui.available_width() - button_w - 7.0;
            ui.add_sized(
                Vec2::new(text_w, 20.0),
                egui::Label::new(egui::RichText::new(&st.slurl).size(12.5).color(p.ink)).truncate(),
            );
            if crate::ui::widgets::action_button_if(
                ui,
                p,
                "copy-filled",
                copy,
                crate::ui::widgets::ActionKind::Flat,
                Vec2::new(button_w, 22.0),
                slurl_copy_enabled(st),
            )
            .clicked()
            {
                ui.ctx().copy_text(st.slurl.clone());
            }
        });
    });
    ui.add_space(6.0);
    // a destination: SLURL, Region/x/y/z or a region's name, then Enter
    let dest_id = Id::unique("bars_place_destination");
    let (field_key, picker_key) = (dest_id.with("field"), dest_id.with("picker"));
    let mut text = ui.ctx().data_mut(|d| d.get_temp::<String>(dest_id)).unwrap_or_default();
    if super::demo::get().locations && ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT) == super::location_suggest::DEMO_FRAME {
        text = super::location_suggest::DEMO_TYPED.to_owned();
    }
    if let Some(typed) = crate::demo::place_search::typed_in_bar(ui.ctx()) {
        text = typed;
    }
    // one place search over the places visited lately, the landmarks, the
    // regions and the Destination Guide, forgiving typos (MCD Next's
    // location field, `ui/place_search.rs`). Kept under @showloc, as
    // LLLocationInputCtrl::rebuildLocationHistory has no RLVa test.
    let index = crate::place_search::index(ui.ctx());
    let limits = crate::place_search::Limits::default();
    let mut picker = crate::ui::place_search::Picker::load(ui.ctx(), picker_key).with_region_lookup();
    picker.refresh(&index, &text, &limits);
    // the arrows go to the list, once it shows, before the field takes them
    let field_id = ui.ctx().data(|d| d.get_temp::<Id>(field_key));
    if let Some(id) = field_id.filter(|id| !text.trim().is_empty() && ui.memory(|m| m.has_focus(*id))) {
        picker.arrows(ui, id);
    }
    let dest = &mut text;
    let field = ui
        .horizontal(|ui| {
            crate::ui::widgets::pills::icon_field(ui, p, "search-filled", dest, aurora_i18n::tr!("place-search-hint"), MENU_WIDTH)
        })
        .inner;
    // the field takes the keyboard as the menu opens: a click on the place,
    // paste, Enter teleports, as the Legacy Viewer's location field does
    // (LLLocationInputCtrl, #1569); once only, so a click elsewhere in the
    // menu keeps its focus
    let focused_id = Id::unique(DEST_FOCUSED);
    if !ui.ctx().data(|d| d.get_temp::<bool>(focused_id)).unwrap_or(false) {
        picker.drop_choice();
        field.request_focus();
        if field.has_focus() {
            ui.ctx().data_mut(|d| d.insert_temp(focused_id, true));
        }
    }
    // typing searches only what the viewer holds (no request to the grid)
    picker.refresh(&index, dest, &limits);
    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let mut take = if enter { picker.enter(ui.ctx(), dest) } else { None };
    // what the text finds, under the field, in sections; Enter or a click
    // takes a row. The list takes the room that the rest of the menu (as
    // tall as it was last) leaves on the screen: a menu too tall to stand
    // under the place moves beside it, away from the field one types in
    let rest_key = dest_id.with("rest");
    if !dest.trim().is_empty() && !picker.is_empty() {
        crate::ui::place_search::mark_active(ui.ctx());
        ui.add_space(4.0);
        let rest = ui.ctx().data(|d| d.get_temp::<f32>(rest_key)).unwrap_or(0.0);
        let room = crate::ui::bar_scale::screen(ui.ctx()).bottom() - ui.cursor().top() - rest - MENU_FOOT;
        if let Some(pick) = picker.show(ui, p, dest, room.clamp(*LIST_H.start(), *LIST_H.end())) {
            take = Some(pick);
        }
    }
    let rest_top = ui.cursor().top();
    // "Find regions named …", and a place RLVa refuses, leave the field as
    // it is
    let asks = matches!(take, Some(crate::ui::place_search::Pick::FindRegions(_)));
    if asks || (enter && take.is_none()) {
        field.request_focus();
    }
    if let Some(pick) = take {
        if !asks {
            dest.clear();
        }
        action = Some(crate::ui::place_search::bar_action(pick));
    }
    picker.store(ui.ctx(), picker_key);
    ui.ctx().data_mut(|d| {
        d.insert_temp(dest_id, text);
        d.insert_temp(field_key, field.id);
    });
    // the rights, in words
    menu::heading(ui, p, aurora_i18n::tr!("ui-bars-parcel-rights"));
    for it in &st.parcel_icons {
        let color = if it.ok { p.ink } else { p.danger };
        let icon_color = if it.ok { p.muted } else { p.danger };
        let text = crate::ui::parcel_icons::headline(&it.tip);
        menu::info_colored(ui, it.icon, text, icon_color, color).on_hover_text(&it.tip);
    }
    menu::separator(ui, p);
    if menu::item_keys(ui, p, "history", aurora_i18n::tr!("common-teleport-history"), "Alt+H") {
        action = Some(BarAction::TeleportHistory);
    }
    if menu::item_if(ui, p, "home-filled", aurora_i18n::tr!("common-go-home"), st.home_entry) {
        action = Some(BarAction::TeleportHome);
    }
    if menu::item(ui, p, "map-pin-filled", aurora_i18n::tr!("common-places")) {
        crate::ui::widgets::toggle_floater(ui.ctx(), "places", &mut panels.places);
    }
    if !st.recent.is_empty() {
        menu::heading(ui, p, aurora_i18n::tr!("ui-bars-recent-places"));
        for item in &st.recent {
            let (name, region) = recent_label(&item.title);
            if menu::item_keys(ui, p, "arrow-back-up", name, region) {
                action = Some(BarAction::TeleportSavedPlace(item.clone()));
            }
        }
    }
    let rest = ui.min_rect().bottom() - rest_top;
    ui.ctx().data_mut(|d| d.insert_temp(rest_key, rest));
    action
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

    /// The location field as the place search (Preferences › Aurora › Place
    /// search), driven frame by frame.
    struct SearchField {
        ctx: egui::Context,
        panels: Panels,
        st: StatusInfo<'static>,
        rect: Rect,
        time: f64,
        screen: Vec2,
    }

    const SCREEN: Vec2 = Vec2::new(1000.0, 700.0);

    impl SearchField {
        fn new(rect: Rect) -> SearchField {
            use crate::place_search::{Candidate, Index, Source, Target};
            let ctx = egui::Context::default();
            let region = |name: &str| Candidate::new(Source::Region, name, name, Target::Region(name.to_owned()));
            let hideout = Candidate::new(Source::Saved, "My hideout", "", Target::Landmark(uuid::Uuid::from_u128(7)));
            let index = Index::new(vec![hideout, region("Lantern Isle"), region("Harbourmoor")], 1);
            crate::place_search::publish(&ctx, std::sync::Arc::new(index));
            let mut st = super::super::islands::tests::status(true, false);
            st.slurl = "secondlife://Aurora%20Demo/132/126/33".into();
            st.place_search_inline = true;
            SearchField {
                ctx,
                panels: Panels::from_settings(&crate::settings::Settings::default()),
                st,
                rect,
                time: 0.0,
                screen: SCREEN,
            }
        }

        /// As a click on the place opens it: on the SLURL, all selected.
        fn open(&mut self) {
            self.panels.nav_edit = Some(self.st.slurl.clone());
            self.panels.nav_edit_new = true;
            for _ in 0..4 {
                assert!(self.frame(vec![]).is_none());
            }
            assert!(self.focused());
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> Option<BarAction> {
            self.time += 0.1;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let p = crate::theme::Theme::default().palette();
            let (ctx, panels, st, rect) = (&self.ctx, &mut self.panels, &self.st, self.rect);
            let mut action = None;
            crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                crate::ui::bar_scale::scope(ctx, || {
                    action = place(ui, &p, &Icons::default(), panels, st, rect, Detail::Bare);
                });
                crate::ui::bar_scale::end_frame(ctx);
            }));
            action
        }

        fn click(&mut self) {
            let pos = Pos2::new(self.rect.left() + 60.0, self.rect.center().y);
            let press = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(vec![egui::Event::PointerMoved(pos)]);
            self.frame(vec![press(true)]);
            self.frame(vec![press(false)]);
            self.frame(vec![]);
        }

        fn focused(&self) -> bool {
            self.ctx.memory(|m| m.has_focus(Id::unique("nav_location_edit")))
        }
    }

    fn field_rect() -> Rect {
        Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(600.0, SLOT))
    }

    fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn typed(text: &str) -> egui::Event {
        egui::Event::Text(text.into())
    }

    /// Both looks draw this block since the bars are made of blocks: a click
    /// turns the islands' place into the field, and opens the place menu
    /// with the classic bars, whatever Preferences › Aurora › Place search.
    #[test]
    fn a_click_opens_the_place_menu_with_the_classic_bars() {
        for (classic, inline) in [(false, true), (false, false), (true, true), (true, false)] {
            let mut f = SearchField::new(field_rect());
            f.st.classic_bars = classic;
            f.st.place_search_inline = inline;
            f.click();
            let field = inline && !classic;
            assert_eq!(f.panels.nav_edit.is_some(), field, "classic {classic}, in the field {inline}");
            assert_eq!(egui::Popup::is_any_open(&f.ctx), !field, "classic {classic}, in the field {inline}");
        }
    }

    /// The place menu stays under the place in a low window, whatever is
    /// found: its list takes the room the rest of the menu leaves, where the
    /// menu moved beside the place, away from the field one types in.
    #[test]
    fn the_place_menu_stays_under_the_place_while_its_list_grows() {
        use crate::place_search::{Candidate, Index, Source, Target};
        let mut f = SearchField::new(field_rect());
        f.st.classic_bars = true;
        f.screen.y = 460.0;
        let found = (0..12).map(|n| {
            let name = format!("Lantern {n}");
            let source = if n % 2 == 0 { Source::Region } else { Source::Destination };
            Candidate::new(source, &name, &name, Target::Region(name.clone()))
        });
        crate::place_search::publish(&f.ctx, std::sync::Arc::new(Index::new(found.collect(), 2)));
        f.click();
        let field = Id::unique("bars_place_destination").with("field");
        let menu = |f: &SearchField| {
            let id = f.ctx.data(|d| d.get_temp::<Id>(field)).expect("the field of the menu");
            let field = f.ctx.read_response(id).expect("shown");
            (field.rect.min, f.ctx.memory(|m| m.area_rect(field.layer_id.id)).expect("the menu"))
        };
        let (at, before) = menu(&f);
        f.frame(vec![typed("lantern")]);
        for _ in 0..4 {
            f.frame(vec![]);
            let (now, area) = menu(&f);
            assert_eq!(now, at, "the field stays where one types: {area:?}");
            assert!(area.bottom() <= f.screen.y, "{area:?}");
            assert!(area.height() > before.height() + 100.0, "with its list: {before:?} {area:?}");
        }
    }

    /// The field's own list in a low window: whole under its field, with the
    /// rows below it, however many places are found.
    #[test]
    fn the_list_of_the_field_stays_under_it_in_a_low_window() {
        use crate::place_search::{Candidate, Index, Source, Target};
        for height in [380.0, 460.0, 700.0] {
            let mut f = SearchField::new(field_rect());
            f.screen.y = height;
            let found = (0..20).map(|n| {
                let name = format!("Lantern {n}");
                let source = [Source::Region, Source::Destination, Source::Recent][n % 3];
                Candidate::new(source, &name, &name, Target::Region(name.clone()))
            });
            crate::place_search::publish(&f.ctx, std::sync::Arc::new(Index::new(found.collect(), 2)));
            f.open();
            f.frame(vec![typed("lantern")]);
            for _ in 0..4 {
                f.frame(vec![]);
                let list = Id::unique("nav_location_edit").with("mcd_list");
                let area = f.ctx.memory(|m| m.area_rect(list)).expect("the list");
                assert!(area.top() >= field_rect().bottom(), "{area:?} in {height}");
                assert!(area.bottom() <= height, "{area:?} in {height}");
            }
        }
    }

    /// Enter goes to a place only once its list shows: opened on the SLURL,
    /// the field shows none, so the arrows choose nothing.
    #[test]
    fn enter_never_goes_to_a_place_the_field_does_not_show() {
        let mut f = SearchField::new(field_rect());
        f.open();
        assert!(f.frame(vec![key(egui::Key::ArrowDown)]).is_none());
        assert!(f.frame(vec![key(egui::Key::Enter)]).is_none());
        assert_eq!(f.panels.nav_edit, None, "Enter with nothing typed closes the field");
        // emptied by hand: the same
        f.open();
        assert!(f.frame(vec![key(egui::Key::Backspace)]).is_none());
        assert_eq!(f.panels.nav_edit.as_deref(), Some(""));
        assert!(f.frame(vec![key(egui::Key::ArrowDown), key(egui::Key::Enter)]).is_none());
        assert_eq!(f.panels.nav_edit, None);
        // something typed: the list, its rows by the arrows
        f.open();
        assert!(f.frame(vec![typed("hideout")]).is_none());
        assert!(f.frame(vec![key(egui::Key::ArrowDown)]).is_none());
        assert!(matches!(f.frame(vec![key(egui::Key::Enter)]), Some(BarAction::TeleportLandmark(_))));
        assert_eq!(f.panels.nav_edit, None);
    }

    /// A slow frame holds the last letters and Enter: all of them count.
    #[test]
    fn enter_takes_all_that_was_typed_before_it() {
        let mut f = SearchField::new(field_rect());
        f.open();
        f.frame(vec![typed("Lantern")]);
        let action = f.frame(vec![typed(" Isle"), key(egui::Key::Enter)]);
        assert!(matches!(action, Some(BarAction::TeleportTo(link)) if link.contains("Lantern%20Isle/")));
        f.open();
        let action = f.frame(vec![typed("harb"), typed("orr/1/2/3"), key(egui::Key::Enter)]);
        assert!(matches!(action, Some(BarAction::LookUpPlace(text)) if text == "harborr/1/2/3"));
    }

    /// "Find regions named …" and a place RLVa refuses leave the field, its
    /// text and the keyboard as they are.
    #[test]
    fn the_field_stays_for_the_regions_asked_and_for_a_refusal() {
        let mut f = SearchField::new(field_rect());
        f.open();
        f.frame(vec![typed("harbour")]);
        f.frame(vec![key(egui::Key::ArrowDown), key(egui::Key::ArrowDown)]);
        let action = f.frame(vec![key(egui::Key::Enter)]);
        assert!(matches!(action, Some(BarAction::FindRegions(name)) if name == "harbour"));
        assert_eq!(f.panels.nav_edit.as_deref(), Some("harbour"));
        assert!(f.focused());
        let refused = crate::ui::place_search::Gate {
            location: false,
            landmark: true,
        };
        crate::ui::place_search::publish_gate(&f.ctx, refused);
        f.frame(vec![key(egui::Key::ArrowUp)]);
        assert!(f.frame(vec![key(egui::Key::Enter)]).is_none(), "a region under @tploc");
        assert!(f.frame(vec![]).is_none());
        assert_eq!(f.panels.nav_edit.as_deref(), Some("harbour"));
        assert!(f.focused());
    }

    /// Preferences › Interface › Bar scale: the list is laid out in the
    /// bars' points like the field over it, and stays on the screen.
    #[test]
    fn the_list_follows_the_bars_own_scale() {
        use egui::emath::TSTransform;
        let list = Id::unique("nav_location_edit").with("mcd_list");
        let layer = egui::LayerId::new(egui::Order::Foreground, list);
        for ratio in [1.0, 0.75, 1.5] {
            // the field at the right edge of the screen, in the bars' points
            let screen = SCREEN / ratio;
            let rect = Rect::from_min_size(Pos2::new(screen.x - 320.0, 20.0), Vec2::new(300.0, SLOT));
            let mut f = SearchField::new(rect);
            crate::ui::bar_scale::set_ratio(&f.ctx, ratio);
            f.open();
            f.frame(vec![typed("lantern")]);
            f.frame(vec![]);
            let shown = f.ctx.layer_transform_to_global(layer).unwrap_or_default();
            assert_eq!(shown, TSTransform::from_scaling(ratio), "bars at {ratio}");
            let area = f.ctx.memory(|m| m.area_rect(list)).unwrap();
            assert!(area.top() >= rect.top() + 8.0, "under the field: {area:?} at {ratio}");
            let on_screen = shown.mul_rect(area);
            assert!(
                on_screen.left() >= 0.0 && on_screen.right() <= SCREEN.x + 0.5,
                "{on_screen:?} at {ratio}"
            );
            assert!(on_screen.bottom() <= SCREEN.y + 0.5, "{on_screen:?} at {ratio}");
        }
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
        assert!((short - MENU_WIDTH).abs() < 0.5, "short names: {short}");
        st.recent = vec![visit(
            "Northern Outfitters - Main Store / Seasonal Collection & Gifts / Gallery, Boreal Lagoon",
            1.0,
        )];
        let recent = width(&st, &mut panels);
        assert!((recent - MENU_WIDTH).abs() < 0.5, "a long recent place: {recent}");
        st.recent.clear();
        // (a name without a space fills its line to the last letter, where
        // one of words may leave the star's room at the end of its lines)
        st.parcel = "AuroraPlazaWelcomeAreaInformationDeskAndCommunityGalleryOfTheNorthernLights";
        let parcel = width(&st, &mut panels);
        assert!((parcel - MENU_WIDTH).abs() < 0.5, "a long parcel name: {parcel}");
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
