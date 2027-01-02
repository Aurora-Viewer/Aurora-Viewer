//! Aurora's command palette: a box in the middle of the window where the
//! commands, the settings, the landmarks and the environments are found by a
//! few letters. The rows are ranked in `rank.rs`, those used often first
//! (`usage.rs`); `entries.rs` lists what is found besides the settings, and
//! `list.rs` draws the list, a setting with its own control. What reads as
//! math has its result first (`calc.rs`), and `t 5m` a timer (`timer.rs`).
//! The user sees it as "Quick Find"; the code and the settings call it
//! Command Search.

mod calc;
mod entries;
mod help;
mod list;
#[cfg(test)]
mod list_tests;
mod order;
pub(crate) mod rank;
mod timer;
pub(crate) mod usage;

pub(crate) use entries::called;
pub(crate) use list::Preferences;

use super::bars::{self, BarAction, StatusInfo};
use super::menu::long_list::{Entry, LongList, Version};
use super::options::Page;
use super::{Panels, menu};
use crate::keybinds::Input;
use crate::theme::Palette;
use crate::world::landmarks::SavedPlace;
use aurora_i18n::tr;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    /// The row of a setting, on its page.
    Setting(Box<super::options::cx::SettingRow>),
    Preferences(Page, usize),
    Teleport {
        asset: Uuid,
        name: String,
    },
    ShowOnMap(Uuid),
    TeleportHome,
    LogOut,
    Environment(super::environment::EnvAction),
    /// The toggle of its field: `Settings::command_search_menus`.
    ShowMenus(bool),
    /// A result to the clipboard: as it is pasted, and as it was shown.
    Copy {
        text: String,
        shown: String,
    },
    StartTimer {
        length: std::time::Duration,
        name: String,
    },
    StopTimer(u64),
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Sources<'a> {
    pub places: &'a [SavedPlace],
    pub can_teleport: bool,
    pub can_show_map: bool,
    pub environments: Option<&'a crate::world::env_select::SettingsCatalog>,
    /// Of the inventory they were read from (`Inventory::generation`).
    pub generation: u64,
    /// Its menus show while nothing is typed (`Settings::command_search_menus`).
    pub menus: bool,
}

/// The palette's width, wider than a menu so that long paths stay readable.
const WIDTH: f32 = 640.0;

/// Kept free under the list: the field, the frame and a margin.
const BELOW: f32 = 64.0;

/// The rows of a sub-menu's list at most, in a window with room for more; the
/// rest scrolls. The palette's own list, whose rows are higher, ends at about
/// the same height (`list::MOST_ROWS`).
const MOST_ROWS: f32 = 16.0;

pub(crate) fn popup_id() -> egui::Id {
    egui::Id::unique("command_search")
}

/// The palette's layer, where `menu::glaze` gives it its own opacity.
pub(crate) fn layer() -> egui::LayerId {
    egui::LayerId::new(egui::Order::Foreground, popup_id())
}

#[derive(Default)]
pub(crate) struct CommandSearch {
    open: bool,
    previous_focus: Option<egui::Id>,
    /// It was opened from the chat bar, which "Shown when typing" puts
    /// away while it has no keyboard (`ChatUi::bar_shown`): the focus given
    /// back is the bar's own request then (`take_chat_refocus`).
    chat_bar: bool,
    /// The chat bar takes the keyboard back on the next frame drawn.
    refocus_chat: bool,
    /// The frame it last closed on, by a click outside or a choice.
    closed_frame: Option<u64>,
    list: list::List,
    /// Kept while the palette is closed: thousands of landmarks are not
    /// listed again at each opening.
    saved: entries::Saved,
    usage: usage::Usage,
    /// They run on while the palette is closed.
    pub(crate) timers: timer::Timers,
    /// The key that opened or closed it, while it is the last one pressed.
    toggle_key: Option<Input>,
    /// A setting changed since the settings were last saved.
    unsaved: bool,
}

/// Whether the palette, closed in this frame, gives the keyboard back to
/// where it was opened from, as Escape does (`dismiss`): a row chosen with
/// the pointer or Enter does, whatever it ran (a menu command, a window's
/// or a status's check, a preset); Preferences, the page of a setting, the
/// teleports, Show on Map and Log out open their own window or question,
/// which keeps it; a click outside leaves the focus where it clicked.
fn restores_focus(clicked_outside: bool, action: Option<&Action>) -> bool {
    !clicked_outside
        && !matches!(
            action,
            Some(
                Action::Preferences(..)
                    | Action::Setting(_)
                    | Action::Teleport { .. }
                    | Action::TeleportHome
                    | Action::ShowOnMap(_)
                    | Action::LogOut
            )
        )
}

