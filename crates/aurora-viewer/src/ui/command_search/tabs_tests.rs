//! The palette with a world: its tabs, the words that open them, and what
//! Enter does on what it finds in the inventory, with the made-up one of
//! `demo`.

use super::kinds::{Kind, LEAD};
use super::*;
use crate::settings::Settings;
use crate::ui::options::OptionsUi;
use crate::world::World;
use crate::world::env_select::{SettingsCatalog, SettingsChoice};
use egui::{Event, Key, Modifiers, Pos2, Rect, Vec2};
use std::sync::Arc;

fn world(more: usize) -> World {
    let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    for event in crate::demo::events() {
        world.apply(event);
    }
    demo::seed(&mut world, more);
    world
}

/// The palette open in a window, over a world.
struct Bench {
    ctx: egui::Context,
    p: Palette,
    panels: Panels,
    settings: Settings,
    options: OptionsUi,
    search: CommandSearch,
    world: World,
    size: Vec2,
    menus: bool,
    places: Vec<SavedPlace>,
    environments: SettingsCatalog,
    time: f64,
    action: Option<Action>,
    shapes: Vec<egui::Shape>,
    /// What a screen reader is told the things shown are called, once it is
    /// asked for (`enable_accesskit`).
    said: Vec<String>,
}

impl Bench {
    fn new() -> Self {
        Self::over(world(0))
    }

    fn over(world: World) -> Self {
        let settings = Settings::default();
        let ctx = egui::Context::default();
        let mut search = CommandSearch::default();
        search.toggle(&ctx, false);
        // (no button acts on the computer the tests run on)
        let mut options = OptionsUi::default();
        options.stand_in = Some(Vec::new());
        let mut bench = Self {
            ctx,
            p: crate::theme::Theme::default().palette(),
            panels: Panels::from_settings(&settings),
            settings,
            options,
            search,
            world,
            size: Vec2::new(1600.0, 900.0),
            menus: false,
            places: Vec::new(),
            environments: SettingsCatalog::default(),
            time: 0.0,
            action: None,
            shapes: Vec::new(),
            said: Vec::new(),
        };
        bench.settle();
        bench
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.time += 1.0 / 60.0;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.time),
            focused: true,
            events,
            ..Default::default()
        };
        let status = crate::ui::bars::islands::tests::status(false, false);
        let out = crate::ui::login::test_output(self.ctx.run_ui(input, |ui| {
            if !self.search.is_open() {
                return;
            }
            let preferences = Preferences {
                settings: &mut self.settings,
                state: &mut self.options,
            };
            let sources = Sources {
                places: &self.places,
                environments: Some(&self.environments),
                can_teleport: true,
                can_show_map: true,
                menus: self.menus,
                ..Default::default()
            };
            let (panels, world) = (&mut self.panels, Some(&self.world));
            let shown = self
                .search
                .show_in(world, ui.ctx(), &self.p, panels, &status, sources, Some(preferences));
            self.action = shown.1.or(self.action.take());
        }));
        self.shapes = out.shapes.into_iter().map(|s| s.shape).collect();
        let nodes = out.platform_output.accesskit_update.into_iter().flat_map(|update| update.nodes);
        self.said = nodes.filter_map(|(_, node)| node.label().map(str::to_owned)).collect();
    }

    fn idle(&mut self, frames: usize) {
        for _ in 0..frames {
            self.frame(Vec::new());
        }
    }

    /// Frames until the inventory is read and searched.
    fn settle(&mut self) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let mut still = 0;
        while still < 5 && self.search.is_open() {
            assert!(std::time::Instant::now() < until, "the inventory is never searched");
            let unread = self.search.names.is_unread() && !self.world.rlva.has("showinv");
            still = if unread || self.search.list.is_waiting() { 0 } else { still + 1 };
            self.idle(1);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// Frames until the places are listed: many are, on another thread.
    fn list_places(&mut self) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            let sources = Sources {
                places: &self.places,
                ..Default::default()
            };
            if !self.search.saved.stirs(&sources) {
                return;
            }
            assert!(std::time::Instant::now() < until, "the places are never listed");
            self.idle(1);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn type_in(&mut self, text: &str) {
        self.frame(vec![Event::Text(text.to_owned())]);
        self.settle();
    }

    /// Nothing typed, and no tab open.
    fn clear(&mut self) {
        self.frame(stroke(Key::A, Modifiers::COMMAND).to_vec());
        self.press(Key::Backspace);
        self.press(Key::Backspace);
        assert_eq!((self.search.list.query(), self.search.list.tab()), ("", None));
    }

    fn press(&mut self, key: Key) {
        self.press_with(key, Modifiers::NONE);
    }

    fn press_with(&mut self, key: Key, modifiers: Modifiers) {
        self.frame(stroke(key, modifiers).to_vec());
        self.settle();
    }

    fn click(&mut self, at: Pos2) {
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(at)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]);
        self.settle();
    }

    /// Long enough for the next press to answer a question.
    fn wait(&mut self) {
        self.idle(40);
    }

    fn lit(&self) -> String {
        self.search.lit().unwrap_or_default()
    }

    fn tab(&self) -> Option<Kind> {
        self.search.list.tab()
    }

    fn names(&self) -> Vec<String> {
        self.search.list.names()
    }

    fn text_at(&self, text: &str) -> Option<Pos2> {
        find(&self.shapes, text)
    }

    fn palette(&self) -> Rect {
        self.ctx.memory(|m| m.area_rect(popup_id())).expect("the palette")
    }
}

