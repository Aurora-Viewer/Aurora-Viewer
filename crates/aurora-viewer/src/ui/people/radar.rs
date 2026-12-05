// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fspanelradar.cpp, newview/fspanelradar.h, newview/fsradar.cpp,
//   newview/fsradar.h, newview/fsradarentry.cpp, newview/fsradarentry.h,
//   newview/fsradarmenu.cpp, newview/fsradarmenu.h
//     Copyright (c) 2013 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//     with changes by Holy Gavenkrantz (patch provided, enter-only radar
//     reports), Cinder Roxley (FS:CR, Milkshake-style radar alerts; radar names
//     by distance) and PanteraPolnocy (FS:PP, radar alert sounds; radar bridge
//     option)
//   newview/fsradarlistctrl.cpp, newview/fsradarlistctrl.h
//     Copyright (c) 2011 Arrehn Oberlander
//     originally LGPL 2.1 only
//   newview/llavataractions.cpp, newview/llavataractions.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (SL:KB, zoom-in check)
//   newview/rlvui.cpp
//     Copyright (c) 2009-2011, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! "Near you" tab of the People window: Firestorm's radar (columns,
//! sorting, options and names of panel_fs_radar.xml, fspanelradar.cpp,
//! fsradarlistctrl.cpp, fsradarentry.cpp and menu_fs_radar_options.xml,
//! originally LGPL 2.1), drawn the Aurora way.

use super::{PeopleAction, PeopleUi};
use crate::theme::Palette;
use crate::ui::context::{self, AvatarList, CtxAction};
use crate::ui::{menu, widgets};
use crate::world::World;
use crate::world::radar::{Radar, chat_ranges};
use aurora_net::profile::flags;
use egui::{Color32, Rect, Sense, Vec2};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

/// Columns of the list, in their order on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Column {
    Name,
    Voice,
    Region,
    Typing,
    Sitting,
    Payment,
    Notes,
    Age,
    Seen,
    Range,
}

impl Column {
    pub(super) const ALL: [Column; 10] = [
        Column::Name,
        Column::Voice,
        Column::Region,
        Column::Typing,
        Column::Sitting,
        Column::Payment,
        Column::Notes,
        Column::Age,
        Column::Seen,
        Column::Range,
    ];

    /// Bit of FSRadarColumnConfig.
    pub(super) const fn bit(self) -> u32 {
        match self {
            Column::Name => 1,
            Column::Voice => 2,
            Column::Region => 4,
            Column::Typing => 8,
            Column::Sitting => 16,
            Column::Payment => 32,
            Column::Age => 64,
            Column::Seen => 128,
            Column::Range => 256,
            Column::Notes => 512,
        }
    }

    /// Its index in `ALL`, the value of `RadarSettings::sort`.
    pub(super) fn sort_index(self) -> u8 {
        Column::ALL.iter().position(|c| *c == self).unwrap_or(0) as u8
    }

    /// The name and the range cannot be hidden.
    const fn optional(self) -> bool {
        !matches!(self, Column::Name | Column::Range)
    }

    /// Width; the name takes what the others leave.
    const fn width(self) -> f32 {
        match self {
            Column::Name => 0.0,
            Column::Voice | Column::Typing | Column::Sitting | Column::Payment | Column::Notes => 20.0,
            Column::Region => 16.0,
            Column::Age => 46.0,
            Column::Seen => 56.0,
            Column::Range => 58.0,
        }
    }

    /// Icon of the column: the header of a narrow one, its entry in the
    /// menus (columns, sort).
    pub(super) const fn icon(self) -> &'static str {
        match self {
            Column::Name => "sort-ascending-letters",
            Column::Voice => "microphone-filled",
            Column::Region => "map-pin-filled",
            Column::Typing => "keyboard-filled",
            Column::Sitting => "armchair",
            Column::Payment => "credit-card-filled",
            Column::Notes => "note",
            Column::Age => "cake",
            Column::Seen => "clock-filled",
            Column::Range => "current-location-filled",
        }
    }

    /// Title in the header of a column of figures, short enough for it.
    fn short(self) -> &'static str {
        match self {
            Column::Seen => aurora_i18n::tr!("radar-col-seen-short"),
            Column::Range => aurora_i18n::tr!("radar-col-range-short"),
            _ => self.title(),
        }
    }

    fn title(self) -> &'static str {
        match self {
            Column::Name => aurora_i18n::tr!("common-name"),
            Column::Voice => aurora_i18n::tr!("common-voice"),
            Column::Region => aurora_i18n::tr!("radar-col-region"),
            Column::Typing => aurora_i18n::tr!("radar-col-typing"),
            Column::Sitting => aurora_i18n::tr!("radar-col-sitting"),
            Column::Payment => aurora_i18n::tr!("radar-col-payment"),
            Column::Notes => aurora_i18n::tr!("radar-col-notes"),
            Column::Age => aurora_i18n::tr!("radar-col-age"),
            Column::Seen => aurora_i18n::tr!("radar-col-seen"),
            Column::Range => aurora_i18n::tr!("common-distance"),
        }
    }
}

/// Firestorm settings of the radar.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct RadarSettings {
    /// FSRadarColumnConfig: bits of the columns shown.
    pub columns: u32,
    /// ShowRadarMinimap. Off by default, unlike Firestorm (asked by the
    /// human): a first launch opens the mini-map window beside the radar,
    /// which would show the same map twice. The options menu turns it on.
    pub show_minimap: bool,
    /// LimitRadarByRange, with NearMeRange.
    pub limit_range: bool,
    pub range: f32,
    /// FSRadarShowMutedAndDerendered.
    pub show_muted: bool,
    /// RadarNameFormat: 0 display name, 1 username, 2 "Display (username)",
    /// 3 "username (Display)".
    pub name_format: u8,
    /// FSRadarColorNamesByDistance.
    pub color_names: bool,
    /// FSMilkshakeRadarToasts: alerts as notifications instead of chat lines.
    pub toasts: bool,
    /// RadarReportChatRangeEnter / Leave, RadarReportDrawRangeEnter / Leave,
    /// RadarReportSimRangeEnter / Leave.
    pub chat_enter: bool,
    pub chat_leave: bool,
    pub draw_enter: bool,
    pub draw_leave: bool,
    pub region_enter: bool,
    pub region_leave: bool,
    /// The seven UISndRadar* sounds all play: a mirror of the preferences
    /// (set by the app each frame, written back when the menu changes it),
    /// not a setting of its own. An Aurora entry: the Legacy Viewer sets
    /// them one by one in Preferences › Chat › Radar only.
    #[serde(skip)]
    pub alert_sounds: bool,
    /// RadarEnterChannelAlert / RadarLeaveChannelAlert: the arrivals and
    /// departures sent to our scripts on `script_channel`
    /// (RadarAlertChannel, a setting the Legacy Viewer does not show either).
    pub enter_scripts: bool,
    pub leave_scripts: bool,
    pub script_channel: i32,
    /// FSRadarEnhanceByBridge: fill missing coarse altitudes through our bridge.
    pub enhance_by_bridge: bool,
    /// RadarAvatarAgeAlert, with RadarAvatarAgeAlertValue (days).
    pub age_alert: bool,
    pub age_alert_days: u32,
    /// Sorted column (index in `Column::ALL`, the order of the enum) and
    /// direction.
    pub sort: u8,
    pub sort_descending: bool,
    /// The Aurora rows in their compact density (one line each, for a
    /// crowd) instead of the rich ones grouped by range.
    pub compact: bool,
}

impl Default for RadarSettings {
    fn default() -> Self {
        RadarSettings {
            columns: 1023,
            show_minimap: false,
            limit_range: false,
            range: 162.0,
            show_muted: true,
            name_format: 0,
            color_names: false,
            toasts: false,
            chat_enter: false,
            chat_leave: false,
            draw_enter: false,
            draw_leave: false,
            region_enter: false,
            region_leave: false,
            alert_sounds: false,
            enter_scripts: false,
            leave_scripts: false,
            script_channel: crate::world::radar::SCRIPT_ALERT_CHANNEL,
            enhance_by_bridge: true,
            age_alert: false,
            age_alert_days: 7,
            // nearest first: who is around matters more than the alphabet
            // (Firestorm sorts by name until a header is clicked)
            sort: Column::Range as u8,
            sort_descending: false,
            compact: false,
        }
    }
}

