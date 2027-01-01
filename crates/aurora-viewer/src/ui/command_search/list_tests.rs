//! The palette as it is used: opened, typed in, its settings changed with
//! the keyboard and the pointer.

use super::*;
use crate::settings::Settings;
use crate::ui::options::cx::{Press, SettingRow, Slot};
use crate::ui::options::{self, OptionsUi};
use aurora_i18n::UiUpper;
use egui::{Event, Key, Modifiers, Pos2, Rect, Vec2, pos2};

mod answers;
mod help;
mod timers;

struct Bench {
    ctx: egui::Context,
    p: Palette,
    panels: Panels,
    settings: Settings,
    options: OptionsUi,
    search: CommandSearch,
    size: Vec2,
    /// The toggle in the field (`Settings::command_search_menus`).
    menus: bool,
    places: Vec<crate::world::landmarks::SavedPlace>,
    environments: crate::world::env_select::SettingsCatalog,
    time: f64,
    /// The viewer's window has the focus.
    focused: bool,
    /// The region lets the avatar live here.
    can_set_home: bool,
    action: Option<Action>,
    /// What an entry of the menus did at once.
    bar: Option<BarAction>,
    shapes: Vec<egui::Shape>,
}

impl Bench {
    fn new() -> Self {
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
            size: Vec2::new(1600.0, 900.0),
            menus: false,
            places: Vec::new(),
            environments: Default::default(),
            time: 0.0,
            focused: true,
            can_set_home: false,
            action: None,
            bar: None,
            shapes: Vec::new(),
        };
        bench.idle(3);
        bench
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.time += 1.0 / 60.0;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.time),
            focused: self.focused,
            events,
            ..Default::default()
        };
        let mut status = crate::ui::bars::islands::tests::status(false, false);
        status.can_set_home = self.can_set_home;
        let out = crate::ui::login::test_output(self.ctx.run_ui(input, |ui| {
            if self.search.is_open() {
                let preferences = Preferences {
                    settings: &mut self.settings,
                    state: &mut self.options,
                };
                let sources = Sources {
                    places: &self.places,
                    can_teleport: true,
                    can_show_map: true,
                    environments: Some(&self.environments),
                    generation: 0,
                    menus: self.menus,
                };
                let (bar, action) = self
                    .search
                    .show_with(ui.ctx(), &self.p, &mut self.panels, &status, sources, Some(preferences));
                match action {
                    Some(Action::ShowMenus(on)) => self.menus = on,
                    Some(action) => self.action = Some(action),
                    None => {}
                }
                if !matches!(bar, BarAction::None) {
                    self.bar = Some(bar);
                }
            }
        }));
        self.shapes = out.shapes.into_iter().map(|s| s.shape).collect();
    }

    fn idle(&mut self, frames: usize) {
        for _ in 0..frames {
            self.frame(Vec::new());
        }
    }

    fn type_in(&mut self, text: &str) {
        self.frame(vec![Event::Text(text.to_owned())]);
        self.idle(4);
    }

    fn clear(&mut self) {
        self.frame(vec![key(Key::A, Modifiers::COMMAND)]);
        self.frame(vec![key(Key::Backspace, Modifiers::NONE)]);
        self.idle(1);
    }

    fn press(&mut self, pressed: Key) {
        self.press_with(pressed, Modifiers::NONE);
    }

    fn press_with(&mut self, pressed: Key, modifiers: Modifiers) {
        self.frame(stroke(pressed, modifiers).to_vec());
        self.idle(4);
    }

    /// (egui takes a key that never went up as held down)
    fn let_go(&mut self, key: Key) {
        self.frame(vec![Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]);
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
        self.idle(4);
    }

    fn lit(&self) -> String {
        self.search.list.lit_name().unwrap_or_default()
    }

    fn text_at(&self, text: &str) -> Option<Pos2> {
        find(&self.shapes, text)
    }
}

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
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

/// The tests run in every language, where a part of a name is another one.
fn in_language<T>(english: T, french: T, japanese: T) -> T {
    match aurora_i18n::language() {
        "fr" => french,
        "ja" => japanese,
        _ => english,
    }
}

/// Whether the words written by hand (`in_language`) are of the language the
/// tests run in. In the others a test takes its words from the texts.
fn has_words_by_hand() -> bool {
    matches!(aurora_i18n::language(), "en" | "en-GB" | "en-AU" | "fr" | "ja")
}

#[test]
fn enter_flips_a_switch_and_the_palette_stays() {
    let mut b = Bench::new();
    let before = b.settings.snap_windows;
    b.type_in(tr!("ui-options-snap-windows"));
    assert_eq!(b.lit(), tr!("ui-options-snap-windows"));
    b.press(Key::Enter);
    assert_eq!(b.settings.snap_windows, !before);
    assert!(b.search.is_open());
    // the keyboard is still the field's: Enter puts it back
    b.press(Key::Enter);
    assert_eq!(b.settings.snap_windows, before);
    b.press(Key::Escape);
    assert!(!b.search.is_open());
    assert!(b.search.take_unsaved(), "saved once it is closed");
    assert!(!b.search.take_unsaved());
}

#[test]
fn a_list_opens_and_is_chosen_from_with_the_keyboard() {
    use crate::settings::RecentEmojisToggle;
    let mut b = Bench::new();
    b.settings.recent_emojis_toggle = RecentEmojisToggle::RightClick;
    b.type_in(tr!("ui-options-recent-emojis-toggle"));
    assert_eq!(b.lit(), tr!("ui-options-recent-emojis-toggle"));
    b.press(Key::Enter);
    assert!(egui::Popup::is_any_open(&b.ctx), "Enter opens the list");
    assert!(b.search.is_open(), "the list belongs to the palette");
    assert!(b.search.steps_back(), "the app leaves Escape to the palette");
    // Escape closes the list and goes back to the field, once
    b.press(Key::Escape);
    assert!(!egui::Popup::is_any_open(&b.ctx));
    assert!(b.search.is_open());
    assert!(!b.search.steps_back());
    b.press(Key::Enter);
    b.press(Key::ArrowDown);
    b.press(Key::ArrowDown);
    b.press(Key::Enter);
    assert!(b.search.is_open());
    assert_ne!(b.settings.recent_emojis_toggle, RecentEmojisToggle::RightClick);
    b.press(Key::Escape);
    b.press(Key::Escape);
    assert!(!b.search.is_open());
}

#[test]
fn a_word_that_brings_many_rows_draws_their_controls_over_a_few_frames() {
    let mut b = Bench::new();
    assert_eq!(b.search.list.drawn_controls(), 0);
    b.frame(vec![Event::Text(in_language("shadow", "qualité", "影").to_owned())]);
    let mut drawn = vec![b.search.list.drawn_controls()];
    for _ in 0..12 {
        b.idle(1);
        drawn.push(b.search.list.drawn_controls());
    }
    assert!(drawn[0] <= list::CONTROLS_A_FRAME);
    assert!(drawn.windows(2).all(|w| w[1] - w[0] <= list::CONTROLS_A_FRAME), "{drawn:?}");
    assert!(drawn[12] > list::CONTROLS_A_FRAME, "all of them in the end: {drawn:?}");
    assert_eq!(drawn[11], drawn[12], "{drawn:?}");
}

#[test]
fn enter_in_a_list_takes_the_choice_and_comes_back_to_the_field() {
    use crate::settings::RecentEmojisToggle;
    for key in [Key::Enter, Key::Space] {
        let mut b = Bench::new();
        b.settings.recent_emojis_toggle = RecentEmojisToggle::RightClick;
        b.type_in(tr!("ui-options-recent-emojis-toggle"));
        b.press(Key::Enter);
        assert!(egui::Popup::is_any_open(&b.ctx));
        b.press(Key::ArrowDown);
        assert!(egui::Popup::is_any_open(&b.ctx), "the arrows only move in it");
        b.press(Key::ArrowDown);
        b.press(key);
        assert_ne!(b.settings.recent_emojis_toggle, RecentEmojisToggle::RightClick);
        assert!(!egui::Popup::is_any_open(&b.ctx), "{key:?} closes the list");
        assert!(b.search.is_open());
        assert!(!b.search.steps_back(), "the keyboard is in the field again");
        b.press(Key::Enter);
        assert!(egui::Popup::is_any_open(&b.ctx), "and the list opens again");
    }
}

#[test]
fn a_list_opens_and_is_chosen_from_with_the_pointer() {
    use crate::settings::RecentEmojisToggle;
    let mut b = Bench::new();
    b.settings.recent_emojis_toggle = RecentEmojisToggle::RightClick;
    b.type_in(tr!("ui-options-recent-emojis-toggle"));
    let at = b
        .text_at(tr!("ui-options-recent-emojis-toggle-right-click"))
        .expect("the list's button");
    b.click(at);
    assert!(b.search.is_open());
    let off = b.text_at(tr!("ui-options-recent-emojis-toggle-off")).expect("the list is open");
    b.click(off);
    assert_eq!(b.settings.recent_emojis_toggle, RecentEmojisToggle::Off);
    assert!(b.search.is_open(), "a click in the list is not one outside the palette");
    b.click(pos2(20.0, 880.0));
    assert!(!b.search.is_open(), "a click outside closes it");
}

#[test]
fn a_slider_is_moved_with_the_arrows_and_keeps_its_limits() {
    let mut b = Bench::new();
    b.settings.draw_distance = crate::settings::DRAW_DISTANCE_MAX;
    b.type_in(tr!("common-draw-distance"));
    assert_eq!(b.lit(), tr!("common-draw-distance"));
    b.press(Key::Enter);
    assert!(b.search.steps_back(), "the keyboard is on the slider");
    b.press(Key::ArrowRight);
    assert_eq!(b.settings.draw_distance, crate::settings::DRAW_DISTANCE_MAX);
    b.press(Key::ArrowLeft);
    assert!(b.settings.draw_distance < crate::settings::DRAW_DISTANCE_MAX);
    assert_eq!(b.lit(), tr!("common-draw-distance"), "the arrows move the slider, not the choice");
    b.press(Key::Escape);
    assert!(b.search.is_open());
    // and the letters typed next go to the field again
    b.type_in("x");
    assert!(b.search.list.query().ends_with('x'));
}

#[test]
fn a_colour_opens_its_picker_over_the_palette() {
    let mut b = Bench::new();
    b.type_in(tr!("ui-options-my-messages"));
    assert_eq!(b.lit(), tr!("ui-options-my-messages"));
    b.press(Key::Enter);
    assert!(b.search.is_open());
    let title = b.text_at(tr!("color-picker-title")).expect("the picker is open");
    b.click(title);
    assert!(b.search.is_open(), "a click in the picker is not one outside the palette");
    assert!(b.text_at(tr!("color-picker-title")).is_some());
    b.press(Key::Escape);
    assert!(b.search.is_open());
    assert!(b.text_at(tr!("color-picker-title")).is_none());
}