/// Enter runs a row after a few letters: what leaves the grid or the place
/// asks first here (the menus' own rows stay as they are). Log out opens the
/// exit dialog, Teleport home asks as a landmark does.
fn ask_first(bar: &mut BarAction, action: &mut Option<Action>) {
    match bar {
        BarAction::Logout => {
            *bar = BarAction::None;
            *action = Some(Action::LogOut);
        }
        BarAction::TeleportHome => {
            *bar = BarAction::None;
            *action = Some(Action::TeleportHome);
        }
        _ => {}
    }
}

/// The list of a sub-menu with a row per entry (places, presets): it scrolls
/// where it is taller than [`MOST_ROWS`] rows or most of the window, and ends
/// after a whole row. A search lists its entries in place, in the palette's
/// own scroll area.
fn scrolled(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    if menu::filtering() {
        body(ui);
    } else {
        let row = menu::row_height(ui);
        let room = (ui.ctx().content_rect().height() * 0.6 / row).floor().min(MOST_ROWS) * row;
        // (egui measures a new sub-menu in 400 points, less than 16 rows of
        // a large text)
        crate::ui::scroll_area::ScrollArea::vertical()
            .max_height(room)
            .min_scrolled_height(room)
            .show(ui, body);
    }
}

/// Where the palette's corner is in the window. A fifth from the top: the
/// list grows downwards, and the box stays in place as it does.
fn place(screen: egui::Rect) -> egui::Pos2 {
    let width = WIDTH.min(screen.width());
    egui::pos2(screen.center().x - width / 2.0, (screen.top() + screen.height() * 0.2).round())
}

/// `text` goes to the clipboard, and "Copied" with the result is said.
pub(crate) fn copy(ctx: &egui::Context, text: String, shown: &str) {
    ctx.copy_text(text);
    say(ctx, tr!("command-search-copied", text = shown.to_owned()));
}

/// Shows `text` for a moment where the palette was: what Enter did, when
/// nothing else on screen tells.
fn say(ctx: &egui::Context, text: String) {
    let at = egui::pos2(ctx.content_rect().center().x, place(ctx.content_rect()).y);
    super::widgets::show_copied(ctx, popup_id(), egui::Rect::from_min_size(at, egui::Vec2::ZERO), text);
}

/// Draws what [`say`] shows, while it lasts.
pub(crate) fn said(ctx: &egui::Context, p: &Palette) {
    super::widgets::copied_feedback(ctx, p, popup_id(), ctx.content_rect());
}

impl CommandSearch {
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    /// Opens or dismisses it; `chat_bar`: the chat bar has the keyboard.
    pub(crate) fn toggle(&mut self, ctx: &egui::Context, chat_bar: bool) {
        if self.open {
            self.dismiss(ctx);
        } else {
            self.previous_focus = ctx.memory(|m| m.focused());
            // a dismissal not drawn yet does not take the keyboard from it,
            // and the bar it was to go back to still gets it at the next one
            self.chat_bar = std::mem::take(&mut self.refocus_chat) || chat_bar;
            // empty and with the keyboard, also right after a dismissal
            menu::restart_search(ctx, popup_id());
            self.open = true;
        }
    }

    /// The chat bar it was opened from is to take the keyboard back
    /// (`ChatUi::focus_request`), once.
    pub(crate) fn take_chat_refocus(&mut self) -> bool {
        std::mem::take(&mut self.refocus_chat)
    }

    pub(crate) fn close(&mut self) {
        *self = Self {
            usage: std::mem::take(&mut self.usage),
            saved: std::mem::take(&mut self.saved),
            timers: std::mem::take(&mut self.timers),
            unsaved: self.unsaved,
            toggle_key: self.toggle_key.take(),
            ..Self::default()
        };
    }

    /// A key press before anything reads it; true for a repeat of the key
    /// given to [`toggled_by`](Self::toggled_by). Nothing gets that one: egui
    /// takes Space as a click on the control with the keyboard, whatever
    /// the modifiers, and the palette gives it the keyboard back.
    /// Another key pressed meanwhile (Shift alone) does not end its repeats.
    pub(crate) fn toggle_key_repeats(&mut self, input: &Input, repeat: bool) -> bool {
        if !repeat && self.toggle_key.as_ref() == Some(input) {
            self.toggle_key = None;
        }
        self.toggle_key.as_ref() == Some(input)
    }

    /// `input` opened or closed it, or was kept from egui where it cannot
    /// open (`App::keep_quick_find_press`).
    pub(crate) fn toggled_by(&mut self, input: Input) {
        self.toggle_key = Some(input);
    }