impl RadarSettings {
    pub(super) fn shows(&self, column: Column) -> bool {
        !column.optional() || self.columns & column.bit() != 0
    }

    /// The radar needs the profiles: a column shows them, or the age alert
    /// watches them.
    pub fn wants_profiles(&self) -> bool {
        self.age_alert || [Column::Payment, Column::Notes, Column::Age].into_iter().any(|c| self.shows(c))
    }
}

/// What the tab reads besides the world.
pub struct RadarData<'a> {
    pub radar: &'a Radar,
    pub settings: &'a mut RadarSettings,
    /// Voice participants: level and speaking.
    pub voice: &'a HashMap<Uuid, (f32, bool)>,
    pub draw_distance: f32,
    /// Logged in to Second Life (not OpenSim): a double click zooms on an
    /// avatar at any distance (LLAvatarActions::canZoomIn).
    pub second_life: bool,
    /// Clock of the radar's sweeps.
    pub now: f64,
    /// Profile pictures the viewer holds.
    pub pics: &'a HashMap<Uuid, egui::TextureHandle>,
}

/// Name of an avatar in the radar and its alerts (FSRadarEntry::getRadarName):
/// with both names, a display name that is only the username is not repeated.
pub fn radar_name(world: &World, id: &Uuid, format: u8) -> String {
    // under @shownames every avatar of the radar is anonymous, the
    // exceptions of the restriction included
    if names_hidden(world) {
        return world.rlva_anonymous(*id).display_name.clone();
    }
    let names = &world.social.avatar_names;
    let Some(name) = names.get(id) else {
        return world.person_name(id).unwrap_or_else(|| "…".into());
    };
    let user = name.user_name_for_display(&names.options);
    let display = &name.display_name;
    match format {
        1 => user,
        2 if !name.is_default => format!("{display} ({user})"),
        3 if !name.is_default => format!("{user} ({display})"),
        2 | 3 => user,
        _ => display.clone(),
    }
}

/// @shownames in the radar: FSRadarEntry::getRadarName anonymises every row,
/// FSRadar::updateRadarList blanks the notes, writes "---" for the age and
/// leaves the friends' names plain, FSRadarEntry::checkAge gives no age
/// alert, FSPanelRadar::updateButtons greys the friendship offer and the
/// gear, and FSRadarListCtrl::handleRightMouseDown opens no menu.
pub(super) fn names_hidden(world: &World) -> bool {
    world.rlva.has("shownames")
}

/// @shownearby empties the list: FSPanelRadar::updateList writes why as the
/// list's comment, and FSRadar::updateRadarList dashes the counters.
pub(super) fn nearby_hidden(world: &World) -> bool {
    world.rlva.has("shownearby")
}

/// The line of an empty list: why, when a restriction empties it.
pub(super) fn empty_text(world: &World) -> &'static str {
    if nearby_hidden(world) {
        aurora_i18n::tr!("rlva-blocked-nearby")
    } else {
        aurora_i18n::tr!("radar-empty")
    }
}

