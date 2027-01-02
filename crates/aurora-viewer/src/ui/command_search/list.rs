//! The list of the command palette: its field, the entries that fit what is
//! typed, the best first, and the keyboard. A setting has its own control
//! at the end of its row, drawn by its page (`options::palette_rows`).

use super::calc;
use super::entries::{self, Entry, Run, Saved};
use super::help::{self, Help};
use super::items::{self, Acts, Wardrobe};
use super::kinds::{self, Counts, Kind, Lead};
use super::names::{self, Names};
use super::order::Order;
use super::rank::{Fit, Query, Text};
use super::timer::{self, Timers};
use super::usage::{self, Usage};
use super::{Action, Sources};
use crate::settings::Settings;
use crate::theme::Palette;
use crate::ui::bars::{BarAction, StatusInfo};
use crate::ui::options::cx::{Press, SettingRow, Slot};
use crate::ui::options::{self, OptionsUi, Page, PaletteRow};
use crate::ui::{Panels, menu, widgets};
use crate::world::World;
use aurora_i18n::tr;
use egui::{Id, Rect, Sense, Vec2, pos2, vec2};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use uuid::Uuid;

/// The least height of a row, a name over where it lives.
const ROW_H: f32 = 40.0;
const NAME_SIZE: f32 = 13.0;
const PLACE_SIZE: f32 = 11.0;
const PAD: f32 = 12.0;
const ICON: f32 = 16.0;
/// Where the name starts.
const TEXT: f32 = PAD + ICON + PAD;
/// Room of the arrow that leads to the setting on its page.
const GO_W: f32 = 26.0;
/// A wider control goes under the name.
const WIDEST_BESIDE: f32 = 320.0;

/// Whether a control of this size stands beside the name: a wider one, or
/// one higher than the row (choices one above the other), goes under it.
fn beside(size: Vec2, row_h: f32) -> bool {
    size.x <= WIDEST_BESIDE && size.y <= row_h
}

/// The rows the list shows at most, in a window with room for more; the rest
/// scrolls. As high as 16 rows of a menu, which the menus under the empty
/// field get in it.
const MOST_ROWS: f32 = 9.0;

/// The height of a row, whose two lines fit their fonts at any size of the
/// text.
fn row_height(ui: &egui::Ui) -> f32 {
    let line = |size| ui.fonts_mut(|f| f.row_height(&egui::FontId::proportional(size)));
    ROW_H.max((line(NAME_SIZE) + line(PLACE_SIZE) + 9.0).ceil())
}
/// Entries shown at most: past them, a longer query is the way.
const MOST: usize = 100;
/// The letters in order are tried when fewer entries than this fit.
const FEW: usize = 5;
/// The entries used most, shown before anything is typed.
const OFTEN: usize = 5;
/// The menus, the landmarks and the environments are read again this often
/// while the palette is open, in seconds.
const REFRESH: f64 = 0.25;

/// The heading of a kind.
const HEAD_H: f32 = 26.0;

/// The settings and the state of their window, for the rows that change
/// them.
pub(crate) struct Preferences<'a> {
    pub settings: &'a mut Settings,
    pub state: &'a mut OptionsUi,
}

/// What the list needs of the viewer, and what it asks of it.
pub(super) struct Frame<'a, 'b> {
    pub p: &'a Palette,
    pub panels: &'a mut Panels,
    pub status: &'a StatusInfo<'b>,
    pub sources: Sources<'a>,
    /// The inventory is read from it; without it the palette has no tabs.
    pub world: Option<&'a World>,
    pub preferences: Option<Preferences<'a>>,
    pub saved: &'a mut Saved,
    pub names: &'a mut Names,
    pub usage: &'a mut Usage,
    pub timers: &'a Timers,
    pub bar: &'a mut BarAction,
    pub action: &'a mut Option<Action>,
}

impl Frame<'_, '_> {
    /// Whether what is used is remembered (Preferences).
    fn remembers(&self) -> bool {
        self.preferences.as_ref().is_none_or(|pr| pr.settings.command_search_usage)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Entry(usize),
    Setting(usize),
    /// An item of the inventory.
    Item(Uuid),
    /// A tab, by the word that opens it.
    Tab(Kind),
}

/// What is asked of a row.
#[derive(Clone, Debug, PartialEq)]
enum How {
    /// Enter or a click; `fresh`: not Enter held down.
    Enter { fresh: bool },
    /// Where it is: a setting on its page, an item in Inventory.
    Go,
    /// An entry of its small menu.
    Do(Action),
}

type Chosen = Option<(Option<RowKey>, How)>;

/// What a row is: where it lives, its name and its key, and how many rows
/// before it had the same ones.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
struct RowKey {
    place: String,
    name: String,
    key: String,
    repeat: usize,
}

impl RowKey {
    fn new(place: String, name: &str, key: &str) -> Self {
        Self {
            place,
            name: name.to_owned(),
            key: key.to_owned(),
            repeat: 0,
        }
    }
}

/// What a row of settings said of itself when it was last drawn.
#[derive(Clone, Copy)]
struct Known {
    size: Vec2,
    off: bool,
    /// (`Slot::goes_in`)
    goes_in: bool,
    #[cfg(test)]
    idle: bool,
}

/// Whether a setting is changed on its row, as far as is known; else its row
/// leads to its page, as does the one that only heads the rows behind its
/// cog.
fn in_place(setting: &SettingRow, known: Option<Known>) -> bool {
    setting.inline && known.is_none_or(|k| k.size.x > 0.0)
}

/// The tabs of Preferences run through for one frame's list, at most.
const TABS_A_FRAME: usize = 4;
/// The controls drawn for the first time on one frame, at most: a word that
/// brings twenty rows at once fills them in over the next frames.
pub(super) const CONTROLS_A_FRAME: usize = 6;
/// Past this much of a frame, a row never written before waits for the next
/// one: a name takes time only once, to shape it and draw its letters.
const FRAME_SHARE: std::time::Duration = std::time::Duration::from_millis(3);
/// Rows written for the first time on a frame however long it takes, so that
/// a slow computer gets through the list too.
const ROWS_ANYWAY: usize = 4;

/// A question is answered by a press of Enter, or a click, this long after it
/// came at the earliest, in seconds: a double one only asks it. Nor does it
/// act on the row a word of the help brought.
const ANSWER_AFTER: f64 = 0.5;

/// The tab whose first rows are kept by the grid, and asked for when they
/// are looked at.
const ACCOUNT: (Page, usize) = (Page::Privacy, 0);

/// The keys the field leaves to the list.
#[derive(Clone, Copy, Default)]
struct Keys {
    step: isize,
    enter: bool,
    /// Enter was pressed on this frame, and not only held down.
    fresh: bool,
    /// Ctrl+Enter: the setting on its page.
    go: bool,
    /// Tab: the next tab, or the one before.
    tab: Option<bool>,
    /// Backspace in the empty field of a tab.
    back: bool,
    /// Another key.
    other: bool,
}

/// A word of the help just went into the field.
#[derive(Clone, Copy)]
struct Tried {
    since: f64,
    /// By a click: how high the help was.
    high: Option<f32>,
}

/// What the saved place the help proposes depends on. Not the time: uses fade
/// all alike, which changes none of their order.
#[derive(PartialEq)]
struct Told {
    /// `List::revision`
    entries: u64,
    index: Option<*const [PaletteRow]>,
    /// `None`: what is used is not told of.
    usage: Option<u64>,
    /// The items used, the most used first.
    items: Vec<(Uuid, String)>,
}

#[derive(Default)]
pub(super) struct List {
    query: String,
    /// The help, shown in place of the rows and the menus.
    help: Option<Help>,
    /// The saved place it proposes, what it was looked for in, and the
    /// `refreshed` that was last compared at.
    place_to_try: Option<String>,
    told: Option<Told>,
    place_read: Option<f64>,
    /// The names ranked for it so far.
    #[cfg(test)]
    names_ranked: std::cell::Cell<usize>,
    tried: Option<Tried>,
    field: Option<Id>,
    commands: Vec<Entry>,
    /// What the inventory holds (`entries::Saved`), numbered after them.
    saved: Arc<[Entry]>,
    /// What answers the query itself, before anything it finds, numbered
    /// after them: the result of what reads as math, a timer.
    answers: Vec<Entry>,
    refreshed: f64,
    /// One of the lists changed since the rows were made of them.
    moved: bool,
    /// Another number after each change of the entries.
    revision: u64,
    /// The tab open; `None`: all kinds.
    tab: Option<Kind>,
    /// How many of each kind fit, and the rows of settings among them.
    counts: Counts,
    fitting: Vec<Hit>,
    /// The headings of the kinds, each before a row.
    heads: Vec<(usize, Kind)>,
    /// The inventory is still searched for what is typed: the rows are those
    /// of before, and Enter waits.
    waiting: bool,
    enter_waits: Option<How>,
    /// Which search of the inventory the rows are made of.
    searched: Option<names::Asked>,
    /// The inventory is hidden (RLVa `@showinv`).
    hidden: bool,
    index: Option<Arc<[PaletteRow]>>,
    hits: Vec<Hit>,
    /// What each of them is, so that a list that changes under the same
    /// query never lets Enter take another one than the one lit.
    rows: Vec<RowKey>,
    ranked: bool,
    /// Tabs of Preferences were run through for the list on this frame.
    ran: bool,
    /// The rows written since the opening.
    written: HashSet<RowKey>,
    /// The lit row; one that went from the list lights nothing until the
    /// arrows, the pointer or a new query light another.
    selected: Option<RowKey>,
    /// Its place when it was last in the list.
    place: usize,
    /// The selected row is brought into view.
    scroll: bool,
    /// The rows of settings each tab of Preferences shows, and the tabs
    /// still to run through (one a frame) to know.
    met: HashMap<(Page, usize), HashSet<Id>>,
    unread: Vec<(Page, usize)>,
    /// The controllers connected when their page was last put in `unread`.
    controllers: Vec<String>,
    known: HashMap<Id, Known>,
    /// Enter on a row whose control is not drawn yet.
    pressed: Option<RowKey>,
    /// The row that asks for a second Enter (`SettingRow::asks`, `Entry::asks`,
    /// `Acts::again`), and since when: the lit one, until something else is done.
    asked: Option<(RowKey, f64)>,
    /// What goes when the question of an item is answered (`Acts::goes`).
    asked_of: Option<Uuid>,
    /// A button that opens something was pressed on this frame.
    leaves: bool,
    /// The part of a control to click on the next frame; after the click,
    /// the keyboard goes to it unless it changed the setting at once.
    click: Option<Id>,
    /// The parts of the controls in view the keyboard can reach.
    parts: Vec<Id>,
    /// The keyboard is in one of them or in a list it opened: Escape comes
    /// back to the field first.
    inside: bool,
    /// The settings changed since the palette opened, counted once each.
    counted: HashSet<String>,
    /// A setting changed: true once.
    pub changed: bool,
    /// The height of a row on this frame (`row_height`).
    pub row_h: f32,
    /// A setting the grid keeps for the account was in view since the
    /// palette opened.
    pub account: bool,
}

impl List {
    #[cfg(test)]
    pub(super) fn inside(&self) -> bool {
        self.inside
    }

