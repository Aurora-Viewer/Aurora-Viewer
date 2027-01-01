// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloatersearch.cpp, newview/fsfloatersearch.h
//     Copyright (C) 2012, Cinder Roxley
//     originally LGPL 2.1 only
//   newview/llavataractions.cpp, newview/llavataractions.h,
//   llmessage/llcachename.cpp, llmessage/llcachename.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Aurora's "Search" (the default; Preferences › Aurora gives back the
//! Legacy Viewer's tabs, `ui/search.rs`): one field for every directory,
//! chips for the type with the number of results, the filters of the type
//! chosen on one line, rich rows (the place card of `ui/place_card.rs`) and
//! the details of the selected row beside them (`aurora_details.rs`).
//!
//! The queries, their replies, pages and status codes are those of the
//! tabs (`world/search.rs`), list by list: "All" sends the five text
//! searches at once (people, places, events, groups, classifieds), each into
//! its own list, and shows their first rows in sections; land sales have no
//! text and are searched by their filters alone. A row that shows a parcel
//! or a classified asks for its details once it is on screen
//! (ParcelInfoRequest, ClassifiedInfoRequest), for its snapshot, its region
//! and its rating: the lists of the Legacy Viewer's places panels do the
//! same for each landmark they show (LLRemoteParcelInfoProcessor).

use super::{SearchAction, SearchUi, WebEnv, aurora_details, combo, event_categories, status_text, unix_now};
use crate::settings::ClockZone;
use crate::theme::Palette;
use crate::ui::place_card::{self, RowSize, Thumb};
use crate::ui::place_details::Ctx;
use crate::ui::widgets::{self, ActionKind};
use crate::world::search::{Key, Request, Row, RowIcon, Search, SearchSettings, Status, Tab, Value};
use aurora_i18n::UiUpper;
use aurora_net::search::{
    AgentAccess, EventsMode, LandFilter, LandKind, LandSort, PLACE_CATEGORY_ANY, SIM_ACCESS_ADULT, SIM_ACCESS_MATURE, SIM_ACCESS_PG,
};
use egui::{Color32, FontId, Pos2, Rect, RichText, Sense, Vec2};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

/// The chips: every directory at once, one of them, or the grid's web page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    All,
    People,
    Places,
    Events,
    Groups,
    Classifieds,
    Land,
    Web,
}

/// The sections of "All", in the default order of their chips: the user
/// drags the chips to change it (`section_order`).
const SECTIONS: [Tab; 5] = [Tab::People, Tab::Places, Tab::Events, Tab::Groups, Tab::Classifieds];
/// Rows of a section of "All" before its "See all".
const SECTION_ROWS: usize = 3;

/// The keyboard of the results (`super::results_keys`), for each row: the
/// list's focus, which a click on the row gives it, and the row an arrow
/// just selected, which scrolls into view.
#[derive(Clone, Copy)]
struct RowKeys {
    id: egui::Id,
    reveal: Option<(Tab, Key)>,
}
/// Detail requests the rows shown may send in one frame.
const ASKS_PER_FRAME: usize = 6;
/// The details pane beside the results.
const DETAILS_W: f32 = 372.0;

/// The order of the sections of "All" and of their chips, from the saved
/// names (`SearchSettings::aurora_order`): those it knows, once each, then
/// the sections it lacks at their default place. Aurora's own:
/// Firestorm's tabs have a fixed order.
fn section_order(saved: &[String]) -> [Tab; 5] {
    // read every frame: no allocation
    let mut out = SECTIONS;
    let mut n = 0;
    let known = saved.iter().filter_map(|k| Tab::from_key(k));
    for tab in known.chain(SECTIONS) {
        if SECTIONS.contains(&tab) && !out[..n].contains(&tab) {
            out[n] = tab;
            n += 1;
        }
    }
    out
}

/// The order once the chip of `from` is dropped before or after the chip
/// of `to`.
fn moved(order: [Tab; 5], from: Tab, to: Tab, before: bool) -> [Tab; 5] {
    if from == to {
        return order;
    }
    let mut v: Vec<Tab> = order.into_iter().filter(|t| *t != from).collect();
    let Some(at) = v.iter().position(|t| *t == to) else {
        return order;
    };
    v.insert(if before { at } else { at + 1 }, from);
    let mut out = order;
    out.copy_from_slice(&v);
    out
}

/// The payload of a section chip being dragged.
#[derive(Clone, Copy)]
struct ChipDrag(Tab);

/// What the user did to the order of the section chips.
#[derive(Clone, Copy)]
enum Reorder {
    Dropped([Tab; 5]),
    /// "Reset the order".
    Default,
}

impl Kind {
    /// The chip of a Legacy tab (a window opened on a tab: a group link,
    /// the demo).
    pub fn of(tab: Tab) -> Kind {
        match tab {
            Tab::Web => Kind::Web,
            Tab::People => Kind::People,
            Tab::Groups => Kind::Groups,
            Tab::Places => Kind::Places,
            Tab::Land => Kind::Land,
            Tab::Events => Kind::Events,
            Tab::Classifieds => Kind::Classifieds,
        }
    }

    fn tab(self) -> Option<Tab> {
        Some(match self {
            Kind::All | Kind::Web => return None,
            Kind::People => Tab::People,
            Kind::Places => Tab::Places,
            Kind::Events => Tab::Events,
            Kind::Groups => Tab::Groups,
            Kind::Classifieds => Tab::Classifieds,
            Kind::Land => Tab::Land,
        })
    }

    /// The lists a search of this chip fills.
    fn tabs(self) -> Vec<Tab> {
        match self {
            Kind::All => SECTIONS.to_vec(),
            k => k.tab().into_iter().collect(),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Kind::All => aurora_i18n::tr!("search-aurora-all"),
            Kind::People => aurora_i18n::tr!("common-people"),
            Kind::Places => aurora_i18n::tr!("common-places"),
            Kind::Events => aurora_i18n::tr!("search-tab-events"),
            Kind::Groups => aurora_i18n::tr!("common-groups"),
            Kind::Classifieds => aurora_i18n::tr!("search-tab-classifieds"),
            Kind::Land => aurora_i18n::tr!("search-tab-land"),
            Kind::Web => aurora_i18n::tr!("search-tab-web"),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Kind::All => "layout-grid-filled",
            Kind::People => "user-filled",
            Kind::Places => "map-pin-filled",
            Kind::Events => "calendar-event-filled",
            Kind::Groups => "users-group",
            Kind::Classifieds => "article-filled",
            Kind::Land => "tag-filled",
            Kind::Web => "world-filled",
        }
    }
}

/// The state of Aurora's window beside the lists of `world/search.rs`.
pub struct Aurora {
    kind: Kind,
    /// The field: the same text for every directory.
    pub text: String,
    /// The request each list was last searched with here: a chip shows its
    /// list again without a new search while the field and the filters
    /// have not changed.
    searched: HashMap<Tab, Request>,
    /// The row chosen in "All" (one of the sections'); a single type uses
    /// its list's selection.
    selected: Option<(Tab, Key)>,
    /// The sections of "All" in the user's order, read from the settings
    /// each frame (`section_order`).
    order: [Tab; 5],
    /// The order of `AURORA_DEMO_SEARCH_ORDER`, for this launch only: it
    /// is read instead of the saved one and never saved, until a chip is
    /// dragged ("Reset the order" empties it: the default order).
    launch_order: Option<Vec<String>>,
    /// "Price ≤" and "Area ≥" of land sales: empty, no limit.
    land_price: String,
    land_area: String,
    /// Parcels, classifieds and groups whose details a visible row asked for.
    asked: HashSet<Uuid>,
    /// The text the grid's web page was opened with: the field's when the
    /// Web chip was chosen, or when Enter is pressed on it.
    web_query: String,
}

impl Default for Aurora {
    fn default() -> Self {
        Aurora {
            kind: Kind::All,
            text: String::new(),
            searched: HashMap::new(),
            selected: None,
            order: SECTIONS,
            launch_order: None,
            land_price: String::new(),
            land_area: String::new(),
            asked: HashSet::new(),
            web_query: String::new(),
        }
    }
}

