//! A drop-down list opens with its current choice in view.

use super::choice_value;
use super::elide_tests::Frames;
use egui::{Event, Id, Key, Modifiers, Pos2, Rect};

const CHOICES: usize = 40;

/// A window with one long list.
struct Bench {
    frames: Frames,
    value: usize,
    button: Rect,
    button_id: Id,
    /// The current choice is greyed.
    greyed: bool,
    /// The entries fully in view, once the list is drawn.
    shown: Vec<usize>,
}

impl Bench {
    fn new(value: usize) -> Self {
        let frames = Frames::new();
        crate::theme::Theme::default().apply(&frames.ctx, 1.0);
        let mut bench = Self {
            frames,
            value,
            button: Rect::NOTHING,
            button_id: Id::NULL,
            greyed: false,
            shown: Vec::new(),
        };
        bench.idle(2);
        bench
    }

    fn frame(&mut self, events: Vec<Event>) {
        let (mut shown, value, button, button_id) = (Vec::new(), &mut self.value, &mut self.button, &mut self.button_id);
        let greyed = self.greyed.then_some(*value);
        self.frames.run(events, |ui| {
            shown.clear(); // a pass before this one was not shown
            let list = egui::ComboBox::from_id_salt("list").selected_text("list").show_ui(ui, |ui| {
                for i in 0..CHOICES {
                    let entry = ui.add_enabled_ui(greyed != Some(i), |ui| choice_value(ui, value, i, format!("choice {i}")));
                    let entry = entry.inner;
                    if !ui.is_sizing_pass() && ui.clip_rect().contains_rect(entry.rect) {
                        shown.push(i);
                    }
                }
            });
            (*button, *button_id) = (list.response.rect, list.response.id);
        });
        self.shown = shown;
    }

    fn idle(&mut self, frames: usize) {
        for _ in 0..frames {
            self.frame(Vec::new());
        }
    }

    fn click(&mut self, pos: Pos2) {
        for pressed in [true, false] {
            let button = egui::PointerButton::Primary;
            let modifiers = Modifiers::NONE;
            self.frame(vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers,
                },
            ]);
        }
    }

    fn open_with_keyboard(&mut self) {
        let button = self.button_id;
        self.frames.ctx.memory_mut(|m| m.request_focus(button));
        self.idle(1);
        self.press(Key::Space);
        self.idle(4);
    }

    fn wheel_to_top(&mut self) {
        let over = self.button.center_bottom() + egui::vec2(0.0, 60.0);
        self.frame(vec![
            Event::PointerMoved(over),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, 5000.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: Modifiers::NONE,
            },
        ]);
    }

    fn press(&mut self, key: Key) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            }]);
        }
    }
}

#[test]
fn a_long_list_opened_with_the_pointer_shows_its_current_choice() {
    for value in [0, 1, 20, CHOICES - 1] {
        let mut bench = Bench::new(value);
        bench.click(bench.button.center());
        bench.idle(4);
        assert!(
            !bench.shown.is_empty() && bench.shown.len() < CHOICES / 2,
            "the list is longer than it shows"
        );
        assert!(bench.shown.contains(&value), "{value} is not in {:?}", bench.shown);
        assert_eq!(bench.value, value);
    }
}

#[test]
fn a_long_list_opened_with_the_keyboard_shows_its_current_choice() {
    let mut bench = Bench::new(30);
    bench.open_with_keyboard();
    assert!(bench.shown.contains(&30), "30 is not in {:?}", bench.shown);
    assert_eq!(bench.value, 30);
}

#[test]
fn the_first_frame_of_an_opening_list_shows_its_current_choice() {
    for value in [0, 20, CHOICES - 1] {
        let mut bench = Bench::new(value);
        bench.click(bench.button.center());
        for _ in 0..4 {
            if !bench.shown.is_empty() {
                break;
            }
            bench.idle(1);
        }
        assert!(bench.shown.contains(&value), "{value} is not in {:?}", bench.shown);
        let opened = bench.shown.clone();
        bench.idle(10);
        assert_eq!(bench.shown, opened, "it stays there");
    }
}

#[test]
fn an_open_list_stays_where_the_user_scrolls_it() {
    let mut bench = Bench::new(30);
    bench.click(bench.button.center());
    bench.idle(4);
    bench.wheel_to_top();
    bench.idle(60);
    assert_eq!(bench.shown.first(), Some(&0), "scrolled back to the top");
    assert!(!bench.shown.contains(&30));

    // closed and opened again, it is back on the current choice
    bench.press(Key::Escape);
    bench.idle(2);
    assert!(bench.shown.is_empty(), "closed");
    bench.click(bench.button.center());
    bench.idle(4);
    assert!(bench.shown.contains(&30), "30 is not in {:?}", bench.shown);
}

#[test]
fn the_arrows_start_from_the_current_choice_and_stay_in_view() {
    // Enter at once closes the list: the keyboard is still on its button
    let mut bench = Bench::new(30);
    bench.open_with_keyboard();
    bench.press(Key::Enter);
    bench.idle(2);
    assert!(bench.shown.is_empty(), "closed");
    assert_eq!(bench.value, 30);

    for (key, reached) in [(Key::ArrowDown, 38), (Key::ArrowUp, 22)] {
        let mut bench = Bench::new(30);
        bench.open_with_keyboard();
        for _ in 0..8 {
            bench.press(key);
            bench.idle(3);
        }
        assert!(bench.shown.contains(&reached), "{reached} is not in {:?}", bench.shown);
        bench.press(Key::Enter);
        assert_eq!(bench.value, reached);
    }
}

#[test]
fn without_a_current_choice_the_arrows_start_from_the_first() {
    let mut bench = Bench::new(CHOICES);
    bench.open_with_keyboard();
    bench.press(Key::ArrowDown);
    bench.idle(3);
    bench.press(Key::Enter);
    assert_eq!(bench.value, 0);
}

#[test]
fn from_a_greyed_current_choice_the_arrows_start_from_the_first() {
    let mut bench = Bench::new(30);
    bench.greyed = true;
    bench.open_with_keyboard();
    assert!(bench.shown.contains(&30), "30 is not in {:?}", bench.shown);
    bench.press(Key::ArrowDown);
    bench.idle(3);
    bench.press(Key::Enter);
    assert_eq!(bench.value, 0);
}

#[test]
fn the_first_arrow_starts_from_the_current_choice_wherever_the_list_is_scrolled() {
    // opened with the pointer, nothing has the keyboard
    for keyboard in [false, true] {
        let mut bench = Bench::new(20);
        if keyboard {
            bench.open_with_keyboard();
        } else {
            bench.click(bench.button.center());
            bench.idle(4);
        }
        bench.wheel_to_top();
        bench.idle(60);
        assert_eq!(bench.shown.first(), Some(&0), "scrolled to the top");
        bench.press(Key::ArrowDown);
        bench.idle(4);
        assert!(bench.shown.contains(&21), "21 is not in {:?}", bench.shown);
        bench.press(Key::Enter);
        assert_eq!(bench.value, 21);
    }
}