/// The mini-map of the list is drawn: its option is on and @showminimap is
/// not set (RlvUIEnabler::onToggleShowMinimap, rlvui.cpp, hides the
/// "minimaplayout" panel of the people panel and of the radar).
pub(super) fn shows_minimap(world: &World, settings: &RadarSettings) -> bool {
    settings.show_minimap && !world.rlva.has("showminimap")
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(super) enum Payment {
    Unknown,
    None,
    OnFile,
    Used,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Age {
    Unknown,
    Hidden,
    Days(i64),
}

/// An avatar of the list, as both looks show it.
pub(super) struct Row {
    pub id: Uuid,
    pub name: String,
    pub friend: bool,
    pub muted: bool,
    /// In the voice channel: speaking or not.
    pub voice: Option<bool>,
    pub same_region: bool,
    pub typing: bool,
    pub sitting: bool,
    pub payment: Payment,
    pub note: String,
    pub age: Age,
    /// Seconds since the first sighting.
    pub seen: f64,
    pub range: Option<f32>,
    pub loaded: bool,
    /// In a region a teleport left behind: faded until it leaves the list.
    pub left_behind: bool,
    /// Under @shownames ([`names_hidden`]): nothing of the row tells who it is.
    pub anonymous: bool,
}

/// Whether a double click sends the camera to an avatar of the list
/// (FSRadar::zoomAvatar, LLAvatarActions::canZoomIn). A drawn avatar is
/// followed at once. One known only by its radar position is reached there
/// and followed once it is drawn (the app waits for it), as the Legacy Viewer
/// zooms on the radar entry's global position. On Second Life any distance
/// is reached: the simulator sends what is around the camera, so the avatar
/// arrives once the camera is there. On OpenSim an avatar beyond the draw
/// distance is refused (RenderFarClip), as the Legacy Viewer does. Without a
/// height there is no point to look at: refused on both, where the Legacy
/// Viewer would look at the 1020 m placeholder height.
pub(super) fn zoom_on(loaded: bool, range: Option<f32>, draw_distance: f32, second_life: bool) -> Result<(), super::ZoomRefusal> {
    use super::ZoomRefusal;
    if loaded {
        return Ok(());
    }
    match range {
        None => Err(ZoomRefusal::Unplaced),
        Some(range) if !second_life && range > draw_distance => Err(ZoomRefusal::BeyondDrawDistance { range, draw_distance }),
        Some(_) => Ok(()),
    }
}

/// Seconds during which more double clicks on the same refused row say
/// nothing more.
const ZOOM_REFUSAL_QUIET: f64 = 10.0;

/// The double click of a row, in either look: the camera goes to the avatar,
/// or the chat says once why it cannot.
pub(super) fn zoom_from_list(ui: &egui::Ui, st: &mut PeopleUi, row: &Row, data: &RadarData, actions: &mut Vec<PeopleAction>) {
    match zoom_on(row.loaded, row.range, data.draw_distance, data.second_life) {
        Ok(()) => {
            st.zoom_refused = None;
            context::request(ui.ctx(), CtxAction::ZoomAvatar(row.id));
        }
        Err(why) => {
            let now = ui.input(|i| i.time);
            if st
                .zoom_refused
                .is_some_and(|(id, at)| id == row.id && now - at < ZOOM_REFUSAL_QUIET)
            {
                return;
            }
            st.zoom_refused = Some((row.id, now));
            actions.push(PeopleAction::ZoomRefused {
                name: row.name.clone(),
                why,
            });
        }
    }
}

/// Age in days of a profile, when it tells it (also for the age alert).
pub fn age_days(profile: &aurora_net::AvatarProfile, unix_now: f64) -> Option<i64> {
    if profile.hide_age == Some(true) {
        return None;
    }
    profile.born.map(|born| ((unix_now - born) / 86_400.0).floor() as i64)
}

fn unix_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// The avatars of the list, filtered and in the order chosen.
pub(super) fn rows(world: &World, data: &RadarData, filter: &str) -> Vec<Row> {
    if nearby_hidden(world) {
        return Vec::new();
    }
    let settings = &*data.settings;
    let anonymous = names_hidden(world);
    let today = unix_now();
    let mut rows: Vec<Row> = data
        .radar
        .entries()
        .filter_map(|e| {
            let muted = world.mutes.is_muted_id(&e.id);
            if muted && !settings.show_muted {
                return None;
            }
            if settings.limit_range && !e.range.is_some_and(|d| d <= settings.range) {
                return None;
            }
            let name = radar_name(world, &e.id, settings.name_format);
            // (an anonymous row is found by what it shows only: its other
            // names would tell an exception of @shownames apart)
            let found = if anonymous {
                filter.is_empty() || name.to_lowercase().contains(filter)
            } else {
                super::matches_name(world, crate::world::names::NameScope::World, &e.id, &name, filter)
            };
            if !found {
                return None;
            }
            let profile = world.profiles.get(&e.id);
            let payment = match profile {
                None => Payment::Unknown,
                Some(p) if p.flags & flags::TRANSACTED != 0 => Payment::Used,
                Some(p) if p.flags & flags::IDENTIFIED != 0 => Payment::OnFile,
                Some(_) => Payment::None,
            };
            let age = match profile {
                None => Age::Unknown,
                _ if anonymous => Age::Unknown,
                Some(p) if p.hide_age == Some(true) => Age::Hidden,
                Some(p) => age_days(p, today).map_or(Age::Unknown, Age::Days),
            };
            Some(Row {
                id: e.id,
                name,
                friend: !anonymous && world.social.is_friend(&e.id),
                muted,
                // a blocked resident shows no voice state (FSRadarEntry)
                voice: data.voice.get(&e.id).filter(|_| !muted).map(|(_, speaking)| *speaking),
                same_region: e.same_region,
                typing: e.typing,
                sitting: e.sitting,
                payment,
                note: profile.filter(|_| !anonymous).and_then(|p| p.notes.clone()).unwrap_or_default(),
                age,
                seen: (data.now - e.first_seen).max(0.0),
                range: e.range,
                loaded: e.loaded,
                left_behind: e.left_behind,
                anonymous,
            })
        })
        .collect();
    let column = Column::ALL.get(settings.sort as usize).copied().unwrap_or(Column::Name);
    rows.sort_by(|a, b| {
        use std::cmp::Ordering;
        let by_name = || crate::natural_order::cmp(&a.name, &b.name);
        // the lit rows of a flag column come first
        let flag = |x: bool, y: bool| y.cmp(&x);
        let order = match column {
            Column::Name => Ordering::Equal,
            Column::Voice => b.voice.cmp(&a.voice),
            Column::Region => flag(a.same_region, b.same_region),
            Column::Typing => flag(a.typing, b.typing),
            Column::Sitting => flag(a.sitting, b.sitting),
            Column::Payment => b.payment.cmp(&a.payment),
            Column::Notes => flag(!a.note.is_empty(), !b.note.is_empty()),
            Column::Age => {
                let days = |r: &Row| match r.age {
                    Age::Days(d) => d,
                    _ => i64::MAX,
                };
                days(a).cmp(&days(b))
            }
            Column::Seen => a.seen.total_cmp(&b.seen),
            Column::Range => a.range.unwrap_or(f32::MAX).total_cmp(&b.range.unwrap_or(f32::MAX)),
        };
        let order = order.then_with(by_name);
        if settings.sort_descending { order.reverse() } else { order }
    });
    rows
}

/// Color of a range (and of a name colored by distance), shared with the
/// name tags.
fn range_color(p: &Palette, range: Option<f32>) -> Color32 {
    crate::ui::colors::range_color(p, range)
}

/// "h:mm:ss" since the first sighting.
fn seen_text(seconds: f64) -> String {
    let s = seconds as u64;
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

pub(super) fn icon(ui: &egui::Ui, name: &str, cell: Rect, size: f32, tint: Color32) {
    if let Some(texture) = crate::ui::icons::global(name) {
        let rect = Rect::from_center_size(cell.center(), Vec2::splat(size));
        let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        ui.painter().image(texture.id(), rect, uv, tint);
    }
}

/// Write `text` against the right edge of `cell`.
fn text_right(ui: &egui::Ui, text: String, cell: Rect, size: f32, color: Color32, bold: bool) {
    let font_id = egui::FontId::proportional(size);
    let format = if bold {
        widgets::bold_format(ui, font_id, color)
    } else {
        egui::TextFormat::simple(font_id, color)
    };
    let galley = ui.painter().layout_job(egui::text::LayoutJob::single_section(text, format));
    let left = egui::pos2(cell.right() - 6.0 - galley.size().x, cell.center().y);
    let painter = ui.painter().with_clip_rect(cell);
    if bold && let Some(offset) = widgets::faux_bold_offset(ui) {
        widgets::paint_ink_left(&painter, galley.clone(), left + offset, color);
    }
    widgets::paint_ink_left(&painter, galley, left, color);
}

/// Keep the resident identifiable before spending width on the fixed columns.
const MIN_NAME_WIDTH: f32 = 60.0;

fn cells(settings: &RadarSettings, row: Rect) -> Vec<(Column, Rect)> {
    if row.width() <= 0.0 {
        return Vec::new();
    }
    // The Legacy Viewer table can be dragged narrower than its configured
    // columns. Drop whole optional cells until they fit, keeping range first.
    let mut spare = row.width() - MIN_NAME_WIDTH - Column::Range.width();
    let show_range = spare >= 0.0;
    let visible: Vec<_> = Column::ALL
        .into_iter()
        .filter(|column| match column {
            Column::Name => true,
            Column::Range => show_range,
            _ if settings.shows(*column) => {
                spare -= column.width();
                spare >= 0.0
            }
            _ => false,
        })
        .collect();
    let name = row.width() - visible.iter().map(|c| c.width()).sum::<f32>();
    let mut x = row.left();
    visible
        .into_iter()
        .map(|column| {
            let width = if column == Column::Name { name } else { column.width() };
            let cell = Rect::from_min_max(egui::pos2(x, row.top()), egui::pos2(x + width, row.bottom()));
            x += width;
            (column, cell)
        })
        .collect()
}

fn header(ui: &mut egui::Ui, p: &Palette, settings: &mut RadarSettings, counts: Option<(usize, usize, usize)>, list: egui::Id) {
    // the columns over those of the rows, left of the list's scroll bar
    let columns = widgets::header_width(ui, list);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::hover());
    ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.field);
    for (column, cell) in cells(settings, rect.with_max_x(rect.left() + columns)) {
        let index = column.sort_index();
        let resp = ui.interact(cell, ui.scope_id().with(("radar_header", index)), Sense::click());
        let sorted = settings.sort == index;
        let color = if sorted || resp.hovered() { p.ink } else { p.muted };
        let font = egui::FontId::proportional(12.0);
        let mut tip = column.title().to_owned();
        match column {
            Column::Name => {
                // no counts under @shownearby: dashes, as mAvatarStats
                let [total, region, chat] = match counts {
                    Some((total, region, chat)) => [total, region, chat].map(|n| n.to_string()),
                    None => std::array::from_fn(|_| "-".to_owned()),
                };
                let text = aurora_i18n::tr!("radar-name-header", total = total, region = region, chat = chat);
                let left = egui::pos2(cell.left() + 8.0, cell.center().y);
                widgets::paint_elided(ui, &text, left, cell.width() - 24.0, font.clone(), color);
                tip = aurora_i18n::tr!("radar-name-header-tip").to_owned();
            }
            Column::Age | Column::Seen | Column::Range => text_right(ui, column.short().to_owned(), cell, 12.0, color, false),
            _ => icon(ui, column.icon(), cell, 14.0, color),
        }
        if sorted {
            // the arrow of the sorted column: after the name, before the
            // title of a column of figures, under an icon
            let title = ui.painter().layout_no_wrap(column.short().to_owned(), font.clone(), color).size().x;
            let arrow = if settings.sort_descending {
                "caret-down-filled"
            } else {
                "caret-up-filled"
            };
            let at = match column {
                Column::Name => egui::pos2(cell.right() - 10.0, cell.center().y),
                Column::Age | Column::Seen | Column::Range => egui::pos2(cell.right() - 6.0 - title - 7.0, cell.center().y),
                _ => egui::pos2(cell.center().x, cell.bottom() - 4.0),
            };
            let arrow_rect = Rect::from_center_size(at, Vec2::splat(8.0));
            if cell.contains_rect(arrow_rect) {
                icon(ui, arrow, arrow_rect, 8.0, p.violet_light);
            }
        }
        if resp.clicked() {
            if sorted {
                settings.sort_descending = !settings.sort_descending;
            } else {
                settings.sort = index;
                settings.sort_descending = false;
            }
        }
        resp.on_hover_text(tip);
    }
}

/// Paint one avatar; returns the text of the cell under the pointer.
#[allow(clippy::too_many_arguments)]
fn paint_row(
    ui: &egui::Ui,
    p: &Palette,
    world: &World,
    data: &RadarData,
    row: &Row,
    rect: Rect,
    pointer: Option<egui::Pos2>,
) -> Option<String> {
    let mut tip = None;
    for (column, cell) in cells(data.settings, rect) {
        let under = pointer.is_some_and(|at| cell.contains(at));
        let mut say = |text: String| {
            if under {
                tip = Some(text);
            }
        };
        match column {
            Column::Name => {
                let color = if data.settings.color_names {
                    range_color(p, row.range)
                } else if row.muted {
                    p.muted
                } else {
                    p.ink
                };
                let color = crate::ui::colors::resident_name(world, &row.id, color);
                let painter = ui.painter().with_clip_rect(cell);
                // Give the name the space of the picture in a narrow column.
                let cell = if cell.width() >= MIN_NAME_WIDTH + 4.0 + PICTURE {
                    let picture = Rect::from_min_size(egui::pos2(cell.left() + 4.0, cell.center().y - PICTURE / 2.0), Vec2::splat(PICTURE));
                    let face = data.pics.get(&row.id).filter(|_| !row.anonymous);
                    widgets::avatar_picture(ui, p, picture, face, &row.name, row.muted);
                    crate::ui::avatar_marks::ring(ui, world, &row.id, picture, false);
                    cell.with_min_x(picture.right())
                } else {
                    cell
                };
                let room = cell.width() - 12.0;
                if room < 13.0 {
                    say(row.name.clone());
                    continue;
                }
                // friends in bold, blocked residents in italics
                let mut format = egui::TextFormat {
                    font_id: egui::FontId::proportional(13.0),
                    color,
                    italics: row.muted,
                    ..Default::default()
                };
                if row.friend {
                    widgets::embolden(ui, &mut format);
                }
                let mut job = egui::text::LayoutJob::single_section(row.name.clone(), format);
                // a member of the Aurora team's tag after the name, cut before it
                // (none on an anonymous row: FSRadarEntry::onAvatarNameCache
                // clears `mIsLinden` under RLVa's `@shownames`)
                let mark = crate::world::staff::mark(world, &row.id).filter(|_| !row.anonymous);
                let staff = crate::ui::staff::width(ui, p, mark, 13.0);
                let staff = if staff > 0.0 && room - staff - 6.0 >= 40.0 {
                    staff + 6.0
                } else {
                    0.0
                };
                job.wrap = egui::text::TextWrapping::truncate_at_width(room - staff);
                let galley = ui.painter().layout_job(job);
                if galley.elided {
                    say(row.name.clone());
                }
                let left = egui::pos2(cell.left() + 8.0, cell.center().y);
                if staff > 0.0 {
                    let at = left + Vec2::new(galley.size().x + 6.0, 0.0);
                    crate::ui::staff::paint_at(ui, &painter, p, mark, at, 13.0);
                }
                if row.friend
                    && let Some(offset) = widgets::faux_bold_offset(ui)
                {
                    widgets::paint_ink_left(&painter, galley.clone(), left + offset, color);
                }
                widgets::paint_ink_left(&painter, galley, left, color);
            }
            Column::Voice => {
                if let Some(speaking) = row.voice {
                    icon(ui, "microphone-filled", cell, 14.0, if speaking { p.success } else { p.ink });
                    say(if speaking {
                        aurora_i18n::tr!("radar-voice-speaking").to_owned()
                    } else {
                        aurora_i18n::tr!("radar-voice-connected").to_owned()
                    });
                }
            }
            Column::Region => {
                if row.same_region {
                    let dot = Rect::from_center_size(cell.center(), Vec2::splat(8.0));
                    ui.painter()
                        .rect_filled(dot, crate::ui::widgets::inner_radius(ui.visuals()), p.violet_light);
                    say(aurora_i18n::tr!("radar-col-region").to_owned());
                }
            }
            Column::Typing => {
                if row.typing {
                    icon(ui, "keyboard-filled", cell, 14.0, p.teal);
                    say(aurora_i18n::tr!("radar-col-typing").to_owned());
                }
            }
            Column::Sitting => {
                if row.sitting {
                    icon(ui, "armchair", cell, 14.0, p.ink);
                    say(aurora_i18n::tr!("radar-col-sitting").to_owned());
                }
            }
            Column::Payment => match row.payment {
                Payment::Unknown => {}
                Payment::None => {
                    icon(ui, "credit-card-off", cell, 14.0, p.muted_dim);
                    say(aurora_i18n::tr!("radar-payment-none").to_owned());
                }
                Payment::OnFile => {
                    icon(ui, "credit-card-filled", cell, 14.0, p.amber);
                    say(aurora_i18n::tr!("radar-payment-on-file").to_owned());
                }
                Payment::Used => {
                    icon(ui, "credit-card-filled", cell, 14.0, p.success);
                    say(aurora_i18n::tr!("radar-payment-used").to_owned());
                }
            },
            Column::Notes => {
                if !row.note.is_empty() {
                    icon(ui, "note", cell, 14.0, p.violet_light);
                    say(row.note.clone());
                }
            }
            Column::Age => match row.age {
                _ if row.anonymous => text_right(ui, "---".to_owned(), cell, 12.0, p.muted_dim, false),
                Age::Unknown => {}
                Age::Hidden => text_right(ui, aurora_i18n::tr!("radar-age-hidden").to_owned(), cell, 12.0, p.muted_dim, false),
                Age::Days(days) => {
                    let young = (0..=i64::from(data.settings.age_alert_days)).contains(&days);
                    let color = if young { p.danger } else { p.muted };
                    text_right(ui, format!("{days}"), cell, 12.0, color, young);
                    say(aurora_i18n::tr!("radar-age-days", days = days));
                }
            },
            Column::Seen => text_right(ui, seen_text(row.seen), cell, 12.0, p.muted, false),
            Column::Range => {
                let color = range_color(p, row.range);
                match row.range {
                    // bold while the avatar itself is drawn
                    Some(d) => text_right(
                        ui,
                        aurora_i18n::number(f64::from(d), 2),
                        cell,
                        12.0,
                        color,
                        row.loaded && d <= data.draw_distance,
                    ),
                    None => text_right(
                        ui,
                        format!(">{}", aurora_i18n::number(f64::from(data.draw_distance), 0)),
                        cell,
                        12.0,
                        color,
                        false,
                    ),
                }
            }
        }
    }
    tip
}

/// Side of the buttons beside the filter.
pub(super) const TOOL: f32 = 24.0;
/// How much of a row shows while its avatar is in a region left behind.
pub(super) const LEFT_BEHIND_OPACITY: f32 = 0.35;
/// Side of the profile picture of a row.
pub(super) const PICTURE: f32 = 18.0;

/// Face of a button of the list's toolbar: the theme's button around an icon.
pub(super) fn tool_button<'a>(p: &Palette, icon: &str, enabled: bool) -> egui::Button<'a> {
    let tint = if enabled { p.ink } else { p.muted_dim };
    let button = match crate::ui::icons::global(icon) {
        Some(texture) => {
            egui::Button::image(egui::Image::from_texture(egui::load::SizedTexture::new(texture.id(), Vec2::splat(14.0))).tint(tint))
        }
        None => egui::Button::new(""),
    };
    button.min_size(Vec2::splat(TOOL))
}

/// A toolbar button opening a menu.
pub(super) fn tool_menu(ui: &mut egui::Ui, p: &Palette, icon: &str, tip: &str, enabled: bool, content: impl FnOnce(&mut egui::Ui)) {
    if !enabled {
        ui.add_enabled(false, tool_button(p, icon, false)).on_disabled_hover_text(tip);
        return;
    }
    let (resp, _) = egui::containers::menu::MenuButton::from_button(tool_button(p, icon, true)).ui(ui, content);
    resp.on_hover_text(tip);
}

/// The options' toolbar button: a `menu::dropdown`, which keeps the menu
/// open for a click on the radius value (`menu::keep_open_on`).
fn options_button(ui: &mut egui::Ui, p: &Palette, s: &mut RadarSettings, blocked: &mut bool) {
    let tip = aurora_i18n::tr!("radar-options");
    let resp = ui.add(tool_button(p, "adjustments-filled", true));
    menu::dropdown(&resp, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
        options_menu(ui, p, s, blocked);
    });
    resp.on_hover_text(tip);
}