    /// The name of the row the keyboard is on.
    #[cfg(test)]
    pub(super) fn lit_name(&self) -> Option<String> {
        let at = self.selected.as_ref().and_then(|row| self.position(row))?;
        self.names().into_iter().nth(at)
    }

    /// Light the row of the setting `key`: false when it is not listed.
    #[cfg(test)]
    pub(super) fn light(&mut self, key: &str) -> bool {
        let index = self.index.clone().unwrap_or_default();
        let is = |hit: &Hit| matches!(hit, Hit::Setting(i) if index[*i].row.key == key);
        self.selected = self.hits.iter().position(is).and_then(|n| self.rows.get(n).cloned());
        self.scroll = true;
        self.selected.is_some()
    }

    /// The control of the setting `id` has no part that takes the keyboard
    /// now.
    #[cfg(test)]
    pub(super) fn nothing_to_press(&self, id: Id) -> bool {
        self.known.get(&id).is_none_or(|known| known.idle)
    }

    /// Whether the setting `key` is the first row.
    #[cfg(test)]
    pub(super) fn is_first(&self, key: &str) -> bool {
        let index = self.index.as_deref().unwrap_or_default();
        matches!(self.hits.first(), Some(Hit::Setting(i)) if index[*i].row.key == key)
    }

    #[cfg(test)]
    pub(super) fn set_query(&mut self, query: &str) {
        query.clone_into(&mut self.query);
        self.ranked = false;
        self.selected = None;
    }

    /// The settings listed, by their key.
    #[cfg(test)]
    pub(super) fn rows_listed(&self) -> HashSet<String> {
        let index = self.index.as_deref().unwrap_or_default();
        let settings = self.hits.iter().filter_map(|hit| match hit {
            Hit::Setting(i) => index.get(*i),
            _ => None,
        });
        settings.map(|setting| setting.row.key.clone()).collect()
    }

    #[cfg(test)]
    pub(super) fn is_waiting(&self) -> bool {
        // (nothing is listed under the empty field, nor behind the help)
        let listing = self.tab.is_some() || !Query::new(&self.query).is_empty();
        self.help.is_none() && (self.waiting || listing && !self.ranked)
    }

    #[cfg(test)]
    pub(super) fn tab(&self) -> Option<Kind> {
        self.tab
    }

    #[cfg(test)]
    pub(super) fn counts(&self) -> Counts {
        self.counts
    }

    #[cfg(test)]
    pub(super) fn heads(&self) -> &[(usize, Kind)] {
        &self.heads
    }

    #[cfg(test)]
    pub(super) fn query(&self) -> &str {
        &self.query
    }

    /// The entries listed besides the settings, by path and name.
    #[cfg(test)]
    pub(super) fn listed(&self) -> Vec<(Vec<String>, String)> {
        let entries = self.hits.iter().filter_map(|hit| match hit {
            Hit::Entry(i) => self.entry(*i),
            _ => None,
        });
        entries
            .map(|e| (e.place.split(" › ").map(str::to_owned).collect(), e.name.clone()))
            .collect()
    }

    /// The names of the rows, in their order.
    #[cfg(test)]
    pub(super) fn names(&self) -> Vec<String> {
        self.hits
            .iter()
            .zip(&self.rows)
            .map(|(hit, row)| self.name(hit, row).to_owned())
            .collect()
    }

    /// The keys of the rows with how well each fits, in their order, without
    /// the ones that come last whatever they are called.
    #[cfg(test)]
    pub(super) fn fits(&self) -> Vec<(String, super::rank::Tier)> {
        let query = Query::new(&self.query);
        let row = |hit: &Hit| match hit {
            Hit::Entry(i) => self
                .entry(*i)
                .filter(|e| !e.hides() && !e.leaves())
                .map(|e| (e.key.clone(), query.fit(&e.text))),
            Hit::Setting(i) => self
                .index
                .as_ref()
                .map(|index| (index[*i].row.key.clone(), query.fit(&index[*i].text))),
            Hit::Item(_) | Hit::Tab(_) => None,
        };
        let rows = self.hits.iter().filter_map(row);
        rows.filter_map(|(key, fit)| Some((key, fit?.tier))).collect()
    }

    /// The keys of the rows.
    #[cfg(test)]
    pub(super) fn listed_keys(&self) -> HashSet<String> {
        self.rows.iter().map(|row| row.key.clone()).collect()
    }

    /// The menus' entries and the pages, by key, name and text.
    #[cfg(test)]
    pub(super) fn texts(&self) -> Vec<(String, String, Text)> {
        self.commands
            .iter()
            .map(|e| (e.key.clone(), e.name.clone(), e.text.clone()))
            .collect()
    }

    /// What names the first row in every language.
    #[cfg(test)]
    pub(super) fn first_key(&self) -> &str {
        self.rows.first().map_or("", |row| &row.key)
    }

    /// The names of the rows as they are searched, and whether each is one of
    /// a long series; without the ones that come last whatever they are
    /// called.
    #[cfg(test)]
    pub(super) fn series(&self) -> Vec<(String, bool)> {
        let row = |hit: &Hit| match hit {
            Hit::Entry(i) => self
                .entry(*i)
                .filter(|e| !e.hides() && !e.leaves())
                .map(|e| (entries::called(&e.name).to_owned(), false)),
            Hit::Setting(i) => self.index.as_ref().map(|index| (index[*i].row.label.clone(), index[*i].row.series)),
            Hit::Item(_) | Hit::Tab(_) => None,
        };
        self.hits.iter().filter_map(row).collect()
    }

    /// The settings listed that only their help or their choices found.
    #[cfg(test)]
    pub(super) fn described(&self) -> Vec<String> {
        let query = Query::new(&self.query);
        let index = self.index.as_deref().unwrap_or_default();
        let rows = self.hits.iter().filter_map(|hit| match hit {
            Hit::Setting(i) => index.get(*i),
            _ => None,
        });
        let more = |fit: Fit| fit.tier == super::rank::Tier::More;
        rows.filter(|r| query.fit(&r.text).is_some_and(more))
            .map(|r| r.row.label.clone())
            .collect()
    }

    /// The rows whose control was drawn since the opening.
    #[cfg(test)]
    pub(super) fn drawn_controls(&self) -> usize {
        self.known.values().filter(|known| known.size != Vec2::ZERO).count()
    }

    fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.commands.iter().chain(self.saved.iter())
    }

    fn entry(&self, i: usize) -> Option<&Entry> {
        let i = match i.checked_sub(self.commands.len()) {
            None => return self.commands.get(i),
            Some(i) => i,
        };
        self.saved.get(i).or_else(|| self.answers.get(i.checked_sub(self.saved.len())?))
    }

    /// What answers the query, over all kinds only: a tab lists its own.
    fn own_answers(&self, timers: &Timers) -> Vec<Entry> {
        if self.tab.is_some() {
            return Vec::new();
        }
        answers(&self.query, timers)
    }

    /// Whether the entry `i` is one of the answers.
    fn is_answer(&self, i: usize) -> bool {
        i >= self.commands.len() + self.saved.len()
    }

    /// The tabs a restriction leaves.
    fn offered(world: &World) -> Vec<Kind> {
        let hidden = world.rlva.has("showinv");
        let kinds = Kind::ALL.into_iter();
        kinds.filter(|kind| !hidden || *kind != Kind::Inventory).collect()
    }

    /// The tabs shown besides All: those that found something and the open
    /// one; every one while nothing is searched.
    fn shown_tabs(&self, world: &World, searches: bool) -> Vec<Kind> {
        let shown = |kind: &Kind| !searches || self.counts[kind.index()] > 0 || self.tab == Some(*kind);
        Self::offered(world).into_iter().filter(shown).collect()
    }

    /// The tabs to list while the word of one is typed.
    fn led(&self, world: Option<&World>) -> Option<Vec<Kind>> {
        match kinds::lead(&self.query, &Self::offered(world?))? {
            Lead::Lists(kinds) => Some(kinds),
            Lead::Opens(..) => None,
        }
    }

    /// Opens `tab`, `None` being All; the word of one is not searched there.
    fn open_tab(&mut self, ctx: &egui::Context, tab: Option<Kind>) {
        if kinds::lead(&self.query, &[]).is_some() {
            self.query.clear();
        }
        self.tab = tab;
        self.start_over();
        // (no wait with the rows of the last tab)
        self.moved = true;
        ctx.request_repaint();
    }

    /// Another query or another tab: nothing of the last list is lit.
    fn start_over(&mut self) {
        self.ranked = false;
        self.selected = None;
        self.pressed = None;
        self.asked = None;
        self.enter_waits = None;
        self.scroll = true;
    }

    /// A list or a colour picker of one of the rows is open.
    fn child_open(&self, ctx: &egui::Context) -> bool {
        egui::Popup::is_any_open(ctx) || self.parts.iter().any(|part| widgets::color_picker_open(ctx, *part))
    }

    /// The choices of one of the rows are open.
    fn choices_open(&self, ctx: &egui::Context) -> bool {
        self.parts.iter().any(|part| egui::Popup::is_id_open(ctx, part.with("popup")))
    }

    /// Where the open choices of one of the rows are.
    #[cfg(test)]
    pub(super) fn open_choices(&self, ctx: &egui::Context) -> Option<Rect> {
        let mut lists = self.parts.iter().map(|part| part.with("popup"));
        let open = lists.find(|list| egui::Popup::is_id_open(ctx, *list))?;
        ctx.memory(|m| m.area_rect(open))
    }