impl Aurora {
    pub fn open(&mut self, kind: Kind) {
        self.kind = kind;
        self.selected = None;
    }
}

/// "Today · 19:00 SLT", "Tomorrow · …", or the weekday and date, in the
/// clock's zone: SLT like the event dates of the directory, or local time
/// with its zone ("Today · 04:00 CET", #1754).
fn event_when(unix: i64, now: i64, zone: ClockZone) -> String {
    let now = crate::ui::bars::clock::clock_timestamp(zone, now);
    let name = match zone {
        ClockZone::Slt => None,
        ClockZone::Local => Some(crate::ui::bars::clock::zone_name(zone, unix)),
    };
    event_when_at(unix, now, |t| crate::ui::bars::clock::offset(zone, t), name.as_deref())
}

/// `event_when` with the zone's offset at a time, and its name (none:
/// SLT, which the line's own text names).
fn event_when_at(unix: i64, now: i64, offset: impl Fn(i64) -> i64, zone: Option<&str>) -> String {
    let local = unix + offset(unix);
    let (_, m, d, weekday, h, min, _) = crate::ui::land::parts_at(local, 0);
    let days_ahead = local.div_euclid(86_400) - (now + offset(now)).div_euclid(86_400);
    let day = match days_ahead {
        0 => aurora_i18n::tr!("search-events-today").to_owned(),
        1 => aurora_i18n::tr!("search-aurora-tomorrow").to_owned(),
        _ => {
            let date = aurora_i18n::tr!("search-events-date", month = m as i64, day = d);
            format!("{} {date}", crate::ui::land::weekdays()[weekday])
        }
    };
    let time = format!("{h:02}:{min:02}");
    match zone {
        None => aurora_i18n::tr!("search-aurora-event-time", day = day, time = time),
        Some(zone) => aurora_i18n::tr!("search-aurora-event-time-zone", day = day, time = time, zone = zone),
    }
}

/// The user name of a directory row: "First Last" → "first.last", a
/// Resident's "First" → "first" (LLCacheName::buildUsername).
fn username(name: &str) -> String {
    name.trim().to_lowercase().replace(' ', ".")
}

/// "L$ 12 500".
pub(super) fn linden(amount: i64) -> String {
    aurora_i18n::tr!("search-aurora-linden", amount = aurora_i18n::integer(amount))
}

/// The rating of an event row, as its icon carries it.
fn event_rating(icon: RowIcon) -> &'static str {
    match icon {
        RowIcon::EventAdult => aurora_i18n::tr!("common-adult"),
        RowIcon::EventModerate => aurora_i18n::tr!("common-moderate"),
        _ => aurora_i18n::tr!("common-general"),
    }
}

/// A small pill of a row or of the details (for sale, started, member).
pub(super) fn pill(ui: &mut egui::Ui, text: &str, ink: Color32, fill: Color32) {
    let font = FontId::new(11.0, crate::ui::fonts::semibold(ui.ctx()));
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, ink);
    let size = Vec2::new(galley.size().x + 12.0, 18.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, fill);
    widgets::paint_ink_centered(ui.painter(), galley, rect.center(), ink);
}

pub(super) fn sale_pill(ui: &mut egui::Ui, p: &Palette, auction: bool) {
    let text = if auction {
        aurora_i18n::tr!("search-aurora-auction")
    } else {
        aurora_i18n::tr!("search-aurora-for-sale")
    };
    pill(ui, text, p.amber, p.amber.gamma_multiply(0.14));
}

pub(super) fn started_pill(ui: &mut egui::Ui, p: &Palette) {
    pill(ui, aurora_i18n::tr!("search-aurora-started"), p.teal, p.teal.gamma_multiply(0.14));
}

/// A muted figure with its icon before it, in a row laid out from the right.
fn meta(ui: &mut egui::Ui, p: &Palette, icon: Option<&str>, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(p.muted));
    if let Some(i) = icon {
        ui.add_space(-4.0);
        widgets::glyph(ui, i, p.muted, 13.0);
    }
}

/// A digits-only field of the land filters, its name as its hint; true
/// when its value is committed (Enter, or the field left).
fn number_field(ui: &mut egui::Ui, label: &str, text: &mut String) -> bool {
    let field = widgets::restricted_text_field(ui, true, text, widgets::TextPolicy::Digits, |b, _| {
        egui::TextEdit::singleline(b)
            .hint_text(label)
            .desired_width(90.0)
            .char_limit(9)
            .align(egui::Align2::LEFT_CENTER)
    })
    .on_hover_text(label);
    field.lost_focus()
}

impl SearchUi {
    /// The request of a list for Aurora's field and filters. "All" keeps
    /// every category and the current and upcoming events: its line of
    /// filters has the ratings only.
    fn aurora_request(&self, tab: Tab, settings: &SearchSettings) -> Option<Request> {
        let text = self.aurora.text.trim().to_owned();
        let ratings = settings.aurora_ratings.ratings();
        let single = self.aurora.kind != Kind::All;
        Some(match tab {
            Tab::Web => return None,
            Tab::People => Request::People { text },
            Tab::Groups => Request::Groups {
                text,
                maturity: settings.group_maturity,
            },
            Tab::Places => Request::Places {
                text,
                ratings,
                category: if single { self.places_category } else { PLACE_CATEGORY_ANY },
            },
            Tab::Events => Request::Events {
                text,
                ratings,
                mode: if single && self.events_by_day {
                    EventsMode::Day(self.events_day)
                } else {
                    EventsMode::Current
                },
                category: if single { self.events_category } else { 0 },
            },
            Tab::Classifieds => Request::Classifieds {
                text,
                ratings,
                category: if single { self.classifieds_category } else { 0 },
            },
            Tab::Land => {
                let price = self.aurora.land_price.trim();
                let area = self.aurora.land_area.trim();
                Request::Land {
                    ratings,
                    filter: LandFilter {
                        kind: LandKind::from_setting(settings.land_type),
                        sort: self.land_sort,
                        ascending: self.land_ascending,
                        // an empty field sets no limit
                        limit_price: !price.is_empty(),
                        limit_area: !area.is_empty(),
                        price: price.parse().unwrap_or(0),
                        area: area.parse().unwrap_or(0),
                    },
                }
            }
        })
    }

    /// Searches the lists of the chip shown; with `stale_only`, only those
    /// last searched for something else (another text, other filters).
    fn aurora_search(&mut self, settings: &SearchSettings, stale_only: bool) -> Vec<Request> {
        let mut out = Vec::new();
        for tab in self.aurora.kind.tabs() {
            let Some(request) = self.aurora_request(tab, settings) else {
                continue;
            };
            if stale_only && self.aurora.searched.get(&tab) == Some(&request) {
                continue;
            }
            self.aurora.searched.insert(tab, request.clone());
            out.push(request);
        }
        if !out.is_empty() {
            self.aurora.selected = None;
        }
        out
    }

    /// `AURORA_DEMO_SEARCH_ORDER=places,people,…`: the chips in this order
    /// for this launch, without touching the saved settings.
    pub fn aurora_launch_order(&mut self, names: &str) {
        let names = names.split(',').map(|n| n.trim().to_lowercase()).filter(|n| !n.is_empty());
        self.aurora.launch_order = Some(names.collect());
    }

    /// The searches of Aurora's window for its chip, as they are (demo).
    pub fn aurora_requests(&mut self, settings: &SearchSettings) -> Vec<Request> {
        self.aurora_search(settings, false)
    }

    #[cfg(test)]
    pub(super) fn aurora_kind(&self) -> Kind {
        self.aurora.kind
    }

    /// The text the web page of the grid is asked with (none in the Legacy
    /// look, as its web tab).
    pub fn web_query(&self, classic: bool) -> &str {
        if classic { "" } else { &self.aurora.web_query }
    }