/// The middle of the first text `text` among `shapes`.
fn find(shapes: &[egui::Shape], text: &str) -> Option<Pos2> {
    shapes.iter().find_map(|shape| match shape {
        egui::Shape::Text(t) if t.galley.text() == text => Some(t.pos + t.galley.size() / 2.0),
        egui::Shape::Vec(inner) => find(inner, text),
        _ => None,
    })
}

fn place(name: &str) -> SavedPlace {
    SavedPlace {
        name: name.to_owned(),
        asset: Uuid::from_u128(1),
        favorite: false,
        folders: String::new(),
    }
}

#[test]
fn the_tabs_come_with_the_first_letter_and_the_tab_key_goes_round_them() {
    let mut b = Bench::new();
    b.places = vec![place("Night Harbour")];
    let all = tr!("common-all");
    assert!(b.text_at(all).is_none() && b.palette().height() < 50.0, "the field alone");
    b.menus = true;
    b.idle(3);
    assert!(b.text_at(all).is_none() && b.palette().height() > 100.0, "the menus, no tabs");
    b.menus = false;
    b.type_in("night");
    assert!(b.text_at(all).is_some());
    let counts = b.search.list.counts();
    for kind in [Kind::Places, Kind::Inventory] {
        let count = counts[kind.index()];
        assert!(count > 0, "{kind:?}");
        assert!(b.text_at(&format!("{} {count}", kind.name())).is_some(), "{kind:?}");
    }
    let shown: Vec<Kind> = Kind::ALL.into_iter().filter(|kind| counts[kind.index()] > 0).collect();
    for kind in &shown {
        b.press(Key::Tab);
        assert_eq!(b.tab(), Some(*kind));
        assert!(!b.names().is_empty(), "{kind:?}");
    }
    b.press(Key::Tab);
    assert_eq!(b.tab(), None, "round to All");
    b.press_with(Key::Tab, Modifiers::SHIFT);
    assert_eq!(b.tab(), shown.last().copied());
    // the keyboard never left the field
    b.type_in("x");
    assert_eq!(b.search.list.query(), "nightx");
    assert_eq!(b.tab(), shown.last().copied(), "the open tab stays, empty as it is");
}

/// Under the tabs too the list ends after 9 rows, and stays in the window.
#[test]
fn a_tab_lists_9_rows_and_scrolls_the_rest() {
    let mut b = Bench::new();
    for (window, least, most) in [(3000.0, 9.0, 12.0), (700.0, 3.0, 12.0)] {
        b.size.y = window;
        b.type_in(":inv ");
        b.idle(20);
        assert_eq!(b.tab(), Some(Kind::Inventory));
        assert!(b.names().len() > 40);
        let rows = b.palette().height() / b.search.list.row_h;
        assert!((least..most).contains(&rows), "{window}: {rows} rows");
        assert!(b.palette().bottom() <= window, "{window}: {:?}", b.palette());
        b.press(Key::Backspace);
    }
}

#[test]
fn all_shows_the_best_one_and_a_few_of_each_kind() {
    let mut b = Bench::new();
    // (two kinds in every language: one alone is listed whole, without a heading)
    let names = ["Night Harbour", "Night Market", "Night Pier", "Night Quay"];
    let places = (1..).zip(names).map(|(n, name)| SavedPlace {
        asset: Uuid::from_u128(n),
        ..place(name)
    });
    b.places = places.collect();
    b.type_in("night hat");
    assert_eq!(b.names().first().map(String::as_str), Some("Night Hat"));
    b.clear();
    b.type_in("night");
    let heads = b.search.list.heads();
    assert!(
        [Kind::Places, Kind::Inventory]
            .iter()
            .all(|kind| heads.iter().any(|(_, k)| k == kind))
    );
    for (n, (at, kind)) in heads.iter().enumerate() {
        let end = heads.get(n + 1).map_or(b.names().len(), |(next, _)| *next);
        assert!(end - at <= kind.few(), "{kind:?}");
    }
    let count = b.search.list.counts()[Kind::Inventory.index()];
    let way = b.text_at(&tr!("command-search-in-all", count = count));
    b.click(way.expect("the way to all of them"));
    assert_eq!(b.tab(), Some(Kind::Inventory));
    assert_eq!(b.names().len(), count);
}

