//! A drop-down list opens with its current choice in view.

use super::elide_tests::Frames;
use super::{ChoiceList as _, choice_value};
use egui::{Event, Id, Key, Modifiers, Pos2, Rect};

const CHOICES: usize = 40;

/// A window with one list, a long one unless told otherwise.
struct Bench {
    frames: Frames,
    choices: usize,
    /// What ends the name of every entry.
    ending: &'static str,
    value: usize,
    button: Rect,
    button_id: Id,
    /// The current choice is greyed.
    greyed: bool,
    /// egui's own list and entries, to compare with.
    plain: bool,
    /// The most layouts one frame took.
    layouts: usize,
    /// What the last frame painted.
    painted: Vec<egui::Shape>,
    /// Where the third entry was drawn last.
    third: Rect,
    /// How far the entries reach past the right side of their room.
    over: f32,
    /// The entries fully in view, once the list is drawn.
    shown: Vec<usize>,
}

impl Bench {
    fn new(value: usize) -> Self {
        let frames = Frames::new();
        crate::theme::Theme::default().apply(&frames.ctx, 1.0);
        let mut bench = Self {
            frames,
            choices: CHOICES,
            ending: "",
            value,
            button: Rect::NOTHING,
            button_id: Id::NULL,
            greyed: false,
            plain: false,
            layouts: 0,
            painted: Vec::new(),
            third: Rect::NOTHING,
            over: 0.0,
            shown: Vec::new(),
        };
        bench.idle(2);
        bench
    }