/// Options of the list (menu_fs_radar_options.xml). `blocked` asks for the
/// block list.
pub(super) fn options_menu(ui: &mut egui::Ui, p: &Palette, s: &mut RadarSettings, blocked: &mut bool) {
    // the value of the entry above it, under its text
    let value_row = |ui: &mut egui::Ui, enabled: bool, label: &str, value: egui::DragValue| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.add_space(menu::TEXT_INDENT - 6.0);
            ui.add_enabled(enabled, egui::Label::new(egui::RichText::new(label).size(12.5).color(p.muted)));
            // the click that starts typing the value leaves the menu open (#5792)
            let r = ui.add_enabled(enabled, value);
            menu::keep_open_on(ui, r.rect);
        });
    };
    menu::toggle(
        ui,
        p,
        "mountain-filled",
        aurora_i18n::tr!("radar-opt-bridge"),
        &mut s.enhance_by_bridge,
    );
    menu::toggle(ui, p, "compass-filled", aurora_i18n::tr!("radar-opt-minimap"), &mut s.show_minimap);
    menu::toggle(
        ui,
        p,
        "current-location-filled",
        aurora_i18n::tr!("radar-opt-limit-range"),
        &mut s.limit_range,
    );
    value_row(
        ui,
        s.limit_range,
        aurora_i18n::tr!("radar-opt-range"),
        egui::DragValue::new(&mut s.range).range(20.0..=4096.0).speed(2.0).suffix(" m"),
    );
    menu::toggle(ui, p, "user-x", aurora_i18n::tr!("radar-opt-show-muted"), &mut s.show_muted);
    menu::submenu(ui, p, "id-filled", aurora_i18n::tr!("radar-opt-name-format"), true, |ui| {
        for (format, icon, label) in [
            (0, "user-filled", aurora_i18n::tr!("radar-name-display")),
            (1, "at", aurora_i18n::tr!("radar-name-user")),
            (2, "id-filled", aurora_i18n::tr!("radar-name-display-user")),
            (3, "user-square", aurora_i18n::tr!("radar-name-user-display")),
        ] {
            if menu::check(ui, p, icon, label, s.name_format == format, true) {
                s.name_format = format;
            }
        }
    });
    menu::submenu(ui, p, "layout-columns", aurora_i18n::tr!("radar-opt-columns"), true, |ui| {
        for column in Column::ALL.into_iter().filter(|c| c.optional()) {
            let mut on = s.columns & column.bit() != 0;
            if menu::toggle(ui, p, column.icon(), column.title(), &mut on) {
                s.columns ^= column.bit();
            }
        }
    });
    menu::toggle(
        ui,
        p,
        "palette-filled",
        aurora_i18n::tr!("radar-opt-color-names"),
        &mut s.color_names,
    );
    menu::separator(ui, p);
    menu::submenu(ui, p, "send-filled", aurora_i18n::tr!("radar-opt-report-to"), true, |ui| {
        if menu::check(ui, p, "messages-filled", aurora_i18n::tr!("radar-report-chat"), !s.toasts, true) {
            s.toasts = false;
        }
        if menu::check(ui, p, "bell-filled", aurora_i18n::tr!("radar-report-toasts"), s.toasts, true) {
            s.toasts = true;
        }
    });
    menu::toggle(ui, p, "volume", aurora_i18n::tr!("radar-opt-sounds"), &mut s.alert_sounds);
    // one icon per range, the same as the radar's (eye: drawn, bubble:
    // chat, pin: region)
    menu::toggle(ui, p, "eye-filled", aurora_i18n::tr!("radar-opt-draw-enter"), &mut s.draw_enter);
    menu::toggle(ui, p, "eye-filled", aurora_i18n::tr!("radar-opt-draw-leave"), &mut s.draw_leave);
    menu::toggle(ui, p, "message-filled", aurora_i18n::tr!("radar-opt-chat-enter"), &mut s.chat_enter);
    menu::toggle(ui, p, "message-filled", aurora_i18n::tr!("radar-opt-chat-leave"), &mut s.chat_leave);
    menu::toggle(
        ui,
        p,
        "map-pin-filled",
        aurora_i18n::tr!("radar-opt-region-enter"),
        &mut s.region_enter,
    );
    menu::toggle(
        ui,
        p,
        "map-pin-filled",
        aurora_i18n::tr!("radar-opt-region-leave"),
        &mut s.region_leave,
    );
    menu::toggle(ui, p, Column::Age.icon(), aurora_i18n::tr!("radar-opt-age-alert"), &mut s.age_alert);
    value_row(
        ui,
        s.age_alert,
        aurora_i18n::tr!("radar-opt-age-days"),
        egui::DragValue::new(&mut s.age_alert_days).range(0..=365).speed(0.2),
    );
    menu::toggle(ui, p, "code", aurora_i18n::tr!("radar-opt-enter-scripts"), &mut s.enter_scripts);
    menu::toggle(ui, p, "code", aurora_i18n::tr!("radar-opt-leave-scripts"), &mut s.leave_scripts);
    menu::separator(ui, p);
    if menu::item(ui, p, "user-off", aurora_i18n::tr!("radar-opt-show-blocked")) {
        *blocked = true;
    }
}