    /// A classified or an event opened from a link (`Search::show_one`):
    /// Aurora's window shows its list as searched, the row selected, and
    /// does not search it again for the text it holds.
    pub fn aurora_show_one(&mut self, tab: Tab, key: Key, settings: &SearchSettings) {
        if let Some(request) = self.aurora_request(tab, settings) {
            self.aurora.searched.insert(tab, request);
        }
        self.aurora.selected = Some((tab, key));
    }

    /// Whether Aurora's window searched this list for what it shows now.
    fn aurora_shows(&self, tab: Tab) -> bool {
        self.aurora.searched.contains_key(&tab)
    }

    /// The count of a chip, once its list answered: "100+" when the
    /// directory has a next page.
    fn chip_count(&self, search: &Search, kind: Kind) -> Option<String> {
        let tab = kind.tab()?;
        let list = search.list(tab)?;
        if !self.aurora_shows(tab) || list.status == Status::Searching {
            return None;
        }
        let n = list.rows.len();
        Some(if let Some(total) = list.web_total {
            total.to_string()
        } else if list.has_next {
            aurora_i18n::tr!("search-aurora-count-more", count = n as i64)
        } else {
            n.to_string()
        })
    }

    /// The row whose details are shown.
    fn aurora_selection(&self, search: &Search) -> Option<(Tab, Key)> {
        let has = |tab: Tab, key: Key| search.list(tab).is_some_and(|l| l.rows.iter().any(|r| r.key == key));
        match self.aurora.kind {
            Kind::All => self.aurora.selected.filter(|(t, k)| has(*t, *k)).or_else(|| {
                self.aurora.order.iter().filter(|t| self.aurora_shows(**t)).find_map(|t| {
                    let list = search.list(*t)?;
                    let first = list.sorted().first()?.key;
                    Some((*t, list.selected.filter(|k| has(*t, *k)).unwrap_or(first)))
                })
            }),
            kind => {
                let tab = kind.tab()?;
                let list = search.list(tab)?;
                self.aurora_shows(tab).then_some(())?;
                list.selected.filter(|k| has(tab, *k)).map(|k| (tab, k))
            }
        }
    }