    fn frame(&mut self, events: Vec<Event>) {
        let (mut shown, value, button, button_id) = (Vec::new(), &mut self.value, &mut self.button, &mut self.button_id);
        let (greyed, plain, mut layouts) = (self.greyed.then_some(*value), self.plain, 0);
        let (choices_len, ending, third, mut over) = (self.choices, self.ending, &mut self.third, 0.0);
        self.painted = self.frames.shapes(events, |ui| {
            shown.clear(); // a pass before this one was not shown
            over = 0.0;
            layouts += 1;
            let mut choices = |ui: &mut egui::Ui| {
                for i in 0..choices_len {
                    let label = format!("choice {i}{ending}");
                    let entry = ui.add_enabled_ui(greyed != Some(i), |ui| {
                        if plain {
                            ui.selectable_value(value, i, label)
                        } else {
                            choice_value(ui, value, i, label)
                        }
                    });
                    let entry = entry.inner;
                    if i == 2 {
                        *third = entry.rect;
                    }
                    over = f32::max(over, entry.rect.right() - ui.clip_rect().right());
                    if !ui.is_sizing_pass() && ui.clip_rect().contains_rect(entry.rect) {
                        shown.push(i);
                    }
                }
            };
            let list = egui::ComboBox::from_id_salt("list").selected_text("list");
            let list = if plain {
                list.show_ui(ui, &mut choices)
            } else {
                list.show_choices(ui, &mut choices)
            };
            (*button, *button_id) = (list.response.rect, list.response.id);
        });
        self.layouts = self.layouts.max(layouts);
        (self.shown, self.over) = (shown, over);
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

    fn is_open(&self) -> bool {
        egui::ComboBox::is_open(&self.frames.ctx, self.button_id)
    }

    /// The open list's box.
    fn list(&self) -> Rect {
        let popup = self.button_id.with("popup");
        self.frames.ctx.memory(|m| m.area_rect(popup)).expect("the list")
    }

    /// The boxes and the texts of the last frame, where they are, in an order
    /// of their own. The right side of a list `wider` than another is moved
    /// back by as much.
    fn look(&self, wider: f32) -> Vec<String> {
        let list = self.list();
        let side = |mut rect: Rect| {
            if rect.top() >= list.top() {
                for x in [&mut rect.min.x, &mut rect.max.x] {
                    *x -= if *x > list.center().x { wider } else { 0.0 };
                }
            }
            rect
        };
        let mut look: Vec<String> = self
            .painted
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Rect(r) if r.fill.a() > 0 || r.stroke.width > 0.0 => {
                    Some(format!("{:?} {:?} {:?} {:?}", side(r.rect), r.corner_radius, r.fill, r.stroke))
                }
                egui::Shape::Text(t) => Some(format!("{:?} {}", t.pos, t.galley.text())),
                _ => None,
            })
            .collect();
        look.sort();
        look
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

#[test]
fn opening_a_list_takes_one_layout_per_frame() {
    for value in [0, 20, CHOICES - 1, CHOICES] {
        for keyboard in [false, true] {
            let mut bench = Bench::new(value);
            bench.layouts = 0;
            if keyboard {
                bench.open_with_keyboard();
            } else {
                bench.click(bench.button.center());
            }
            bench.idle(10);
            assert!(bench.is_open());
            assert_eq!(bench.layouts, 1, "choice {value}, keyboard {keyboard}");
        }
    }
}

#[test]
fn a_long_list_looks_as_egui_draws_it() {
    // (its first entry the current one: both open at the top)
    let [ours, egui] = [false, true].map(|plain| {
        let mut bench = Bench::new(0);
        bench.plain = plain;
        bench.click(bench.button.center());
        // past the fade and the opening of the bar's strip
        bench.idle(60);
        let (list, room) = (bench.list(), bench.frames.ctx.global_style().spacing.combo_height);
        assert!(
            list.height() >= room && list.height() < room + 40.0,
            "it stops at its height: {list:?}"
        );
        assert!(bench.shown.len() < CHOICES / 2, "it is longer than it shows");
        bench
    });
    // egui's list grows a point past its button while the bar's strip opens
    // (its width is rounded up each frame); ours keeps the button's width
    let wider = egui.list().width() - ours.list().width();
    assert!((0.0..=1.0).contains(&wider), "{wider} narrower");
    assert_eq!(ours.look(0.0), egui.look(wider));
}

#[test]
fn a_long_list_shows_its_scroll_bar() {
    let mut bench = Bench::new(CHOICES - 1);
    bench.click(bench.button.center());
    bench.idle(60);
    let list = bench.list();
    let width = bench.frames.ctx.global_style().spacing.scroll.bar_width;
    let bars = bench.painted.iter().filter_map(|shape| match shape {
        egui::Shape::Rect(r) if r.fill.a() > 0 && (r.rect.width() - width).abs() < 0.5 && list.contains_rect(r.rect) => Some(r.rect),
        _ => None,
    });
    let bars: Vec<Rect> = bars.collect();
    let [track, handle] = bars[..] else {
        panic!("a track and its handle, not {bars:?}");
    };
    assert!(handle.height() < track.height() / 2.0, "{handle:?} in {track:?}");
    assert!((handle.bottom() - track.bottom()).abs() < 1.0, "at the end, with the last choice");
}

#[test]
fn a_list_closes_and_picks_as_egui_does() {
    /// What is done, the list open, and whether it closes and what is chosen.
    type Case = (&'static str, fn(&mut Bench), bool, usize);
    let cases: [Case; 5] = [
        ("a click outside", |b| b.click(egui::pos2(900.0, 700.0)), true, CHOICES),
        ("a click on the button", |b| b.click(b.button.center()), true, CHOICES),
        ("Escape", |b| b.press(Key::Escape), true, CHOICES),
        // (it picks and leaves the list open)
        (
            "the arrows, then Enter",
            |b| {
                for key in [Key::ArrowDown, Key::ArrowDown, Key::Enter] {
                    b.press(key);
                    b.idle(2);
                }
            },
            false,
            1,
        ),
        ("a click on an entry", |b| b.click(b.third.center()), true, 2),
    ];
    for (what, act, closes, chosen) in cases {
        for plain in [true, false] {
            // (without a current choice, both start from the top)
            let mut bench = Bench::new(CHOICES);
            bench.plain = plain;
            bench.click(bench.button.center());
            bench.idle(10);
            assert!(bench.is_open());
            act(&mut bench);
            bench.idle(2);
            assert_eq!(
                (!bench.is_open(), bench.value),
                (closes, chosen),
                "{what}, egui's own list: {plain}"
            );
        }
    }
}

#[test]
fn a_short_list_looks_as_egui_draws_it() {
    for scale in [0.8, 0.9, 1.0, 1.1, 1.25, 1.5] {
        for choices in 1..=6 {
            let [ours, egui] = [false, true].map(|plain| {
                let mut bench = Bench::new(0);
                bench.frames.ctx.set_zoom_factor(scale);
                (bench.plain, bench.choices) = (plain, choices);
                bench.idle(2);
                bench.click(bench.button.center());
                bench.idle(60);
                assert!(bench.is_open());
                bench.look(0.0)
            });
            assert_eq!(ours, egui, "{choices} entries at {scale}");
        }
    }
}

#[test]
fn a_list_shows_entries_wider_than_its_button_whole() {
    for scale in [0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 2.0] {
        for choices in [4, CHOICES] {
            let [ours, egui] = [false, true].map(|plain| {
                let mut bench = Bench::new(0);
                bench.frames.ctx.set_zoom_factor(scale);
                (bench.plain, bench.choices, bench.ending) = (plain, choices, ", with a name longer than the button");
                bench.idle(2);
                bench.click(bench.button.center());
                bench.idle(60);
                assert!(bench.is_open());
                bench
            });
            let widths = [ours.list().width(), egui.list().width()];
            let what = format!("{choices} entries at {scale}: {widths:?}, over {} and {}", ours.over, egui.over);
            assert!(ours.list().width() > ours.button.width() + 50.0, "{what}");
            assert!(ours.over <= 0.0, "{what}");
            // (nor wrapped)
            assert_eq!(ours.third.height(), egui.third.height(), "{what}");
        }
    }
}

#[test]
fn a_click_on_the_scroll_bar_scrolls_and_leaves_the_list_open() {
    let mut bench = Bench::new(0);
    bench.click(bench.button.center());
    bench.idle(60);
    let list = bench.list();
    // (the bar stands inside the popup's margin)
    let bar = bench.frames.ctx.global_style().spacing.scroll.bar_width;
    bench.click(list.right_bottom() - egui::vec2(7.0 + bar / 2.0, 20.0));
    bench.idle(60);
    assert!(bench.is_open());
    assert!(
        bench.shown.first().is_some_and(|first| *first > 0),
        "it moved on: {:?}",
        bench.shown
    );
    assert_eq!(bench.value, 0);
    // elsewhere in the list and outside, a click closes it as before
    bench.click(egui::pos2(900.0, 700.0));
    bench.idle(2);
    assert!(!bench.is_open());
}