/// The radar tab. `blocked` is set when the options ask for the block list.
pub fn tab(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    data: &mut RadarData,
    st: &mut PeopleUi,
    map: &mut dyn FnMut(&mut egui::Ui, Vec2),
    actions: &mut Vec<PeopleAction>,
    blocked: &mut bool,
) {
    st.radar_selected.retain(|id| data.radar.get(id).is_some());
    let first = st.radar_selected.first().copied();
    // one line: the filter, then the buttons of the list (its options, the
    // menu of the selection, a friendship offer). Laid out from the right,
    // the filter takes exactly what the buttons leave
    let line = Vec2::new(ui.available_width(), TOOL);
    ui.allocate_ui_with_layout(line, egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let anonymous = names_hidden(world);
        let can_befriend = !anonymous && first.is_some_and(|id| !world.social.is_friend(&id));
        let add = ui
            .add_enabled(can_befriend, tool_button(p, "user-plus", can_befriend))
            .on_hover_text(aurora_i18n::tr!("radar-add-friend"));
        if add.clicked()
            && let Some(id) = first
        {
            context::request(ui.ctx(), CtxAction::AddFriend(id));
        }
        tool_menu(
            ui,
            p,
            "settings-filled",
            aurora_i18n::tr!("radar-selection-menu"),
            first.is_some() && !anonymous,
            |ui| {
                if st.radar_selected.len() > 1 {
                    context::avatars_menu(ui, p, world, &st.radar_selected);
                } else if let Some(id) = first {
                    context::avatar_list_menu(ui, p, world, id, AvatarList::Nearby);
                }
            },
        );
        options_button(ui, p, data.settings, blocked);
        // `search_box` keeps the field inside what the buttons leave; raw
        // `search_field` / TextEdit could allocate wider and grow the floater
        // every frame while an edge was held (#3033).
        let w = ui.available_width();
        widgets::search_box(ui, p, &mut st.filter, aurora_i18n::tr!("ui-people-filter"), w);
    });
    ui.add_space(4.0);
    if shows_minimap(world, data.settings) {
        ui.vertical_centered(|ui| map(ui, Vec2::new(ui.available_width().min(320.0), 150.0)));
        ui.add_space(4.0);
    }
    let filter = st.filter.trim().to_lowercase();
    let list = rows(world, data, &filter);
    let order: Vec<Uuid> = list.iter().map(|r| r.id).collect();
    let anonymous = names_hidden(world);
    let counts = (!nearby_hidden(world)).then(|| {
        (
            data.radar.total,
            list.iter().filter(|r| r.same_region).count(),
            list.iter().filter(|r| r.range.is_some_and(|d| d <= chat_ranges().say)).count(),
        )
    });
    let rows_id = ui.scope_id().with("radar_list");
    header(ui, p, data.settings, counts, rows_id);
    let out = crate::ui::scroll_area::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            if list.is_empty() {
                ui.add_space(8.0);
                ui.label(egui::RichText::new(empty_text(world)).size(12.0).color(p.muted));
            }
            let radius = ui.visuals().window_corner_radius;
            for row in &list {
                // dragged onto a conversation, the resident joins it
                let (rect, resp) = super::rows::allocate(ui, row.id, Vec2::new(ui.available_width(), 22.0));
                widgets::reveal_search_selection(
                    ui,
                    &resp,
                    st.radar_anchor
                        .filter(|id| st.radar_selected.contains(id))
                        .or_else(|| st.radar_selected.last().copied())
                        == Some(row.id),
                );
                resp.dnd_set_drag_payload(crate::ui::call_invite::PersonDrag(row.id));
                if !ui.is_rect_visible(rect) {
                    if !anonymous {
                        super::rows::list_menu(
                            &resp,
                            p,
                            world,
                            crate::world::names::NameScope::World,
                            &st.radar_selected,
                            row.id,
                            AvatarList::Nearby,
                        );
                    }
                    continue;
                }
                let selected = st.radar_selected.contains(&row.id);
                if selected {
                    ui.painter().rect_filled(rect, radius, p.violet.gamma_multiply(0.30));
                } else if resp.hovered() {
                    ui.painter().rect_filled(rect, radius, p.raised.gamma_multiply(0.6));
                }
                if !anonymous && !data.pics.contains_key(&row.id) {
                    st.want_pic(row.id, ui.input(|i| i.time));
                }
                let pointer = resp.hover_pos();
                // who stayed in the region we teleported from is on the way out
                let opacity = ui.opacity();
                if row.left_behind {
                    ui.set_opacity(opacity * LEFT_BEHIND_OPACITY);
                }
                let tip = paint_row(ui, p, world, data, row, rect, pointer);
                ui.set_opacity(opacity);
                if resp.clicked() {
                    // Ctrl adds to the selection or takes away from it, Shift
                    // takes the rows from the last one clicked
                    let mods = ui.input(|i| i.modifiers);
                    crate::ui::contacts::click_select(&mut st.radar_selected, &mut st.radar_anchor, &order, row.id, mods);
                }
                if resp.secondary_clicked() && !selected {
                    st.radar_selected = vec![row.id];
                    st.radar_anchor = Some(row.id);
                }
                // double click: the camera goes to the avatar and follows it
                // (LLAvatarActions::zoomIn)
                if resp.double_clicked() {
                    zoom_from_list(ui, st, row, data, actions);
                }
                // menu_fs_radar.xml, menu_fs_radar_multiselect.xml for several
                if !anonymous {
                    super::rows::list_menu(
                        &resp,
                        p,
                        world,
                        crate::world::names::NameScope::World,
                        &st.radar_selected,
                        row.id,
                        AvatarList::Nearby,
                    );
                }
                if let Some(tip) = tip {
                    resp.on_hover_text(tip);
                }
            }
        });
    widgets::remember_scroll_bar(ui, rows_id, &out);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The radius of the options menu can be typed: a click on its value
    /// leaves the menu open and edits the number, where a click on another
    /// entry still closes it (#5792).
    #[test]
    fn a_click_on_the_radius_types_it_and_keeps_the_menu_open() {
        use crate::ui::widgets::elide_tests::Frames;
        let theme = crate::theme::Theme::default();
        let p = theme.palette();
        let mut frames = Frames::new();
        theme.apply(&frames.ctx, 1.0);
        let mut settings = RadarSettings {
            limit_range: true,
            ..RadarSettings::default()
        };
        let mut blocked = false;
        let button = std::cell::Cell::new(egui::Rect::NOTHING);
        let mut run = |frames: &mut Frames, settings: &mut RadarSettings, events: Vec<egui::Event>| {
            frames.run(events, |ui| {
                button.set(ui.horizontal(|ui| options_button(ui, &p, settings, &mut blocked)).response.rect);
            })
        };
        let click = |pos: egui::Pos2| {
            [true, false].map(|pressed| {
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            })
        };
        for _ in 0..3 {
            run(&mut frames, &mut settings, vec![]);
        }
        for events in click(button.get().center()) {
            run(&mut frames, &mut settings, events);
        }
        let value = format!("{}", settings.range as i32);
        let mut texts = vec![];
        for _ in 0..3 {
            texts = run(&mut frames, &mut settings, vec![]);
        }
        let at = texts
            .iter()
            .find(|t| t.shown == value)
            .map(|t| t.rect.center())
            .expect("radius shown");
        for events in click(at) {
            run(&mut frames, &mut settings, events);
        }
        for _ in 0..2 {
            texts = run(&mut frames, &mut settings, vec![]);
        }
        let radius = aurora_i18n::tr!("radar-opt-range");
        assert!(texts.iter().any(|t| t.shown == radius), "the menu stays open");
        run(
            &mut frames,
            &mut settings,
            vec![egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }],
        );
        run(&mut frames, &mut settings, vec![egui::Event::Text("150".into())]);
        run(
            &mut frames,
            &mut settings,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        run(&mut frames, &mut settings, vec![]);
        assert_eq!(settings.range, 150.0, "the typed radius is kept");
        // another entry still closes the menu
        texts = run(&mut frames, &mut settings, vec![]);
        let minimap = aurora_i18n::tr!("radar-opt-minimap");
        let at = texts
            .iter()
            .find(|t| t.shown == minimap)
            .map(|t| t.rect.center())
            .expect("menu open");
        for events in click(at) {
            run(&mut frames, &mut settings, events);
        }
        for _ in 0..2 {
            texts = run(&mut frames, &mut settings, vec![]);
        }
        assert!(!texts.iter().any(|t| t.shown == radius), "an entry closes the menu");
    }

    #[test]
    fn a_double_click_reaches_an_avatar_not_drawn_yet_within_the_draw_distance() {
        use super::super::ZoomRefusal;
        for second_life in [false, true] {
            // drawn: always followed
            assert_eq!(zoom_on(true, Some(300.0), 160.0, second_life), Ok(()));
            assert_eq!(zoom_on(true, None, 160.0, second_life), Ok(()));
            // 120 m, draw distance 160 m, not drawn yet
            assert_eq!(zoom_on(false, Some(120.0), 160.0, second_life), Ok(()));
            assert_eq!(zoom_on(false, Some(160.0), 160.0, second_life), Ok(()));
            // no height: no point to look at
            assert_eq!(zoom_on(false, None, 160.0, second_life), Err(ZoomRefusal::Unplaced));
        }
        // beyond the draw distance: refused on OpenSim only
        assert_eq!(
            zoom_on(false, Some(300.0), 160.0, false),
            Err(ZoomRefusal::BeyondDrawDistance {
                range: 300.0,
                draw_distance: 160.0
            })
        );
    }

    #[test]
    fn a_double_click_reaches_an_avatar_at_any_distance_on_second_life() {
        // the simulator sends what is around the camera
        // (LLAvatarActions::canZoomIn: "special case for SL")
        assert_eq!(zoom_on(false, Some(300.0), 160.0, true), Ok(()));
        assert_eq!(zoom_on(false, Some(4000.0), 64.0, true), Ok(()));
    }

    fn name_filter_world() -> (World, Radar) {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.social.avatar_names.on_display_names(
            &[
                aurora_net::AvatarNameData {
                    id: Uuid::from_u128(1),
                    username: "jane.doe".into(),
                    display_name: "Étoile ✧".into(),
                    legacy_first: "Jane".into(),
                    legacy_last: "Doe".into(),
                    ..Default::default()
                },
                aurora_net::AvatarNameData {
                    id: Uuid::from_u128(2),
                    username: "exampleuser".into(),
                    display_name: "Another Name".into(),
                    legacy_first: "exampleuser".into(),
                    legacy_last: "Resident".into(),
                    ..Default::default()
                },
            ],
            &[],
            Some(3600),
        );
        let mut radar = Radar::default();
        radar.sweep(
            (1..=3)
                .map(|n| crate::world::radar::Sighting {
                    id: Uuid::from_u128(n),
                    region: 1,
                    position: glam::Vec3::new(n as f32, 0.0, 0.0),
                    altitude_known: true,
                    loaded: true,
                    sitting: false,
                    typing: false,
                })
                .collect(),
            glam::Vec3::ZERO,
            Some(1),
            &HashMap::new(),
            96.0,
            0.0,
        );
        (world, radar)
    }

    fn filtered_ids(world: &World, radar: &Radar, format: u8, query: &str) -> Vec<Uuid> {
        let mut settings = RadarSettings {
            name_format: format,
            ..Default::default()
        };
        let data = RadarData {
            radar,
            settings: &mut settings,
            voice: &HashMap::new(),
            draw_distance: 96.0,
            second_life: true,
            now: 0.0,
            pics: &HashMap::new(),
        };
        let filter = query.trim().to_lowercase();
        let result = rows(world, &data, &filter);
        for row in &result {
            assert_eq!(row.name, radar_name(world, &row.id, format), "search keeps the chosen name format");
        }
        result.into_iter().map(|row| row.id).collect()
    }

    #[test]
    fn people_name_filter_matches_all_names_in_every_radar_format() {
        let (mut world, radar) = name_filter_world();
        for format in 0..=3 {
            for query in ["  JANE DOE  ", "JaNe.DoE", "doe", "ÉTOILE", "✧"] {
                assert_eq!(
                    filtered_ids(&world, &radar, format, query),
                    vec![Uuid::from_u128(1)],
                    "{format}: {query}"
                );
            }
            for query in ["EXAMPLEUSER RESIDENT", "exampleuser", "ANOTHER NAME"] {
                assert_eq!(
                    filtered_ids(&world, &radar, format, query),
                    vec![Uuid::from_u128(2)],
                    "{format}: {query}"
                );
            }
            assert_eq!(filtered_ids(&world, &radar, format, "  ").len(), 3);
            assert!(filtered_ids(&world, &radar, format, "no such person").is_empty());
        }
        // A legacy-only reply becomes searchable without restarting the filter.
        assert!(filtered_ids(&world, &radar, 0, "fallback").is_empty());
        for last in ["Resident", ""] {
            world.social.avatar_names.on_legacy(Uuid::from_u128(3), "Fallback", last);
            assert_eq!(filtered_ids(&world, &radar, 0, "fallback resident"), vec![Uuid::from_u128(3)]);
        }
    }

    fn restrict(world: &mut World, commands: &str) {
        world.rlva.configure(true);
        assert!(world.rlva.receive(&aurora_net::ChatMessage {
            from_name: "Fixture".into(),
            source_id: Uuid::from_u128(99),
            owner_id: Uuid::nil(),
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            region: None,
            position: glam::Vec3::ZERO,
            message: commands.into(),
        }));
    }

    fn all_rows(world: &World, radar: &Radar, filter: &str) -> Vec<Row> {
        let mut settings = RadarSettings::default();
        let data = RadarData {
            radar,
            settings: &mut settings,
            voice: &HashMap::new(),
            draw_distance: 96.0,
            second_life: true,
            now: 0.0,
            pics: &HashMap::new(),
        };
        rows(world, &data, filter)
    }

    /// FSRadarEntry::getRadarName and FSRadar::updateRadarList under
    /// @shownames: every row is anonymous, the restriction's exceptions too.
    #[test]
    fn rlva_shownames_leaves_nothing_of_a_row_that_tells_who_it_is() {
        let (mut world, radar) = name_filter_world();
        let friend = Uuid::from_u128(1);
        world.social.form_friendship(friend);
        assert!(
            all_rows(&world, &radar, "")
                .iter()
                .any(|row| row.id == friend && row.friend && !row.anonymous)
        );
        restrict(&mut world, &format!("@shownames=n,shownames:{friend}=add"));
        assert!(names_hidden(&world) && !nearby_hidden(&world));
        let listed = all_rows(&world, &radar, "");
        assert_eq!(listed.len(), 3, "the avatars stay listed");
        let real = ["jane", "doe", "toile", "exampleuser", "another name"];
        for row in &listed {
            assert!(row.anonymous && !row.friend && row.note.is_empty());
            assert_eq!(row.age, Age::Unknown);
            for format in 0..=3 {
                let shown = radar_name(&world, &row.id, format).to_lowercase();
                assert!(
                    !shown.is_empty() && !real.iter().any(|name| shown.contains(name)),
                    "{format}: {shown}"
                );
            }
        }
        // the search never finds a row by the names it hides
        for query in ["jane.doe", "jane doe", "exampleuser", "another name"] {
            assert!(all_rows(&world, &radar, query).is_empty(), "{query}");
        }
    }

    /// FSPanelRadar::updateList (`blocked_nearby`) and
    /// RlvUIEnabler::onToggleShowMinimap ("minimaplayout").
    #[test]
    fn rlva_shownearby_empties_the_list_and_showminimap_hides_its_map() {
        let (mut world, radar) = name_filter_world();
        let in_any_language = |key: &'static str, text: &str| ["en", "fr", "ja"].iter().any(|l| aurora_i18n::text_in(l, key) == text);
        let settings = RadarSettings {
            show_minimap: true,
            ..Default::default()
        };
        assert!(shows_minimap(&world, &settings));
        assert!(in_any_language("radar-empty", empty_text(&world)));
        restrict(&mut world, "@shownearby=n,showminimap=n");
        assert!(all_rows(&world, &radar, "").is_empty());
        assert!(in_any_language("rlva-blocked-nearby", empty_text(&world)));
        assert!(!in_any_language("radar-empty", empty_text(&world)));
        assert!(!shows_minimap(&world, &settings));
    }

    #[test]
    fn people_name_filter_keeps_aliases_and_account_identity() {
        let (mut world, radar) = name_filter_world();
        let id = Uuid::from_u128(1);
        world.social.avatar_names.set_aliases(HashMap::from([(id, "Best friend".into())]));
        for query in ["best friend", "jane doe", "jane.doe"] {
            assert_eq!(filtered_ids(&world, &radar, 0, query), vec![id]);
        }
        assert!(
            filtered_ids(&world, &radar, 0, "étoile").is_empty(),
            "an alias still replaces the chosen display name"
        );
    }

    #[test]
    fn people_name_filter_does_not_reveal_rlva_hidden_names() {
        let (mut world, radar) = name_filter_world();
        let id = Uuid::from_u128(1);
        world.social.avatar_names.set_aliases(HashMap::from([(id, "Best friend".into())]));
        world.social.avatar_names.set_rlva_privacy(true, Default::default());
        for format in 0..=3 {
            for query in ["jane doe", "jane.doe", "étoile", "best friend"] {
                assert!(filtered_ids(&world, &radar, format, query).is_empty());
            }
            let anonymous = radar_name(&world, &id, format);
            assert!(filtered_ids(&world, &radar, format, &anonymous).contains(&id));
        }
        world
            .social
            .avatar_names
            .set_rlva_privacy(true, std::collections::HashSet::from([id]));
        assert_eq!(filtered_ids(&world, &radar, 0, "jane.doe"), vec![id]);
        assert!(filtered_ids(&world, &radar, 0, "exampleuser").is_empty());
    }

    #[test]
    fn column_bits_follow_firestorm_and_the_default_shows_them_all() {
        let all: u32 = Column::ALL.into_iter().map(Column::bit).sum();
        assert_eq!(all, 1023);
        let settings = RadarSettings::default();
        assert!(Column::ALL.into_iter().all(|c| settings.shows(c)));
        // the name and the range stay whatever the setting says
        let none = RadarSettings {
            columns: 0,
            ..Default::default()
        };
        let shown: Vec<Column> = Column::ALL.into_iter().filter(|c| none.shows(*c)).collect();
        assert_eq!(shown, vec![Column::Name, Column::Range]);
        assert!(!none.wants_profiles());
        assert!(
            RadarSettings {
                columns: 0,
                age_alert: true,
                ..Default::default()
            }
            .wants_profiles()
        );
    }

    #[test]
    fn the_name_takes_the_width_the_other_columns_leave() {
        let settings = RadarSettings::default();
        let row = Rect::from_min_size(egui::pos2(10.0, 0.0), Vec2::new(400.0, 22.0));
        let cells = cells(&settings, row);
        assert_eq!(cells.len(), 10);
        assert_eq!(cells[0].0, Column::Name);
        assert_eq!(cells[0].1.left(), 10.0);
        let last = cells.last().expect("ten columns");
        assert_eq!(last.0, Column::Range);
        assert!((last.1.right() - 410.0).abs() < 0.01);
        // consecutive, without holes
        for pair in cells.windows(2) {
            assert!((pair[0].1.right() - pair[1].1.left()).abs() < 0.01);
        }
    }

    #[test]
    fn a_narrow_radar_row_does_not_measure_wider_than_the_list() {
        let settings = RadarSettings::default();
        let mut previous_columns = 0;
        for width in 0..=450 {
            let row = Rect::from_min_size(egui::pos2(17.0, 4.0), Vec2::new(width as f32, 22.0));
            let cells = cells(&settings, row);
            if width == 0 {
                assert!(cells.is_empty());
                continue;
            }
            let shown: u32 = cells.iter().map(|(c, _)| c.bit()).sum();
            assert_eq!(shown & previous_columns, previous_columns, "widening retains visible columns");
            previous_columns = shown;
            let (name, first) = cells[0];
            assert_eq!(name, Column::Name);
            assert!(first.width() >= MIN_NAME_WIDTH.min(row.width()));
            assert_eq!(first.left(), row.left());
            assert_eq!(cells.last().unwrap().1.right(), row.right());
            assert_eq!(
                cells.last().unwrap().0 == Column::Range,
                row.width() >= MIN_NAME_WIDTH + Column::Range.width()
            );
            for pair in cells.windows(2) {
                assert_eq!(pair[0].1.right(), pair[1].1.left());
                assert_eq!(pair[1].1.width(), pair[1].0.width());
            }
        }
    }

    #[test]
    fn resizing_the_radar_header_restores_only_the_configured_sort_targets() {
        let mut settings = RadarSettings {
            columns: Column::Age.bit(),
            ..Default::default()
        };
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        let palette = crate::theme::Theme::default().palette();
        for width in [260.0, 130.0, 20.0, 130.0, 260.0] {
            let mut draw = |ui: &mut egui::Ui| {
                ui.set_width(width);
                header(ui, &palette, &mut settings, None, egui::Id::unique("radar-test-list"));
            };
            let mut edge = egui::Pos2::ZERO;
            frames.run(Vec::new(), |ui| {
                draw(ui);
                for column in Column::ALL {
                    let id = ui.scope_id().with(("radar_header", column.sort_index()));
                    let response = ui.ctx().viewport(|v| v.this_pass.widgets.get(id).copied());
                    let visible = match column {
                        Column::Name => true,
                        Column::Range => width >= 130.0,
                        Column::Age => width == 260.0,
                        _ => false,
                    };
                    assert_eq!(response.is_some(), visible, "{column:?} at {width}");
                    if let Some(response) = response {
                        assert!(response.interact_rect.width() > 0.0);
                        assert!(response.rect.right() <= ui.max_rect().right());
                        edge = response.rect.right_center() - Vec2::X;
                    }
                }
            });
            for pressed in [true, false] {
                let click = egui::Event::PointerButton {
                    pos: edge,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                frames.run(vec![egui::Event::PointerMoved(edge), click], &mut draw);
            }
            let last = if width == 20.0 { Column::Name } else { Column::Range };
            assert_eq!(settings.sort, last.sort_index());
        }
        assert_eq!(settings.columns, Column::Age.bit());
    }

    #[test]
    fn the_narrow_radar_row_keeps_the_resident_name_before_the_picture() {
        let (world, radar) = name_filter_world();
        let mut row = all_rows(&world, &radar, "").remove(0);
        row.name = "A resident with a long display name".to_owned();
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        let picture = frames
            .ctx
            .load_texture("resident", egui::ColorImage::filled([1, 1], Color32::WHITE), Default::default());
        let picture_id = picture.id();
        let mut settings = RadarSettings::default();
        let data = RadarData {
            radar: &radar,
            settings: &mut settings,
            voice: &HashMap::new(),
            draw_distance: 96.0,
            second_life: true,
            now: 0.0,
            pics: &HashMap::from([(row.id, picture)]),
        };
        let palette = crate::theme::Theme::default().palette();
        for (width, picture_visible) in [(400.0, true), (130.0, false), (10.0, false), (400.0, true)] {
            let rect = Rect::from_min_size(egui::pos2(20.0, 30.0), Vec2::new(width, 22.0));
            let shapes = frames.shapes(Vec::new(), |ui| {
                let tip = paint_row(ui, &palette, &world, &data, &row, rect, Some(rect.left_center() + Vec2::X));
                assert_eq!(tip.as_deref(), Some(row.name.as_str()));
            });
            assert_eq!(
                shapes
                    .iter()
                    .any(|shape| matches!(shape, egui::Shape::Mesh(mesh) if mesh.texture_id == picture_id)),
                picture_visible
            );
            assert_eq!(
                shapes
                    .iter()
                    .any(|shape| matches!(shape, egui::Shape::Text(t) if t.galley.text() == row.name)),
                width >= 130.0
            );
        }
    }

    #[test]
    fn a_long_radar_figure_is_clipped_to_its_own_cell() {
        let ctx = egui::Context::default();
        let cell = Rect::from_min_size(egui::pos2(150.0, 25.0), Vec2::new(Column::Range.width(), 22.0));
        let text = "123456789012345.67";
        let mut output = ctx.run_ui(Default::default(), |ui| {
            text_right(ui, text.to_owned(), cell, 12.0, Color32::WHITE, true);
        });
        output.textures_delta.clear();
        let mut found = false;
        for shape in output.shapes {
            if let egui::Shape::Text(label) = shape.shape
                && label.galley.text() == text
            {
                assert!(label.pos.x < cell.left());
                assert_eq!(shape.clip_rect, cell);
                found = true;
            }
        }
        assert!(found);
    }

    /// The People window opens wide enough for every column, the name
    /// keeping some eighteen characters (13 px font, ellipsis beyond).
    #[test]
    fn the_default_window_shows_every_column_beside_a_readable_name() {
        // the floater keeps a 10 px margin on each side of the list
        let width = super::super::DEFAULT_SIZE.x - 20.0;
        let row = Rect::from_min_size(egui::pos2(0.0, 0.0), Vec2::new(width, 22.0));
        let settings = RadarSettings::default();
        assert!(!settings.show_minimap, "the mini-map window shows the map on a first launch");
        let cells = cells(&settings, row);
        assert_eq!(cells.len(), Column::ALL.len());
        let last = cells.last().expect("ten columns");
        assert!(last.1.right() <= row.right() + 0.01, "the range is not pushed out of the list");
        assert!(cells[0].1.width() >= 140.0, "name column: {}", cells[0].1.width());
    }

    #[test]
    fn seen_time_reads_as_hours_minutes_seconds() {
        assert_eq!(seen_text(0.0), "0:00:00");
        assert_eq!(seen_text(75.9), "0:01:15");
        assert_eq!(seen_text(3_725.0), "1:02:05");
    }

    #[test]
    fn age_in_days_respects_a_hidden_age() {
        let day = 86_400.0;
        let mut profile = aurora_net::AvatarProfile {
            born: Some(10.0 * day),
            ..Default::default()
        };
        assert_eq!(age_days(&profile, 13.5 * day), Some(3));
        profile.hide_age = Some(true);
        assert_eq!(age_days(&profile, 13.5 * day), None);
        profile.hide_age = Some(false);
        profile.born = None;
        assert_eq!(age_days(&profile, 13.5 * day), None);
    }
}

#[cfg(test)]
mod bridge_settings_tests {
    use super::*;
    #[test]
    fn bridge_enhancement_migrates_as_enabled_and_preserves_an_explicit_opt_out() {
        let defaults: RadarSettings = serde_json::from_str("{}").expect("old radar settings");
        assert!(defaults.enhance_by_bridge);
        let settings = RadarSettings {
            enhance_by_bridge: false,
            ..defaults
        };
        let restored: RadarSettings = serde_json::from_str(&serde_json::to_string(&settings).expect("save")).expect("reload");
        assert!(!restored.enhance_by_bridge);
    }
}