    /// The app's frame on which `show` left it closed.
    pub(crate) fn mark_closed(&mut self, frame: u64) {
        self.closed_frame = Some(frame);
    }

    /// It closed on this frame: the click that closed it is not also one
    /// that opens it.
    pub(crate) fn closed_on(&self, frame: u64) -> bool {
        self.closed_frame == Some(frame)
    }

    /// Closes it and gives the keyboard back to where it was opened from:
    /// Escape, or its key again.
    pub(crate) fn dismiss(&mut self, ctx: &egui::Context) {
        if !self.open {
            return;
        }
        let chat_bar = self.chat_bar;
        if let Some(id) = self.previous_focus.take() {
            ctx.memory_mut(|m| m.request_focus(id));
        }
        self.close();
        self.refocus_chat = chat_bar;
    }

    pub(crate) fn start_timer(&mut self, ctx: &egui::Context, length: std::time::Duration, name: String) {
        say(ctx, timer::started(length, &name));
        self.timers.start(length, name, std::time::Instant::now());
    }

    pub(crate) fn stop_timer(&mut self, ctx: &egui::Context, id: u64) {
        if let Some(name) = self.timers.stop(id) {
            say(ctx, timer::stopped(name));
        }
    }

    /// Another account, by its folder, with what it used often in its earlier
    /// sessions; `None`: nobody, or a demo, which keeps nothing.
    pub(crate) fn account(&mut self, folder: Option<&std::path::Path>) {
        self.usage = folder.map(usage::Usage::load).unwrap_or_default();
    }

    /// For the account in use only.
    pub(crate) fn forget_usage(&mut self) {
        self.usage.clear();
    }

    /// The keyboard is in a control of the list: Escape comes back to the
    /// field from it.
    #[cfg(test)]
    pub(crate) fn steps_back(&self) -> bool {
        self.open && self.list.inside()
    }

    /// Escape as the app hears it, before the interface, which does not get
    /// it then: it ends the question of a row, or comes back to the field
    /// from a control of the list, before it closes the palette.
    pub(crate) fn escape(&mut self, ctx: &egui::Context) {
        if !(self.open && self.list.step_back(ctx)) {
            self.dismiss(ctx);
        }
    }

    /// The viewer's window lost the focus: the palette stays open, with its
    /// text and its lit row, and takes the keys again when the focus is back.
    pub(crate) fn window_left(&mut self, ctx: &egui::Context) {
        if self.open {
            self.list.window_left(ctx);
        }
    }

    /// A setting the grid keeps for the account is looked at: its value is
    /// asked for, as at the opening of Preferences.
    pub(crate) fn shows_account(&self) -> bool {
        self.open && self.list.account
    }

    /// The palette is closed and changed settings: they are saved now, once.
    pub(crate) fn take_unsaved(&mut self) -> bool {
        !self.open && std::mem::take(&mut self.unsaved)
    }

    /// What the palette lists besides the settings, by path and name.
    #[cfg(test)]
    pub(crate) fn listed(&self) -> Vec<(Vec<String>, String)> {
        self.list.listed()
    }

    /// The name of the lit row.
    #[cfg(test)]
    pub(crate) fn lit(&self) -> Option<String> {
        self.list.lit_name()
    }

    /// `show_with` without the settings.
    #[cfg(test)]
    pub(crate) fn show(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        panels: &mut Panels,
        status: &StatusInfo<'_>,
        sources: Sources<'_>,
    ) -> (BarAction, Option<Action>) {
        self.show_with(ctx, p, panels, status, sources, None)
    }