/// "rendering": a setting comes before the keys "Rendering type: …".
#[test]
fn a_row_of_keys_comes_last_under_the_tabs_too() {
    let word = tr!("common-rendering");
    let mut b = Bench::new();
    b.type_in(word);
    let query = rank::Query::new(word);
    let fits = b.search.list.series().into_iter().filter(|(name, _)| {
        let fit = query.fit(&rank::Text::new(name, "", ""));
        fit.is_some_and(|fit| fit.tier <= rank::Tier::Words)
    });
    let keys: Vec<bool> = fits.map(|(_, binding)| binding).collect();
    assert!(keys.is_sorted(), "{keys:?}");
    assert!(keys.contains(&false) && keys.contains(&true), "both are found: {keys:?}");
}

/// Under All a word of a setting's help does not push away what is called
/// that; the setting is found in its tab all the same.
#[test]
fn a_setting_found_by_its_help_alone_waits_in_its_tab() {
    let word = match aurora_i18n::language() {
        "fr" => "thème",
        "ja" => "地図",
        _ => "fps",
    };
    let mut b = Bench::new();
    b.places = vec![place(&format!("Club {word}"))];
    b.type_in(word);
    assert!(b.names().contains(&format!("Club {word}")));
    assert_eq!(b.search.list.described(), Vec::<String>::new());
    b.clear();
    b.type_in(&format!(":pref {word}"));
    assert_eq!(b.tab(), Some(Kind::Settings));
    assert!(!b.search.list.described().is_empty());
    // also where nothing else than settings is found
    b.clear();
    b.places.clear();
    b.idle(60);
    b.type_in(word);
    let counts = b.search.list.counts();
    assert_eq!((counts[Kind::Places.index()], counts[Kind::Inventory.index()]), (0, 0), "{word}");
    assert!(!b.names().is_empty(), "{word}: some are called so");
    assert_eq!(b.search.list.described(), Vec::<String>::new());
    assert!(counts[Kind::Settings.index()] > b.names().len(), "their tab has the others");
}

/// The commands come before what others named, on the top row too.
#[test]
fn a_command_comes_before_own_things_with_the_word() {
    let sit = tr!("ui-bars-sit-on-ground");
    let word = sit.split(' ').next().expect("a word");
    let mut b = Bench::new();
    b.places = vec![place(&format!("{word} a"))];
    b.type_in(word);
    // (the word may start another command too)
    let first = b.search.list.first_key();
    assert!(first.starts_with("menu:"), "{first}");
}

#[test]
fn a_word_after_a_colon_opens_its_tab_and_backspace_leaves_it() {
    for kind in Kind::ALL {
        for word in kind.words() {
            let mut b = Bench::new();
            b.type_in(&format!("{LEAD}{word}"));
            assert_eq!(b.tab(), None, "{word}: it may go on");
            assert_eq!(b.lit(), kind.name(), "{word}");
            b.type_in(" ");
            assert_eq!((b.tab(), b.search.list.query()), (Some(kind), ""), "{word}");
            b.press(Key::Backspace);
            assert_eq!(b.tab(), None, "{word}");
            assert!(b.search.is_open());
        }
    }
    let mut b = Bench::new();
    b.type_in(":i winter hat");
    assert_eq!((b.tab(), b.search.list.query()), (Some(Kind::Inventory), "winter hat"));
    assert_eq!(b.names(), ["Winter Hat"]);
    // another word from there
    b.frame(stroke(Key::A, Modifiers::COMMAND).to_vec());
    b.type_in(":pref ");
    assert_eq!(b.tab(), Some(Kind::Settings));
    // later in the text it is a letter as any other
    b.clear();
    b.type_in("a:inv ");
    assert_eq!((b.tab(), b.search.list.query()), (None, "a:inv "));
}