    /// An Escape that came to the interface (a demo's; the app keeps a real
    /// one, `CommandSearch::escape`): before the palette is drawn, which
    /// closes on it.
    pub(super) fn take_escape(&mut self, ctx: &egui::Context) {
        if (self.help.is_some() || self.asked.is_some() || self.inside)
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.step_back(ctx);
        }
    }

    /// Escape while the help is shown: back to what was there before. While a
    /// row asks: the question ends. Else, while the keyboard is in a control:
    /// back to the field. The palette stays. False when there is none of them.
    pub(super) fn step_back(&mut self, ctx: &egui::Context) -> bool {
        if self.help.is_some() {
            self.leave_help();
            return true;
        }
        if self.asked.take().is_some() {
            return true;
        }
        let inside = self.inside;
        if inside {
            self.close_controls(ctx);
            if let Some(field) = self.field {
                ctx.memory_mut(|m| m.request_focus(field));
            }
        }
        inside
    }

    /// The viewer's window lost the focus: an Enter after it came back must
    /// not answer a question asked before, nor press a button, and the keys
    /// are the field's then (`keep_focus`). A field that has the keyboard
    /// keeps it, with its caret.
    pub(super) fn window_left(&mut self, ctx: &egui::Context) {
        self.asked = None;
        self.pressed = None;
        self.enter_waits = None;
        if self.inside {
            self.close_controls(ctx);
        }
        ctx.memory_mut(|m| {
            if let Some(focused) = m.focused().filter(|id| Some(*id) != self.field) {
                m.surrender_focus(focused);
            }
        });
    }

    /// Closes what a control of a row opened: its choices, a colour.
    fn close_controls(&mut self, ctx: &egui::Context) {
        egui::Popup::close_all(ctx);
        for part in &self.parts {
            widgets::close_color_picker(ctx, *part);
        }
        self.inside = false;
    }

    /// `browse` draws the menus shown while nothing is typed, under what is
    /// used often, when `menus`, the toggle in the field, is on; without
    /// them the palette is its field alone.
    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        f: &mut Frame<'_, '_>,
        room: f32,
        menus: &mut bool,
        browse: impl FnOnce(&mut egui::Ui, &mut Frame<'_, '_>),
    ) {
        let started = std::time::Instant::now();
        // a list opened by a control of a row (its choices, a colour): a
        // click in it is not one outside the palette
        let child = self.child_open(ui.ctx());
        if child {
            menu::keep_parent_open_this_pass(ui);
        }
        // Enter in a list of choices takes one and closes it, as a click does
        // (egui closes it for the pointer only)
        let choosing = self.choices_open(ui.ctx());
        let pressed = ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space));
        let taken = choosing && pressed;
        let clicked = self.click.take();
        if let Some(part) = clicked {
            click(ui.ctx(), part);
        }
        let world = f.world;
        // (a small menu takes the keys while it is open, and the help knows no
        // tabs)
        let tabs = world.is_some() && self.help.is_none();
        let mut keys = if child { Keys::default() } else { self.keys(ui, tabs) };
        if let Some(world) = world {
            if self.tab.is_some_and(|tab| keys.back || !Self::offered(world).contains(&tab)) {
                self.open_tab(ui.ctx(), None);
            }
            if let Some(back) = keys.tab {
                let searches = !Query::new(&self.query).is_empty() && self.led(Some(world)).is_none();
                let shown = self.shown_tabs(world, searches);
                self.open_tab(ui.ctx(), kinds::next(self.tab, &shown, back));
            }
        }
        if keys.other {
            self.asked = None;
            self.enter_waits = None;
        }
        self.field(ui, f.p, world, menus);
        // what is only read is drawn out of sight, in a place of its own
        // that is there on every frame: the ids after it stay the same
        let mut aside = ui.new_child(egui::UiBuilder::new().id_salt("command_search_aside").invisible());
        self.refresh(&mut aside, f, keys.enter);
        if self.help.is_some() {
            self.show_help(ui, f, keys, room);
            self.keep_focus(ui, child);
            return;
        }
        let tried = self.just_tried(ui, &mut keys);
        let top = ui.cursor().top();
        let typed = !Query::new(&self.query).is_empty();
        let listing = typed || self.tab.is_some();
        let led = self.led(world);
        if let Some(world) = world.filter(|world| !world.rlva.has("showinv")) {
            f.names.follow(ui.ctx(), &world.inventory, ui.input(|i| i.time));
        }
        self.look(ui.ctx(), f, listing && led.is_none());
        if !listing && !*menus {
            self.leave_empty();
            self.keep_focus(ui, child);
            return;
        }
        self.count_down(ui, f.timers);
        // (the inventory is waited for, so that the list does not move under
        // the keyboard)
        if !self.ranked && (!self.waiting || self.moved) {
            self.rank(&mut aside, f, listing, led.as_deref());
            self.rows = self.row_keys(world);
        }
        if timer::lists(&self.query) && !self.answers.is_empty() {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(REFRESH));
        }
        let into_menus = self.choose(keys, typed, listing);
        // (Enter held down does not answer the question it brought)
        let held = !keys.fresh && self.selected.as_ref().is_some_and(|row| self.question(row, keys.go).is_some());
        let enter = (keys.enter && !held).then_some(if keys.go { How::Go } else { How::Enter { fresh: keys.fresh } });
        let mut act = match (enter.or_else(|| self.enter_waits.take()), self.waiting) {
            (Some(how), true) => {
                self.enter_waits = Some(how);
                None
            }
            (how, _) => how.map(|how| (self.selected.clone(), how)),
        };
        if let Some(world) = world.filter(|_| listing) {
            self.tabs(ui, f.p, world, typed && led.is_none());
        }
        ui.add_space(4.0);
        self.row_h = row_height(ui);
        // (the tabs take theirs from it)
        let room = (room - (ui.cursor().top() - top)).max(3.0 * self.row_h).min(MOST_ROWS * self.row_h);
        crate::ui::scroll_area::ScrollArea::vertical()
            .max_height(room)
            .min_scrolled_height(room)
            .show(ui, |ui| {
                if !listing && !self.hits.is_empty() {
                    menu::heading(ui, f.p, tr!("command-search-often-used"));
                }
                if let Some(chosen) = self.rows(ui, f, clicked, child, started) {
                    // (a click takes the place of an Enter that waits)
                    self.enter_waits = None;
                    act = Some(chosen);
                }
                if !listing {
                    if !self.hits.is_empty() {
                        menu::separator(ui, f.p);
                    }
                    let before = widgets_drawn(ui);
                    browse(ui, f);
                    if into_menus && let Some(first) = parts_after(ui, before).first() {
                        ui.memory_mut(|m| m.request_focus(first.0));
                    }
                } else if self.hits.is_empty() && !self.waiting {
                    menu::info(ui, f.p, "search-filled", &self.nothing());
                }
            });
        if let Some(high) = tried {
            cover(ui, top, high);
        }
        if taken {
            egui::Popup::close_all(ui.ctx());
        }
        if self.asked.as_ref().is_some_and(|(row, _)| self.selected.as_ref() != Some(row)) {
            self.asked = None;
        }
        if let Some((Some(row), how)) = act {
            self.act(ui, f, &row, how);
        }
        self.keep_focus(ui, child);
    }

    /// The help in place of the rows, which stay as they are behind it. The
    /// word chosen in it goes into the field.
    fn show_help(&mut self, ui: &mut egui::Ui, f: &Frame<'_, '_>, keys: Keys, room: f32) {
        if self.place_read != Some(self.refreshed) {
            self.place_read = Some(self.refreshed);
            let told = Some(self.told(f));
            if self.told != told {
                self.place_to_try = self.find_place_to_try(f);
                self.told = told;
            }
        }
        let now = help::Now {
            place: self.place_to_try.as_deref(),
            timers: !answers("t", f.timers).is_empty(),
            tabs: f.world.is_some_and(|world| Self::offered(world).contains(&Kind::Inventory)),
        };
        let Some(help) = self.help.as_mut() else { return };
        let top = ui.cursor().top();
        ui.add_space(4.0);
        let room = room.min(MOST_ROWS * row_height(ui));
        // (Enter held down since it chose a row chooses nothing here)
        let chosen = crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt("command_search_help")
            .max_height(room)
            .min_scrolled_height(room)
            .show(ui, |ui| help.show(ui, f.p, &now, (keys.step, keys.enter && keys.fresh)))
            .inner;
        let Some((word, clicked)) = chosen else { return };
        self.tried = Some(Tried {
            since: ui.input(|i| i.time),
            high: clicked.then(|| ui.min_rect().bottom() - top),
        });
        self.query = word;
        self.help = None;
        // (what it brings may be of any kind, or an answer)
        self.moved |= self.tab.take().is_some();
        self.start_over();
        if let Some(field) = self.field {
            ui.memory_mut(|m| m.request_focus(field));
        }
        self.caret_to_end(ui.ctx());
        ui.ctx().request_repaint();
    }

    fn told(&self, f: &Frame<'_, '_>) -> Told {
        let used = if f.remembers() {
            f.usage.most_used(usage::now())
        } else {
            Vec::new()
        };
        let item = |key: &str| {
            kept_item(f.world?, key)?;
            let id = names::of_key(key)?;
            Some((id, f.world?.inventory.items.get(&id)?.name.clone()))
        };
        Told {
            entries: self.revision,
            index: self.index.as_ref().map(Arc::as_ptr),
            usage: f.remembers().then(|| f.usage.changes()),
            items: used.into_iter().filter_map(item).collect(),
        }
    }

    #[cfg(test)]
    pub(super) fn take_names_ranked(&self) -> usize {
        self.names_ranked.take()
    }

    /// The name of a saved place that brings its own row first: a command of
    /// the same name, or a setting or an item used often, comes before it
    /// (`found`), and the word of a tab in front opens that. Places may share
    /// a name: each is ranked once.
    fn find_place_to_try(&self, f: &Frame<'_, '_>) -> Option<String> {
        let index = self.index.as_deref().unwrap_or_default();
        let scores = if f.remembers() {
            f.usage.scores(usage::now())
        } else {
            HashMap::new()
        };
        let used = |key: &str| scores.get(key).copied().unwrap_or_default();
        let first = |name: &str| {
            #[cfg(test)]
            self.names_ranked.set(self.names_ranked.get() + 1);
            let query = Query::new(name);
            let one_word = query.is_one_word();
            let entries = self.entries().enumerate();
            let entries = entries.filter_map(|(i, e)| Some((Order::entry(e, query.fit(&e.text)?, used(&e.key), one_word), Hit::Entry(i))));
            let rows = index.iter().enumerate().filter_map(|(i, r)| {
                let order = Order::setting(&r.row, r.text.len(), query.fit(&r.text)?, used(&r.row.key), one_word);
                Some((order, Hit::Setting(i)))
            });
            // (one never used comes after a place of its name)
            let items = scores.iter().filter_map(|(key, used)| {
                let hit = kept_item(f.world?, key)?;
                let text = Text::new(&f.world?.inventory.items.get(&names::of_key(key)?)?.name, "", "");
                Some((Order::item(text.len(), query.fit(&text)?, *used, one_word), hit))
            });
            entries.chain(rows).chain(items).min_by(|a, b| a.0.cmp(&b.0)).map(|(_, hit)| hit)
        };
        let named = |name: &str| {
            let leads = help::asked_by(name) || kinds::lead(name, &[]).is_some();
            !Query::new(name).is_empty() && !leads && answers(name, &Timers::default()).is_empty()
        };
        let mut places = self.entries().enumerate().filter(|(_, e)| e.enabled && e.key.starts_with("place:"));
        let mut ranked: HashMap<&str, Option<Hit>> = HashMap::new();
        let place = places.find(|(i, e)| {
            let mut first = || *ranked.entry(&e.name).or_insert_with(|| first(&e.name));
            named(&e.name) && first() == Some(Hit::Entry(*i))
        });
        place.map(|(_, e)| e.name.clone())
    }

    /// The next letter goes on after what stands in the field.
    fn caret_to_end(&self, ctx: &egui::Context) {
        let Some(field) = self.field else { return };
        let mut state = egui::TextEdit::load_state(ctx, field).unwrap_or_default();
        let end = egui::text::CCursor::new(self.query.chars().count());
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
        state.store(ctx, field);
    }

    /// The field as it was before the help: empty when `?` asked for it.
    fn leave_help(&mut self) {
        self.help = None;
        if help::asked_by(&self.query) {
            self.query.clear();
            self.start_over();
        }
    }

    /// The press that chose a word of the help is over with it: an Enter held
    /// down or pressed twice does nothing to the row it brought, nor does the
    /// second click of a double one. How high the help was, while a click
    /// waits (`cover`).
    fn just_tried(&mut self, ui: &egui::Ui, keys: &mut Keys) -> Option<f32> {
        let tried = self.tried?;
        let (now, down) = ui.input(|i| (i.time, i.key_down(egui::Key::Enter)));
        let left = tried.since + ANSWER_AFTER - now;
        if left <= 0.0 && (keys.fresh || !down) {
            self.tried = None;
            return None;
        }
        keys.enter = false;
        keys.go = false;
        if left <= 0.0 {
            return None;
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(left));
        if tried.high.is_some() {
            // (each click takes the keyboard from the field, which selects its
            // text as it gets it back)
            self.caret_to_end(ui.ctx());
        }
        tried.high
    }

    /// The time left of the timers listed, as it passes: on the frames that
    /// read the menus again (`refresh`), a few a second.
    fn count_down(&mut self, ui: &egui::Ui, timers: &Timers) {
        if self.refreshed != ui.input(|i| i.time) || !timer::lists(&self.query) {
            return;
        }
        let now = self.own_answers(timers);
        if now.iter().map(|e| &e.key).eq(self.answers.iter().map(|e| &e.key)) {
            self.answers = now;
        } else {
            self.ranked = false;
        }
    }

    /// No row stands under the field: none is lit, and Enter and the arrows
    /// have nothing to go to.
    fn leave_empty(&mut self) {
        self.hits.clear();
        self.rows.clear();
        self.parts.clear();
        self.heads.clear();
        self.start_over();
    }

    /// What the row asks before its button is pressed or its command runs;
    /// `go`: before Ctrl+Enter, which only shows a setting on its page.
    fn question(&self, row: &RowKey, go: bool) -> Option<&str> {
        match *self.position(row).and_then(|n| self.hits.get(n))? {
            Hit::Setting(i) if !go => self.index.as_ref()?.get(i)?.row.asks.as_deref(),
            Hit::Setting(_) => None,
            Hit::Entry(i) => self.entry(i)?.asks(),
            Hit::Item(_) | Hit::Tab(_) => None,
        }
    }

    /// Shows its question; one that stands there already stays as it is.
    fn ask(&mut self, ui: &egui::Ui, row: &RowKey) {
        if self.asked.as_ref().is_none_or(|(asked, _)| asked != row) {
            self.asked = Some((row.clone(), ui.input(|i| i.time)));
        }
        ui.ctx().request_repaint();
    }

    /// Its question was asked long enough ago for a press to answer it.
    fn answers(&self, row: &RowKey, now: f64) -> bool {
        self.asked
            .as_ref()
            .is_some_and(|(asked, since)| asked == row && now - since >= ANSWER_AFTER)
    }

    /// The keys of the list, taken before the field sees them and only
    /// while it has the keyboard: a one-line field has no use for them.
    fn keys(&self, ui: &egui::Ui, tabs: bool) -> Keys {
        use egui::{Key, Modifiers};
        if !self.field.is_some_and(|field| ui.memory(|m| m.has_focus(field))) {
            return Keys::default();
        }
        let empty = tabs && self.query.is_empty();
        let tabs = tabs && (self.tab.is_some() || !Query::new(&self.query).is_empty());
        ui.input_mut(|i| {
            let fresh = pressed_anew(i);
            let other = i
                .events
                .iter()
                .any(|event| matches!(event, egui::Event::Key { key, pressed: true, .. } if *key != Key::Enter));
            // (with Shift first: a key alone also answers with it)
            let tab = if tabs && i.consume_key(Modifiers::SHIFT, Key::Tab) {
                Some(true)
            } else {
                (tabs && i.consume_key(Modifiers::NONE, Key::Tab)).then_some(false)
            };
            let back = empty && self.tab.is_some() && i.consume_key(Modifiers::NONE, Key::Backspace);
            let mut step = 0;
            for (key, by) in [(Key::ArrowDown, 1), (Key::ArrowUp, -1), (Key::PageDown, 8), (Key::PageUp, -8)] {
                step += by * i.count_and_consume_key(Modifiers::NONE, key) as isize;
            }
            let go = i.consume_key(Modifiers::COMMAND, Key::Enter);
            Keys {
                step,
                enter: go || i.consume_key(Modifiers::NONE, Key::Enter),
                fresh,
                go,
                tab,
                back,
                other,
            }
        })
    }

    fn field(&mut self, ui: &mut egui::Ui, p: &Palette, world: Option<&World>, menus: &mut bool) {
        let before = self.query.clone();
        let (menus_before, mut help) = (*menus, self.help.is_some());
        let width = ui.available_width();
        let field = ui
            .horizontal(|ui| {
                let toggle = ("menu-2-filled", tr!("command-search-menus"), &mut *menus);
                let help = (tr!("command-search-help"), &mut help);
                widgets::clearable_search_box_with_toggle(ui, p, &mut self.query, tr!("command-search-title"), width, toggle, help)
            })
            .inner;
        if self.field.is_none() {
            field.request_focus();
        }
        self.field = Some(field.id);
        if self.query != before {
            // `:inv hat`: the word opens its tab, and is no part of what is
            // searched there
            if let Some(world) = world
                && let Some(Lead::Opens(kind, rest)) = kinds::lead(&self.query, &Self::offered(world))
            {
                self.query = rest;
                self.tab = Some(kind);
            }
            self.start_over();
            self.tried = None;
            self.help = help::asked_by(&self.query).then(Help::default);
        } else if help != self.help.is_some() {
            if help {
                self.close_controls(ui.ctx());
                self.parts.clear();
                self.pressed = None;
                self.asked = None;
                self.enter_waits = None;
                self.help = Some(Help::default());
            } else {
                self.leave_help();
            }
        } else if *menus != menus_before && self.help.is_some() {
            self.leave_help();
        }
        if world.is_some() && (self.help.is_some() || self.tab.is_some() || !self.query.trim().is_empty()) {
            // the Tab key goes to the next tab, not to a control of the rows,
            // and nowhere from the help: the field keeps the keyboard
            let filter = egui::EventFilter {
                tab: true,
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: false,
            };
            ui.memory_mut(|m| m.set_focus_lock_filter(field.id, filter));
        }
    }

    /// Has the inventory searched for what is typed, on its thread.
    fn look(&mut self, ctx: &egui::Context, f: &mut Frame<'_, '_>, searches: bool) {
        self.waiting = false;
        let mut searched = None;
        let hidden = f.world.is_some_and(|world| world.rlva.has("showinv"));
        if hidden != self.hidden {
            self.hidden = hidden;
            self.ranked = false;
            self.moved = true;
        }
        if searches && f.world.is_some() && !hidden {
            let query = Query::new(&self.query);
            let usage = f.remembers().then_some(&*f.usage);
            let used = || -> HashMap<Uuid, f64> {
                let scores = usage.map(|usage| usage.scores(usage::now())).unwrap_or_default();
                let items = scores.into_iter().filter_map(|(key, score)| Some((names::of_key(&key)?, score)));
                items.collect()
            };
            let found = f.names.ask(ctx, &query, usage.map(|usage| usage.changes()), &used, MOST);
            // (the first reading may take a while: the commands do not wait
            // for it, the tab with nothing else does)
            self.waiting = !found && !(f.names.is_unread() && self.tab != Some(Kind::Inventory));
            searched = f.names.version().filter(|asked| asked.query == query.whole()).cloned();
        }
        if searched != self.searched {
            self.searched = searched;
            self.ranked = false;
        }
    }

    /// What is said when the open tab, or all of them, found nothing.
    fn nothing(&self) -> String {
        let elsewhere: usize = self.counts.iter().sum();
        match self.tab {
            Some(tab) if elsewhere > 0 => {
                tr!("command-search-nothing-in-tab", tab = tab.name(), count = elsewhere)
            }
            _ => tr!("ui-bars-menu-no-match", query = self.query.trim().to_string()),
        }
    }

    /// A setting Preferences' own search would not show now, as far as its
    /// tab is known.
    fn is_absent(&self, index: &[PaletteRow], hit: Hit) -> bool {
        let Hit::Setting(i) = hit else { return false };
        index.get(i).is_none_or(|r| {
            let rows = self.met.get(&(r.row.page, r.row.tab));
            rows.is_some_and(|rows| !rows.contains(&r.row.id))
        })
    }

    /// One line of tabs, each with how many it found.
    fn tabs(&mut self, ui: &mut egui::Ui, p: &Palette, world: &World, searches: bool) {
        // (its tab of Preferences may be known since the list was made)
        let index = self.index.as_deref().unwrap_or_default();
        self.counts[Kind::Settings.index()] = self.fitting.iter().filter(|hit| !self.is_absent(index, **hit)).count();
        let shown = self.shown_tabs(world, searches);
        let mut chosen = None;
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            for tab in std::iter::once(None).chain(shown.into_iter().map(Some)) {
                let name = tab.map_or(tr!("common-all"), Kind::name);
                let label = match tab {
                    Some(kind) if searches => format!("{name} {}", self.counts[kind.index()]),
                    _ => name.to_owned(),
                };
                if widgets::filter_pill(ui, p, "", &label, self.tab == tab).clicked() {
                    chosen = Some(tab);
                }
            }
        });
        if let Some(tab) = chosen {
            self.open_tab(ui.ctx(), tab);
        }
    }

    fn entries_changed(&mut self) {
        self.ranked = false;
        self.moved = true;
        self.revision += 1;
    }

    /// The entries as they are now, at the opening, a few times a second and
    /// before Enter runs one (`acts`): it may have gone since.
    fn refresh(&mut self, ui: &mut egui::Ui, f: &mut Frame<'_, '_>, acts: bool) {
        let now = ui.input(|i| i.time);
        let opening = self.commands.is_empty();
        if acts || opening || now - self.refreshed >= REFRESH || now < self.refreshed {
            self.refreshed = now;
            let commands = entries::commands(ui, f.p, f.panels, f.status);
            if commands != self.commands {
                self.commands = commands;
                self.entries_changed();
            }
            if f.saved.refresh(ui.ctx(), f.status, &f.sources) {
                self.entries_changed();
            }
            self.saved = f.saved.entries.clone();
        } else if f.saved.stirs(&f.sources) && f.saved.refresh(ui.ctx(), f.status, &f.sources) {
            self.saved = f.saved.entries.clone();
            self.entries_changed();
        }
        let Some(pr) = f.preferences.as_mut() else { return };
        let index = options::palette_index();
        if index.as_ref().map(Arc::as_ptr) != self.index.as_ref().map(Arc::as_ptr) {
            self.index = index;
            self.known.clear();
            self.met.clear();
            self.unread = all_tabs();
            self.ranked = false;
        }
        // a controller came or went: its page has other rows
        let controllers = &pr.state.game_control.devices;
        if !controllers.iter().map(|c| &c.id).eq(&self.controllers) {
            self.controllers = controllers.iter().map(|c| c.id.clone()).collect();
            self.unread.retain(|(page, _)| *page != Page::GameControls);
            self.unread.extend(tabs_of(Page::GameControls));
            ui.ctx().request_repaint();
        }
        // which rows a tab shows: one tab a frame, ahead of what is typed; not
        // on the first, which has the menus to write
        if opening {
            ui.ctx().request_repaint();
        } else if let Some(tab) = self.unread.pop() {
            let before = self.met.get(&tab).cloned();
            options::palette_rows(ui, f.p, pr.settings, pr.state, &[tab], &mut [], &mut self.met);
            self.ranked &= before.as_ref() == self.met.get(&tab) || before.is_none();
        }
    }

    /// The rows: before anything is typed, the entries used most. Then what
    /// fits, by its kind: with all kinds shown, the best one on top and a few
    /// of each under its heading. `led`: the tabs whose words are asked for.
    /// Right after the opening the list may stop short, at a tab of
    /// Preferences not run through yet: its end comes on the next frames.
    fn rank(&mut self, ui: &mut egui::Ui, f: &mut Frame<'_, '_>, listing: bool, led: Option<&[Kind]>) {
        self.ranked = !self.waiting;
        self.moved = false;
        self.ran = false;
        self.hits.clear();
        self.heads.clear();
        self.fitting.clear();
        self.answers.clear();
        self.counts = Counts::default();
        if let Some(kinds) = led {
            self.hits = kinds.iter().copied().map(Hit::Tab).collect();
            return;
        }
        let index = self.index.clone().unwrap_or_else(|| Arc::from([]));
        let now = usage::now();
        let remembers = f.remembers();
        if !listing {
            if remembers {
                let keys: Vec<String> = f.usage.most_used(now).into_iter().map(str::to_owned).collect();
                for key in keys {
                    let entry = self.entries().position(|e| e.key == key).map(Hit::Entry);
                    let hit = entry.or_else(|| index.iter().position(|r| r.row.key == key).map(Hit::Setting));
                    let hit = hit.or_else(|| kept_item(f.world?, &key));
                    if let Some(hit) = hit
                        && self.is_there(ui, f, &index, hit)
                    {
                        self.hits.push(hit);
                    }
                    if self.hits.len() == OFTEN {
                        break;
                    }
                }
            }
            return;
        }
        self.answers = self.own_answers(f.timers);
        let first = self.commands.len() + self.saved.len();
        self.hits.extend((first..first + self.answers.len()).map(Hit::Entry));
        let mut found = self.found(f, &index);
        self.fitting = found[Kind::Settings.index()].iter().map(|(_, hit)| *hit).collect();
        let mut to_run = TABS_A_FRAME;
        // (a word of a help may be any word: such settings wait in their tab
        // while something is called what is typed)
        if self.tab.is_none() && f.world.is_some() && found.iter().flatten().any(|(order, _)| order.is_named()) {
            let list = &mut found[Kind::Settings.index()];
            list.retain(|(order, hit)| !matches!(hit, Hit::Setting(_)) || !order.is_described());
        }
        let some: Vec<Kind> = Kind::ALL.into_iter().filter(|kind| !found[kind.index()].is_empty()).collect();
        if let Some(kind) = self.tab.or(if let [only] = some[..] { Some(only) } else { None }) {
            let rows = self.those_there(ui, f, &index, &found[kind.index()], MOST, &mut to_run);
            self.hits.extend(rows.into_iter().map(|(_, hit)| hit));
            return;
        }
        // (one more than shown: the best one may be among them)
        let mut lists = Vec::new();
        for kind in some {
            let rows = self.those_there(ui, f, &index, &found[kind.index()], kind.few() + 1, &mut to_run);
            lists.push((kind, rows));
        }
        let firsts = lists.iter().filter_map(|(_, rows)| rows.first());
        let best = firsts.min_by(|a, b| a.0.cmp(&b.0)).map(|(_, hit)| *hit);
        self.hits.extend(best);
        for (kind, rows) in lists {
            let rows = rows.into_iter().map(|(_, hit)| hit).filter(|hit| Some(*hit) != best);
            let before = self.hits.len();
            self.hits.extend(rows.take(kind.few()));
            if self.hits.len() > before {
                self.heads.push((before, kind));
            }
        }
    }

    /// What fits of each kind, the best first, and how many in all
    /// (`counts`); everything in its own order while nothing is typed.
    /// Without a world all of it is of one kind.
    fn found(&mut self, f: &Frame<'_, '_>, index: &[PaletteRow]) -> [Vec<(Order, Hit)>; Kind::ALL.len()] {
        let query = Query::new(&self.query);
        let (nothing_typed, one_word) = (query.is_empty(), query.is_one_word());
        let scores = if f.remembers() {
            f.usage.scores(usage::now())
        } else {
            HashMap::new()
        };
        let used = |key: &str| scores.get(key).copied().unwrap_or_default();
        let hidden = f.world.is_some_and(|world| world.rlva.has("showinv"));
        let kind_of = |e: &Entry| match e.kind() {
            _ if f.world.is_none() => Kind::Settings,
            // an environment is of the inventory, unless that is hidden
            Kind::Inventory if hidden => Kind::Settings,
            kind => kind,
        };
        // (the same place on the map is in the small menu of its row)
        let in_a_menu = |e: &Entry| f.world.is_some() && matches!(e.run, Run::Act(Action::ShowOnMap(_)));
        let mut found: [Vec<(Order, Hit)>; Kind::ALL.len()] = Default::default();
        for letters in [false, true] {
            let there = found.iter().flatten().filter(|(_, hit)| !self.is_absent(index, *hit));
            if letters && (nothing_typed || there.count() >= FEW) {
                break;
            }
            let fit = |text: &Text| match letters {
                _ if nothing_typed => Some(Fit::NONE),
                true => query.letters_fit(text),
                false => query.fit(text),
            };
            let before = found.each_ref().map(Vec::len);
            let mut add = |kind: Kind, order: Order, hit: Hit| {
                let list = &mut found[kind.index()];
                if !letters || !list[..before[kind.index()]].iter().any(|(_, other)| *other == hit) {
                    list.push((order, hit));
                }
            };
            for (i, e) in self.entries().enumerate() {
                let kind = kind_of(e);
                if in_a_menu(e) || letters && kind != Kind::Settings {
                    continue;
                }
                if let Some(fit) = fit(&e.text) {
                    add(kind, Order::entry(e, fit, used(&e.key), one_word), Hit::Entry(i));
                }
            }
            for (i, r) in index.iter().enumerate() {
                if let Some(fit) = fit(&r.text) {
                    let order = Order::setting(&r.row, r.text.len(), fit, used(&r.row.key), one_word);
                    add(Kind::Settings, order, Hit::Setting(i));
                }
            }
            if let Some(items) = f.names.found().filter(|_| !letters && self.searched.is_some()) {
                for item in &items.best {
                    add(Kind::Inventory, item.order(&query), Hit::Item(item.id));
                }
            }
            if !nothing_typed {
                for (list, before) in found.iter_mut().zip(before) {
                    // (a stable sort: the lists' own order last, commands first)
                    list[before..].sort_by(|a, b| a.0.cmp(&b.0));
                }
            }
        }
        self.counts = found.each_ref().map(Vec::len);
        if let Some(items) = f.names.found().filter(|_| self.searched.is_some()) {
            // (the thread keeps the best ones only)
            self.counts[Kind::Inventory.index()] += items.all - items.best.len();
        }
        found
    }

    /// The first `most` of `list` that are there now. It may stop short at a
    /// tab of Preferences not run through yet: the next frame goes on.
    fn those_there(
        &mut self,
        ui: &mut egui::Ui,
        f: &mut Frame<'_, '_>,
        index: &[PaletteRow],
        list: &[(Order, Hit)],
        most: usize,
        to_run: &mut usize,
    ) -> Vec<(Order, Hit)> {
        let mut out = Vec::new();
        // (what comes last keeps a place in a list that is full)
        let kept = list.iter().filter(|(order, _)| order.last).count().min(MOST / 2);
        let kept = if most == MOST { kept } else { 0 };
        for (order, hit) in list {
            if out.len() >= if order.last { most } else { most - kept } {
                continue;
            }
            if self.is_unread(index, *hit) {
                if *to_run == 0 {
                    self.ranked = false;
                    ui.ctx().request_repaint();
                    break;
                }
                *to_run -= 1;
                self.ran = true;
            }
            if self.is_there(ui, f, index, *hit) {
                out.push((*order, *hit));
            }
        }
        out
    }

    /// The row is on a tab not run through since the opening.
    fn is_unread(&self, index: &[PaletteRow], hit: Hit) -> bool {
        let Hit::Setting(i) = hit else { return false };
        index.get(i).is_some_and(|r| !self.met.contains_key(&(r.row.page, r.row.tab)))
    }

    /// Whether Preferences' own search would show this row of settings now:
    /// not one this computer or this grid has no use for. A tab not run
    /// through yet is, at once.
    fn is_there(&mut self, ui: &mut egui::Ui, f: &mut Frame<'_, '_>, index: &[PaletteRow], hit: Hit) -> bool {
        let Hit::Setting(i) = hit else { return true };
        let (Some(row), Some(pr)) = (index.get(i).map(|r| &r.row), f.preferences.as_mut()) else {
            return false;
        };
        let tab = (row.page, row.tab);
        if !self.met.contains_key(&tab) {
            options::palette_rows(ui, f.p, pr.settings, pr.state, &[tab], &mut [], &mut self.met);
            self.unread.retain(|other| *other != tab);
        }
        self.met.get(&tab).is_some_and(|rows| rows.contains(&row.id))
    }

    /// What each row is, in their order.
    fn row_keys(&self, world: Option<&World>) -> Vec<RowKey> {
        let mut repeats: HashMap<RowKey, usize> = HashMap::new();
        let index = self.index.as_deref().unwrap_or_default();
        let hits = self.hits.iter();
        hits.map(|hit| {
            let mut key = match hit {
                // (its name changes while it stays the same row)
                Hit::Entry(i) if self.is_answer(*i) => self.entry(*i).map(|e| RowKey::new(String::new(), "", &e.key)),
                Hit::Entry(i) => self.entry(*i).map(|e| RowKey::new(e.place.clone(), &e.name, &e.key)),
                Hit::Setting(i) => index
                    .get(*i)
                    .map(|r| RowKey::new(r.row.place.join(" › "), &r.row.label, &r.row.key)),
                Hit::Item(id) => {
                    let item = world.and_then(|w| w.inventory.items.get(id));
                    Some(RowKey::new(String::new(), item.map_or("", |it| &it.name), &names::key(*id)))
                }
                Hit::Tab(kind) => Some(RowKey::new(kind.typed(), kind.name(), "tab")),
            }
            .unwrap_or_default();
            let seen = repeats.entry(key.clone()).or_default();
            key.repeat = *seen;
            *seen += 1;
            key
        })
        .collect()
    }

    /// What the row is called now: its key leaves out the name of an answer.
    fn name<'a>(&'a self, hit: &Hit, row: &'a RowKey) -> &'a str {
        match hit {
            Hit::Entry(i) => self.entry(*i).map_or("", |e| e.name.as_str()),
            _ => &row.name,
        }
    }

    fn position(&self, row: &RowKey) -> Option<usize> {
        self.rows.iter().position(|other| other == row)
    }

    /// Whether the first row is lit by what is typed. Not one that hides part
    /// of the world (`Entry::hides`), nor one that changes something at once
    /// and has nothing of what is typed in its name: "slopes" lists Use Aurora
    /// foot placement for its help, and Enter would flip it unseen. A slider,
    /// a list or a color may be: Enter only goes into it (`Known::goes_in`,
    /// known once it is drawn).
    fn lights_first(&self) -> bool {
        let query = Query::new(&self.query);
        match self.hits.first() {
            Some(Hit::Entry(i)) => self
                .entry(*i)
                .is_some_and(|e| !e.hides() && (!e.acts() || query.is_in_name(&e.text))),
            Some(Hit::Setting(i)) => {
                let index = self.index.as_deref().unwrap_or_default();
                let goes_in = |row: &SettingRow| self.known.get(&row.id).is_some_and(|known| known.goes_in);
                index
                    .get(*i)
                    .is_some_and(|r| !r.row.acts || goes_in(&r.row) || query.is_in_name(&r.text))
            }
            // (only its name is searched)
            Some(Hit::Item(_) | Hit::Tab(_)) => true,
            None => false,
        }
    }

    /// The selection after the arrows: the first entry when something is
    /// typed (`lights_first`), none before, so that Enter in an empty field
    /// does nothing.
    /// From a row that went, the arrows go to the ones around its place: Down
    /// to the row that moved up into it.
    /// True when Down leaves the last entry for the menus below.
    fn choose(&mut self, keys: Keys, typed: bool, listing: bool) -> bool {
        let count = self.hits.len();
        let at = self.selected.as_ref().and_then(|row| self.position(row));
        if let Some(at) = at {
            self.place = at;
        }
        if keys.step == 0 {
            if self.selected.is_none() && typed && !self.waiting && self.lights_first() {
                self.selected = self.rows.first().cloned();
                self.place = 0;
            }
            return false;
        }
        self.pressed = None;
        self.asked = None;
        let last = count.saturating_sub(1);
        let went = at.is_none() && self.selected.is_some();
        if !listing && keys.step > 0 && (count == 0 || at == Some(last) || went && self.place > last) {
            self.selected = None;
            return true;
        }
        if count == 0 {
            return false;
        }
        let next = match (at, keys.step) {
            (None, 1..) if went => {
                if self.place > last {
                    0
                } else {
                    self.place
                }
            }
            (None, _) if went => self.place.min(count).checked_sub(1).unwrap_or(last),
            (None, 1..) => 0,
            (None, _) => last,
            // one step wraps around, a page stops at the end
            (Some(at), 1) => (at + 1) % count,
            (Some(at), -1) => (at + last) % count,
            (Some(at), step) => at.saturating_add_signed(step).min(last),
        };
        self.selected = self.rows.get(next).cloned();
        self.place = next;
        self.scroll = true;
        false
    }

    /// The rows in view and the controls of the settings among them. The
    /// row a click chose, and whether to go to its page.
    fn rows(&mut self, ui: &mut egui::Ui, f: &mut Frame<'_, '_>, clicked: Option<Id>, child: bool, started: std::time::Instant) -> Chosen {
        let index = self.index.clone();
        let world = f.world;
        let mut wardrobe: Option<Wardrobe<'_>> = None;
        let heads = self.heads.clone();
        let mut opened = None;
        let query = Query::new(&self.query);
        // (an answer is not found by its letters: none is lit)
        let nothing = Query::new("");
        let (width, row_h) = (ui.available_width(), self.row_h);
        let ran = std::mem::take(&mut self.ran);
        let mut fresh = 0;
        let mut chosen = None;
        let mut slots: Vec<(usize, Slot)> = Vec::new();
        let mut unmeasured: Vec<(usize, Slot)> = Vec::new();
        let hits = self.hits.clone();
        let moved = ui.input(|i| i.pointer.delta() != Vec2::ZERO);
        let now = ui.input(|i| i.time);
        // (Enter held down on a button is a click on every frame)
        let only_held = ui.input(|i| (i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space)) && !pressed_anew(i));
        for (n, hit) in hits.iter().enumerate() {
            if let Some((_, kind)) = heads.iter().find(|(before, _)| *before == n)
                && self.head(ui, f.p, *kind)
            {
                opened = Some(*kind);
            }
            let setting = match hit {
                Hit::Setting(i) => index.as_ref().and_then(|index| index.get(*i)),
                _ => None,
            };
            let known = setting.and_then(|s| self.known.get(&s.row.id).copied());
            let below = setting
                .filter(|s| s.row.inline)
                .and(known)
                .filter(|k| !beside(k.size, row_h))
                .map_or(0.0, |k| k.size.y + 8.0);
            let (rect, _) = ui.allocate_exact_size(vec2(width, row_h + below), Sense::hover());
            let Some(row) = self.rows.get(n).cloned() else { continue };
            let selected = self.selected.as_ref() == Some(&row);
            if selected && self.scroll {
                ui.scroll_to_rect(rect, None);
            }
            // (the row after the last one in view only touches it)
            if !ui.is_rect_visible(rect) || rect.top() + 0.5 >= ui.clip_rect().bottom() {
                continue;
            }
            let id = ui.layer_id().id.with(("command_search_row", &row));
            // (not a stop of the Tab key: the arrows choose a row)
            let resp = ui.interact(rect, id, Sense::CLICK);
            // the pointer chooses a row when it moves, not when the list
            // moves under it, nor for an Enter that waits
            if resp.hovered() && moved && !child && !selected && self.enter_waits.is_none() {
                self.selected = Some(row.clone());
            }
            let head = Rect::from_min_size(rect.min, vec2(width, row_h));
            let mut line = Line {
                rect,
                head,
                selected: self.selected.as_ref() == Some(&row),
                hovered: resp.hovered(),
                written: self.written.contains(&row) || fresh < ROWS_ANYWAY || started.elapsed() < FRAME_SHARE,
                asks: self
                    .question(&row, false)
                    .filter(|_| self.asked.as_ref().is_some_and(|(asked, _)| *asked == row))
                    .map(|question| {
                        let about = setting.and_then(|s| f.preferences.as_ref()?.state.question_about(s.row.id));
                        about.map_or_else(|| question.to_owned(), |name| format!("{name} · {question}"))
                    }),
            };
            if !line.written {
                ui.ctx().request_repaint();
            } else if !self.written.contains(&row) {
                self.written.insert(row.clone());
                fresh += 1;
            }
            let mut enabled = true;
            let asked = self.asked.as_ref().is_some_and(|(asked, _)| *asked == row);
            let asked_of = self.asked_of;
            let mut thing = |thing: Thing<'_>| {
                line.asks = thing.acts.again.clone().filter(|_| asked && asked_of == thing.acts.goes);
                if let Some(how) = line.thing(ui, f.p, &thing, &query, &resp) {
                    chosen = Some((Some(row.clone()), how));
                }
            };
            match (hit, setting) {
                (Hit::Entry(i), _) => {
                    if let Some(entry) = self.entry(*i) {
                        enabled = entry.enabled;
                        match world.and_then(|world| items::entry(world, entry)) {
                            Some(acts) => thing(Thing {
                                icon: &entry.icon,
                                name: &entry.name,
                                place: &entry.place,
                                text: Some(&entry.text),
                                acts,
                            }),
                            None => line.entry(ui, f.p, entry, if self.is_answer(*i) { &nothing } else { &query }),
                        }
                    }
                }
                (Hit::Item(id), _) => {
                    // (gone since: the next reading of the inventory says so)
                    if let Some(world) = world
                        && let Some(item) = world.inventory.items.get(id)
                    {
                        let acts = wardrobe.get_or_insert_with(|| Wardrobe::new(world)).item(item);
                        enabled = acts.enter.enabled;
                        thing(Thing {
                            icon: items::icon(item, f.p),
                            name: &item.name,
                            place: &items::path(&world.inventory, item),
                            text: None,
                            acts,
                        });
                    }
                }
                (Hit::Tab(kind), _) => {
                    line.face(ui, f.p);
                    let right = line.head.right() - PAD;
                    line.text(
                        ui,
                        f.p,
                        kind.icon(),
                        [kind.name(), &row.place],
                        (&Query::default(), None),
                        true,
                        right,
                    );
                }
                (Hit::Setting(_), Some(setting)) => {
                    let go = line.setting(ui, f.p, setting, &query, known, id);
                    if go {
                        chosen = Some((Some(row.clone()), How::Go));
                    }
                    let mut slot = line.slot(setting, known);
                    slot.held = setting.row.asks.is_some() && (only_held || !self.answers(&row, now));
                    if known.is_some() || slot.room.is_none() {
                        slots.push((n, slot));
                    } else if ran {
                        // (tabs were run through for the list on this frame:
                        // that is enough for one)
                        ui.ctx().request_repaint();
                    } else if unmeasured.len() < CONTROLS_A_FRAME {
                        // (measuring asks for the next frame, which goes on)
                        unmeasured.push((n, slot));
                    }
                }
                _ => {}
            }
            let name = match (hit, setting) {
                (_, Some(setting)) => &setting.row.label,
                _ => self.name(hit, &row),
            };
            let name = line.asks.as_deref().unwrap_or(name);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
            if resp.clicked() && chosen.is_none() {
                self.selected = Some(row.clone());
                chosen = Some((Some(row), How::Enter { fresh: true }));
            }
        }
        if let Some(kind) = opened {
            self.open_tab(ui.ctx(), Some(kind));
            return None;
        }
        self.scroll = false;
        self.controls(ui, f, slots, unmeasured, clicked);
        if std::mem::take(&mut self.leaves) {
            // (as after a command: what the button opened is under here)
            menu::note_row_chosen(ui.ctx());
            ui.close();
        }
        chosen
    }

    /// The name of a kind over its rows, with the way to all of them; true
    /// when that is clicked.
    fn head(&self, ui: &mut egui::Ui, p: &Palette, kind: Kind) -> bool {
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(width, HEAD_H), Sense::hover());
        if !ui.is_rect_visible(rect) {
            return false;
        }
        let center = rect.center().y + 2.0;
        let font = egui::FontId::new(11.0, crate::ui::fonts::semibold(ui.ctx()));
        let name = ui.painter().layout_no_wrap(kind.name().to_owned(), font.clone(), p.muted);
        widgets::paint_row_text(ui.painter(), name, rect.left() + PAD, center, p.muted);
        let count = self.counts[kind.index()];
        if count <= kind.few() {
            return false;
        }
        let all = tr!("command-search-in-all", count = count);
        let all = ui.painter().layout_no_wrap(all, font, p.muted);
        let right = rect.right() - PAD;
        let place = Rect::from_min_max(pos2(right - all.size().x - 6.0, rect.top()), rect.right_bottom());
        let id = ui.layer_id().id.with(("command_search_head", kind));
        let resp = ui.interact(place, id, Sense::CLICK).on_hover_cursor(egui::CursorIcon::PointingHand);
        let ink = if resp.hovered() { p.ink } else { p.violet_light };
        widgets::paint_row_text(ui.painter(), all, place.left() + 6.0, center, ink);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, kind.name()));
        resp.clicked()
    }

    /// The controls of the settings in view, each drawn by its page.
    fn controls(
        &mut self,
        ui: &mut egui::Ui,
        f: &mut Frame<'_, '_>,
        slots: Vec<(usize, Slot)>,
        unmeasured: Vec<(usize, Slot)>,
        clicked: Option<Id>,
    ) {
        self.parts.clear();
        let Some(pr) = f.preferences.as_mut() else { return };
        if ui.is_sizing_pass() {
            return;
        }
        let style = ui.ctx().global_style();
        let focused = ui.memory(|m| m.focused());
        // a control never drawn yet is measured first, out of sight for that
        // one frame, so that it does not jump to its place
        for (measuring, wanted) in [(false, slots), (true, unmeasured)] {
            let (places, mut slots): (Vec<usize>, Vec<Slot>) = wanted.into_iter().unzip();
            if slots.is_empty() {
                continue;
            }
            let mut tabs: Vec<(Page, usize)> = slots.iter().map(|s| (s.page, s.tab)).collect();
            tabs.sort_by_key(|(page, tab)| (*page as usize, *tab));
            tabs.dedup();
            // (the menus' style shows a button without its face)
            let mut builder = egui::UiBuilder::new()
                .id_salt(("command_search_controls", measuring))
                .style(style.clone());
            if measuring {
                builder = builder.invisible();
                ui.ctx().request_repaint();
            }
            let mut child = ui.new_child(builder);
            let changed = options::palette_rows(&mut child, f.p, pr.settings, pr.state, &tabs, &mut slots, &mut self.met);
            if changed {
                self.changed = true;
                // another setting may grey or bring other rows
                self.unread = all_tabs();
            }
            for (n, slot) in places.into_iter().zip(slots) {
                let Some(row) = self.rows.get(n).cloned() else { continue };
                let Some(Hit::Setting(i)) = self.hits.get(n).copied() else {
                    continue;
                };
                let setting = self.index.as_ref().and_then(|index| index.get(i)).map(|r| &r.row);
                let Some((key, opens)) = setting.map(|row| (row.key.clone(), row.opens)) else {
                    continue;
                };
                if !slot.shown {
                    // gone since the list was made
                    self.ranked = false;
                    self.known.remove(&slot.id);
                    continue;
                }
                let inline = slot.room.is_some();
                if inline || !self.known.contains_key(&slot.id) {
                    self.known.insert(
                        slot.id,
                        Known {
                            size: slot.size,
                            off: slot.off,
                            // (all of it is greyed while it is measured)
                            goes_in: slot.goes_in && !measuring,
                            #[cfg(test)]
                            idle: slot.parts.is_empty(),
                        },
                    );
                }
                if let Some(known) = self.known.get_mut(&slot.id) {
                    known.off = slot.off;
                }
                self.account |= (slot.page, slot.tab) == ACCOUNT;
                match slot.press {
                    Press::Asked => {
                        self.selected = Some(row.clone());
                        self.ask(ui, &row);
                    }
                    Press::Acted => {
                        self.asked = None;
                        self.leaves |= opens;
                    }
                    // (no question left to answer: the next press asks anew)
                    Press::Withdrawn => {
                        self.asked.take_if(|(asked, _)| *asked == row);
                        ui.ctx().request_repaint();
                    }
                    Press::Acts | Press::Held => {}
                }
                let own = slot.parts.iter().map(|(part, _)| *part).chain(slot.reset);
                self.parts.extend(own.clone());
                // the keyboard moved into another row's control (Tab)
                if focused.is_some_and(|id| own.clone().any(|part| part == id)) {
                    self.selected = Some(row.clone());
                }
                let entered = clicked.filter(|part| own.clone().any(|id| id == *part));
                let opened = self.child_open(ui.ctx());
                if let Some(part) = entered.filter(|_| opened && !slot.changed) {
                    // a list opened: the arrows go through it
                    ui.memory_mut(|m| m.request_focus(part));
                }
                // (a switch of the account or a button changes no setting
                // here: the app does what it asks for)
                let pressed = |part| ui.ctx().read_response(part).is_some_and(|r| r.clicked());
                let used = slot.changed || !opened && (entered.is_some() || own.clone().any(pressed));
                let used = used && !matches!(slot.press, Press::Asked | Press::Withdrawn);
                if used && self.counted.insert(key.clone()) && pr.settings.command_search_usage {
                    f.usage.record(&key, usage::now());
                }
                if self.pressed.as_ref() == Some(&row) && !measuring {
                    self.pressed = None;
                    match slot.parts.as_slice() {
                        [] => {}
                        [(part, true)] => {
                            self.click = Some(*part);
                            ui.ctx().request_repaint();
                        }
                        [(part, _), ..] => ui.memory_mut(|m| m.request_focus(*part)),
                    }
                }
            }
        }
    }

    /// Does `how` with `row`.
    fn act(&mut self, ui: &mut egui::Ui, f: &mut Frame<'_, '_>, row: &RowKey, how: How) {
        let Some(hit) = self.position(row).and_then(|n| self.hits.get(n).copied()) else {
            return;
        };
        // (a choice, not a click outside the palette)
        menu::note_row_chosen(ui.ctx());
        let remembers = f.remembers();
        let world = f.world;
        match hit {
            Hit::Entry(i) => {
                let Some(entry) = self.entry(i).cloned() else { return };
                if let Some(acts) = world.and_then(|world| items::entry(world, &entry)) {
                    self.do_it(ui, f, row, acts, how, &entry.key);
                    return;
                }
                if !entry.enabled {
                    return;
                }
                if entry.asks().is_some() && !self.answers(row, ui.input(|i| i.time)) {
                    self.ask(ui, row);
                    return;
                }
                if remembers && !self.is_answer(i) {
                    f.usage.record(&entry.key, usage::now());
                }
                entries::run(ui, f.p, f.panels, f.status, entry.run, f.bar, f.action);
                ui.close();
            }
            Hit::Item(id) => {
                let Some(world) = world else { return };
                let Some(item) = world.inventory.items.get(&id) else { return };
                let acts = Wardrobe::new(world).item(item);
                self.do_it(ui, f, row, acts, how, &names::key(id));
            }
            Hit::Tab(kind) => self.open_tab(ui.ctx(), Some(kind)),
            Hit::Setting(i) => {
                let Some(index) = self.index.clone() else { return };
                let Some(setting) = index.get(i).map(|r| &r.row) else { return };
                if in_place(setting, self.known.get(&setting.id).copied()) && how != How::Go {
                    // taken up when its control is drawn, on the next frame
                    self.pressed = Some(row.clone());
                    ui.ctx().request_repaint();
                    return;
                }
                if remembers {
                    f.usage.record(&setting.key, usage::now());
                }
                *f.action = Some(Action::Setting(Box::new(setting.clone())));
                ui.close();
            }
        }
    }

    /// `how` of a row with `acts`; what replaces something worn asks for
    /// Enter twice first. `key`: what it is counted as.
    fn do_it(&mut self, ui: &mut egui::Ui, f: &mut Frame<'_, '_>, row: &RowKey, acts: Acts, how: How, key: &str) {
        let action = match how {
            How::Do(action) => Some(action),
            How::Go => acts.place,
            How::Enter { fresh } => {
                if !acts.enter.enabled {
                    return;
                }
                // (something else may be worn there since it was asked)
                if self.asked_of != acts.goes {
                    self.asked = None;
                    self.asked_of = acts.goes;
                }
                if acts.again.is_some() && !(fresh && self.answers(row, ui.input(|i| i.time))) {
                    self.ask(ui, row);
                    return;
                }
                Some(acts.enter.action)
            }
        };
        let Some(action) = action else { return };
        if f.remembers() {
            f.usage.record(key, usage::now());
        }
        *f.action = Some(action);
        ui.close();
    }

    /// The keyboard stays in the palette: a click on a row takes it from the
    /// field, and egui drops it when a list closes. Not while another window
    /// has the focus: one of the viewer's own outside it reads the keys then.
    fn keep_focus(&mut self, ui: &egui::Ui, child: bool) {
        let child = child || self.child_open(ui.ctx());
        let focused = ui.memory(|m| m.focused());
        if focused.is_none()
            && !child
            && ui.input(|i| i.focused)
            && let Some(field) = self.field
        {
            ui.memory_mut(|m| m.request_focus(field));
        }
        self.inside = child || focused.is_some_and(|id| self.parts.contains(&id));
    }
}