    pub(crate) fn show_with(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        panels: &mut Panels,
        status: &StatusInfo<'_>,
        sources: Sources<'_>,
        preferences: Option<Preferences<'_>>,
    ) -> (BarAction, Option<Action>) {
        let _profile = crate::frame_profile::Scope::new("command_search");
        let mut bar = BarAction::None;
        let mut action = None;
        // a dialog a setting opened (DLSS to install): it has the keyboard
        if ctx.memory(|m| m.top_modal_layer().is_some()) {
            self.close();
            return (bar, action);
        }
        let mut menus = demo_menus().map_or(sources.menus, |shown| shown.load(Relaxed));
        let shown = menus;
        let screen = ctx.content_rect();
        let width = WIDTH.min(screen.width());
        let pos = place(screen);
        let room = (screen.bottom() - pos.y - BELOW).max(120.0);
        let (list, saved, usage) = (&mut self.list, &mut self.saved, &mut self.usage);
        let timers = &self.timers;
        list.take_escape(ctx);
        menu::popup_at(ctx, popup_id(), pos, &mut self.open, p, |ui| {
            // (the frame of a menu is around it)
            ui.set_width((width - 10.0).max(1.0));
            let mut frame = list::Frame {
                p,
                panels,
                status,
                sources,
                preferences,
                saved,
                usage,
                timers,
                bar: &mut bar,
                action: &mut action,
            };
            list.show(ui, &mut frame, room, &mut menus, |ui, f| {
                bars::main_menus(ui, p, f.panels, status, f.bar, true);
                preferences_menu(ui, p, f.action);
                if let Some(catalog) = sources.environments {
                    environments(ui, p, catalog, sources.generation, f.action);
                }
                if !status.location_hidden {
                    saved_places(ui, p, &sources, f.action);
                }
            });
        });
        self.unsaved |= std::mem::take(&mut self.list.changed);
        ask_first(&mut bar, &mut action);
        if menus != shown {
            match demo_menus() {
                Some(shown) => shown.store(menus, Relaxed),
                None => action = Some(Action::ShowMenus(menus)),
            }
        }
        if !self.open {
            // a click that chose no row closed it from outside
            // (`PopupCloseBehavior::CloseOnClickOutside`); a row in a
            // sub-menu is a choice too, though it lies outside the palette
            let clicked_outside = ctx.input(|i| i.pointer.any_click()) && !menu::row_chosen(ctx);
            let previous = self.previous_focus.take();
            if restores_focus(clicked_outside, action.as_ref()) {
                if let Some(id) = previous {
                    ctx.memory_mut(|m| m.request_focus(id));
                }
                self.refocus_chat = self.chat_bar;
            }
            self.chat_bar = false;
            self.list = list::List::default();
        }
        (bar, action)
    }

    pub(crate) fn demo_input(&mut self, frame: u64, input: &mut egui::RawInput) {
        let Some(query) = demo_query().filter(|query| !matches!(*query, "closed" | "off")) else {
            return;
        };
        let (query, run) = [",run", ",confirm", ",menus"]
            .into_iter()
            .find_map(|suffix| query.strip_suffix(suffix))
            .map_or((query, false), |q| (q, demo_menus().is_none()));
        // a control answers its keys, and shows it has them, only in a window
        // with the system's focus: a demo runs on a desktop nobody looks at
        input.focused = true;
        if let Some(at) = frame.checked_sub(660).filter(|at| at % 20 == 0)
            && let Some(pressed) = demo_keys().get(at as usize / 20)
        {
            use egui::{Key, Modifiers};
            let key = match pressed.as_str() {
                "enter" => Key::Enter,
                "up" => Key::ArrowUp,
                "down" => Key::ArrowDown,
                "left" => Key::ArrowLeft,
                "right" => Key::ArrowRight,
                "tab" => Key::Tab,
                "escape" => Key::Escape,
                "page" => {
                    input.events.extend(stroke(Key::Enter, Modifiers::COMMAND));
                    return;
                }
                "clear" => {
                    input.events.extend(stroke(Key::A, Modifiers::COMMAND));
                    Key::Backspace
                }
                other => {
                    log::warn!("AURORA_DEMO_COMMAND_SEARCH_KEYS: {other} is no key of it");
                    return;
                }
            };
            input.events.extend(stroke(key, Modifiers::NONE));
        }
        match frame {
            620 => {
                timer::demo(&mut self.timers);
                self.open = true;
            }
            630 => input.events.push(egui::Event::Text(query.to_owned())),
            650 if run => input.events.extend(stroke(egui::Key::Enter, egui::Modifiers::NONE)),
            _ => {}
        }
    }
}

/// A key pressed and let go: one that never goes up counts as held down.
fn stroke(key: egui::Key, modifiers: egui::Modifiers) -> [egui::Event; 2] {
    [true, false].map(|pressed| egui::Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    })
}

pub(crate) fn demo_query() -> Option<&'static str> {
    static QUERY: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    QUERY.get_or_init(|| std::env::var("AURORA_DEMO_COMMAND_SEARCH").ok()).as_deref()
}

/// `,menus`: the menus show under the empty field, and the toggle switches
/// them for this run only, not `Settings::command_search_menus`.
fn demo_menus() -> Option<&'static AtomicBool> {
    static SHOWN: std::sync::OnceLock<Option<AtomicBool>> = std::sync::OnceLock::new();
    SHOWN
        .get_or_init(|| {
            demo_query()
                .is_some_and(|query| query.ends_with(",menus"))
                .then(|| AtomicBool::new(true))
        })
        .as_ref()
}

/// The keys pressed after the query (`AURORA_DEMO_COMMAND_SEARCH_KEYS`).
fn demo_keys() -> &'static [String] {
    static KEYS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    KEYS.get_or_init(|| {
        let keys = std::env::var("AURORA_DEMO_COMMAND_SEARCH_KEYS").unwrap_or_default();
        keys.split(',').filter(|key| !key.is_empty()).map(str::to_owned).collect()
    })
}