#[test]
fn a_colon_alone_lists_the_tabs_and_enter_opens_the_lit_one() {
    let mut b = Bench::new();
    b.type_in(":");
    let all: Vec<&str> = Kind::ALL.into_iter().map(Kind::name).collect();
    assert_eq!(b.names(), all);
    for kind in Kind::ALL {
        assert!(b.text_at(&kind.typed()).is_some(), "{kind:?}: what is typed for it");
    }
    b.press(Key::ArrowDown);
    b.press(Key::Enter);
    assert_eq!((b.tab(), b.search.list.query()), (Some(Kind::Places), ""));
    assert!(b.search.is_open() && b.action.is_none());
    // two words start so: they are listed until one is left
    b.clear();
    b.type_in(":p ");
    assert_eq!(b.tab(), None);
    assert_eq!(b.names(), [Kind::Settings.name(), Kind::Places.name()]);
    // the Tab key goes on from there, without the word
    b.press(Key::Tab);
    assert_eq!((b.tab(), b.search.list.query()), (Some(Kind::Settings), ""));
}

/// A name is found as it is written, typed or pasted, in All and in its tab.
#[test]
fn a_name_that_starts_with_a_colon_is_found() {
    let mut world = world(0);
    let (club, dress) = (":: Club ::", ":Moon: Dress");
    world.inventory.items.get_mut(&demo::item(1, 0)).expect("a dress").name = dress.to_owned();
    let mut b = Bench::over(world);
    b.places = vec![place(club)];
    b.idle(60);
    for (name, kind) in [(club, Kind::Places), (dress, Kind::Inventory)] {
        for tab in [None, Some(kind)] {
            b.clear();
            if let Some(kind) = tab {
                b.type_in(&format!("{LEAD}{} ", kind.words()[0]));
                assert_eq!(b.tab(), tab);
            }
            b.type_in(name);
            assert_eq!((b.tab(), b.search.list.query()), (tab, name));
            assert_eq!(b.names(), [name], "{tab:?}");
            // letter by letter too: the tabs are listed only while a word of
            // theirs may come
            b.frame(stroke(Key::A, Modifiers::COMMAND).to_vec());
            for letter in name.chars() {
                b.type_in(&letter.to_string());
            }
            assert_eq!((b.tab(), b.names()), (tab, vec![name.to_owned()]));
        }
    }
    // the Tab key keeps it
    b.clear();
    b.type_in(dress);
    b.press(Key::Tab);
    assert_eq!((b.tab(), b.search.list.query()), (Some(Kind::Inventory), dress));
}

/// An item called as a word a command is looked for with waits behind it;
/// one called as nothing else is stays first.
#[test]
fn an_item_of_one_word_leaves_enter_to_the_command() {
    let sit = tr!("ui-bars-sit-on-ground");
    let word = sit.split(' ').next().expect("a word");
    let mut world = world(0);
    for (item, name) in [(demo::item(1, 29), word), (demo::item(1, 28), "Zyzzyva")] {
        world.inventory.items.get_mut(&item).expect("an item").name = name.to_owned();
    }
    let mut b = Bench::over(world);
    b.type_in(word);
    let first = b.search.list.first_key();
    assert!(first.starts_with("menu:"), "{first}");
    assert!(b.names().iter().any(|name| name == word), "the item is listed too");
    b.clear();
    b.type_in("zyzzyva");
    assert_eq!(b.names(), ["Zyzzyva"]);
}

#[test]
fn enter_adds_clothing_and_takes_off_what_is_worn() {
    let mut b = Bench::new();
    b.type_in("winter jacket");
    b.press(Key::Enter);
    assert_eq!(b.action, Some(Action::Item(demo::item(2, 3), ItemDo::Add)));
    let mut b = Bench::new();
    b.type_in("silk jacket");
    // (the lit row says what Enter does, the others that they are worn)
    let off = tr!("command-search-enter-does", action = tr!("ui-appearance-gallery-take-off"));
    assert!(b.text_at(&off).is_some());
    b.press(Key::Enter);
    assert_eq!(b.action, Some(Action::Item(demo::item(6, 3), ItemDo::TakeOff)));
}

#[test]
fn ctrl_enter_shows_the_item_in_inventory() {
    let mut b = Bench::new();
    b.type_in("winter jacket");
    b.press_with(Key::Enter, Modifiers::COMMAND);
    assert_eq!(b.action, Some(Action::Item(demo::item(2, 3), ItemDo::Show)));
}