/// An item used often, while it is there to be found.
fn kept_item(world: &World, key: &str) -> Option<Hit> {
    let id = names::of_key(key).filter(|_| !world.rlva.has("showinv"))?;
    let inv = &world.inventory;
    let there = names::is_listed(inv.items.get(&id)?) && !crate::world::inventory::actions::in_type(inv, id, names::TRASH);
    there.then_some(Hit::Item(id))
}

/// What answers `typed` itself.
fn answers(typed: &str, timers: &Timers) -> Vec<Entry> {
    let timers = timer::answers(typed, timers, std::time::Instant::now());
    calc::answer(typed).into_iter().chain(timers).collect()
}

/// Keeps the palette as `high` as the help was, and its rows from the
/// pointer: the second click of a double one is meant for the help.
fn cover(ui: &mut egui::Ui, top: f32, high: f32) {
    ui.add_space((top + high - ui.min_rect().bottom()).max(0.0));
    let rect = Rect::from_min_max(pos2(ui.max_rect().left(), top), pos2(ui.max_rect().right(), top + high));
    ui.interact(rect, ui.scope_id().with("command_search_tried"), Sense::CLICK | Sense::DRAG);
}

fn all_tabs() -> Vec<(Page, usize)> {
    Page::ALL.into_iter().flat_map(tabs_of).collect()
}