#[test]
fn ctrl_enter_goes_to_the_row_in_preferences() {
    let mut b = Bench::new();
    b.type_in(tr!("common-draw-distance"));
    b.press_with(Key::Enter, Modifiers::COMMAND);
    assert!(!b.search.is_open());
    let Some(Action::Setting(row)) = b.action.take() else {
        panic!("no row asked for")
    };
    assert_eq!(row.page, Page::Graphics);
    assert_eq!(row.label, tr!("common-draw-distance"));
}

#[test]
fn a_setting_that_needs_its_window_opens_it() {
    let mut b = Bench::new();
    b.type_in(tr!("ui-options-window-scale"));
    assert_eq!(b.lit(), tr!("ui-options-window-scale"));
    b.press(Key::Enter);
    assert!(matches!(b.action, Some(Action::Setting(_))));
    assert!(!b.search.is_open());
}

#[test]
fn a_row_without_a_control_opens_its_page() {
    let mut b = Bench::new();
    b.type_in(tr!("ui-options-per-sound-choices"));
    assert_eq!(b.lit(), tr!("ui-options-per-sound-choices"));
    b.press(Key::Enter);
    assert!(matches!(b.action, Some(Action::Setting(_))));
}

#[test]
fn a_locked_setting_shows_and_does_not_move() {
    let mut b = Bench::new();
    b.options.rlva_camera_preset_locked = true;
    b.type_in(tr!("ui-options-camera-preset"));
    let before = b.settings.camera.clone();
    // (a command may have the same name)
    for _ in 0..if has_words_by_hand() { 0 } else { 5 } {
        if b.lit() != tr!("ui-options-camera-preset") {
            b.press(Key::ArrowDown);
        }
    }
    assert_eq!(b.lit(), tr!("ui-options-camera-preset"));
    b.press(Key::Enter);
    b.press(Key::ArrowRight);
    b.press(Key::ArrowLeft);
    b.press(Key::Enter);
    assert!(b.settings.camera == before);
    assert!(b.search.is_open());
}

#[test]
fn letters_in_order_find_a_setting() {
    let mut b = Bench::new();
    let name = tr!("common-draw-distance");
    if !has_words_by_hand() {
        // (all of its letters but the last but one)
        let mut letters: Vec<char> = name.chars().collect();
        letters.remove(letters.len() - 2);
        b.type_in(&letters.into_iter().collect::<String>());
        assert!(b.search.list.names().iter().any(|listed| listed == name));
        return;
    }
    b.type_in(in_language("drdist", "distaffi", "描画離"));
    assert_eq!(b.lit(), name);
}

#[test]
fn what_is_used_often_comes_first_until_it_is_switched_off() {
    let mut b = Bench::new();
    b.menus = true;
    let name = tr!("ui-options-snap-windows").to_owned();
    b.type_in(&name);
    b.press(Key::Enter);
    b.clear();
    assert_eq!(b.search.list.names().first(), Some(&name), "shown before anything is typed");
    b.settings.command_search_usage = false;
    b.type_in("a");
    b.clear();
    assert!(b.search.list.names().is_empty());
    b.settings.command_search_usage = true;
    b.search.forget_usage();
    b.type_in("a");
    b.clear();
    assert!(b.search.list.names().is_empty());
}

/// Without its menus the palette is its field alone: what is used often
/// stands with them.
#[test]
fn nothing_stands_under_the_empty_field_until_the_menus_are_asked_for() {
    let mut b = Bench::new();
    let often = &tr!("command-search-often-used").ui_upper();
    let name = tr!("ui-options-snap-windows").to_owned();
    b.type_in(&name);
    b.press(Key::Enter);
    let flipped = b.settings.snap_windows;
    b.clear();
    b.idle(2);
    assert!(b.search.list.names().is_empty() && b.text_at(often).is_none());
    // no row that is not seen is lit, or run
    b.press(Key::ArrowDown);
    b.press(Key::Enter);
    assert!(b.search.is_open() && b.lit().is_empty() && b.action.is_none());
    assert_eq!(b.settings.snap_windows, flipped);

    b.menus = true;
    b.idle(3);
    assert!(b.text_at(often).is_some() && b.text_at(tr!("common-preferences")).is_some());
    assert_eq!(b.search.list.names(), [name]);
    b.menus = false;
    b.idle(1);
    assert!(b.search.list.names().is_empty() && b.text_at(often).is_none());
}

/// The list ends after 9 of its rows, whatever the size of the text; both
/// lines of a row fit it, and 16 rows of a menu fit the list.
#[test]
fn the_list_ends_after_9_whole_rows_at_any_size_of_the_text() {
    for text in [1.0, 2.0] {
        let mut b = Bench::new();
        crate::theme::Theme::default().apply(&b.ctx, text);
        b.size.y = 3000.0;
        b.type_in("e");
        b.idle(20);
        assert!(b.search.list.names().len() > 40);
        let palette = b.ctx.memory(|m| m.area_rect(popup_id())).expect("the palette");
        let high = b.search.list.row_h;
        let rows = palette.height() / high;
        assert!((9.0..11.0).contains(&rows), "{text}: {rows} rows of {high}");
        let line = |size| b.ctx.fonts_mut(|f| f.row_height(&egui::FontId::proportional(size)));
        assert!(line(13.0) + line(11.0) < high, "{text}: {high}");
        // (`menu::row_height`)
        let in_a_menu = (line(12.5) + 6.0).ceil().max(22.0);
        assert!(16.0 * in_a_menu <= 9.0 * high, "{text}: {in_a_menu} in {high}");
    }
}

#[test]
fn an_empty_field_shows_the_menus_and_enter_does_nothing() {
    let mut b = Bench::new();
    b.menus = true;
    b.idle(1);
    assert!(b.text_at(tr!("common-preferences")).is_some());
    b.press(Key::Enter);
    assert!(b.search.is_open());
    assert!(b.action.is_none());
}

/// What each tab of Preferences shows now, with every row drawn once in
/// `width`: the row, whether it is there and the size of its control.
fn drawn_everywhere(b: &mut Bench) -> Vec<(SettingRow, bool, Vec2)> {
    let index = options::palette_index().expect("built at once in a test");
    let mut out = Vec::new();
    let (p, settings, state) = (b.p, &mut b.settings, &mut b.options);
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 900.0))),
        ..Default::default()
    };
    // (a context of its own: this is not the palette's frame)
    let ctx = egui::Context::default();
    crate::ui::login::test_output(ctx.run_ui(input, |ui| {
        out.clear();
        for page in Page::ALL {
            for tab in 0..page.tabs().len().max(1) {
                let rows: Vec<&SettingRow> = index.iter().map(|r| &r.row).filter(|r| r.page == page && r.tab == tab).collect();
                let mut slots: Vec<Slot> = rows.iter().map(|row| slot(row)).collect();
                let mut met = Default::default();
                options::palette_rows(ui, &p, settings, state, &[(page, tab)], &mut slots, &mut met);
                let answers = rows.into_iter().zip(slots).map(|(row, slot)| (row.clone(), slot.shown, slot.size));
                out.extend(answers);
            }
        }
    }));
    out
}