#[test]
fn what_replaces_something_worn_asks_for_enter_twice() {
    let mut b = Bench::new();
    b.type_in("night skin");
    // Enter held down asks, and does not answer
    for n in 0..90 {
        b.frame(vec![Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: n > 0,
            modifiers: Modifiers::NONE,
        }]);
    }
    let [_, let_go] = stroke(Key::Enter, Modifiers::NONE);
    b.frame(vec![let_go]);
    assert_eq!(b.action, None, "asked");
    assert!(b.search.is_open());
    // nor does it after another key
    b.press(Key::ArrowDown);
    b.press(Key::ArrowUp);
    assert_eq!(b.lit(), "Night Skin");
    b.press(Key::Enter);
    assert_eq!(b.action, None, "asked again");
    // Escape takes the question back, and leaves the list
    b.wait();
    b.press(Key::Escape);
    assert!(b.search.is_open());
    b.press(Key::Enter);
    // a double one only asks
    b.press(Key::Enter);
    assert_eq!(b.action, None, "asked again");
    b.wait();
    b.press(Key::Enter);
    assert_eq!(b.action, Some(Action::Item(demo::item(1, 9), ItemDo::Add)));
}

#[test]
fn enter_waits_for_the_inventory_and_takes_what_was_typed() {
    let mut b = enter_while_it_is_searched();
    b.search.names.held = false;
    b.settle();
    assert_eq!(b.action, Some(Action::Item(demo::item(2, 11), ItemDo::Add)));
}

/// "winter hat" and Enter, with the answer of the thread still held back.
fn enter_while_it_is_searched() -> Bench {
    let mut b = Bench::new();
    b.search.names.held = true;
    b.frame(vec![Event::Text("winter hat".into())]);
    b.frame(stroke(Key::Enter, Modifiers::NONE).to_vec());
    b.idle(5);
    assert!(b.action.is_none() && b.search.list.is_waiting());
    b
}

/// The rows of the last search stay in view meanwhile: the pointer that goes
/// over them chooses none for it.
#[test]
fn an_enter_that_waits_takes_the_first_row_wherever_the_pointer_goes() {
    let mut b = Bench::new();
    b.type_in(":inv ");
    b.type_in("ha");
    let [first, second] = [0, 1].map(|n| b.names()[n].clone());
    assert_eq!((first.as_str(), second.as_str()), ("Star Hat", "Silk Hat"));
    let at = b.text_at(&second).expect("the second row");
    b.search.names.held = true;
    b.frame(vec![Event::Text("t".into())]);
    b.frame(stroke(Key::Enter, Modifiers::NONE).to_vec());
    for right in [0.0, 4.0, 8.0] {
        b.frame(vec![Event::PointerMoved(at + Vec2::new(right, 0.0))]);
    }
    assert!(b.action.is_none() && b.search.list.is_waiting());
    assert!(b.text_at(&second).is_some(), "still in view");
    b.search.names.held = false;
    b.settle();
    assert_eq!(b.action, Some(Action::Item(demo::item(8, 11), ItemDo::Add)));
}

/// Nor does it answer what a click on a row asks.
#[test]
fn a_click_takes_the_place_of_an_enter_that_waits() {
    let mut b = Bench::new();
    b.type_in(":inv ");
    b.type_in("ski");
    let name = b.names()[1].clone();
    let at = b.text_at(&name).expect("the second row");
    b.search.names.held = true;
    b.frame(vec![Event::Text("n".into())]);
    b.frame(stroke(Key::Enter, Modifiers::NONE).to_vec());
    b.frame(vec![Event::PointerMoved(at)]);
    for pressed in [true, false] {
        b.frame(vec![Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }]);
    }
    b.wait();
    let asks = tr!("command-search-again-item", name = "Beach Skin".to_owned());
    assert!(b.text_at(&asks).is_some(), "{name}");
    b.search.names.held = false;
    b.settle();
    assert_eq!((b.action.as_ref(), b.search.is_open()), (None, true));
}

/// Of two copies of one environment, the one of the row.
#[test]
fn an_environment_is_shown_by_its_own_item() {
    let mut b = Bench::new();
    let copy = |n: u128, name: &str| SettingsChoice {
        item: Uuid::from_u128(n),
        asset: Uuid::from_u128(77),
        name: name.into(),
    };
    b.environments.sky = vec![copy(1, "Qxz clear"), copy(2, "Qxz night")];
    b.idle(60);
    for (name, item) in [("qxz clear", 1), ("qxz night", 2)] {
        b.clear();
        b.type_in(name);
        b.press_with(Key::Enter, Modifiers::COMMAND);
        assert_eq!(b.action.take(), Some(Action::ShowEnvironment(Uuid::from_u128(item))), "{name}");
        if !b.search.is_open() {
            b.search.toggle(&b.ctx.clone(), false);
            b.settle();
        }
    }
}

/// The answer may come while another window has the keyboard.
#[test]
fn an_enter_that_waits_ends_when_the_window_is_left() {
    let mut b = enter_while_it_is_searched();
    b.search.window_left(&b.ctx);
    b.search.names.held = false;
    b.settle();
    assert_eq!((b.action.as_ref(), b.search.is_open()), (None, true));
    assert_eq!(b.names().first().map(String::as_str), Some("Winter Hat"));
}