fn tabs_of(page: Page) -> impl Iterator<Item = (Page, usize)> {
    (0..page.tabs().len().max(1)).map(move |tab| (page, tab))
}

fn widgets_drawn(ui: &egui::Ui) -> usize {
    ui.ctx().viewport(|v| v.this_pass.widgets.get_layer(ui.layer_id()).count())
}

/// The parts the keyboard can reach drawn after the `before` first ones, and
/// whether each is only ever clicked.
fn parts_after(ui: &egui::Ui, before: usize) -> Vec<(Id, bool)> {
    ui.ctx().viewport(|v| {
        let parts = v.this_pass.widgets.get_layer(ui.layer_id()).skip(before);
        let reached = parts.filter(|w| w.enabled && w.sense.is_focusable());
        reached.map(|w| (w.id, !w.sense.senses_drag())).collect()
    })
}

/// Enter or Space went down on this frame, and is not only still held.
fn pressed_anew(i: &egui::InputState) -> bool {
    use egui::{Event, Key};
    let anew = |event: &Event| {
        matches!(
            event,
            Event::Key {
                key: Key::Enter | Key::Space,
                pressed: true,
                repeat: false,
                ..
            }
        )
    };
    i.events.iter().any(anew)
}

/// Clicks `part` when it is next drawn, as a screen reader does: the
/// control's own code answers it.
fn click(ctx: &egui::Context, part: Id) {
    use egui::accesskit;
    ctx.input_mut(|i| {
        i.events.push(egui::Event::AccessKitActionRequest(accesskit::ActionRequest {
            action: accesskit::Action::Click,
            target_tree: accesskit::TreeId::ROOT,
            target_node: part.accesskit_id(),
            data: None,
        }));
    });
}