    /// The window's body in Aurora's look.
    pub(super) fn aurora_body(
        &mut self,
        ui: &mut egui::Ui,
        c: &mut Ctx,
        pics: &HashMap<Uuid, egui::TextureHandle>,
        settings: &mut SearchSettings,
        web: &WebEnv,
        actions: &mut Vec<SearchAction>,
    ) {
        let p = c.p;
        let world = c.world;
        let access = world.agent_access();
        let mut find = false;
        let saved = self.aurora.launch_order.as_deref().unwrap_or(&settings.aurora_order);
        self.aurora.order = section_order(saved);
        // the field
        ui.horizontal(|ui| {
            let hint = if self.aurora.kind == Kind::Land {
                aurora_i18n::tr!("search-aurora-land-hint")
            } else {
                aurora_i18n::tr!("search-aurora-hint")
            };
            let field = widgets::clearable_search_box(ui, p, &mut self.aurora.text, hint, ui.available_width());
            if std::mem::take(&mut self.focus) {
                field.request_focus();
            }
            find |= field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        });
        ui.add_space(6.0);
        // Counts and translated labels can exceed the minimum width. Wrap
        // whole chips, including Web, so every directory stays reachable.
        let mut picked = None;
        let mut reorder = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let sections = self.aurora.order.map(Kind::of);
            let chips = std::iter::once(Kind::All).chain(sections).chain([Kind::Land]);
            for kind in chips {
                let count = self.chip_count(&world.search, kind);
                let mut chip = widgets::pill_tab(ui, p, kind.icon(), kind.label(), count, false, self.aurora.kind == kind, true);
                if let Some(tab) = kind.tab().filter(|t| SECTIONS.contains(t)) {
                    let (dragged, order) = self.section_chip_drag(ui, p, chip, tab);
                    chip = dragged;
                    reorder = order.or(reorder);
                }
                if chip.clicked() {
                    picked = Some(kind);
                }
            }
            let web_chip = widgets::pill_tab(
                ui,
                p,
                Kind::Web.icon(),
                Kind::Web.label(),
                None,
                false,
                self.aurora.kind == Kind::Web,
                true,
            );
            if web_chip.on_hover_text(aurora_i18n::tr!("search-aurora-web-tip")).clicked() {
                picked = Some(Kind::Web);
            }
        });
        let order = match reorder {
            Some(Reorder::Dropped(order)) => Some(order),
            Some(Reorder::Default) => match &mut self.aurora.launch_order {
                Some(names) => {
                    // the saved order stays as it is
                    names.clear();
                    self.aurora.order = SECTIONS;
                    None
                }
                None => Some(SECTIONS),
            },
            None => None,
        };
        if let Some(order) = order.filter(|o| *o != self.aurora.order) {
            self.aurora.order = order;
            self.aurora.launch_order = None;
            settings.aurora_order = if order == SECTIONS {
                Vec::new()
            } else {
                order.iter().map(|t| t.key().to_owned()).collect()
            };
            actions.push(SearchAction::SettingsChanged);
        }
        if let Some(kind) = picked.filter(|k| *k != self.aurora.kind) {
            self.aurora.kind = kind;
            self.aurora.selected = None;
            self.focus = kind != Kind::Web;
            if kind == Kind::Web {
                self.aurora.web_query = self.aurora.text.trim().to_owned();
            }
            actions.extend(self.aurora_search(settings, true).into_iter().map(SearchAction::Find));
        }
        if self.aurora.kind != Kind::Web {
            ui.add_space(6.0);
            find |= self.aurora_filters(ui, p, world, settings, access, actions);
        }
        if find && self.aurora.kind == Kind::Web {
            self.aurora.web_query = self.aurora.text.trim().to_owned();
        } else if find {
            actions.extend(self.aurora_search(settings, false).into_iter().map(SearchAction::Find));
        }
        ui.add_space(4.0);
        widgets::divider(ui, p);
        if self.aurora.kind == Kind::Web {
            ui.add_space(4.0);
            self.web_tab(ui, p, web);
            return;
        }
        // the results, then the details beside them
        let body = Rect::from_min_max(ui.cursor().min, ui.max_rect().max);
        ui.allocate_rect(body, Sense::hover());
        let details_w = DETAILS_W.min(body.width() * 0.45);
        let left = Rect::from_min_max(body.min, Pos2::new(body.right() - details_w - 1.0, body.bottom()));
        let right = Rect::from_min_max(Pos2::new(left.right() + 1.0, body.top()), body.max);
        ui.painter().vline(left.right() + 0.5, body.y_range(), widgets::divider_stroke(p));
        let selection = self.aurora_selection(&world.search);
        let mut list_ui = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("aurora-search-list", self.aurora.kind as usize))
                .max_rect(left.shrink2(Vec2::new(0.0, 2.0)))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        self.aurora_list(&mut list_ui, c, settings, selection, actions);
        let mut detail_ui = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("aurora-search-details")
                .max_rect(right.shrink2(Vec2::new(12.0, 10.0)))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        match selection {
            Some((tab, key)) => {
                let row = world.search.list(tab).and_then(|l| l.rows.iter().find(|r| r.key == key));
                aurora_details::show(&mut detail_ui, c, pics, &mut self.wanted_pics, tab, key, row, actions);
            }
            None => {
                detail_ui.add_space(40.0);
                detail_ui.vertical_centered(|ui| {
                    ui.label(RichText::new(aurora_i18n::tr!("search-aurora-select")).size(12.5).color(p.muted));
                });
            }
        }
    }

    /// A section chip is dragged onto another to change the order of the
    /// chips and of the sections of "All"; its right click puts the
    /// default order back. The chip, and what changes the order.
    fn section_chip_drag(&self, ui: &egui::Ui, p: &Palette, chip: egui::Response, tab: Tab) -> (egui::Response, Option<Reorder>) {
        let chip = chip.interact(Sense::click_and_drag());
        if chip.drag_started_by(egui::PointerButton::Primary) {
            chip.dnd_set_drag_payload(ChipDrag(tab));
        }
        if chip.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        let mut out = None;
        if let Some(drag) = chip.dnd_hover_payload::<ChipDrag>().filter(|d| d.0 != tab) {
            // the half of the chip under the pointer: before or after it
            let before = ui.ctx().pointer_hover_pos().is_none_or(|pos| pos.x < chip.rect.center().x);
            let r = chip.rect;
            let x = if before { r.left() - 2.0 } else { r.right() + 2.0 };
            ui.painter()
                .vline(x, r.y_range().shrink(2.0), egui::Stroke::new(2.0, p.violet_light));
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            if chip.dnd_release_payload::<ChipDrag>().is_some() {
                out = Some(Reorder::Dropped(moved(self.aurora.order, drag.0, tab, before)));
            }
        }
        if self.aurora.order != SECTIONS {
            crate::ui::menu::context_menu(&chip, p, |ui| {
                if crate::ui::menu::item(ui, p, "restore", aurora_i18n::tr!("search-aurora-reset-order")) {
                    out = Some(Reorder::Default);
                }
            });
        }
        (chip.on_hover_text(aurora_i18n::tr!("search-aurora-reorder-tip")), out)
    }

    /// The line of filters of the chip shown, and the number of results at
    /// its right end. True when a search is asked.
    fn aurora_filters(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        world: &crate::world::World,
        settings: &mut SearchSettings,
        access: AgentAccess,
        actions: &mut Vec<SearchAction>,
    ) -> bool {
        let kind = self.aurora.kind;
        let mut find = false;
        let mut saved = false;
        let count = self.results_text(&world.search);
        let count_font = FontId::proportional(12.0);
        let count_w = ui.painter().layout_no_wrap(count.clone(), count_font, p.muted).size().x;
        ui.horizontal(|ui| {
            let room = Vec2::new((ui.available_width() - count_w - 12.0).max(80.0), 28.0);
            ui.allocate_ui_with_layout(room, egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true), |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                let web_places = world.search.web_places_enabled();
                if matches!(kind, Kind::All | Kind::Places | Kind::Events | Kind::Classifieds | Kind::Land) {
                    let boxes = &mut settings.aurora_ratings;
                    for (on, name, allowed) in [
                        (&mut boxes.pg, aurora_i18n::tr!("common-general"), true),
                        (&mut boxes.mature, aurora_i18n::tr!("common-moderate"), access.can_access_mature()),
                        (&mut boxes.adult, aurora_i18n::tr!("common-adult"), access.can_access_adult()),
                    ] {
                        if widgets::pills::rating_toggle(ui, p, on, name, allowed, true) {
                            saved = true;
                            find = true;
                        }
                    }
                }
                match kind {
                    Kind::People => {
                        ui.label(
                            RichText::new(aurora_i18n::tr!("search-aurora-people-hint"))
                                .size(12.0)
                                .color(p.muted),
                        );
                    }
                    Kind::Groups => {
                        let levels = [
                            (SIM_ACCESS_PG, aurora_i18n::tr!("search-aurora-groups-general")),
                            (SIM_ACCESS_MATURE, aurora_i18n::tr!("search-aurora-groups-moderate")),
                            (SIM_ACCESS_ADULT, aurora_i18n::tr!("search-aurora-groups-adult")),
                        ];
                        if combo(ui, "aurora-search-group-maturity", &mut settings.group_maturity, &levels, 230.0) {
                            saved = true;
                            find = true;
                        }
                    }
                    Kind::Places => {
                        ui.add_space(6.0);
                        find |= combo(
                            ui,
                            "aurora-search-place-category",
                            &mut self.places_category,
                            &super::place_categories(),
                            180.0,
                        );
                        if web_places {
                            super::web_sort_combo(ui, "aurora-places-sort", &world.search, actions);
                        }
                    }
                    Kind::Classifieds => {
                        ui.add_space(6.0);
                        let cats = world.classified_categories();
                        let mut items = vec![(0, aurora_i18n::tr!("search-all-categories"))];
                        items.extend(cats.iter().map(|(id, name)| (*id, name.as_str())));
                        find |= combo(
                            ui,
                            "aurora-search-classified-category",
                            &mut self.classifieds_category,
                            &items,
                            180.0,
                        );
                    }
                    Kind::Events => {
                        ui.add_space(6.0);
                        find |= combo(
                            ui,
                            "aurora-search-event-category",
                            &mut self.events_category,
                            &event_categories(),
                            180.0,
                        );
                        let mut mode = usize::from(self.events_by_day);
                        let options = [
                            (aurora_i18n::tr!("search-events-current"), false),
                            (aurora_i18n::tr!("search-aurora-by-date"), false),
                        ];
                        if widgets::segmented(ui, p, &mut mode, &options) {
                            self.events_by_day = mode == 1;
                            find = true;
                        }
                        if self.events_by_day {
                            if widgets::icon_button(ui, p, "caret-left-filled", aurora_i18n::tr!("search-events-previous-day"), true) {
                                self.events_day -= 1;
                                find = true;
                            }
                            let (month, day, weekday) = super::directory_day(unix_now(), self.events_day);
                            let date = aurora_i18n::tr!("search-events-date", month = month as i64, day = day);
                            let label = format!("{} {date}", crate::ui::land::weekdays()[weekday]);
                            ui.label(RichText::new(label).size(12.0).color(p.ink));
                            if widgets::icon_button(ui, p, "caret-right-filled", aurora_i18n::tr!("search-events-next-day"), true) {
                                self.events_day += 1;
                                find = true;
                            }
                            if self.events_day != 0 && widgets::flat_button(ui, p, aurora_i18n::tr!("search-events-today")).clicked() {
                                self.events_day = 0;
                                find = true;
                            }
                        }
                    }
                    Kind::Land => {
                        ui.add_space(6.0);
                        let kinds = [
                            (LandKind::All, aurora_i18n::tr!("search-aurora-land-all")),
                            (LandKind::Auction, aurora_i18n::tr!("search-land-auction")),
                            (LandKind::Mainland, aurora_i18n::tr!("search-land-mainland")),
                            (LandKind::Estate, aurora_i18n::tr!("search-land-estate")),
                        ];
                        let mut land_kind = LandKind::from_setting(settings.land_type);
                        if combo(ui, "aurora-search-land-kind", &mut land_kind, &kinds, 140.0) {
                            settings.land_type = land_kind.setting();
                            saved = true;
                            find = true;
                        }
                        find |= number_field(ui, aurora_i18n::tr!("search-land-max-price"), &mut self.aurora.land_price);
                        find |= number_field(ui, aurora_i18n::tr!("search-land-min-area"), &mut self.aurora.land_area);
                        let sorts = [
                            (LandSort::Name, aurora_i18n::tr!("search-aurora-sort-name")),
                            (LandSort::Price, aurora_i18n::tr!("search-aurora-sort-price")),
                            (LandSort::PerMeter, aurora_i18n::tr!("search-aurora-sort-per-meter")),
                            (LandSort::Area, aurora_i18n::tr!("search-aurora-sort-area")),
                        ];
                        find |= combo(ui, "aurora-search-land-sort", &mut self.land_sort, &sorts, 130.0);
                        if widgets::icon_toggle(ui, p, "arrows-sort", aurora_i18n::tr!("search-land-ascending"), self.land_ascending) {
                            self.land_ascending = !self.land_ascending;
                            find = true;
                        }
                    }
                    Kind::All | Kind::Web => {}
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(count).size(12.0).color(p.muted));
            });
        });
        if saved {
            actions.push(SearchAction::SettingsChanged);
        }
        find
    }

    /// "6 results", "> 100 results" for the chip shown, once answered.
    fn results_text(&self, search: &Search) -> String {
        match self.aurora.kind {
            Kind::All => {
                let lists: Vec<_> = SECTIONS
                    .iter()
                    .filter(|t| self.aurora_shows(**t))
                    .filter_map(|t| search.list(*t))
                    .collect();
                let n: usize = lists.iter().map(|l| l.rows.len()).sum();
                results(n, lists.iter().any(|l| l.has_next))
            }
            kind => match kind.tab().and_then(|t| search.list(t)) {
                Some(list) if self.aurora_shows(list.tab) => {
                    results(list.web_total.unwrap_or(list.rows.len()), list.web_total.is_none() && list.has_next)
                }
                _ => String::new(),
            },
        }
    }

    /// What "All" says without a row: nothing searched yet, a search going
    /// on, or the first reason a list gave.
    fn all_status(&self, search: &Search) -> String {
        let statuses: Vec<&Status> = SECTIONS
            .iter()
            .filter(|t| self.aurora_shows(**t))
            .filter_map(|t| search.list(*t))
            .map(|l| &l.status)
            .collect();
        if statuses.is_empty() {
            return aurora_i18n::tr!("search-aurora-start").to_owned();
        }
        if let Some(s) = statuses.iter().find(|s| matches!(s, Status::Searching)) {
            return status_text(s);
        }
        let reason = statuses
            .iter()
            .find(|s| !matches!(s, Status::Found | Status::Idle | Status::NotFound(_)))
            .copied()
            .cloned()
            .unwrap_or_else(|| Status::NotFound(self.aurora.text.trim().to_owned()));
        status_text(&reason)
    }

    /// The results: the sections of "All", or the list of one type with its
    /// pages.
    fn aurora_list(
        &mut self,
        ui: &mut egui::Ui,
        c: &mut Ctx,
        settings: &SearchSettings,
        selection: Option<(Tab, Key)>,
        actions: &mut Vec<SearchAction>,
    ) {
        let p = c.p;
        let world = c.world;
        let kind = self.aurora.kind;
        let mut asks = 0;
        let mut goto = None;
        // the arrows move the selection through the rows shown, those of
        // every section in "All", in the order of the chips, like a click
        // (#5902)
        let keys_id = ui.scope_id().with(("aurora-search-keys", kind as usize));
        // built only on a key press: the lists are sorted again for the rows
        let order = || -> Vec<(Tab, Key)> {
            match kind {
                Kind::All => self
                    .aurora
                    .order
                    .into_iter()
                    .filter(|t| self.aurora_shows(*t))
                    .filter_map(|t| world.search.list(t).map(|l| (t, l)))
                    .flat_map(|(t, l)| l.sorted().into_iter().take(SECTION_ROWS).map(move |r| (t, r.key)))
                    .collect(),
                kind => kind
                    .tab()
                    .filter(|t| self.aurora_shows(*t))
                    .and_then(|t| world.search.list(t).map(|l| l.sorted().iter().map(|r| (t, r.key)).collect()))
                    .unwrap_or_default(),
            }
        };
        let moved =
            super::results_keys(ui, keys_id, ui.available_rect_before_wrap()).and_then(|by| super::moved_row(&order(), selection, by));
        let selection = if let Some((tab, key)) = moved {
            self.aurora.selected = Some((tab, key));
            actions.push(SearchAction::Select(tab, key));
            moved
        } else {
            selection
        };
        let keys = RowKeys {
            id: keys_id,
            reveal: moved,
        };
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt(("aurora-search-rows", kind as usize))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                let note = |ui: &mut egui::Ui, text: String| {
                    ui.add_space(16.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.add_space(8.0);
                        ui.label(RichText::new(text).size(12.5).color(p.muted));
                    });
                };
                if kind == Kind::All {
                    let mut any = false;
                    for tab in self.aurora.order {
                        let Some(list) = world.search.list(tab).filter(|_| self.aurora_shows(tab)) else {
                            continue;
                        };
                        let rows = list.sorted();
                        if list.web_fallback && rows.is_empty() {
                            note(ui, aurora_i18n::tr!("search-places-traffic-fallback").to_owned());
                        }
                        if rows.is_empty() {
                            continue;
                        }
                        any = true;
                        let total = if let Some(total) = list.web_total {
                            total.to_string()
                        } else if list.has_next {
                            aurora_i18n::tr!("search-aurora-count-more", count = rows.len() as i64)
                        } else {
                            rows.len().to_string()
                        };
                        if section_head(ui, p, Kind::of(tab), &total, rows.len() > SECTION_ROWS) {
                            goto = Some(Kind::of(tab));
                        }
                        if list.web_fallback {
                            note(ui, aurora_i18n::tr!("search-places-traffic-fallback").to_owned());
                        }
                        for row in rows.iter().take(SECTION_ROWS) {
                            self.aurora_row(ui, c, tab, row, selection, keys, &mut asks, actions);
                        }
                    }
                    if !any {
                        note(ui, self.all_status(&world.search));
                    }
                    return;
                }
                let Some(tab) = kind.tab() else {
                    return;
                };
                let Some(list) = world.search.list(tab) else {
                    return;
                };
                if !self.aurora_shows(tab) {
                    note(ui, aurora_i18n::tr!("search-aurora-start").to_owned());
                    return;
                }
                if list.web_fallback {
                    note(ui, aurora_i18n::tr!("search-places-traffic-fallback").to_owned());
                }
                let rows = list.sorted();
                if rows.is_empty() {
                    note(ui, status_text(&list.status));
                    return;
                }
                ui.add_space(3.0);
                for row in &rows {
                    self.aurora_row(ui, c, tab, row, selection, keys, &mut asks, actions);
                }
                // the directory's pages of a hundred rows
                if list.has_back() || list.has_next {
                    ui.add_space(8.0);
                    ui.vertical_centered(|ui| {
                        let size = Vec2::new(0.0, 26.0);
                        if list.has_next {
                            let next = aurora_i18n::tr!("search-aurora-next-page");
                            if widgets::action_button(ui, p, "caret-right-filled", next, ActionKind::Flat, size).clicked() {
                                actions.push(SearchAction::Page(tab, true));
                            }
                        }
                        if list.has_back() {
                            let back = aurora_i18n::tr!("search-aurora-previous-page");
                            if widgets::action_button(ui, p, "caret-left-filled", back, ActionKind::Flat, size).clicked() {
                                actions.push(SearchAction::Page(tab, false));
                            }
                        }
                        let page = aurora_i18n::tr!("search-page", page = list.page() as i64);
                        ui.label(RichText::new(page).size(11.5).color(p.muted_dim));
                    });
                    ui.add_space(8.0);
                }
            });
        if let Some(kind) = goto {
            self.aurora.kind = kind;
            self.aurora.selected = None;
            actions.extend(self.aurora_search(settings, true).into_iter().map(SearchAction::Find));
        }
    }

    /// One result row; a click selects it (and asks for its details), a
    /// resident's double click opens the profile, a right click its menu.
    #[allow(clippy::too_many_arguments)]
    fn aurora_row(
        &mut self,
        ui: &mut egui::Ui,
        c: &mut Ctx,
        tab: Tab,
        row: &Row,
        selection: Option<(Tab, Key)>,
        keys: RowKeys,
        asks: &mut usize,
        actions: &mut Vec<SearchAction>,
    ) {
        let p = c.p;
        let world = c.world;
        let size = RowSize::SEARCH;
        let next = Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), size.height));
        if !ui.is_rect_visible(next) {
            let (_, resp) = ui.allocate_exact_size(next.size(), Sense::hover());
            if keys.reveal == Some((tab, row.key)) {
                resp.scroll_to_me(None);
            }
            return;
        }
        let selected = selection == Some((tab, row.key));
        let semibold = crate::ui::fonts::semibold(ui.ctx());
        let mut ask = |asked: &mut HashSet<Uuid>, id: Uuid, action: SearchAction| {
            if *asks < ASKS_PER_FRAME && asked.insert(id) {
                *asks += 1;
                actions.push(action);
            }
        };
        let web_place = (tab == Tab::Places)
            .then(|| world.search.list(tab).and_then(|list| list.web_results.get(&row.key)))
            .flatten();
        let resp = match (tab, row.key) {
            (Tab::Places, _) if web_place.is_some() => {
                let place = web_place.expect("web Places row");
                let parcel = if let Key::Id(id) = row.key {
                    let data = world.profiles.parcels.get(&id);
                    if data.is_none() {
                        ask(&mut self.aurora.asked, id, SearchAction::WantParcel(id));
                    }
                    data
                } else {
                    None
                };
                let snapshot = parcel.map(|d| d.snapshot).filter(|s| !s.is_nil());
                if let Some(snapshot) = snapshot {
                    c.wanted_images.insert(snapshot);
                }
                let subtitle = super::web_place_location(world, place);
                let card = place_card::Row {
                    thumb: Thumb::Picture(snapshot.and_then(|s| c.images.get(&s))),
                    title: &row.name,
                    subtitle: &subtitle,
                    rating: Some(super::web_place_rating(place)),
                    selected,
                };
                place_card::row(ui, p, size, &card, |ui| {
                    if let Some(Value::Int(traffic)) = row.values.first() {
                        meta(ui, p, Some("walk"), &aurora_i18n::integer(*traffic));
                    }
                })
            }
            (Tab::Places | Tab::Land, Key::Id(id)) => {
                let parcel = world.profiles.parcels.get(&id);
                if parcel.is_none() {
                    ask(&mut self.aurora.asked, id, SearchAction::WantParcel(id));
                }
                let snapshot = parcel.map(|d| d.snapshot).filter(|s| !s.is_nil());
                if let Some(s) = snapshot {
                    c.wanted_images.insert(s);
                }
                let tex = snapshot.and_then(|s| c.images.get(&s));
                let subtitle = if tab == Tab::Land {
                    land_subtitle(row)
                } else {
                    parcel.filter(|d| !d.sim_name.is_empty()).map_or_else(
                        || aurora_i18n::tr!("common-loading-2").to_owned(),
                        |d| crate::ui::place_details::region_name_pos(&d.sim_name, glam::Vec3::ZERO, d.global, &world.map),
                    )
                };
                let card = place_card::Row {
                    thumb: Thumb::Picture(tex),
                    title: &row.name,
                    subtitle: &subtitle,
                    rating: parcel.map(|d| crate::ui::place_details::maturity(d.flags)),
                    selected,
                };
                place_card::row(ui, p, size, &card, |ui| {
                    if tab == Tab::Land {
                        let price = match row.values.get(1) {
                            Some(Value::Int(n)) if row.icon != RowIcon::Auction => linden(*n),
                            _ => String::new(),
                        };
                        if !price.is_empty() {
                            meta(ui, p, None, &price);
                        }
                        sale_pill(ui, p, row.icon == RowIcon::Auction);
                    } else {
                        if let Some(Value::Int(traffic)) = row.values.first() {
                            meta(ui, p, Some("walk"), &aurora_i18n::integer(*traffic));
                        }
                        if matches!(row.icon, RowIcon::ForSale | RowIcon::Auction) {
                            sale_pill(ui, p, row.icon == RowIcon::Auction);
                        }
                    }
                })
            }
            (Tab::Classifieds, Key::Id(id)) => {
                let info = world.profiles.classifieds.get(&id);
                if info.is_none() {
                    ask(&mut self.aurora.asked, id, SearchAction::WantClassified(id));
                }
                let snapshot = info.map(|i| i.snapshot).filter(|s| !s.is_nil());
                if let Some(s) = snapshot {
                    c.wanted_images.insert(s);
                }
                let tex = snapshot.and_then(|s| c.images.get(&s));
                let subtitle = info.map_or_else(
                    || aurora_i18n::tr!("common-loading-2").to_owned(),
                    |i| aurora_i18n::tr!("search-aurora-published", date = crate::world::profiles::slt_date(i.creation_date)),
                );
                let mature = info.map(|i| {
                    i.flags & (aurora_net::profile::classified_flags::MATURE | aurora_net::profile::classified_flags::QUERY_INC_MATURE) != 0
                });
                let card = place_card::Row {
                    thumb: Thumb::Picture(tex),
                    title: &row.name,
                    subtitle: &subtitle,
                    rating: mature.map(|m| {
                        if m {
                            aurora_i18n::tr!("common-moderate")
                        } else {
                            aurora_i18n::tr!("common-general")
                        }
                    }),
                    selected,
                };
                place_card::row(ui, p, size, &card, |ui| {
                    if let Some(Value::Int(price)) = row.values.first() {
                        meta(ui, p, None, &linden(*price));
                    }
                })
            }
            (Tab::Events, _) => {
                let (listed, server) = match row.values.first() {
                    Some(value @ Value::Dated { text, .. }) => (Some(value), text.as_str()),
                    _ => (None, ""),
                };
                let start = super::event_start(0, listed);
                let now = unix_now();
                let zone = crate::ui::bars::clock::zone();
                let date = start.map(|unix| {
                    let (_, month, day, ..) = super::event_parts(unix, zone);
                    (
                        crate::ui::land::months()[month - 1].trim_end_matches('.').ui_upper(),
                        day.to_string(),
                    )
                });
                let (violet, ink) = (p.violet_light, p.ink);
                let font = semibold.clone();
                let paint = move |painter: &egui::Painter, rect: Rect| {
                    let Some((mon, day)) = &date else { return };
                    let m = painter.layout_no_wrap(mon.clone(), FontId::new(9.5, font.clone()), violet);
                    widgets::paint_ink_centered(painter, m, rect.center() - Vec2::new(0.0, 8.0), violet);
                    let d = painter.layout_no_wrap(day.clone(), FontId::new(16.0, font.clone()), ink);
                    widgets::paint_ink_centered(painter, d, rect.center() + Vec2::new(0.0, 6.0), ink);
                };
                let subtitle = start.map_or_else(|| server.to_owned(), |unix| event_when(unix, now, zone));
                let card = place_card::Row {
                    thumb: Thumb::Paint(&paint),
                    title: &row.name,
                    subtitle: &subtitle,
                    rating: Some(event_rating(row.icon)),
                    selected,
                };
                place_card::row(ui, p, size, &card, |ui| {
                    if start.is_some_and(|unix| unix <= now) {
                        started_pill(ui, p);
                    }
                })
            }
            (Tab::Groups, Key::Id(id)) => {
                let profile = world.search.groups.get(&id);
                if profile.is_none() {
                    ask(&mut self.aurora.asked, id, SearchAction::RefreshGroup(id));
                }
                let insignia = profile
                    .map(|g| g.insignia)
                    .filter(|i| !i.is_nil())
                    .or_else(|| world.groups.group(&id).map(|g| g.insignia).filter(|i| !i.is_nil()));
                if let Some(i) = insignia {
                    c.wanted_images.insert(i);
                }
                let texture = insignia.and_then(|i| c.images.get(&i));
                let initials = widgets::initials(&row.name);
                let (pale, font) = (p.violet_pale, semibold.clone());
                let paint = move |painter: &egui::Painter, rect: Rect| {
                    let g = painter.layout_no_wrap(initials.clone(), FontId::new(13.0, font.clone()), pale);
                    widgets::paint_ink_centered(painter, g, rect.center(), pale);
                };
                let count = world.group_member_count(id).or_else(|| match row.values.first() {
                    Some(Value::Int(n)) => Some(*n),
                    _ => None,
                });
                let members = count.map_or_else(String::new, |n| aurora_i18n::tr!("search-group-members", count = n));
                let card = place_card::Row {
                    thumb: texture.map_or(Thumb::Paint(&paint), |t| Thumb::Picture(Some(t))),
                    title: &row.name,
                    subtitle: &members,
                    rating: None,
                    selected,
                };
                let member = world.groups.is_member(&id);
                place_card::row(ui, p, size, &card, |ui| {
                    if member {
                        pill(ui, aurora_i18n::tr!("search-aurora-member"), p.violet_pale, p.raised);
                    }
                })
            }
            (Tab::People, _) => {
                let dim = p.muted_dim;
                let paint = move |painter: &egui::Painter, rect: Rect| {
                    if let Some(t) = crate::ui::icons::global("user-filled") {
                        let at = Rect::from_center_size(rect.center(), Vec2::splat(20.0));
                        painter.image(t.id(), at, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), dim);
                    }
                };
                let name = username(&row.name);
                let card = place_card::Row {
                    thumb: Thumb::Paint(&paint),
                    title: &row.name,
                    subtitle: &name,
                    rating: None,
                    selected,
                };
                place_card::row(ui, p, size, &card, |_| {})
            }
            _ => return,
        };
        let resp = super::place_drag_source(resp, c, tab, row);
        if keys.reveal == Some((tab, row.key)) {
            resp.scroll_to_me(None);
        }
        if resp.clicked() {
            super::focus_results(ui, keys.id);
            if !selected {
                self.aurora.selected = Some((tab, row.key));
                actions.push(SearchAction::Select(tab, row.key));
            }
        }
        match (tab, row.key) {
            (Tab::People, Key::Id(id)) => {
                // LLAvatarActions::showProfile on a double click;
                // gFSAvatarSearchMenu on a right click
                // (FSFloaterSearch has no `@shownames` test: its results
                // name their residents, `NameScope::Roster`)
                if resp.double_clicked() {
                    crate::ui::context::request(ui.ctx(), crate::ui::context::CtxAction::RosterProfile(id));
                }
                crate::ui::menu::context_menu(&resp, p, |ui| {
                    crate::ui::context::avatar_roster_menu(ui, p, world, id, crate::ui::context::AvatarList::Search)
                });
            }
            (Tab::Groups, Key::Id(id)) if resp.double_clicked() => crate::ui::group_profile::request_open(ui.ctx(), id),
            _ => {}
        }
    }
}