/// Nor does it run behind the help, or as the help closes.
#[test]
fn an_enter_that_waits_ends_when_the_help_opens() {
    let mut b = enter_while_it_is_searched();
    let button = b.ctx.memory(|m| m.focused()).expect("the keyboard").with("help");
    let at = b.ctx.read_response(button).expect("its button").rect.center();
    b.click(at);
    assert!(b.text_at(tr!("command-search-help-finds")).is_some());
    b.search.names.held = false;
    b.press(Key::Escape);
    assert!(b.text_at(tr!("command-search-help-finds")).is_none());
    assert_eq!((b.action.as_ref(), b.search.is_open()), (None, true));
    assert_eq!(b.names().first().map(String::as_str), Some("Winter Hat"));
}

/// The sentence names what goes: with something else worn there since, the
/// next Enter asks about that.
#[test]
fn a_question_ends_when_something_else_is_worn_there() {
    let mut b = Bench::new();
    b.type_in("night skin");
    b.press(Key::Enter);
    let asks = |b: &Bench, name: &str| b.text_at(&tr!("command-search-again-item", name = name.to_owned())).is_some();
    assert!(asks(&b, "Beach Skin"));
    let inv = &mut b.world.inventory;
    let cof = crate::world::appearance::cof(inv).expect("what is worn");
    let mut links = inv.folders[&cof].items.iter().copied();
    let link = links.find(|id| inv.items[id].asset_id == demo::item(0, 9)).expect("its link");
    inv.items.get_mut(&link).expect("its link").asset_id = demo::item(2, 9);
    b.wait();
    assert!(!asks(&b, "Beach Skin") && !asks(&b, "Winter Skin"));
    b.press(Key::Enter);
    assert_eq!(b.action, None, "asked anew");
    assert!(asks(&b, "Winter Skin"));
    b.wait();
    b.press(Key::Enter);
    assert_eq!(b.action, Some(Action::Item(demo::item(1, 9), ItemDo::Add)));
}

/// Used often, it stands above the menus with its name and folders.
#[test]
fn a_hidden_inventory_takes_its_things_from_what_is_used_often() {
    let mut b = Bench::new();
    b.menus = true;
    b.search.usage.record(&names::key(demo::item(1, 11)), usage::now());
    b.clear();
    b.idle(3);
    assert!(b.names().iter().any(|name| name == "Night Hat"), "{:?}", b.names());
    b.world.rlva_configure(true);
    b.world.rlva_console_input("@showinv=n");
    b.idle(1);
    assert!(!b.names().iter().any(|name| name == "Night Hat"));
}

#[test]
fn a_hidden_inventory_has_no_tab_and_is_never_found() {
    let mut b = Bench::new();
    b.type_in("night");
    b.world.rlva_configure(true);
    b.world.rlva_console_input("@showinv=n");
    b.settle();
    assert_eq!(b.search.list.counts()[Kind::Inventory.index()], 0);
    assert!(b.text_at(Kind::Inventory.name()).is_none());
    assert!(!b.names().iter().any(|name| name == "Night Hat"));
    b.clear();
    b.type_in(":");
    assert!(!b.names().iter().any(|name| name == Kind::Inventory.name()));
    b.type_in("inv ");
    assert_eq!(b.tab(), None, "its word opens nothing");
}

/// The demo's grid lists each folder as it knows it, soon after the login:
/// the made-up things stay.
#[test]
fn the_made_up_inventory_outlasts_a_listing_of_every_folder() {
    let mut world = world(0);
    let before = world.inventory.items.len();
    let folders = world.inventory.folders.values().filter(|f| !f.library).map(|f| f.info.id).collect();
    let ask = aurora_net::NetCommand::FetchInventory {
        folders,
        owner: world.agent_id,
        library: false,
    };
    for mut event in crate::demo::demo_reply(&ask) {
        if let aurora_net::NetEvent::InventoryContents(listings) = &mut event {
            for listing in listings {
                crate::world::inventory::demo::keep_live_listing(&world.inventory, listing);
                demo::keep(&world, listing);
            }
        }
        world.apply(event);
    }
    assert!(world.inventory.items.len() >= before);
    let mut b = Bench::over(world);
    b.type_in("night");
    let counts = b.search.list.counts();
    assert!(counts[Kind::Inventory.index()] > 20, "{counts:?}");
}