/// A row of the things that are neither a setting nor a command.
struct Thing<'a> {
    icon: &'a str,
    name: &'a str,
    place: &'a str,
    /// What it is searched by, when that is more than its name.
    text: Option<&'a Text>,
    acts: Acts,
}

/// Where a row stands and how it is lit.
struct Line {
    rect: Rect,
    /// The part with its name: a wide control goes below it.
    head: Rect,
    selected: bool,
    hovered: bool,
    /// Its text is drawn on this frame.
    written: bool,
    /// What it asks now, in place of where it lives.
    asks: Option<String>,
}

impl Line {
    fn face(&self, ui: &egui::Ui, p: &Palette) {
        let radius = ui.visuals().window_corner_radius;
        if self.selected {
            ui.painter().rect_filled(self.rect, radius, p.violet.gamma_multiply(0.35));
        } else if self.hovered {
            ui.painter().rect_filled(self.rect, radius, p.raised.gamma_multiply(0.35));
        }
    }

    /// The icon, the name with the part found lit, the other name it was
    /// found by (`Query::found_as`), and where it lives.
    fn text(
        &self,
        ui: &egui::Ui,
        p: &Palette,
        icon: &str,
        [name, place]: [&str; 2],
        (query, text): (&Query, Option<&Text>),
        on: bool,
        right: f32,
    ) {
        let (ink, tint) = match (on, self.selected) {
            (false, _) => (p.muted_dim, p.muted_dim),
            (true, true) => (p.ink, p.ink),
            (true, false) => (p.ink, p.violet_light),
        };
        let left = self.head.left();
        let center = self.head.center().y;
        widgets::paint_glyph(ui.painter(), icon, pos2(left + PAD + ICON / 2.0, center), ICON, tint);
        if !self.written {
            return;
        }
        let width = (right - left - TEXT).max(1.0);
        let format = |color| egui::TextFormat::simple(egui::FontId::proportional(NAME_SIZE), color);
        let mut job = egui::text::LayoutJob::default();
        let mut at = 0;
        let other = text.and_then(|text| query.found_as(text));
        for range in if other.is_some() { Vec::new() } else { query.lit(name) } {
            job.append(&name[at..range.start], 0.0, format(ink));
            let mut lit = format(ink);
            lit.background = p.teal.gamma_multiply(0.3);
            job.append(&name[range.clone()], 0.0, lit);
            at = range.end;
        }
        job.append(&name[at..], 0.0, format(ink));
        if let Some(other) = other {
            let mut lit = egui::TextFormat::simple(egui::FontId::proportional(PLACE_SIZE), if on { p.muted } else { p.muted_dim });
            lit.background = p.teal.gamma_multiply(0.18);
            job.append(other, 8.0, lit);
        }
        job.wrap = egui::text::TextWrapping::truncate_at_width(width);
        let name = ui.painter().layout_job(job);
        let (place, place_ink) = match &self.asks {
            Some(question) => (question.as_str(), p.amber),
            None => (place, if on { p.muted } else { p.muted_dim }),
        };
        let place = egui::RichText::new(place).size(PLACE_SIZE).color(place_ink);
        let place = widgets::elided_galley(ui, place, width);
        let gap = 1.0;
        let place_h = if place.text().is_empty() { 0.0 } else { place.size().y + gap };
        let top = center - (name.size().y + place_h) / 2.0;
        let name_h = name.size().y;
        ui.painter().galley(pos2(left + TEXT, top), name, ink);
        ui.painter().galley(pos2(left + TEXT, top + name_h + gap), place, place_ink);
    }