/// "6 results", "More than 100 results" when the directory has a next
/// page; nothing before the first row.
fn results(n: usize, more: bool) -> String {
    if n == 0 {
        String::new()
    } else if more {
        aurora_i18n::tr!("search-aurora-results-more", count = n as i64)
    } else {
        aurora_i18n::tr!("search-aurora-results", count = n as i64)
    }
}

/// "Estate · 4096 m² · 3.05 L$/m²": what a land row knows without asking.
fn land_subtitle(row: &Row) -> String {
    let mut parts = Vec::new();
    if let Some(Value::Text(kind)) = row.values.first() {
        parts.push(kind.clone());
    }
    if let Some(Value::Int(area)) = row.values.get(2) {
        parts.push(aurora_i18n::tr!("search-aurora-area", area = aurora_i18n::integer(*area)));
    }
    if row.icon != RowIcon::Auction
        && let Some(Value::Real(per_meter)) = row.values.get(3)
    {
        parts.push(aurora_i18n::tr!(
            "search-aurora-per-meter",
            value = aurora_i18n::number(*per_meter, 2)
        ));
    }
    parts.join(" · ")
}

/// A section of "All": its icon, its name in small capitals and its count,
/// "See all" at the right when it has more rows than it shows. True when
/// "See all" is clicked.
fn section_head(ui: &mut egui::Ui, p: &Palette, kind: Kind, count: &str, more: bool) -> bool {
    let mut clicked = false;
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.spacing_mut().item_spacing.x = 6.0;
        widgets::glyph(ui, kind.icon(), p.muted, 13.0);
        let caps = RichText::new(kind.label().ui_upper())
            .size(11.0)
            .color(p.muted)
            .family(crate::ui::fonts::semibold(ui.ctx()));
        ui.label(caps);
        ui.label(RichText::new(count).size(11.0).color(p.muted_dim));
        if more {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(8.0);
                let see = ui
                    .add(
                        egui::Label::new(
                            RichText::new(aurora_i18n::tr!("search-aurora-see-all"))
                                .size(12.0)
                                .color(p.violet_light),
                        )
                        .sense(Sense::click()),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                clicked = see.clicked();
            });
        }
    });
    ui.add_space(2.0);
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(order: &[Tab]) -> Vec<String> {
        order.iter().map(|t| t.key().to_owned()).collect()
    }

    #[test]
    fn the_saved_order_is_read_back_and_mended() {
        assert_eq!(section_order(&[]), SECTIONS, "no saved order: the default one");
        let mine = [Tab::Places, Tab::Groups, Tab::People, Tab::Classifieds, Tab::Events];
        assert_eq!(section_order(&keys(&mine)), mine);
        // a name twice, a tab that is not a section, a name from a later
        // version, and two sections missing: they come back at the end
        let odd: Vec<String> = ["groups", "groups", "web", "land", "teleports", "events"]
            .map(String::from)
            .to_vec();
        assert_eq!(
            section_order(&odd),
            [Tab::Groups, Tab::Events, Tab::People, Tab::Places, Tab::Classifieds]
        );
        for tab in Tab::ALL {
            assert_eq!(Tab::from_key(tab.key()), Some(tab));
        }
    }

    #[test]
    fn a_chip_dropped_on_another_goes_before_or_after_it() {
        let [people, places, events, groups, classifieds] = SECTIONS;
        assert_eq!(moved(SECTIONS, places, people, true), [places, people, events, groups, classifieds]);
        assert_eq!(
            moved(SECTIONS, people, groups, false),
            [places, events, groups, people, classifieds]
        );
        assert_eq!(
            moved(SECTIONS, classifieds, people, false),
            [people, classifieds, places, events, groups]
        );
        assert_eq!(
            moved(SECTIONS, people, classifieds, false),
            [places, events, groups, classifieds, people]
        );
        assert_eq!(moved(SECTIONS, events, events, true), SECTIONS);
    }

    #[test]
    fn the_order_survives_a_save_and_older_settings_keep_the_default() {
        let old: SearchSettings = serde_json::from_str(r#"{"last_tab": 1}"#).expect("old settings");
        assert!(old.aurora_order.is_empty());
        let settings = SearchSettings {
            aurora_order: keys(&[Tab::Places, Tab::People]),
            ..SearchSettings::default()
        };
        let back: SearchSettings = serde_json::from_str(&serde_json::to_string(&settings).expect("json")).expect("read");
        assert_eq!(
            section_order(&back.aurora_order),
            [Tab::Places, Tab::People, Tab::Events, Tab::Groups, Tab::Classifieds]
        );
    }

    #[test]
    fn all_searches_the_five_texts_and_keeps_their_categories_open() {
        let mut ui = SearchUi::default();
        let settings = SearchSettings::default();
        ui.aurora.text = " lune ".into();
        ui.places_category = 9;
        ui.events_by_day = true;
        let requests = ui.aurora_requests(&settings);
        let tabs: Vec<Tab> = requests.iter().map(Request::tab).collect();
        assert_eq!(tabs, SECTIONS.to_vec(), "land sales have no text");
        assert!(requests.contains(&Request::Places {
            text: "lune".into(),
            ratings: settings.aurora_ratings.ratings(),
            category: PLACE_CATEGORY_ANY,
        }));
        assert!(
            requests.iter().any(|r| matches!(
                r,
                Request::Events {
                    mode: EventsMode::Current,
                    category: 0,
                    ..
                }
            )),
            "All shows the current and upcoming events"
        );
        // a chip shows its list without searching again, until a filter of
        // its own changes the request
        ui.aurora.kind = Kind::Places;
        let again = ui.aurora_search(&settings, true);
        assert_eq!(again.len(), 1, "the category of the chip makes another request");
        assert!(ui.aurora_search(&settings, true).is_empty(), "nothing changed since");
        ui.aurora.kind = Kind::People;
        assert!(ui.aurora_search(&settings, true).is_empty(), "people were searched by All");
        ui.aurora.text = "lunes".into();
        assert_eq!(ui.aurora_search(&settings, true).len(), 1);
    }

    #[test]
    fn land_limits_come_from_the_fields() {
        let mut ui = SearchUi::default();
        let mut settings = SearchSettings::default();
        ui.aurora.kind = Kind::Land;
        let Some(Request::Land { filter, .. }) = ui.aurora_request(Tab::Land, &settings) else {
            panic!("land");
        };
        assert!(!filter.limit_price && !filter.limit_area, "empty fields set no limit");
        ui.aurora.land_price = "5000".into();
        ui.aurora.land_area = "512".into();
        settings.land_type = LandKind::Estate.setting();
        let Some(Request::Land { filter, .. }) = ui.aurora_request(Tab::Land, &settings) else {
            panic!("land");
        };
        assert_eq!(
            (filter.limit_price, filter.price, filter.limit_area, filter.area, filter.kind),
            (true, 5000, true, 512, LandKind::Estate)
        );
        assert_eq!(ui.aurora_request(Tab::Web, &settings), None);
    }

    #[test]
    fn rows_say_what_the_directory_gave() {
        assert_eq!(username("Lune Azurine"), "lune.azurine");
        assert_eq!(username("lunette"), "lunette");
        let land = Row {
            key: Key::Id(Uuid::nil()),
            icon: RowIcon::ForSale,
            name: "Rivage".into(),
            values: vec![
                Value::Text("Estate".into()),
                Value::Int(12500),
                Value::Int(4096),
                Value::Real(3.0517),
            ],
        };
        let sub = land_subtitle(&land);
        assert!(sub.starts_with("Estate · ") && sub.contains("3"), "{sub}");
        let auction = Row {
            icon: RowIcon::Auction,
            values: vec![Value::None, Value::Int(0), Value::Int(2048), Value::Real(1.0)],
            ..land
        };
        assert_eq!(
            land_subtitle(&auction),
            aurora_i18n::tr!("search-aurora-area", area = aurora_i18n::integer(2048)),
            "an auction has no price per metre"
        );
        // 10:00 SLT on a day of the demo events: an hour later is the same day
        let base = 1_791_475_200;
        let (.., h, min, sec) = crate::ui::land::slt_parts(base);
        let now = base - h * 3600 - min * 60 - sec + 10 * 3600;
        assert!(event_when(now + 3600, now, ClockZone::Slt).starts_with(aurora_i18n::tr!("search-events-today")));
        assert!(event_when(now + 86_400, now, ClockZone::Slt).starts_with(aurora_i18n::tr!("search-aurora-tomorrow")));
        assert_eq!(event_rating(RowIcon::EventAdult), aurora_i18n::tr!("common-adult"));
        assert_eq!(Kind::of(Tab::Classifieds).tab(), Some(Tab::Classifieds));
        assert_eq!(Kind::All.tabs(), SECTIONS.to_vec());
        assert!(Kind::Web.tabs().is_empty());
    }

    /// Independent calendar reference for Pacific cards, including the two days
    /// of 2026 that have 23 or 25 hours.
    fn pacific_event_when(unix: i64, now: i64) -> String {
        use chrono::{Datelike, TimeZone, Timelike};
        let pacific = chrono_tz::America::Los_Angeles;
        let event = pacific.timestamp_opt(unix, 0).single().unwrap();
        let today = pacific.timestamp_opt(now, 0).single().unwrap().date_naive();
        let day = match (event.date_naive() - today).num_days() {
            0 => aurora_i18n::tr!("search-events-today").to_owned(),
            1 => aurora_i18n::tr!("search-aurora-tomorrow").to_owned(),
            _ => {
                let date = aurora_i18n::tr!("search-events-date", month = i64::from(event.month()), day = i64::from(event.day()));
                format!(
                    "{} {date}",
                    crate::ui::land::weekdays()[event.weekday().num_days_from_sunday() as usize]
                )
            }
        };
        aurora_i18n::tr!(
            "search-aurora-event-time",
            day = day,
            time = format!("{:02}:{:02}", event.hour(), event.minute())
        )
    }

    #[test]
    fn event_cards_in_slt_follow_the_pacific_calendar() {
        for now in (1_767_225_600..1_798_761_600_i64).step_by(3600) {
            for ahead in [0, 3600, 7 * 3600, 20 * 3600, 30 * 3600, 3 * 86_400] {
                assert_eq!(
                    event_when(now + ahead, now, ClockZone::Slt),
                    pacific_event_when(now + ahead, now),
                    "{now} +{ahead}"
                );
            }
        }
    }

    #[test]
    fn local_tomorrow_uses_the_next_calendar_date_across_dst() {
        use chrono::{Offset, TimeZone};
        let zone = chrono_tz::Europe::Paris;
        let offset = |unix| i64::from(zone.timestamp_opt(unix, 0).unwrap().offset().fix().local_minus_utc());
        for ((month, day, hour), (next_month, next_day), abbreviation) in [((3, 28, 23), (3, 29), "CEST"), ((10, 25, 0), (10, 26), "CET")] {
            let now = zone.with_ymd_and_hms(2026, month, day, hour, 30, 0).unwrap().timestamp();
            let start = zone.with_ymd_and_hms(2026, next_month, next_day, 11, 0, 0).unwrap().timestamp();
            assert_eq!(
                event_when_at(start, now, offset, Some(abbreviation)),
                aurora_i18n::tr!(
                    "search-aurora-event-time-zone",
                    day = aurora_i18n::tr!("search-aurora-tomorrow"),
                    time = "11:00",
                    zone = abbreviation
                ),
            );
        }
    }

    #[test]
    fn event_ranges_name_both_sides_of_a_clock_change() {
        use chrono::{Offset, TimeZone};
        use chrono_tz::OffsetName;
        let zone = chrono_tz::Europe::Paris;
        let offset = |unix| i64::from(zone.timestamp_opt(unix, 0).unwrap().offset().fix().local_minus_utc());
        let start = zone.with_ymd_and_hms(2026, 3, 29, 1, 30, 0).unwrap().timestamp();
        assert_eq!(super::super::event_hours_at(start, 60, offset), "01:30–03:30");

        let name = |unix| zone.timestamp_opt(unix, 0).unwrap().offset().abbreviation().unwrap().to_owned();
        assert_eq!(
            super::super::event_zone_range(start, 60, name),
            aurora_i18n::tr!("search-event-zone-range", from = "CET", to = "CEST")
        );
        let fall = zone.with_ymd_and_hms(2026, 10, 25, 2, 30, 0).earliest().unwrap().timestamp();
        assert_eq!(super::super::event_hours_at(fall, 60, offset), "02:30–02:30");
        assert_eq!(
            super::super::event_zone_range(fall, 60, name),
            aurora_i18n::tr!("search-event-zone-range", from = "CEST", to = "CET")
        );
        assert_eq!(super::super::event_zone_range(fall, 0, name), "CEST");
        assert_eq!(super::super::event_zone_range(fall, 5, name), "CEST");
    }

    /// #1754, the clock in local time: the hour and the day are local
    /// time's, and its zone ends the line.
    #[test]
    fn event_cards_in_local_time() {
        // now 2026-11-04 12:00 UTC, the event at 2026-11-05 03:00 UTC: 19:00
        // today in SLT, 12:00 tomorrow in Tokyo
        let (now, start) = (1_793_793_600, 1_793_847_600);
        let today = aurora_i18n::tr!("search-events-today");
        let tomorrow = aurora_i18n::tr!("search-aurora-tomorrow");
        assert_eq!(
            event_when(start, now, ClockZone::Slt),
            aurora_i18n::tr!("search-aurora-event-time", day = today, time = "19:00")
        );
        assert_eq!(
            event_when_at(start, now, |_| 9 * 3600, Some("JST")),
            aurora_i18n::tr!("search-aurora-event-time-zone", day = tomorrow, time = "12:00", zone = "JST")
        );
        // Paris: 04:00 tomorrow
        assert_eq!(
            event_when_at(start, now, |_| 3600, Some("CET")),
            aurora_i18n::tr!("search-aurora-event-time-zone", day = tomorrow, time = "04:00", zone = "CET")
        );
        // the machine's own zone, as the clock names it
        let name = crate::ui::bars::clock::zone_name(ClockZone::Local, start);
        assert_eq!(
            event_when(start, now, ClockZone::Local),
            event_when_at(start, now, |t| crate::ui::bars::clock::offset(ClockZone::Local, t), Some(&name))
        );
    }
}