/// The frames of a search in a large inventory. Its times are for a build
/// with optimizations; run it by its name.
#[test]
#[ignore = "takes long, prints times"]
fn a_hundred_thousand_items() {
    let mut b = Bench::over(world(100_000));
    let mut slowest = 0.0f64;
    let mut timed = |b: &mut Bench, events: Vec<Event>| {
        let started = std::time::Instant::now();
        b.frame(events);
        slowest = slowest.max(started.elapsed().as_secs_f64() * 1000.0);
        std::thread::sleep(std::time::Duration::from_millis(4));
    };
    for letter in "night dress".chars() {
        timed(&mut b, vec![Event::Text(letter.to_string())]);
        for _ in 0..20 {
            timed(&mut b, Vec::new());
        }
    }
    b.settle();
    println!("typing {slowest:.2} ms");
    assert!(b.search.list.counts()[Kind::Inventory.index()] > 300);
}

/// A result and a timer stand over all kinds, with what is found under them
/// as ever; a tab lists its own things only.
#[test]
fn an_answer_stands_over_all_kinds_and_in_no_tab() {
    let mut b = Bench::new();
    b.ctx.enable_accesskit();
    b.places = vec![place("1+1"), place("t")];
    let started = std::time::Instant::now();
    b.search
        .timers
        .start(std::time::Duration::from_secs(3600), "bread".to_owned(), started);
    for (typed, answer) in [("1+1", "= 2"), ("t", "bread")] {
        b.type_in(typed);
        assert_eq!(b.names()[..2], [answer, typed], "the answer, then the best one found");
        assert_eq!(b.lit(), answer);
        assert!(
            b.said.iter().any(|name| name == answer),
            "a screen reader has its name: {:?}",
            b.said
        );
        let heads: Vec<usize> = b.search.list.heads().iter().map(|(before, _)| *before).collect();
        assert!(heads.iter().all(|before| *before >= 2), "{typed}: {heads:?}");
        while b.tab() != Some(Kind::Places) {
            b.press(Key::Tab);
        }
        // (a command that starts with a "t" may be there too)
        let names = b.names();
        assert_eq!((names[0].as_str(), b.lit().as_str()), (typed, typed));
        assert!(!names.iter().any(|name| name == answer), "{typed}: {names:?}");
        let counted = b.search.list.counts()[Kind::Places.index()];
        assert_eq!(counted, names.len(), "{typed}: it counts in no tab");
        // (the time left is read again, and brings none here)
        b.idle(60);
        assert_eq!(b.names(), names);
        b.clear();
    }
    b.type_in("1+1");
    b.press(Key::Enter);
    assert!(matches!(b.action, Some(Action::Copy { .. })), "{:?}", b.action);
}

/// The help from an open tab: its keys leave the tab alone, Escape comes back
/// to it, and a word chosen is looked for among all kinds.
#[test]
fn the_help_keeps_the_open_tab_until_a_word_is_chosen() {
    let about = |b: &Bench| b.text_at(tr!("command-search-help-finds")).is_some();
    let mut b = Bench::new();
    b.type_in(":inv ");
    assert_eq!(b.tab(), Some(Kind::Inventory));
    let field = b.ctx.memory(|m| m.focused());
    b.type_in("?");
    assert!(about(&b) && b.text_at(tr!("common-all")).is_none(), "in place of the tabs");
    b.press(Key::Tab);
    assert!(about(&b) && b.tab() == Some(Kind::Inventory));
    assert_eq!(b.ctx.memory(|m| m.focused()), field, "the field keeps the keyboard");
    b.press(Key::Escape);
    assert!(!about(&b) && b.search.is_open());
    assert_eq!((b.search.list.query(), b.tab()), ("", Some(Kind::Inventory)));
    // from its button, over the empty field of the tab
    let mark = b
        .ctx
        .read_response(field.expect("the keyboard").with("help"))
        .expect("the ?")
        .rect
        .center();
    b.click(mark);
    assert!(about(&b));
    b.press(Key::Backspace);
    assert_eq!(b.tab(), Some(Kind::Inventory), "Backspace is not for the tab now");
    let sum = b.text_at("1+1").expect("the word");
    b.click(sum);
    assert_eq!((b.search.list.query(), b.tab()), ("1+1", None));
    assert_eq!(b.lit(), "= 2");
}