    /// A command: its check mark and its keys at the end.
    fn entry(&self, ui: &egui::Ui, p: &Palette, entry: &Entry, query: &Query) {
        self.face(ui, p);
        let mut right = self.head.right() - PAD;
        let center = self.head.center().y;
        let ink = if entry.enabled { p.muted } else { p.muted_dim };
        if !entry.keys.is_empty() {
            let keys = ui
                .painter()
                .layout_no_wrap(entry.keys.clone(), egui::FontId::proportional(11.5), ink);
            right -= keys.size().x;
            widgets::paint_row_text(ui.painter(), keys, right, center, ink);
            right -= PAD;
        }
        if entry.checked == Some(true) {
            let tint = if entry.enabled { p.violet_light } else { p.muted_dim };
            widgets::paint_glyph(ui.painter(), "check", pos2(right - 7.0, center), 14.0, tint);
            right -= 14.0 + PAD;
        }
        self.text(
            ui,
            p,
            &entry.icon,
            [&entry.name, &entry.place],
            (query, Some(&entry.text)),
            entry.enabled,
            right,
        );
    }

    /// Something found in the world: what Enter does at its end while it is
    /// lit, and its small menu. What was chosen there.
    fn thing(&self, ui: &egui::Ui, p: &Palette, thing: &Thing<'_>, query: &Query, resp: &egui::Response) -> Option<How> {
        self.face(ui, p);
        let acts = &thing.acts;
        let center = self.head.center().y;
        let mut right = self.head.right() - PAD;
        let mut more = false;
        if self.selected || self.hovered {
            let dots = Rect::from_center_size(pos2(right - 9.0, center), Vec2::splat(22.0));
            let button = ui.interact(dots, resp.id.with("more"), Sense::CLICK);
            if button.hovered() {
                let radius = ui.visuals().widgets.inactive.corner_radius;
                ui.painter().rect_filled(dots, radius, p.raised);
            }
            let ink = if button.hovered() { p.ink } else { p.muted };
            widgets::paint_glyph(ui.painter(), "dots", dots.center(), 14.0, ink);
            more = button.on_hover_text(tr!("command-search-more")).clicked();
        }
        right -= 26.0;
        // (while it asks, the question says what Enter does)
        let end = if self.asks.is_some() {
            String::new()
        } else if self.selected && acts.enter.enabled {
            tr!("command-search-enter-does", action = acts.enter.label)
        } else if acts.worn {
            tr!("common-worn").to_owned()
        } else {
            String::new()
        };
        if !end.is_empty() {
            let ink = p.muted;
            let widest = (self.head.width() * 0.6).max(1.0);
            let end = widgets::elided_galley(ui, egui::RichText::new(end).size(11.5).color(ink), widest);
            right -= end.size().x;
            widgets::paint_row_text(ui.painter(), end, right, center, ink);
            right -= PAD;
        }
        if acts.locked {
            widgets::paint_glyph(ui.painter(), "lock-filled", pos2(right - 7.0, center), 13.0, p.muted);
            right -= 14.0 + PAD;
        }
        let found = (query, thing.text);
        self.text(ui, p, thing.icon, [thing.name, thing.place], found, acts.enter.enabled, right);
        let mut chosen = None;
        menu::context_menu_also(resp, p, more, |ui| {
            for deed in &acts.more {
                if menu::item_if(ui, p, deed.icon, deed.label, deed.enabled) {
                    chosen = Some(How::Do(deed.action.clone()));
                }
            }
        });
        chosen
    }