fn slot(row: &SettingRow) -> Slot {
    Slot {
        page: row.page,
        tab: row.tab,
        id: row.id,
        room: row.inline.then(|| Rect::from_min_size(pos2(100.0, 100.0), Vec2::new(300.0, 24.0))),
        held: false,
        dot: pos2(80.0, 100.0),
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

#[test]
fn every_setting_is_listed_once_where_it_lives() {
    let index = options::palette_index().expect("built at once in a test");
    let mut rows = std::collections::HashSet::new();
    let mut keys = std::collections::HashMap::new();
    for row in index.iter().map(|r| &r.row) {
        assert!(!row.label.is_empty(), "a row of {:?} has no name", row.page);
        assert!(rows.insert((row.page, row.tab, row.id)), "{} is listed twice", row.label);
        // two rows with one key would share how often they are used
        if let Some(other) = keys.insert(row.key.clone(), row.label.clone()) {
            assert_eq!(other, row.label, "{} names two rows", row.key);
        }
    }
    // every path Preferences describes has a row of that name here
    let labels: std::collections::HashSet<&str> = index.iter().map(|r| r.row.label.as_str()).collect();
    for (path, label, ..) in options::describe_settings() {
        assert!(labels.contains(label.as_str()), "{path} ({label}) is not in the palette");
    }
    assert!(index.len() > 500, "only {} rows", index.len());
}

#[test]
fn every_setting_preferences_shows_is_found_by_its_name() {
    let mut b = Bench::new();
    let mut missing = Vec::new();
    let mut alone = 0;
    let shown = drawn_everywhere(&mut b);
    // (a tab of Preferences is run through on each frame: until the last one
    // the end of a list may still be missing)
    b.idle(60);
    for (row, there, _) in &shown {
        // a query typed over the last one
        b.search.list.set_query(&row.label);
        b.frame(Vec::new());
        let listed = b.search.list.rows_listed().contains(&row.key);
        if listed != *there {
            missing.push(format!("{} ({}): listed {listed}, shown {there}", row.label, row.key));
        }
        alone += usize::from(!there);
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
    assert!(alone * 4 < shown.len(), "{alone} of {} rows are not on this computer", shown.len());
}

#[test]
fn every_control_fits_the_palette() {
    let mut b = Bench::new();
    let room = WIDTH - 60.0;
    let rows = drawn_everywhere(&mut b);
    let inline = rows.iter().filter(|(row, _, _)| row.inline).count();
    for (row, there, size) in &rows {
        assert!(!there || size.x <= room, "{} is {} wide", row.label, size.x);
        assert!(!there || size.y <= 200.0, "{} is {} high", row.label, size.y);
    }
    let window: Vec<&str> = rows
        .iter()
        .filter(|(row, ..)| !row.inline)
        .map(|(row, ..)| row.label.as_str())
        .collect();
    println!(
        "{inline} of {} rows change in place; the others open Preferences: {window:#?}",
        rows.len()
    );
}

#[test]
fn a_page_run_for_its_rows_draws_nothing_else() {
    let mut b = Bench::new();
    let (p, settings, state) = (b.p, &mut b.settings, &mut b.options);
    let ctx = egui::Context::default();
    let input = || egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 900.0))),
        ..Default::default()
    };
    let bare = crate::ui::login::test_output(ctx.run_ui(input(), |_| {})).shapes.len();
    for page in Page::ALL {
        for tab in 0..page.tabs().len().max(1) {
            let mut used = Vec2::ZERO;
            let out = crate::ui::login::test_output(ctx.run_ui(input(), |ui| {
                let mut met = Default::default();
                let before = ui.min_rect();
                let changed = options::palette_rows(ui, &p, settings, state, &[(page, tab)], &mut [], &mut met);
                used = ui.min_rect().size() - before.size();
                assert!(!changed);
            }));
            assert_eq!(out.shapes.len(), bare, "{} tab {tab} paints", page.name());
            assert_eq!(used, Vec2::ZERO, "{} tab {tab} takes room", page.name());
        }
    }
}
#[test]
fn thousands_of_landmarks_are_found_without_waiting_for_them() {
    let mut b = Bench::new();
    b.places = (1..=3000u128)
        .map(|i| crate::world::landmarks::SavedPlace {
            name: format!("Harbour club {i}"),
            asset: uuid::Uuid::from_u128(i),
            favorite: false,
            folders: "Trips".into(),
        })
        .collect();
    b.type_in("club 2999");
    // (listed by a thread of its own)
    for _ in 0..500 {
        b.idle(20);
        if !b.lit().is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(b.lit(), "Harbour club 2999");
    b.press(Key::Enter);
    assert!(matches!(b.action, Some(Action::Teleport { .. })));
    // and they go with the inventory
    b.search.toggle(&b.ctx.clone(), false);
    b.places.clear();
    b.idle(20);
    b.type_in("club 2999");
    assert!(b.lit().is_empty());
}

/// Thousands of rows fit "e": they are matched once a letter, not once a
/// frame, and only those in sight are written, as with a short list.
#[test]
fn a_long_list_is_matched_once_and_written_in_sight_only() {
    use crate::world::env_select::SettingsChoice;
    let work = |places: u128, environments: u128| {
        let mut b = Bench::new();
        b.places = (1..=places)
            .map(|i| crate::world::landmarks::SavedPlace {
                name: format!("Elven forest {i}"),
                asset: uuid::Uuid::from_u128(i),
                favorite: false,
                folders: "Trips".into(),
            })
            .collect();
        b.environments.sky = (1..=environments)
            .map(|i| SettingsChoice {
                item: uuid::Uuid::from_u128(1 << 70 | i),
                asset: uuid::Uuid::from_u128(1 << 71 | i),
                name: format!("Evening {i}"),
            })
            .collect();
        // each landmark is listed twice: to go there and on the map
        let all = (places * 2 + environments) as usize;
        for _ in 0..500 {
            b.idle(1);
            if b.search.saved.entries.len() == all {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(b.search.saved.entries.len(), all);
        // every tab of Preferences is run through first, one a frame
        b.idle(120);
        rank::take_work();
        b.frame(vec![Event::Text("e".to_owned())]);
        let letter = rank::take_work();
        assert!(letter.matched >= all, "{letter:?}");
        // the controls of the rows in view come over the next frames
        b.idle(40);
        rank::take_work();
        b.idle(60);
        (letter, rank::take_work())
    };
    let (few, few_later) = work(30, 10);
    let (many, many_later) = work(3000, 300);
    assert_eq!(
        (few_later.matched, many_later.matched),
        (0, 0),
        "nothing changed: nothing is matched again"
    );
    let in_sight = |work: rank::Work, frames: usize| work.written.div_ceil(frames);
    // (720 points of list, 40 a row)
    assert!((1..=20).contains(&in_sight(many_later, 60)), "{many_later:?}");
    assert!(
        in_sight(many_later, 60) <= in_sight(few_later, 60) + 1,
        "{few_later:?} {many_later:?}"
    );
    // the letter itself: once for each entry (a frame may match twice, when
    // next to nothing fits)
    assert!(many.matched <= few.matched + 2 * (6300 - 70), "{few:?} {many:?}");
    assert!(many.written <= 20, "{many:?}");
}

#[test]
fn a_new_list_of_landmarks_is_taken_as_soon_as_it_is_made() {
    let mut b = Bench::new();
    b.type_in("quokka");
    assert!(b.lit().is_empty());
    b.places = vec![crate::world::landmarks::SavedPlace {
        name: "Quokka quay".into(),
        asset: uuid::Uuid::from_u128(1),
        favorite: false,
        folders: String::new(),
    }];
    b.idle(1);
    assert_eq!(b.lit(), "Quokka quay", "without waiting for the next look at the menus");
}

#[test]
fn a_button_pressed_with_enter_leaves_the_keyboard_in_the_field() {
    let mut b = Bench::new();
    b.type_in(tr!("command-search-forget"));
    assert_eq!(b.lit(), tr!("command-search-forget"));
    b.press(Key::Enter);
    assert!(b.search.is_open() && !b.search.steps_back(), "still in the field");
    b.frame(vec![Event::Text("zz".to_owned())]);
    assert!(b.search.list.query().ends_with("zz"));
}

#[test]
fn a_switch_the_app_carries_out_leaves_the_keyboard_in_the_field_and_counts() {
    let mut b = Bench::new();
    b.options.login_favorites = Some(false);
    b.type_in(tr!("ui-options-login-favorites"));
    assert_eq!(b.lit(), tr!("ui-options-login-favorites"));
    b.press(Key::Enter);
    assert!(!b.search.steps_back(), "still in the field");
    b.menus = true;
    b.clear();
    b.idle(2);
    assert_eq!(b.search.list.names(), [tr!("ui-options-login-favorites")]);
}

#[test]
fn enter_on_a_row_that_just_went_does_nothing() {
    let place = |i: u128, name: &str| crate::world::landmarks::SavedPlace {
        name: name.to_owned(),
        asset: uuid::Uuid::from_u128(i),
        favorite: false,
        folders: String::new(),
    };
    let listed = || {
        let mut b = Bench::new();
        b.places = vec![place(1, "Quokka quay"), place(2, "Quokka quay north")];
        b.idle(20);
        b.type_in("quokka");
        assert_eq!(b.lit(), "Quokka quay");
        b.places.remove(0);
        b
    };
    // the frame on which the list is read again: the same both times
    let mut b = listed();
    let frames = (0..60).take_while(|_| {
        b.idle(1);
        b.lit() == "Quokka quay"
    });
    let frames = frames.count();
    assert_eq!(b.lit(), "", "a row that went lights nothing");
    let mut b = listed();
    b.idle(frames);
    assert_eq!(b.lit(), "Quokka quay");
    b.frame(vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(b.lit(), "");
    b.press(Key::Enter);
    assert!(b.search.is_open() && b.action.is_none(), "and Enter runs nothing");
    // Down goes to the one that moved up into its place
    b.press(Key::ArrowDown);
    assert_eq!(b.lit(), "Quokka quay north");
    b.press(Key::Enter);
    assert!(matches!(b.action, Some(Action::Teleport { .. })));
}

#[test]
fn a_namesake_never_takes_the_place_of_the_lit_landmark() {
    let place = |i: u128| crate::world::landmarks::SavedPlace {
        name: "Quokka quay".to_owned(),
        asset: uuid::Uuid::from_u128(i),
        favorite: false,
        folders: "Trips".to_owned(),
    };
    let mut b = Bench::new();
    // (one of them twice in the folder: two rows, told apart)
    b.places = vec![place(1), place(2), place(2)];
    b.idle(20);
    b.type_in("quokka");
    assert_eq!(b.lit(), "Quokka quay");
    b.places.remove(0);
    b.idle(20);
    assert_eq!(b.lit(), "");
    b.press(Key::Enter);
    assert!(b.search.is_open() && b.action.is_none());
    // the one that comes back is lit again
    b.places.insert(0, place(1));
    b.idle(20);
    b.press(Key::Enter);
    assert!(matches!(&b.action, Some(Action::Teleport { asset, .. }) if *asset == uuid::Uuid::from_u128(1)));
}

#[test]
fn choices_one_above_the_other_stay_in_their_row() {
    let mut b = Bench::new();
    let name = tr!("ui-options-proxy-http-type");
    // (high enough for the rows around it)
    b.size.y = 3000.0;
    b.idle(2);
    // ("Other", which other rows have in their names too)
    let word = name.split(' ').next().unwrap();
    b.type_in(word);
    b.idle(20);
    for cut in (1..if has_words_by_hand() { 0 } else { word.chars().count() }).rev() {
        // (its start, where the row is the last one of the whole word)
        if b.search
            .list
            .names()
            .iter()
            .position(|n| n == name)
            .is_some_and(|at| at + 1 < b.search.list.names().len())
        {
            break;
        }
        b.clear();
        b.type_in(&word.chars().take(cut).collect::<String>());
        b.idle(20);
    }
    let row = b.text_at(name).expect("the row is listed");
    let names = b.search.list.names();
    let at = names.iter().position(|n| n == name).expect("the row is listed");
    let next = b.text_at(names.get(at + 1).expect("a row after it")).expect("in view");
    for choice in [tr!("ui-options-proxy-http-none"), tr!("ui-options-proxy-http-socks")] {
        let y = b.text_at(choice).expect("its choices").y;
        assert!(y > row.y && y + 10.0 < next.y, "{choice} at {y}, between {} and {}", row.y, next.y);
    }
}

#[test]
fn log_and_enter_does_not_log_out() {
    let out = tr!("ui-bars-log-out");
    let part = in_language(["log", "lo", "log o"], ["déco", "dé", "se dé"], ["ログア", "ロ", "ログ"]);
    for typed in part {
        let mut b = Bench::new();
        // (not even one used often)
        b.type_in(out);
        assert_eq!(b.lit(), out, "its whole name puts it first");
        b.press(Key::Enter);
        assert!(!b.search.is_open());
        b.search.toggle(&b.ctx.clone(), false);
        b.idle(3);
        b.type_in(typed);
        let names = b.search.list.names();
        assert_ne!(b.lit(), out, "{typed}: {names:?}");
        assert!(
            typed != part[0] || names.iter().any(|name| name == out),
            "found all the same: {names:?}"
        );
    }
}

#[test]
fn enter_never_runs_a_rendering_types_switch_the_arrows_did_not_light() {
    let menu = tr!("render-types-menu");
    let mut b = Bench::new();
    // (with the menu it is in: in Japanese the keys for them are called so)
    b.type_in(&format!("{menu} {}", tr!("common-advanced")));
    let listed = b.search.listed();
    assert!(!listed.is_empty(), "the switches are found");
    assert!(listed.iter().all(|(place, _)| place.iter().any(|part| part == menu)), "{listed:?}");
    assert_eq!(b.search.lit(), None);
    b.press(Key::Enter);
    assert!(b.search.is_open() && b.bar.is_none(), "nothing ran");
    b.press(Key::ArrowDown);
    assert_eq!(b.search.lit().as_ref(), listed.first().map(|(_, name)| name));
}

#[test]
fn a_rendering_types_switch_comes_after_its_namesakes() {
    let menu = tr!("render-types-menu");
    let mut b = Bench::new();
    b.type_in(tr!("render-types-avatars"));
    // more rows fit than are listed; the last ones come over a few frames
    b.idle(20);
    let listed = b.search.listed();
    let hides = |(place, _): &(Vec<String>, String)| place.iter().any(|part| part == menu);
    assert!(listed.iter().any(hides), "found all the same: {listed:?}");
    assert!(listed.iter().skip_while(|row| !hides(row)).all(hides), "{listed:?}");
    assert_eq!(b.search.lit().as_ref(), b.search.list.names().first());
}

/// The rows of Shortcuts, of the controllers' buttons, of the sounds and the
/// like: hundreds of names, which the settings and the commands of those
/// words come before.
#[test]
fn a_row_of_a_series_comes_after_the_settings_and_commands_that_fit_as_well() {
    let sky = tr!("keybinds-render-sky");
    let word = sky.split(' ').next().expect("a word");
    for typed in [word, "e"] {
        let mut b = Bench::new();
        b.type_in(typed);
        // more rows fit than are listed at once
        b.idle(20);
        let query = rank::Query::new(typed);
        let mut keys = false;
        for (name, of_a_series) in b.search.list.series() {
            let fit = query.fit(&rank::Text::new(&name, "", ""));
            if fit.is_some_and(|fit| fit.tier <= rank::Tier::Words) {
                keys |= of_a_series;
                assert!(of_a_series || !keys, "{typed}: {name} after a row of keys");
            }
        }
        assert!(typed != word || keys, "{typed}: found all the same");
    }
    if sky.contains(' ') {
        let mut b = Bench::new();
        b.type_in(sky);
        assert_eq!(b.lit(), sky, "its whole name puts it first");
    }
}

/// The first row of each word whose order was looked at by hand, for one
/// with landmarks and environments of those names. A row is named by its key,
/// so another wording of it changes nothing here.
#[test]
fn the_settled_words_start_with_their_row() {
    let whole_names = [
        (tr!("ui-bars-sit-on-ground"), "menu:common-me/ui-bars-sit-on-ground"),
        (tr!("common-stand-up"), "menu:common-me/common-stand-up"),
        (tr!("common-go-home"), "menu:common-me/common-go-home"),
        (tr!("common-world-map"), "menu:common-world/common-world-map"),
    ];
    let by_hand: &[(&str, &str)] = in_language(
        &[
            // the settings and commands, not a key, a button, a sound or a
            // color of that name
            ("rendering", "graphics.0:pbr_enabled"),
            ("sit", "menu:common-me/ui-bars-sit-on-ground"),
            ("stand", "menu:common-me/common-stand-up"),
            ("teleport", "menu:common-me/common-go-home"),
            ("preferences", "menu:common-me/ui-bars-preferences"),
            ("people", "menu:ui-bars-communicate/entry-radar-filled"),
            ("friends", "menu:ui-bars-communicate/entry-users"),
            ("block", "menu:ui-bars-communicate/entry-ban"),
            // not a landmark or an environment
            ("home", "menu:common-me/common-go-home"),
            ("map", "page:gamepad.1"),
            ("shadow", "graphics.1:shadow_quality"),
            // the main one of many, and none that acts at once (Invisible)
            ("e", "menu:common-build/entry-mountain-filled"),
            ("m", "page:media"),
            ("w", "menu:common-world/common-world-map"),
            ("p", "menu:common-me/picks"),
            ("inv", "menu:common-contents/common-inventory"),
            ("walk", "menu:common-me/water_walk"),
            ("sound", "menu:common-world/toolbar-command-sound-explorer"),
            // the command, whatever its menu writes behind it, not the page
            ("appearance", "menu:common-me/ui-bars-appearance"),
            ("mouselook", "menu:common-world/common-mouselook-m"),
        ][..],
        &[
            ("rendu", "graphics.0:pbr_enabled"),
            ("s'asseoir", "menu:common-me/ui-bars-sit-on-ground"),
            ("téléportation", "menu:common-world/common-teleport-history"),
            ("préférences", "menu:common-me/ui-bars-preferences"),
            ("amis", "menu:ui-bars-communicate/entry-users"),
            ("carte", "menu:common-world/common-world-map"),
            ("e", "menu:common-me/ui-experiences-title"),
            ("m", "page:media"),
            ("inv", "menu:common-contents/common-inventory"),
            ("eau", "menu:common-me/water_walk"),
            ("son", "page:sound"),
            ("apparence", "menu:common-me/ui-bars-appearance"),
            ("vue souris", "menu:common-world/common-mouselook-m"),
        ][..],
        &[
            ("レンダリング", "graphics.0:pbr_enabled"),
            ("座る", "menu:common-me/ui-bars-sit-on-ground"),
            ("テレポート", "menu:common-world/common-teleport-history"),
            ("フレンド", "menu:ui-bars-communicate/entry-users"),
            ("ホーム", "menu:common-me/common-go-home"),
            ("影", "graphics.1:shadow_quality"),
            ("マウスルック", "menu:common-world/common-mouselook-m"),
        ][..],
    );
    let settled = if has_words_by_hand() { by_hand } else { &whole_names[..] };
    let mut b = Bench::new();
    let named = |base: u128, names: &[&str]| -> Vec<crate::world::env_select::SettingsChoice> {
        let choice = |(i, name): (usize, &&str)| crate::world::env_select::SettingsChoice {
            item: uuid::Uuid::from_u128(base + i as u128),
            asset: uuid::Uuid::from_u128(2 * base + i as u128),
            name: (*name).to_owned(),
        };
        names.iter().enumerate().map(choice).collect()
    };
    let places = ["Map room", "Home sweet home", "Sit and chat", "Carte au trésor", "ホームの森"];
    b.places = places
        .iter()
        .zip(1..)
        .map(|(name, asset)| crate::world::landmarks::SavedPlace {
            name: (*name).to_owned(),
            asset: uuid::Uuid::from_u128(asset),
            favorite: asset == 1,
            folders: String::new(),
        })
        .collect();
    b.environments.sky = named(1 << 70, &["Shadow World", "Midnight", "Son et lumière", "影の国"]);
    b.environments.water = named(1 << 72, &["Pond", "Eau claire"]);
    b.idle(60);
    let mut wrong = Vec::new();
    for (typed, key) in settled {
        b.search.list.set_query(typed);
        b.idle(2);
        let list = &b.search.list;
        let first = list.names().into_iter().next();
        if list.first_key() != *key || list.lit_name() != first {
            wrong.push(format!(
                "{typed}: {key} expected, {} ({first:?}) is first, {:?} is lit",
                list.first_key(),
                list.lit_name()
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The other names the catalogues give (`ui::search_words`): the start of
/// the keys, the key they name and the names in English, French and Japanese.
fn other_names() -> Vec<(&'static str, &'static str, Vec<Vec<String>>)> {
    let source = |code: &str| aurora_i18n::SOURCES.iter().find(|(c, _)| *c == code).expect("a catalogue").1;
    let lines = |code: &str| -> Vec<(&'static str, &'static str, &'static str)> {
        let line = |line: &'static str| {
            let prefix = ["menu-keywords", "prefs-keywords", "page-keywords"]
                .into_iter()
                .find(|prefix| line.starts_with(prefix))?;
            let (key, names) = line[prefix.len()..].strip_prefix('-')?.split_once(" = ")?;
            Some((prefix, key, names))
        };
        source(code).lines().filter_map(line).collect()
    };
    let languages = ["en", "fr", "ja"].map(lines);
    // nothing is named in another language only
    for (prefix, key, _) in languages.iter().flatten() {
        assert!(languages[0].iter().any(|(p, k, _)| p == prefix && k == key), "{prefix}-{key}");
    }
    let names = |of: &[(&str, &str, &str)], prefix: &str, key: &str| -> Vec<String> {
        let line = of.iter().find(|(p, k, _)| *p == prefix && *k == key);
        line.map_or_else(Vec::new, |(_, _, names)| names.split(',').map(|n| n.trim().to_owned()).collect())
    };
    languages[0]
        .iter()
        .map(|(prefix, key, _)| (*prefix, *key, languages.iter().map(|of| names(of, prefix, key)).collect()))
        .collect()
}

/// Each other name is typed as it is written: what it names is listed. In
/// the languages the interface is not in, the search is asked alone.
#[test]
fn every_other_name_leads_to_what_it_names() {
    let mut b = Bench::new();
    b.idle(60);
    b.type_in("a");
    let commands = b.search.list.texts();
    let index = options::palette_index().expect("built at once in a test");
    let all = other_names();
    assert!(all.len() >= 30, "{}", all.len());
    let mut wrong = Vec::new();
    for (prefix, key, languages) in all {
        let label = || aurora_i18n::lookup(key).unwrap_or_default();
        // (a sub-menu is no row of its own: what it holds is)
        let inside = format!("/{key}/");
        let is_command = |id: &str| crate::ui::toolbar::commands::key(id) == key;
        let named: Vec<(String, rank::Text)> = match prefix {
            "menu-keywords" => commands
                .iter()
                .filter(|(id, ..)| {
                    id.starts_with("menu:") && (is_command(id) || !commands.iter().any(|(id, ..)| is_command(id)) && id.contains(&inside))
                })
                .map(|(id, _, text)| (id.clone(), text.clone()))
                .collect(),
            "page-keywords" => commands
                .iter()
                .filter(|(id, name, _)| id.starts_with("page:") && name == label())
                .map(|(id, _, text)| (id.clone(), text.clone()))
                .collect(),
            _ => index
                .iter()
                .filter(|r| r.row.label == label())
                .map(|r| (r.row.key.clone(), r.text.clone()))
                .collect(),
        };
        if named.is_empty() {
            // (the VR view is not on every system)
            if !(key == "vr-flycam" && !crate::ui::toolbar::ready("vr_view")) {
                wrong.push(format!("{prefix}-{key} names nothing"));
            }
            continue;
        }
        for names in &languages {
            for name in names {
                let fits = |text: &rank::Text| {
                    rank::Query::new(name)
                        .fit(text)
                        .is_some_and(|fit| fit.tier <= rank::Tier::OtherName)
                };
                if !named.iter().any(|(_, text)| fits(&text.clone().also(names.clone()))) {
                    wrong.push(format!("{name}: does not find {key}"));
                }
            }
        }
        // (the rows of settings that wait for a graphics card or a grid are
        // not listed here)
        if prefix == "prefs-keywords" {
            continue;
        }
        for name in crate::ui::search_words::keywords(prefix, key) {
            b.search.list.set_query(&name);
            b.idle(2);
            let listed = b.search.list.listed_keys();
            if !named.iter().any(|(id, _)| listed.contains(id)) {
                wrong.push(format!("{name}: does not list {key}, but {:?}", b.search.list.names()));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Whatever other name is begun, the rows that have it at the start of a word
/// of their own name come first. (Its last letter is left out: typed whole, it
/// comes before them.)
#[test]
fn a_row_found_by_its_name_comes_before_one_found_by_another() {
    let mut b = Bench::new();
    b.idle(60);
    let mut both = 0;
    let mut wrong = Vec::new();
    for (prefix, key, _) in other_names() {
        for mut name in crate::ui::search_words::keywords(prefix, key) {
            name.pop();
            b.search.list.set_query(&name);
            b.idle(2);
            let fits = b.search.list.fits();
            let by_name = fits.iter().rposition(|(_, tier)| *tier < rank::Tier::OtherName);
            let by_other = fits.iter().position(|(_, tier)| *tier == rank::Tier::OtherName);
            if let (Some(last), Some(first)) = (by_name, by_other) {
                both += 1;
                if last > first {
                    wrong.push(format!("{name}: {fits:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(both > 0, "no word finds rows both ways");
}

/// "version" is typed for About Aurora Viewer, and settings have the word in
/// their names ("Skipped version"). Only what is called just that comes before
/// it, as a setting is in Japanese.
#[test]
fn a_whole_other_name_comes_before_the_names_that_contain_it() {
    let mut b = Bench::new();
    b.idle(60);
    let about = tr!("ui-bars-about");
    b.type_in("version");
    assert_eq!(b.lit(), about, "{:?}", b.search.list.names());
    assert!(b.search.list.names().len() > 1, "others contain it");
    b.clear();
    let word = in_language("version", "version", "バージョン");
    b.type_in(word);
    let mut names = b.search.list.names();
    names.retain(|name| name != word);
    assert_eq!(names.first().map(String::as_str), Some(about), "{names:?}");
}

#[test]
fn a_row_found_by_another_name_says_which() {
    let mut b = Bench::new();
    b.idle(60);
    b.type_in("joypad");
    let controller = tr!("joystick-gamepad");
    assert!(b.text_at(&format!("{controller}joypad")).is_some());
    assert!(b.text_at(controller).is_none());
    b.clear();
    b.type_in(controller);
    assert!(b.text_at(controller).is_some(), "found by its name, it needs no other");
}

/// A sub-menu is no row here: its other names find what it holds.
#[test]
fn the_other_names_of_a_sub_menu_find_what_it_holds() {
    let mut b = Bench::new();
    b.type_in("stuck avatar");
    let listed = b.search.list.listed_keys();
    let held = listed.iter().filter(|key| key.contains("/avatar-health-menu/")).count();
    assert!(held >= 5, "{listed:?}");
}

#[test]
fn a_command_is_called_without_what_its_menu_writes_behind_it() {
    for (label, called) in [
        ("Appearance…", "Appearance"),
        ("Search...", "Search"),
        ("Mouselook (M)", "Mouselook"),
        ("マウスルック（Ｍ）", "マウスルック"),
        ("Walk / run on water", "Walk / run on water"),
        ("(all)", "(all)"),
        ("…", "…"),
    ] {
        assert_eq!(entries::called(label), called);
    }
    // written out as the menu does, it is still its name
    for label in [tr!("ui-bars-appearance"), tr!("common-mouselook-m")] {
        let mut b = Bench::new();
        b.type_in(label);
        assert_eq!(b.lit(), label);
    }
}

/// A switch whose name has nothing of what is typed: Enter would flip it
/// unseen.
#[test]
fn a_switch_found_by_its_help_alone_waits_for_the_arrows() {
    let mut b = Bench::new();
    b.idle(60);
    if has_words_by_hand() {
        b.type_in(in_language("slopes", "valeurs", "傾斜"));
    } else {
        // a word of its help that nothing else has
        let name = tr!("ui-options-aurora-ground-feet");
        let help = tr!("ui-options-aurora-ground-feet-help");
        let parts = |text: &str| -> Vec<String> {
            let words = text.split(|c: char| !c.is_alphanumeric()).filter(|word| word.chars().count() > 3);
            // (Chinese writes no spaces)
            let cut = |word: &str| -> Vec<String> {
                let letters: Vec<char> = word.chars().collect();
                let long = if word.is_ascii() || letters[0] < '\u{3000}' {
                    letters.len()
                } else {
                    3
                };
                letters.windows(long).map(|part| part.iter().collect()).collect()
            };
            words.flat_map(cut).collect()
        };
        let found = parts(help).into_iter().any(|word| {
            b.clear();
            b.type_in(&word);
            b.idle(20);
            b.search.list.names() == [name] && !rank::Query::new(&word).is_in_name(&rank::Text::new(name, "", ""))
        });
        assert!(found, "a word of its own in {help}");
    }
    assert!(!b.search.list.names().is_empty(), "it is listed");
    assert_eq!(b.search.lit(), None);
    let before = saved(&b);
    b.press(Key::Enter);
    assert_eq!(saved(&b), before);
    assert!(b.search.is_open() && b.action.is_none() && b.bar.is_none(), "nothing ran");
    b.press(Key::ArrowDown);
    assert_eq!(b.search.lit().as_ref(), b.search.list.names().first());
    b.press(Key::Enter);
    assert_ne!(saved(&b), before);
}

/// The word need not start the name: World map, used, comes before Map
/// controls. A landmark used as often still waits behind the commands.
#[test]
fn what_is_used_comes_first_wherever_the_word_is_in_its_name() {
    let mut b = Bench::new();
    let (map, word) = if has_words_by_hand() {
        (tr!("common-world-map"), in_language("map", "monde", "マップ").to_owned())
    } else {
        // a word of a command's name, or its start, that another row comes
        // first with (Chinese writes no spaces: any part)
        b.idle(60);
        let parts = |name: &'static str| {
            let letters: Vec<char> = name.chars().collect();
            let from = (0..letters.len()).filter(|&at| at == 0 || letters[at - 1] == ' ' || name.starts_with(|c| c >= '\u{3000}'));
            let of = |at: usize| (at + 1..=letters.len()).rev().map(move |end| (at, end));
            let text = |(at, end): (usize, usize)| (name, letters[at..end].iter().collect::<String>());
            from.flat_map(of).map(text).collect::<Vec<_>>()
        };
        let names = [tr!("common-world-map"), tr!("ui-bars-sit-on-ground")];
        let other_first = |(name, part): &(&str, String)| {
            b.clear();
            b.type_in(part);
            b.idle(20);
            b.search.list.names().iter().any(|n| n == name) && b.lit() != *name && !b.lit().is_empty()
        };
        let found = names.into_iter().flat_map(parts).find(other_first);
        b.clear();
        found.expect("a part of a name")
    };
    b.places = vec![crate::world::landmarks::SavedPlace {
        name: format!("{word} 21"),
        asset: uuid::Uuid::from_u128(1),
        favorite: false,
        folders: String::new(),
    }];
    b.idle(60);
    b.type_in(&word);
    assert_ne!(b.lit(), map);
    for used in [format!("{word} 21"), map.to_owned()] {
        b.clear();
        b.type_in(&used);
        assert_eq!(b.lit(), used);
        b.press(Key::Enter);
        assert!(!b.search.is_open());
        b.search.toggle(&b.ctx.clone(), false);
        b.idle(3);
        b.type_in(&word);
        assert_ne!(b.lit(), format!("{word} 21"));
    }
    assert_eq!(b.lit(), map);
}

#[test]
fn log_out_and_teleport_home_ask_first() {
    for (name, asks) in [
        (tr!("ui-bars-log-out"), Action::LogOut),
        (tr!("common-go-home"), Action::TeleportHome),
    ] {
        let mut b = Bench::new();
        b.type_in(name);
        assert_eq!(b.lit(), name);
        b.press(Key::Enter);
        assert_eq!(b.action, Some(asks));
        assert!(b.bar.is_none(), "{name} waits for the answer");
    }
}

/// The home there was before is lost: the second press sets the new one.
#[test]
fn set_home_to_here_asks_in_its_row() {
    let (name, question) = (tr!("world-set-home-here"), tr!("command-search-asks-home"));
    let used = |b: &Bench| !b.search.usage.most_used(usage::now()).is_empty();
    let set = |b: &Bench| matches!(b.bar, Some(BarAction::SetHome));
    let mut b = Bench::new();
    b.can_set_home = true;
    b.type_in(name);
    if b.search.lit().is_none() {
        b.press(Key::ArrowDown);
    }
    assert_eq!(b.lit(), name);
    // held down, it only asks; and so does a double one
    for _ in 0..90 {
        b.frame(vec![key(Key::Enter, Modifiers::NONE)]);
    }
    b.let_go(Key::Enter);
    assert!(b.text_at(question).is_some(), "asked");
    assert!(b.bar.is_none() && b.search.is_open() && !used(&b), "nothing is done yet");
    b.press(Key::Escape);
    assert!(b.text_at(question).is_none() && b.search.is_open(), "Escape ends the question only");
    b.press(Key::Enter);
    b.press(Key::Enter);
    assert!(b.text_at(question).is_some() && b.bar.is_none(), "a double Enter");
    b.press(Key::ArrowDown);
    b.press(Key::ArrowUp);
    assert_eq!(b.lit(), name);
    assert!(b.text_at(question).is_none(), "an arrow");
    // Ctrl+Enter, which leads a setting to its page, asks too
    for modifiers in [Modifiers::NONE, Modifiers::COMMAND] {
        b.press_with(Key::Enter, modifiers);
        assert!(b.text_at(question).is_some() && b.bar.is_none(), "{modifiers:?}");
        b.press(Key::Escape);
    }
    b.press(Key::Enter);
    b.wait();
    b.press(Key::Enter);
    assert!(set(&b) && !b.search.is_open() && used(&b), "the second one sets it");

    // with the pointer
    let mut b = Bench::new();
    b.can_set_home = true;
    b.type_in(name);
    // (until the row is not greyed any more)
    b.wait();
    // (its name is in the field too)
    let row = b.text_at(tr!("common-world")).expect("where it lives, in its row");
    b.click(row);
    assert!(b.text_at(question).is_some() && b.bar.is_none(), "asked");
    b.wait();
    b.click(row);
    assert!(set(&b) && !b.search.is_open());
}

#[test]
fn each_account_has_its_own_most_used() {
    let root = std::env::temp_dir().join(format!("aurora-usage-{}", uuid::Uuid::new_v4()));
    let (first, second) = (root.join("first"), root.join("second"));
    let uses = |b: &Bench| -> Vec<String> { b.search.usage.most_used(usage::now()).into_iter().map(str::to_owned).collect() };
    let choose = |b: &mut Bench, name: &str| {
        if !b.search.is_open() {
            b.search.toggle(&b.ctx.clone(), false);
            b.idle(3);
        }
        b.type_in(name);
        assert_eq!(b.lit(), name);
        b.press(Key::Enter);
    };
    let mut b = Bench::new();
    b.search.account(Some(&first));
    choose(&mut b, tr!("ui-bars-log-out"));
    let of_first = uses(&b);
    assert_eq!(of_first.len(), 1);

    // another account in the same session, without the first one's
    b.search.account(Some(&second));
    assert!(uses(&b).is_empty());
    choose(&mut b, tr!("common-go-home"));
    let of_second = uses(&b);
    assert_eq!(of_second.len(), 1);
    assert_ne!(of_first, of_second);

    // nobody: kept nowhere
    b.search.account(None);
    choose(&mut b, tr!("common-go-home"));

    // each one's file has its own only, and is emptied alone
    b.search.account(Some(&first));
    assert_eq!(uses(&b), of_first);
    b.search.forget_usage();
    b.search.account(Some(&second));
    assert_eq!(uses(&b), of_second);
    b.search.account(Some(&first));
    assert!(uses(&b).is_empty());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_very_long_folder_path_leaves_the_palette_its_width() {
    let field = |b: &Bench| b.ctx.memory(|m| m.area_rect(popup_id())).expect("the palette is drawn");
    let mut b = Bench::new();
    let before = field(&b).width();
    b.places = vec![crate::world::landmarks::SavedPlace {
        name: "Quokka quay ".repeat(20),
        asset: uuid::Uuid::from_u128(1),
        favorite: false,
        folders: "A folder in a folder › ".repeat(40),
    }];
    b.idle(20);
    b.type_in("quokka");
    assert!(b.lit().starts_with("Quokka quay"));
    assert_eq!(field(&b).width(), before);
    b.clear();
    b.idle(4);
    assert_eq!(field(&b).width(), before);
}

#[test]
fn escape_on_the_dot_of_a_changed_setting_comes_back_to_the_field() {
    let mut b = Bench::new();
    b.settings.snap_windows = !b.settings.snap_windows;
    b.type_in(tr!("ui-options-snap-windows"));
    // from the field through what the row holds
    for _ in 0..6 {
        b.press(Key::Tab);
        if b.search.steps_back() {
            break;
        }
    }
    assert!(b.search.steps_back(), "in the switch");
    b.press(Key::Tab);
    assert!(b.search.steps_back(), "on its dot");
    b.press(Key::Escape);
    assert!(b.search.is_open() && !b.search.steps_back());
}

#[test]
fn a_colour_picker_closes_with_the_palette() {
    let mut b = Bench::new();
    b.type_in(tr!("ui-options-my-messages"));
    b.press(Key::Enter);
    assert!(b.text_at(tr!("color-picker-title")).is_some());
    b.search.dismiss(&b.ctx.clone());
    b.idle(2);
    b.search.toggle(&b.ctx.clone(), false);
    b.idle(3);
    b.type_in(tr!("ui-options-my-messages"));
    assert_eq!(b.lit(), tr!("ui-options-my-messages"));
    assert!(b.text_at(tr!("color-picker-title")).is_none(), "and does not come back by itself");
}

/// Lists much shorter than their choices need.
fn short_lists(b: &Bench) {
    b.ctx.all_styles_mut(|style| style.spacing.combo_height = 80.0);
}

/// The keyboard's place in the open list: the choice's rectangle and whether
/// all of it is in view. None while the keyboard is not on a choice (it is on
/// the list's button until an arrow is pressed).
fn marked(b: &Bench) -> Option<(Rect, bool)> {
    let focused = b.ctx.memory(|m| m.focused())?;
    let choice = b.ctx.read_response(focused)?;
    egui::Popup::is_id_open(&b.ctx, choice.layer_id.id).then(|| (choice.rect, choice.interact_rect.height() >= choice.rect.height() - 0.5))
}

/// The text drawn last inside `rect`: a list is over its row.
fn text_in(shapes: &[egui::Shape], rect: Rect) -> Option<String> {
    shapes.iter().rev().find_map(|shape| match shape {
        egui::Shape::Text(t) if rect.contains(t.pos + t.galley.size() / 2.0) => Some(t.galley.text().to_owned()),
        egui::Shape::Vec(inner) => text_in(inner, rect),
        _ => None,
    })
}

/// The names of the choices in view in the open list.
fn shown_choices(b: &Bench) -> Vec<String> {
    fn texts(shape: &egui::Shape, list: Rect, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) if list.contains(t.pos + t.galley.size() / 2.0) => out.push(t.galley.text().to_owned()),
            egui::Shape::Vec(inner) => inner.iter().for_each(|shape| texts(shape, list, out)),
            _ => {}
        }
    }
    let list = b.search.list.open_choices(&b.ctx).expect("a list is open");
    let mut out = Vec::new();
    b.shapes.iter().for_each(|shape| texts(shape, list, &mut out));
    out
}

fn saved(b: &Bench) -> serde_json::Value {
    serde_json::to_value(&b.settings).expect("settings are written as JSON")
}

#[test]
fn a_long_list_opens_on_its_current_choice() {
    let mut b = Bench::new();
    short_lists(&b);
    b.settings.time_of_day = *crate::world::env::TIME_OF_DAY_ORDER.last().expect("the day has times");
    let names = crate::ui::bars::time_of_day();
    let current = names[b.settings.time_of_day as usize];
    let before = saved(&b);
    b.type_in(tr!("common-time-of-day"));
    assert_eq!(b.lit(), tr!("common-time-of-day"));
    b.press(Key::Enter);
    assert!(shown_choices(&b).iter().any(|name| name == current), "{current} is out of sight");
    // Enter at once changes nothing
    b.press(Key::Enter);
    assert!(!egui::Popup::is_any_open(&b.ctx));
    assert_eq!(saved(&b), before);
    // the arrows start from it, and what they mark stays in view
    b.press(Key::Enter);
    let order: Vec<u8> = std::iter::once(0).chain(crate::world::env::TIME_OF_DAY_ORDER).collect();
    for time in order.iter().rev().skip(1) {
        b.press(Key::ArrowUp);
        let (at, in_view) = marked(&b).expect("a choice is marked");
        assert_eq!(text_in(&b.shapes, at).as_deref(), Some(names[*time as usize]));
        assert!(in_view, "{} is out of sight", names[*time as usize]);
    }
    assert!(
        !shown_choices(&b).iter().any(|name| name == current),
        "the list is long enough to test with"
    );
    b.press(Key::Enter);
    assert_eq!(b.settings.time_of_day, 0);
}

impl Bench {
    /// The buttons pressed since the last call; none of them acts here.
    fn buttons_pressed(&mut self) -> Vec<String> {
        self.options.stand_in.replace(Vec::new()).expect("a stand-in for every button")
    }

    /// The rows of Preferences that are only a button and are there now, each
    /// lit in a palette of its own word.
    fn each_button(&mut self, mut test: impl FnMut(&mut Self, &options::cx::SettingRow)) -> usize {
        let index = options::palette_index().expect("built at once in a test");
        let mut rows = 0;
        for row in index.iter().map(|r| &r.row).filter(|row| row.asks.is_some() || row.opens) {
            if !self.search.is_open() {
                self.search.toggle(&self.ctx.clone(), false);
                self.idle(3);
            }
            self.clear();
            self.type_in(&row.label);
            if self.search.list.light(&row.key) {
                self.idle(2);
                test(self, row);
                rows += 1;
            }
        }
        rows
    }

    /// Long enough for a question to take an answer.
    fn wait(&mut self) {
        self.idle(40);
    }
}

/// What only opens something is pressed by the first Enter; the others ask,
/// the ones nobody marked too.
#[test]
fn a_button_that_takes_something_away_asks_for_a_second_enter() {
    let mut b = Bench::new();
    // (something to reset for the buttons that are greyed otherwise)
    b.settings.interface_colors.teal = Some([255, 0, 0, 255]);
    let (mut asking, mut wrong) = (0, Vec::new());
    let rows = b.each_button(|b, row| {
        let before = saved(b);
        b.press(Key::Enter);
        let first = b.buttons_pressed();
        let Some(question) = &row.asks else {
            if first != [row.label.as_str()] || b.search.is_open() {
                wrong.push(format!("{}: opens at the first Enter: {first:?}", row.key));
            }
            return;
        };
        if b.text_at(question).is_none() {
            // greyed: nothing to press
            assert!(first.is_empty(), "{}", row.key);
            return;
        }
        asking += 1;
        b.wait();
        if !first.is_empty() || saved(b) != before {
            wrong.push(format!("{}: the first Enter did it", row.key));
        }
        b.press(Key::Enter);
        if b.buttons_pressed() != [row.label.as_str()] || b.text_at(question).is_some() {
            wrong.push(format!("{}: the second Enter did not do it", row.key));
        }
    });
    println!("{rows} buttons, {asking} ask");
    assert!(asking >= 6 && rows > asking, "{asking} of {rows} ask");
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// "Every color", which asks.
fn asking() -> (Bench, &'static str) {
    let mut b = Bench::new();
    b.type_in(tr!("ui-options-all-colors"));
    let question = tr!("command-search-asks-colors");
    assert_eq!(b.lit(), tr!("ui-options-all-colors"));
    b.press(Key::Enter);
    assert!(b.text_at(question).is_some(), "asked");
    (b, question)
}

#[test]
fn escape_an_arrow_and_typing_take_the_question_back() {
    let (mut b, question) = asking();
    b.wait();
    b.press(Key::Escape);
    assert!(b.text_at(question).is_none() && b.search.is_open(), "Escape ends the question only");
    b.press(Key::Enter);
    b.wait();
    assert_eq!(b.buttons_pressed(), Vec::<String>::new(), "asked again");
    b.press(Key::ArrowDown);
    b.press(Key::ArrowUp);
    assert!(b.text_at(question).is_none(), "an arrow");
    assert_eq!(b.lit(), tr!("ui-options-all-colors"));
    b.press(Key::Enter);
    b.wait();
    b.press(Key::Backspace);
    assert!(b.text_at(question).is_none(), "typing");
    assert_eq!(b.buttons_pressed(), Vec::<String>::new());
}

/// A real Escape is heard by the app first (`App::command_search_input`) and
/// never comes to the interface: what it does is decided in `escape`.
#[test]
fn the_escape_the_app_hears_takes_one_step_at_a_time() {
    let (mut b, question) = asking();
    b.wait();
    let ctx = b.ctx.clone();
    b.search.escape(&ctx);
    b.idle(4);
    assert!(b.search.is_open(), "it ends the question only");
    assert!(b.text_at(question).is_none());
    assert_eq!(b.lit(), tr!("ui-options-all-colors"));
    b.press(Key::Enter);
    assert!(b.text_at(question).is_some(), "the field kept the keyboard: asked again");
    assert_eq!(b.buttons_pressed(), Vec::<String>::new());
    // two before the next frame
    b.search.escape(&ctx);
    b.search.escape(&ctx);
    assert!(!b.search.is_open(), "the next one closes it");

    let mut b = Bench::new();
    let ctx = b.ctx.clone();
    b.type_in(tr!("common-draw-distance"));
    b.press(Key::Enter);
    assert!(b.search.steps_back(), "the keyboard is on the slider");
    b.search.escape(&ctx);
    b.idle(4);
    assert!(b.search.is_open() && !b.search.steps_back(), "in the field again");
    b.search.escape(&ctx);
    assert!(!b.search.is_open());
}

impl Bench {
    /// The viewer's window loses the focus, as the app tells the palette,
    /// and is drawn on without it.
    fn window_left(&mut self) {
        self.search.window_left(&self.ctx.clone());
        self.focused = false;
        self.frame(vec![Event::WindowFocused(false)]);
        self.wait();
    }

    fn window_back(&mut self) {
        self.focused = true;
        self.frame(vec![Event::WindowFocused(true)]);
        self.idle(4);
    }
}

#[test]
fn it_stays_as_it_is_while_another_window_has_the_focus() {
    let mut b = Bench::new();
    b.type_in(in_language("shadow", "qualité", "影"));
    let first = b.lit();
    // (two rows may have one name)
    b.press(Key::ArrowDown);
    b.press(Key::ArrowDown);
    let (text, lit) = (b.search.list.query().to_owned(), b.lit());
    assert_ne!(lit, first);
    b.window_left();
    assert!(b.search.is_open());
    assert_eq!((b.search.list.query(), b.lit()), (text.as_str(), lit.clone()));
    b.window_back();
    assert_eq!((b.search.list.query(), b.lit()), (text.as_str(), lit));
    b.type_in("x");
    assert_eq!(b.search.list.query(), format!("{text}x"), "typed after what was there");
    b.search.escape(&b.ctx.clone());
    assert!(!b.search.is_open(), "Escape");

    let mut b = Bench::new();
    b.type_in(tr!("common-draw-distance"));
    b.window_left();
    b.window_back();
    b.click(pos2(20.0, 860.0));
    assert!(!b.search.is_open(), "a click in the world");
}

#[test]
fn a_question_ends_when_another_window_takes_the_focus() {
    let (mut b, question) = asking();
    b.window_left();
    assert!(b.text_at(question).is_none());
    b.window_back();
    assert_eq!(b.lit(), tr!("ui-options-all-colors"));
    b.press(Key::Enter);
    assert_eq!(b.buttons_pressed(), Vec::<String>::new(), "asked again");
    assert!(b.text_at(question).is_some());
}

#[test]
fn the_field_has_the_keyboard_when_the_focus_comes_back() {
    let mut b = Bench::new();
    b.type_in(tr!("common-draw-distance"));
    b.press(Key::Enter);
    assert!(b.search.steps_back(), "the keyboard is on the slider");
    let distance = b.settings.draw_distance;
    b.window_left();
    let nothing = b.ctx.memory(|m| m.focused());
    assert_eq!(nothing, None, "a window of the viewer outside may read the keys");
    b.window_back();
    b.press(Key::ArrowRight);
    assert_eq!(b.settings.draw_distance, distance);
    b.type_in("x");
    assert!(b.search.list.query().ends_with('x'));

    // the field's own keyboard taken by such a window (`outside_window_event`)
    let mut b = Bench::new();
    b.window_left();
    let field = b.ctx.memory(|m| m.focused()).expect("the field keeps it");
    b.ctx.memory_mut(|m| m.surrender_focus(field));
    b.wait();
    assert_eq!(b.ctx.memory(|m| m.focused()), None);
    b.window_back();
    b.type_in("x");
    assert_eq!(b.search.list.query(), "x");
}

/// Neither Enter held down nor a double one is the second.
#[test]
fn only_a_new_press_answers_the_question() {
    let (mut b, question) = asking();
    // a double one, whose second stays down
    for _ in 0..90 {
        b.frame(vec![key(Key::Enter, Modifiers::NONE)]);
    }
    b.let_go(Key::Enter);
    assert_eq!(b.buttons_pressed(), Vec::<String>::new());
    assert!(b.text_at(question).is_some(), "still asked");
    // the same with the keyboard on the button itself
    b.press(Key::Escape);
    // (past the controls of other rows, where the words find some)
    let on_it = |b: &Bench| b.search.steps_back() && b.lit() == tr!("ui-options-all-colors");
    for _ in 0..20 {
        if !on_it(&b) {
            b.press(Key::Tab);
        }
    }
    assert!(on_it(&b), "the keyboard is on the button");
    for _ in 0..90 {
        b.frame(vec![key(Key::Enter, Modifiers::NONE)]);
    }
    b.let_go(Key::Enter);
    assert_eq!(b.buttons_pressed(), Vec::<String>::new());
    assert!(b.text_at(question).is_some(), "asked");
    b.press(Key::Enter);
    assert_eq!(b.buttons_pressed(), [tr!("ui-options-all-colors")]);
}

#[test]
fn a_click_on_the_button_asks_too() {
    let mut b = Bench::new();
    b.type_in(tr!("ui-options-all-colors"));
    b.wait();
    let question = tr!("command-search-asks-colors");
    let button = b.text_at(tr!("ui-options-default-colors")).expect("its button");
    b.click(button);
    assert!(b.text_at(question).is_some(), "asked");
    b.click(button);
    assert_eq!(b.buttons_pressed(), Vec::<String>::new(), "a double click");
    b.wait();
    b.click(button);
    assert_eq!(b.buttons_pressed(), [tr!("ui-options-all-colors")]);
}

#[test]
fn the_second_enter_does_what_the_button_is_for() {
    let mut b = Bench::new();
    b.options.stand_in = None;
    b.settings.colors.chat_mine = [255, 0, 0, 255];
    b.type_in(tr!("ui-options-all-colors"));
    b.press(Key::Enter);
    b.wait();
    assert_ne!(b.settings.colors, crate::settings::ColorSettings::default());
    b.press(Key::Enter);
    assert_eq!(b.settings.colors, crate::settings::ColorSettings::default(), "what the button does");
}

/// Every list of choices the palette draws on this computer.
#[test]
fn every_list_is_used_with_the_keyboard() {
    let mut b = Bench::new();
    short_lists(&b);
    let index = options::palette_index().expect("built at once in a test");
    let before = saved(&b);
    let mut lists = 0;
    let mut wrong = Vec::new();
    for row in index.iter().map(|r| &r.row).filter(|row| row.inline) {
        b.clear();
        b.type_in(&row.label);
        if !b.search.list.light(&row.key) {
            continue;
        }
        b.idle(2);
        b.press(Key::Enter);
        b.idle(4);
        if egui::Popup::is_any_open(&b.ctx) && b.text_at(tr!("color-picker-title")).is_none() {
            lists += 1;
            b.press(Key::Enter);
            if saved(&b) != before || egui::Popup::is_any_open(&b.ctx) {
                wrong.push(format!("{}: Enter at once changed it or left it open", row.key));
            }
            b.press(Key::Enter);
            // (the current choice may be the last one, or the first)
            let reached = [Key::ArrowDown, Key::ArrowUp].into_iter().any(|arrow| {
                b.press(arrow);
                marked(&b).is_some_and(|(_, in_view)| in_view)
            });
            if !reached {
                wrong.push(format!("{}: the arrows mark nothing in view", row.key));
            }
        }
        b.press(Key::Escape);
        b.settings = Settings::default();
        if !b.search.is_open() {
            b.search.toggle(&b.ctx.clone(), false);
            b.idle(3);
        }
    }
    println!("{lists} lists");
    assert!(lists > 20, "{lists} lists opened");
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_list_without_a_current_choice_starts_on_its_first() {
    let mut b = Bench::new();
    b.settings.audio.output_device = "A headset that is unplugged".to_owned();
    b.type_in(tr!("ui-options-audio-output"));
    assert_eq!(b.lit(), tr!("ui-options-audio-output"));
    b.press(Key::Enter);
    b.press(Key::ArrowDown);
    let (at, in_view) = marked(&b).expect("a choice is marked");
    assert_eq!(text_in(&b.shapes, at).as_deref(), Some(tr!("ui-options-system-default")));
    assert!(in_view);
    b.press(Key::Enter);
    assert_eq!(b.settings.audio.output_device, "");
    // and the same from the list's own button
    b.settings.audio.output_device = "A headset that is unplugged".to_owned();
    for _ in 0..6 {
        if !b.search.steps_back() {
            b.press(Key::Tab);
        }
    }
    b.press(Key::Space);
    b.press(Key::ArrowDown);
    let (at, _) = marked(&b).expect("a choice is marked");
    assert_eq!(text_in(&b.shapes, at).as_deref(), Some(tr!("ui-options-system-default")));
}

const RESTORE_CONTROLLER: [(&str, &str); 2] = [
    ("game_controls.restore_device", "command-search-asks-controller"),
    ("game_controls.restore_device_options", "command-search-asks-controller-axes"),
];

/// Two controllers, both with mappings and axes of their own, the first one
/// chosen, and the row of the button `link` lit.
fn two_controllers(link: &str) -> (Bench, String) {
    use crate::game_control::device::Options;
    let mut b = Bench::new();
    b.options.stand_in = None;
    let mut own = Options::default();
    own.axis_map[0] = 3;
    own.axes[0].multiplier = -1;
    for (id, name) in [("a", "Pad A"), ("b", "Pad B")] {
        b.options.game_control.devices.push(crate::game_control::DeviceView {
            id: id.to_owned(),
            name: name.to_owned(),
            ..Default::default()
        });
        b.settings.game_control.devices.insert(id.to_owned(), own.save(name, true));
    }
    let index = options::palette_index().expect("built at once in a test");
    let row = index.iter().map(|r| &r.row).find(|r| r.key.ends_with(&format!(":{link}")));
    let row = row.expect("the button's row");
    b.type_in(&row.label);
    b.idle(20);
    assert!(b.search.list.light(&row.key), "{link} is listed");
    b.idle(2);
    let question = row.asks.clone().expect("it asks");
    (b, question)
}

fn controllers(b: &Bench) -> [Option<String>; 2] {
    ["a", "b"].map(|id| b.settings.game_control.devices.get(id).cloned())
}

/// The controller unplugged between the question and its answer: the page
/// takes the next one, which is not the one that was asked about.
#[test]
fn a_question_about_a_controller_never_resets_another() {
    for (link, asks) in RESTORE_CONTROLLER {
        // seen before the second Enter, on its frame, and on the ones that
        // bring it to the button
        for late in 0..6 {
            let (mut b, question) = two_controllers(link);
            assert_eq!(question, aurora_i18n::text(asks), "{link}");
            let before = controllers(&b);
            let about = |name: &str| format!("{name} · {question}");
            b.press(Key::Enter);
            b.wait();
            assert!(b.text_at(&about("Pad A")).is_some(), "{link}: the question names its controller");
            assert_eq!(controllers(&b), before);
            if late == 0 {
                b.options.game_control.devices.remove(0);
                b.idle(1);
            }
            b.frame(stroke(Key::Enter, Modifiers::NONE).to_vec());
            for frame in 1..=20 {
                if frame == late {
                    b.options.game_control.devices.remove(0);
                }
                b.idle(1);
            }
            assert_eq!(controllers(&b)[1], before[1], "{link}, {late}: the other one was reset");
            assert!(b.text_at(&about("Pad A")).is_none(), "{link}, {late}: the question is over");
        }
    }
}

/// The question is over when its controller goes, and what follows is a new
/// one, which waits for its own answer.
#[test]
fn a_new_question_is_asked_about_the_next_controller() {
    for (link, _) in RESTORE_CONTROLLER {
        let (mut b, question) = two_controllers(link);
        let before = controllers(&b);
        let about = |name: &str| format!("{name} · {question}");
        b.press(Key::Enter);
        b.wait();
        b.options.game_control.devices.remove(0);
        b.idle(2);
        assert!(
            b.text_at(&about("Pad A")).is_none() && b.text_at(&about("Pad B")).is_none(),
            "{link}: over"
        );
        b.press(Key::Enter);
        assert!(b.text_at(&about("Pad B")).is_some(), "{link}: asked anew");
        // (too early: a double press)
        b.press(Key::Enter);
        b.wait();
        assert_eq!(controllers(&b), before, "{link}: asked only");
        b.press(Key::Enter);
        assert_eq!(controllers(&b)[0], before[0], "{link}");
        assert_ne!(controllers(&b)[1], before[1], "{link}: the one asked about");
    }
}

#[test]
fn the_controller_asked_about_is_the_one_reset() {
    for (link, _) in RESTORE_CONTROLLER {
        let (mut b, _) = two_controllers(link);
        let before = controllers(&b);
        b.press(Key::Enter);
        b.wait();
        // (another one that goes changes nothing)
        b.options.game_control.devices.remove(1);
        b.press(Key::Enter);
        assert_ne!(controllers(&b)[0], before[0], "{link}");
        assert_eq!(controllers(&b)[1], before[1], "{link}");
    }
}

/// A controller connected while the palette is open brings its rows, and
/// they go with it.
#[test]
fn the_rows_of_a_controller_come_and_go_with_it() {
    for (link, _) in RESTORE_CONTROLLER {
        let (mut b, _) = two_controllers(link);
        let index = options::palette_index().expect("built at once in a test");
        let row = index.iter().map(|r| &r.row).find(|r| r.key.ends_with(&format!(":{link}")));
        let row = row.expect("the button's row");
        let both = std::mem::take(&mut b.options.game_control.devices);
        b.idle(20);
        assert!(!b.search.list.light(&row.key), "{link}: no controller, no row");
        b.options.game_control.devices = both;
        b.idle(20);
        assert!(b.search.list.light(&row.key), "{link}: connected, its row is there");
    }
}

/// The names and the rows the Graphics page has with DLSS or MetalFX are in
/// the palette when the page shows them, and only then.
#[test]
fn what_the_graphics_page_shows_in_another_state_is_found() {
    use aurora_render::{DlssSupport as Dlss, MetalFxSupport as MetalFx};
    let index = options::palette_index().expect("built at once in a test");
    let known: std::collections::HashSet<_> = index.iter().map(|r| (r.row.page, r.row.tab, r.row.id)).collect();
    let (mode, interpolation) = (tr!("ui-options-dlss-quality"), tr!("ui-options-metalfx-fg"));
    for (dlss, chosen, reconstruction, metalfx) in [
        (Dlss::NotBuilt, false, false, MetalFx::NotMacOs),
        (Dlss::Ready, false, false, MetalFx::NotMacOs),
        (Dlss::Ready, true, false, MetalFx::NotMacOs),
        (Dlss::Ready, true, true, MetalFx::NotMacOs),
        (Dlss::NoFiles, true, false, MetalFx::NotMacOs),
        (Dlss::Failed, true, true, MetalFx::NotMacOs),
        (Dlss::NotBuilt, false, false, MetalFx::Ready),
    ] {
        let state = format!("{dlss:?} {chosen} {reconstruction} {metalfx:?}");
        let mut b = Bench::new();
        b.settings.antialiasing = 7;
        b.settings.dlss = chosen;
        b.settings.dlss_rr = reconstruction;
        b.options.dlss = dlss;
        b.options.metalfx = metalfx;
        b.options.metalfx_fg = metalfx;
        let there: Vec<SettingRow> = drawn_everywhere(&mut b)
            .into_iter()
            .filter_map(|(row, there, _)| there.then_some(row))
            .collect();
        let keys: std::collections::HashSet<&str> = there.iter().map(|row| row.key.as_str()).collect();
        assert_eq!(keys.len(), there.len(), "{state}: two rows with one key");
        // every row the page has, its name in this state included
        let mut met = Default::default();
        let tabs: Vec<(Page, usize)> = (0..Page::Graphics.tabs().len()).map(|tab| (Page::Graphics, tab)).collect();
        let ctx = egui::Context::default();
        crate::ui::login::test_output(ctx.run_ui(egui::RawInput::default(), |ui| {
            options::palette_rows(ui, &b.p, &mut b.settings, &mut b.options, &tabs, &mut [], &mut met);
        }));
        for ((page, tab), rows) in &met {
            let missing = rows.iter().filter(|id| !known.contains(&(*page, *tab, **id))).count();
            assert_eq!(missing, 0, "{state}: {missing} rows of {page:?} {tab} are not in the palette");
        }
        // (`dlss_wanted`: never in a build without DLSS)
        let drawing = aurora_render::dlss_wanted(chosen) && matches!(dlss, Dlss::Ready | Dlss::Failed);
        for (name, there) in [(mode, drawing), (interpolation, metalfx == MetalFx::Ready)] {
            b.type_in(name);
            b.idle(60);
            assert_eq!(b.lit() == name, there, "{state}: {}", b.lit());
            b.clear();
        }
    }
}

/// Used in the state it is there in, and not lost in the one it is not.
#[test]
fn a_row_of_another_state_comes_back_with_what_is_used_often() {
    use aurora_render::MetalFxSupport as MetalFx;
    let mut b = Bench::new();
    b.menus = true;
    b.options.metalfx_fg = MetalFx::Ready;
    let name = tr!("ui-options-metalfx-fg");
    b.type_in(name);
    b.idle(60);
    assert_eq!(b.lit(), name);
    b.press(Key::Enter);
    let reopen = |b: &mut Bench| {
        b.search.toggle(&b.ctx.clone(), false);
        b.search.toggle(&b.ctx.clone(), false);
        b.idle(60);
    };
    for (state, listed) in [(MetalFx::Ready, true), (MetalFx::NotMacOs, false), (MetalFx::Ready, true)] {
        b.options.metalfx_fg = state;
        reopen(&mut b);
        assert_eq!(b.search.list.names() == [name], listed, "{state:?}: {:?}", b.search.list.names());
    }
}

/// The file of what is used holds no asset id, and what was used is known
/// again when it is read back.
#[test]
fn no_asset_id_is_kept_with_what_is_used() {
    use crate::world::env_select::SettingsChoice;
    let folder = std::env::temp_dir().join(format!("aurora-usage-{}", uuid::Uuid::new_v4()));
    let ids = [1, 2, 3].map(|n: u128| uuid::Uuid::from_u128(0x5085_7636_aaaa_bbbb_cccc_dddd_eeee_0000 + n));
    let mut b = Bench::new();
    b.search.account(Some(&folder));
    b.places = vec![crate::world::landmarks::SavedPlace {
        name: "Qxzharbour".into(),
        asset: ids[0],
        favorite: false,
        folders: String::new(),
    }];
    let choice = |n: usize, name: &str| SettingsChoice {
        item: uuid::Uuid::from_u128(n as u128),
        asset: ids[n],
        name: name.into(),
    };
    b.environments.sky = vec![choice(1, "Qxzsky"), choice(2, "Qxzother")];
    b.idle(60);
    // the landmark, its row of the map and one of the two skies
    let mut chosen = Vec::new();
    for (name, down) in [("Qxzharbour", 0), ("Qxzharbour", 1), ("Qxzother", 0)] {
        if !b.search.is_open() {
            b.search.toggle(&b.ctx.clone(), false);
            b.idle(60);
        }
        b.clear();
        b.type_in(name);
        for _ in 0..down {
            b.press(Key::ArrowDown);
        }
        b.press(Key::Enter);
        chosen.push(b.action.take().expect("it is done"));
    }
    let teleport = Action::Teleport {
        asset: ids[0],
        name: "Qxzharbour".into(),
    };
    assert!(
        chosen.contains(&teleport) && chosen.contains(&Action::ShowOnMap(ids[0])),
        "{chosen:?}"
    );
    assert!(matches!(&chosen[2], Action::Environment(crate::ui::environment::EnvAction::Pick(_, id)) if *id == ids[2]));

    let file = folder.join("command_search_usage.json");
    assert!(crate::saves::wait_for(&file, crate::saves::BEFORE_READ));
    let kept = std::fs::read_to_string(&file).unwrap().to_lowercase();
    assert_eq!(kept.matches("\"key\"").count(), 3, "{kept}");
    for id in ids {
        assert!(
            !kept.contains(&id.to_string()) && !kept.contains(&id.simple().to_string()),
            "{kept}"
        );
    }

    // read back: the sky used comes before its namesake
    b.search.account(None);
    b.search.account(Some(&folder));
    b.search.toggle(&b.ctx.clone(), false);
    b.idle(60);
    b.type_in("qxz");
    let names = b.search.list.names();
    let at = |name: &str| names.iter().position(|n| n == name).expect("listed");
    assert!(at("Qxzother") < at("Qxzsky"), "{names:?}");
    std::fs::remove_dir_all(folder).unwrap();
}

/// "shadows", another name of Shadow quality: its slider may be lit, as
/// Enter only goes into it.
#[test]
fn a_slider_found_by_another_name_is_lit_and_enter_goes_into_it() {
    let mut b = Bench::new();
    b.idle(60);
    let name = tr!("ui-options-shadow-quality");
    b.type_in(in_language("shadows", "ombres", "影"));
    if !has_words_by_hand() {
        let index = options::palette_index().expect("built at once in a test");
        let row = index.iter().find(|r| r.row.label == name).expect("it is a setting");
        let found = row.row.other_names.iter().any(|word| {
            b.clear();
            b.type_in(word);
            b.search.list.names().first().is_some_and(|first| first == name)
        });
        assert!(found, "by one of {:?}", row.row.other_names);
    }
    assert_eq!(b.lit(), name);
    let before = saved(&b);
    b.press(Key::Enter);
    assert_eq!(saved(&b), before, "nothing changed yet");
    assert!(b.search.steps_back(), "the keyboard is on the slider");
    b.press(Key::ArrowLeft);
    b.press(Key::ArrowRight);
    b.press(Key::ArrowRight);
    assert_ne!(saved(&b), before);
}

/// Every row that comes first by another of its names or by its help: lit
/// where Enter changes nothing, and not where it would.
#[test]
fn a_row_found_by_another_word_is_lit_only_where_enter_changes_nothing() {
    let mut b = Bench::new();
    b.idle(60);
    let index = options::palette_index().expect("built at once in a test");
    let (mut lit, mut waiting, mut wrong) = (0, 0, Vec::new());
    for row in index
        .iter()
        .map(|r| &r.row)
        .filter(|row| row.acts && row.asks.is_none() && !row.opens)
    {
        let text = rank::Text::new(&row.label, "", "");
        let mut helps: Vec<&str> = row.hint.split(|c: char| !c.is_alphanumeric()).collect();
        helps.sort_by_key(|word| std::cmp::Reverse(word.chars().count()));
        let words = row.other_names.iter().map(String::as_str).chain(helps.into_iter().take(1));
        for word in words.filter(|word| !word.is_empty() && !rank::Query::new(word).is_in_name(&text)) {
            if !b.search.is_open() {
                b.search.toggle(&b.ctx.clone(), false);
                b.idle(3);
            }
            b.clear();
            b.type_in(word);
            if !b.search.list.is_first(&row.key) {
                continue;
            }
            let is_lit = b.search.lit().is_some();
            let (before, uses) = (saved(&b), b.search.usage.scores(0.0));
            if !is_lit {
                b.press(Key::ArrowDown);
            }
            b.press(Key::Enter);
            // (a use is counted when something changed or was pressed)
            let did = saved(&b) != before || b.search.usage.scores(0.0) != uses;
            if is_lit {
                lit += 1;
            } else {
                waiting += 1;
            }
            // (nothing to press: greyed or no control at all; and a switch
            // that is not alone in its row, held back as any switch is though
            // Enter only goes to it: three check boxes, voice with its button)
            let not_alone = [":windows_stop_left", ":audio.voice_enabled"]
                .iter()
                .any(|key| row.key.ends_with(key));
            let idle = !did && (not_alone || b.search.list.nothing_to_press(row.id));
            if is_lit == did && !(idle && !is_lit) {
                wrong.push(format!("{} by {word}: lit {is_lit}, Enter does something {did}", row.key));
            }
            while b.search.steps_back() {
                b.press(Key::Escape);
            }
            b.settings = Settings::default();
            break;
        }
    }
    println!("{lit} lit, {waiting} wait");
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert!(lit > 15 && waiting > 15, "{lit} lit, {waiting} wait");
}