/// `:` is an example where there are tabs: chosen, it lists them. The help
/// still fits the list with it.
#[test]
fn the_help_proposes_the_tabs_and_fits_the_list() {
    let mut b = Bench::new();
    // every line there is
    b.places = vec![place("Night Harbour")];
    let started = std::time::Instant::now();
    b.search
        .timers
        .start(std::time::Duration::from_secs(3600), "bread".to_owned(), started);
    b.idle(20);
    b.type_in("?");
    b.idle(5);
    let palette = b.palette();
    for text in [
        "command-search-help-finds",
        "command-search-help-place",
        "command-search-help-escape",
    ] {
        let at = b.text_at(aurora_i18n::text(text));
        assert!(at.is_some_and(|at| palette.contains(at)), "{text}: {at:?} in {palette:?}");
    }
    let last = b.text_at(tr!("command-search-help-escape")).expect("the last line");
    assert!(palette.bottom() - last.y >= 10.0, "it is whole: {last:?} in {palette:?}");
    let tabs = b.text_at(tr!("command-search-help-tabs")).expect("the line of the tabs");
    b.click(tabs);
    assert_eq!((b.search.list.query(), b.tab()), (":", None));
    assert_eq!(b.names(), Kind::ALL.map(|kind| kind.name().to_owned()));
    assert_eq!(b.lit(), Kind::ALL[0].name());

    // an inventory that is hidden is not told of
    let mut b = Bench::new();
    b.world.rlva_configure(true);
    b.world.rlva_console_input("@showinv=n");
    b.idle(5);
    b.type_in("?");
    assert!(b.text_at(tr!("command-search-help-finds")).is_some());
    assert!(b.text_at(tr!("command-search-help-tabs")).is_none());
}

/// Hundreds of places of one name that a command has too: it is ranked once,
/// and not again until something it depends on changes.
#[test]
fn the_help_ranks_the_name_of_many_places_once() {
    let mut b = Bench::new();
    let taken = tr!("common-world-map");
    b.places = (0..500u128)
        .map(|n| {
            let name = if n == 499 { "Silver Tower" } else { taken };
            let mut place = place(name);
            place.asset = Uuid::from_u128(n + 1);
            place
        })
        .collect();
    b.list_places();
    b.idle(40);
    let ranked = |b: &Bench| b.search.list.take_names_ranked();
    assert_eq!(ranked(&b), 0, "only for the help");
    b.type_in("?");
    b.idle(5);
    assert!(b.text_at("Silver Tower").is_some());
    assert_eq!(ranked(&b), 2, "the name taken and the one proposed");
    b.idle(120);
    assert_eq!(ranked(&b), 0, "nothing changed");
    // closed and opened again, all is as it was
    b.clear();
    b.type_in("?");
    b.idle(40);
    assert_eq!(ranked(&b), 0);

    // an item of that name gets used: it comes before the place
    let id = demo::item(1, 11);
    b.world.inventory.items.get_mut(&id).expect("the hat").name = "Silver Tower".to_owned();
    b.search.usage.record(&names::key(id), usage::now());
    b.idle(40);
    assert_eq!(ranked(&b), 2);
    assert!(b.text_at(tr!("command-search-help-place")).is_none());
    // it gets another name
    b.world.inventory.items.get_mut(&id).expect("the hat").name = "Night Hat".to_owned();
    b.idle(40);
    assert_eq!(ranked(&b), 2);
    assert!(b.text_at(tr!("command-search-help-place")).is_some());
    // the place goes
    b.places.truncate(499);
    b.list_places();
    b.idle(40);
    assert_eq!(ranked(&b), 1);
    assert!(b.text_at(tr!("command-search-help-place")).is_none());
}

/// An item used more than a place of its name comes before it, and a name
/// that starts as the word of a tab opens that: neither place is proposed.
#[test]
fn the_help_proposes_a_place_that_its_name_finds_first() {
    let mut b = Bench::new();
    b.search.usage.record(&names::key(demo::item(1, 11)), usage::now());
    b.places = [":inv Night Club", "Night Hat", "Silver Tower"].map(place).to_vec();
    for (n, place) in b.places.iter_mut().enumerate() {
        place.asset = Uuid::from_u128(n as u128 + 1);
    }
    b.idle(20);
    b.type_in("Night Hat");
    assert!(b.search.list.first_key().starts_with("item:"), "{}", b.search.list.first_key());
    b.clear();
    b.type_in("?");
    b.idle(5);
    let line = b.text_at(tr!("command-search-help-place")).expect("the line of a place");
    b.click(line);
    assert_eq!(b.search.list.query(), "Silver Tower");
    assert!(b.search.list.first_key().starts_with("place:"), "{}", b.search.list.first_key());

    b.places.truncate(2);
    // (a click holds the field for a moment: a second one is meant for it)
    b.wait();
    b.clear();
    b.type_in("?");
    b.idle(20);
    assert!(b.text_at(tr!("command-search-help-finds")).is_some());
    assert!(b.text_at(tr!("command-search-help-place")).is_none());
}