    /// The right end of a control beside the name.
    fn control_right(&self) -> f32 {
        self.head.right() - PAD - GO_W
    }

    /// A setting: room for its control, and the arrow that leads to it. True
    /// when the arrow is clicked.
    fn setting(&self, ui: &egui::Ui, p: &Palette, setting: &PaletteRow, query: &Query, known: Option<Known>, id: Id) -> bool {
        self.face(ui, p);
        let row = &setting.row;
        let beside = known
            .filter(|k| row.inline && beside(k.size, self.head.height()))
            .map_or(0.0, |k| k.size.x + 24.0);
        let place = format!("{} › {}", tr!("common-preferences"), row.place.join(" › "));
        let on = known.is_none_or(|k| !k.off);
        let right = self.control_right() - beside - 6.0;
        self.text(
            ui,
            p,
            row.page.icon(),
            [&row.label, &place],
            (query, Some(&setting.text)),
            on,
            right,
        );
        // always there on a row that only leads to its page
        let hot = self.selected || self.hovered;
        if in_place(row, known) && !hot {
            return false;
        }
        let go = Rect::from_center_size(pos2(self.head.right() - PAD - 9.0, self.head.center().y), Vec2::splat(22.0));
        let resp = ui.interact(go, id.with("go"), Sense::CLICK);
        if resp.hovered() {
            let radius = ui.visuals().widgets.inactive.corner_radius;
            ui.painter().rect_filled(go, radius, p.raised);
        }
        let ink = if resp.hovered() { p.ink } else { p.muted };
        widgets::paint_glyph(ui.painter(), "arrow-right", go.center(), 13.0, ink);
        resp.on_hover_text(tr!("ui-options-go-to-setting")).clicked()
    }

    /// Where the control of `setting` goes; its size as it was last drawn.
    fn slot(&self, setting: &PaletteRow, known: Option<Known>) -> Slot {
        let row = &setting.row;
        let center = self.head.center().y;
        let right = self.control_right();
        let size = known.map_or(vec2(WIDEST_BESIDE, 24.0), |k| k.size);
        let room = if beside(size, self.head.height()) {
            Rect::from_min_max(pos2(right - size.x, center - size.y / 2.0), pos2(right, center + size.y / 2.0))
        } else {
            Rect::from_min_max(
                pos2(self.head.left() + TEXT, self.head.bottom() - 2.0),
                pos2(self.head.right() - PAD, self.head.bottom() - 2.0 + size.y),
            )
        };
        let dot = if beside(size, self.head.height()) {
            pos2(room.left() - 12.0, center)
        } else {
            pos2(right - 8.0, center)
        };
        Slot {
            page: row.page,
            tab: row.tab,
            id: row.id,
            room: row.inline.then_some(room),
            held: row.asks.is_some(),
            dot,
            shown: false,
            off: false,
            changed: false,
            press: Press::Acts,
            size: Vec2::ZERO,
            parts: Vec::new(),
            goes_in: false,
            reset: None,
        }
    }
}