pub(crate) fn demo_confirm() -> bool {
    demo_query().is_some_and(|query| query.ends_with(",confirm"))
}

fn preferences_menu(ui: &mut egui::Ui, p: &Palette, action: &mut Option<Action>) {
    menu::submenu(ui, p, "settings-filled", tr!("common-preferences"), true, |ui| {
        for page in Page::ALL {
            let tabs = page.tabs();
            if (tabs.len() <= 1 || menu::filtering()) && menu::item(ui, p, page.icon(), page.name()) {
                *action = Some(Action::Preferences(page, 0));
            }
            if tabs.len() > 1 {
                menu::submenu(ui, p, page.icon(), page.name(), true, |ui| {
                    for (index, tab) in tabs.iter().enumerate() {
                        if menu::item(ui, p, "", tab) {
                            *action = Some(Action::Preferences(page, index));
                        }
                    }
                });
            }
        }
    });
}

fn environments(
    ui: &mut egui::Ui,
    p: &Palette,
    catalog: &crate::world::env_select::SettingsCatalog,
    generation: u64,
    action: &mut Option<Action>,
) {
    use crate::world::env_select::SettingsKind;
    for (kind, label, icon, id) in [
        (SettingsKind::Sky, tr!("ui-environment-sky-environment"), "sun-filled", "skies"),
        (
            SettingsKind::Water,
            tr!("ui-environment-water-environment"),
            "droplet-filled",
            "waters",
        ),
        (SettingsKind::Day, tr!("extra-day-night"), "sunset-2-filled", "days"),
    ] {
        let choices = catalog.list(kind);
        let list = LongList {
            id,
            icon,
            enabled: true,
            version: Version::of(generation, choices),
            entry: &|at| {
                choices.get(at).map(|choice| Entry {
                    label: &choice.name,
                    folders: "",
                    asset: choice.asset,
                })
            },
        };
        menu::submenu(ui, p, icon, label, true, |ui| {
            scrolled(ui, |ui| {
                if let Some(choice) = list.show(ui, p).and_then(|at| choices.get(at)) {
                    *action = Some(Action::Environment(super::environment::EnvAction::Pick(kind, choice.asset)));
                }
            });
        });
    }
}

fn saved_places(ui: &mut egui::Ui, p: &Palette, sources: &Sources<'_>, action: &mut Option<Action>) {
    for (favorite, label, icon, ids) in [
        (true, tr!("common-favorites"), "star-filled", ["favorites", "favorites_on_map"]),
        (false, tr!("common-landmarks"), "map-pin-filled", ["landmarks", "landmarks_on_map"]),
    ] {
        if !sources.places.iter().any(|place| place.favorite == favorite) {
            continue;
        }
        let entry = |at: usize| {
            let place = sources.places.get(at).filter(|place| place.favorite == favorite)?;
            Some(Entry {
                label: &place.name,
                folders: &place.folders,
                asset: place.asset,
            })
        };
        let list = |id, icon, enabled| LongList {
            id,
            icon,
            enabled,
            version: Version::of(sources.generation, sources.places),
            entry: &entry,
        };
        menu::submenu(ui, p, icon, label, true, |ui| {
            scrolled(ui, |ui| {
                let chosen = list(ids[0], icon, sources.can_teleport).show(ui, p);
                if let Some(place) = chosen.and_then(|at| sources.places.get(at)) {
                    *action = Some(Action::Teleport {
                        asset: place.asset,
                        name: place.name.clone(),
                    });
                }
            });
            if !sources.can_show_map {
                return;
            }
            menu::submenu(ui, p, "map", tr!("common-show-on-map"), true, |ui| {
                scrolled(ui, |ui| {
                    let chosen = list(ids[1], "map", true).show(ui, p);
                    if let Some(place) = chosen.and_then(|at| sources.places.get(at)) {
                        *action = Some(Action::ShowOnMap(place.asset));
                    }
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, restores_focus};
    use crate::ui::options::Page;

    #[test]
    fn a_choice_that_acts_in_place_gives_the_keyboard_back() {
        let preset = Action::Environment(crate::ui::environment::EnvAction::Shared);
        assert!(restores_focus(false, Some(&preset)));
        // a menu command or a window's check row: no action of the palette's
        assert!(restores_focus(false, None));
        // their own window or question keeps it
        assert!(!restores_focus(false, Some(&Action::Preferences(Page::Graphics, 0))));
        assert!(!restores_focus(false, Some(&Action::ShowOnMap(uuid::Uuid::nil()))));
        let teleport = Action::Teleport {
            asset: uuid::Uuid::nil(),
            name: String::new(),
        };
        assert!(!restores_focus(false, Some(&teleport)));
        // a click outside: where it clicked
        assert!(!restores_focus(true, None));
    }

    /// Held down, the palette's key goes on to nothing else; the next press,
    /// of the same key too, is an ordinary one again.
    #[test]
    fn the_key_that_toggles_the_palette_repeats_for_nothing_else() {
        use crate::keybinds::Input;
        use winit::keyboard::KeyCode;
        let (space, a) = (Input::key(KeyCode::Space), Input::key(KeyCode::KeyA));
        let mut search = super::CommandSearch::default();
        assert!(!search.toggle_key_repeats(&space, true), "a Space held for something else");
        let ctx = egui::Context::default();
        for open in [true, false] {
            assert!(!search.toggle_key_repeats(&space, false));
            search.toggle(&ctx, false);
            search.toggled_by(space.clone());
            assert_eq!(search.is_open(), open);
            assert!(search.toggle_key_repeats(&space, true));
            assert!(!search.toggle_key_repeats(&a, true));
        }
        assert!(!search.toggle_key_repeats(&a, false));
        assert!(search.toggle_key_repeats(&space, true), "still held");
        assert!(!search.toggle_key_repeats(&space, false), "pressed again");
        assert!(!search.toggle_key_repeats(&space, true));
    }

    #[test]
    fn leaving_asks_first_from_the_palette() {
        use super::{BarAction, ask_first};
        let (mut bar, mut action) = (BarAction::Logout, None);
        ask_first(&mut bar, &mut action);
        assert!(matches!(bar, BarAction::None));
        assert_eq!(action, Some(Action::LogOut));
        let (mut bar, mut action) = (BarAction::TeleportHome, None);
        ask_first(&mut bar, &mut action);
        assert!(matches!(bar, BarAction::None));
        assert_eq!(action, Some(Action::TeleportHome));
        assert!(!restores_focus(false, action.as_ref()), "the question keeps it");
    }

    #[test]
    fn a_long_list_of_a_sub_menu_stays_inside_the_window() {
        let ctx = egui::Context::default();
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
            ..Default::default()
        };
        let mut height = 0.0;
        for _ in 0..3 {
            let _ = crate::ui::login::test_output(ctx.run_ui(input(), |ui| {
                super::scrolled(ui, |ui| {
                    for n in 0..80 {
                        ui.label(format!("place {n}"));
                    }
                });
                height = ui.min_rect().height();
            }));
        }
        assert!(height > 100.0 && height < 420.0, "{height}");
    }

    /// 80 landmarks searched in a window `height` tall, at the text size
    /// `font`: the palette, its landmarks in sight, and the height of a row.
    fn searched(height: f32, font: f32, query: &str, keys: &[egui::Key]) -> (egui::Rect, Vec<(String, egui::Rect)>, f32) {
        let mut run = crate::ui::widgets::elide_tests::Frames::new();
        run.screen_size.y = height;
        let ctx = run.ctx.clone();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, font);
        let p = theme.palette();
        let place = |n: u128| super::SavedPlace {
            name: format!("Kelpmere {n}"),
            asset: uuid::Uuid::from_u128(n + 1),
            favorite: false,
            folders: String::new(),
        };
        let places: Vec<_> = (0..80).map(place).collect();
        let sources = super::Sources {
            places: &places,
            can_teleport: true,
            ..Default::default()
        };
        let mut panels = super::Panels::from_settings(&crate::settings::Settings::default());
        let status = crate::ui::bars::islands::tests::status(false, false);
        let mut search = super::CommandSearch::default();
        search.toggle(&ctx, false);
        let mut frames = vec![vec![], vec![], vec![egui::Event::Text(query.to_owned())], vec![], vec![]];
        frames.extend(keys.iter().map(|key| {
            vec![egui::Event::Key {
                key: *key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]
        }));
        // (the list glides to the row lit)
        frames.extend(std::iter::repeat_n(vec![], 60));
        let mut texts = Vec::new();
        for events in frames {
            texts = run.run(events, |ui| {
                let _ = search.show(ui.ctx(), &p, &mut panels, &status, sources);
            });
        }
        let palette = ctx.memory(|m| m.area_rect(super::popup_id())).expect("the palette");
        let named = |name: &str| places.iter().any(|place| place.name == name);
        let rows: Vec<_> = texts.into_iter().filter(|t| named(&t.source)).map(|t| (t.source, t.rect)).collect();
        let row = rows.get(1).map_or(f32::NAN, |second| second.1.top() - rows[0].1.top());
        (palette, rows, row)
    }

    #[test]
    fn a_searched_list_ends_after_9_rows_or_inside_a_small_window() {
        for font in [1.0, 2.0] {
            let (palette, rows, row) = searched(1600.0, font, "kelpmere", &[]);
            // (over the list, the field)
            let tall = palette.height() / row;
            assert!(
                (9.0..12.0).contains(&tall) && rows.len() <= 9,
                "{font}: {tall} rows, {}",
                rows.len()
            );
            // the row the arrows light is brought into sight, whole
            let (palette, rows, _) = searched(1600.0, font, "kelpmere", &[egui::Key::ArrowUp]);
            let last = rows.iter().find(|(name, _)| name == "Kelpmere 79").expect("the last row, lit");
            assert!(palette.contains_rect(last.1), "{font}: {last:?} in {palette:?}");

            let height = 320.0 * font;
            let (palette, rows, row) = searched(height, font, "kelpmere", &[]);
            assert!(palette.bottom() <= height, "{font}: {palette:?}");
            assert!(
                palette.bottom() > height - row && !rows.is_empty(),
                "{font}: all of its room, {palette:?}"
            );
        }
        let (palette, rows, _) = searched(1600.0, 1.0, "kelpmere 42", &[]);
        assert!(rows.len() == 1 && palette.height() < 110.0, "a short list stays short: {palette:?}");
    }

    #[test]
    fn a_long_list_of_a_sub_menu_ends_after_16_whole_rows_or_inside_a_small_window() {
        for (window, font, most) in [(1600.0, 1.0, 16.0), (1600.0, 2.0, 16.0), (400.0, 1.0, 10.0)] {
            let mut run = crate::ui::widgets::elide_tests::Frames::new();
            run.screen_size.y = window;
            let ctx = run.ctx.clone();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, font);
            let p = theme.palette();
            let (mut open, mut height, mut row) = (true, 0.0, 0.0);
            for _ in 0..4 {
                run.run(vec![], |ui| {
                    super::menu::popup_at(ui.ctx(), egui::Id::unique("places"), egui::pos2(40.0, 40.0), &mut open, &p, |ui| {
                        super::scrolled(ui, |ui| {
                            for n in 0..80 {
                                super::menu::item(ui, &p, "", &format!("Kelpmere {n}"));
                            }
                            row = ui.min_rect().height() / 80.0;
                        });
                        height = ui.min_rect().height();
                    });
                });
            }
            assert!((height / row - most).abs() < 0.01, "{window}, {font}: {} rows", height / row);
        }
    }

    /// The palette open in a window, over `places`, as the app shows it.
    struct Bench {
        run: crate::ui::widgets::elide_tests::Frames,
        search: super::CommandSearch,
        panels: super::Panels,
        /// `Settings::command_search_menus`.
        menus: bool,
        /// What it ran, its toggle apart.
        ran: Vec<Action>,
    }

    impl Bench {
        fn new(menus: bool) -> Self {
            let run = crate::ui::widgets::elide_tests::Frames::new();
            crate::theme::Theme::default().apply(&run.ctx, 1.0);
            let mut search = super::CommandSearch::default();
            search.toggle(&run.ctx, false);
            let mut bench = Self {
                run,
                search,
                panels: super::Panels::from_settings(&crate::settings::Settings::default()),
                menus,
                ran: Vec::new(),
            };
            bench.frames(vec![]);
            bench
        }

        /// A frame of `events` and three more; the texts of the last.
        fn frames(&mut self, events: Vec<egui::Event>) -> Vec<String> {
            let p = crate::theme::Theme::default().palette();
            let status = crate::ui::bars::islands::tests::status(false, false);
            let mut texts = Vec::new();
            for events in [events, vec![], vec![], vec![]] {
                let sources = super::Sources {
                    menus: self.menus,
                    ..Default::default()
                };
                let Self {
                    run,
                    search,
                    panels,
                    menus,
                    ran,
                } = self;
                texts = run.run(events, |ui| {
                    if search.is_open() {
                        match search.show(ui.ctx(), &p, panels, &status, sources) {
                            (_, Some(Action::ShowMenus(on))) => *menus = on,
                            (super::BarAction::None, action) => ran.extend(action),
                            _ => panic!("a command ran"),
                        }
                    }
                });
            }
            // (an icon not loaded is drawn as its name)
            let icon = |text: &str| text.is_empty() || text == "menu-2-filled";
            texts.into_iter().map(|t| t.source).filter(|text| !icon(text)).collect()
        }

        fn key(&mut self, key: egui::Key) -> Vec<String> {
            self.frames(vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }])
        }

        /// A press and its release there, twice for a double click.
        fn click(&mut self, pos: egui::Pos2, times: usize) -> Vec<String> {
            let press = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let mut texts = self.frames(vec![egui::Event::PointerMoved(pos)]);
            for _ in 0..times {
                self.frames(vec![press(true)]);
                texts = self.frames(vec![press(false)]);
            }
            texts
        }

        fn focus(&self) -> Option<egui::Id> {
            self.run.ctx.memory(|m| m.focused())
        }

        fn height(&self) -> f32 {
            let palette = self.run.ctx.memory(|m| m.area_rect(super::popup_id()));
            palette.expect("the palette").height()
        }
    }

    /// The palette opens as its field alone; its menus stand under it once
    /// they are asked for, and a search finds the same either way.
    #[test]
    fn the_menus_show_under_the_empty_field_only_when_asked_for() {
        let found = [false, true].map(|menus| {
            let mut bench = Bench::new(menus);
            let texts = bench.frames(vec![]);
            let preferences = texts.iter().any(|text| text == super::tr!("common-preferences"));
            assert_eq!(preferences, menus, "{texts:?}");
            if !menus {
                assert_eq!(texts, [super::tr!("command-search-title")], "the field alone");
                assert!(bench.height() < 50.0, "nothing under it: {}", bench.height());
                bench.key(egui::Key::Enter);
                bench.key(egui::Key::ArrowDown);
                assert!(bench.search.is_open() && bench.ran.is_empty(), "Enter has nothing to run");
            }
            bench.frames(vec![egui::Event::Text("e".into())]);
            bench.search.listed()
        });
        assert!(!found[0].is_empty(), "the search finds something");
        assert_eq!(found[0], found[1]);
    }

    #[test]
    fn the_toggle_and_the_clear_button_keep_their_places_and_the_keyboard() {
        let mut bench = Bench::new(false);
        let field = bench.focus().expect("the field has the keyboard");
        let rect = |bench: &Bench, id: egui::Id| bench.run.ctx.read_response(id).map(|r| r.rect);
        let right = rect(&bench, field).expect("the field").right();
        let toggle = egui::pos2(right + 13.0, rect(&bench, field).unwrap().center().y);
        bench.click(toggle, 1);
        assert!(bench.menus, "shown");
        assert_eq!(bench.focus(), Some(field), "the next letter is a query");
        bench.click(toggle, 1);
        assert!(!bench.menus, "hidden again");

        // under a text it has nothing to show, and stays where it was
        bench.frames(vec![egui::Event::Text("e".into())]);
        assert_eq!(rect(&bench, field).unwrap().right(), right);
        bench.click(toggle, 1);
        assert!(!bench.menus && bench.search.is_open());
        // two clicks on the clear button empty the field, and flip nothing
        let clear = rect(&bench, field.with("clear")).expect("the clear button");
        assert!(!clear.contains(toggle) && clear.right() <= right);
        let texts = bench.click(clear.center(), 2);
        assert_eq!(texts, [super::tr!("command-search-title")], "empty, the menus still hidden");
        assert!(!bench.menus && bench.search.is_open());
        assert_eq!(bench.focus(), Some(field));

        // Tab reaches the toggle: Enter is its own there
        bench.key(egui::Key::Tab);
        let there = bench.focus();
        assert!(there.is_some() && there != Some(field), "{there:?}");
        bench.key(egui::Key::Enter);
        assert!(bench.menus);
        bench.key(egui::Key::Enter);
        assert!(!bench.menus);
        assert_eq!(bench.focus(), there, "it keeps the keyboard");
        assert!(bench.ran.is_empty() && bench.search.is_open());
    }

    #[test]
    fn the_chat_bar_takes_the_keyboard_back_once_after_escape() {
        let ctx = egui::Context::default();
        let mut search = super::CommandSearch::default();
        search.toggle(&ctx, true);
        search.dismiss(&ctx);
        assert!(search.take_chat_refocus());
        assert!(!search.take_chat_refocus());
        search.toggle(&ctx, false);
        search.dismiss(&ctx);
        assert!(!search.take_chat_refocus(), "opened elsewhere");
        // dismissed, then opened again before a frame is drawn
        search.toggle(&ctx, true);
        search.dismiss(&ctx);
        search.toggle(&ctx, false);
        assert!(!search.take_chat_refocus(), "the palette open again keeps the keyboard");
        // and the bar it left still gets it back from that one
        search.dismiss(&ctx);
        assert!(search.take_chat_refocus());
        // the viewer's window losing the focus with nothing open
        search.dismiss(&ctx);
        assert!(!search.take_chat_refocus());
    }
}
