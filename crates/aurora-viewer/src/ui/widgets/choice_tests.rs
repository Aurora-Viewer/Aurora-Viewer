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
    /// The height the list asks for, egui's usual one unless told.
    height: Option<f32>,
    /// The most layouts one frame took.
    layouts: usize,
    /// What the last frame painted.
    painted: Vec<egui::Shape>,
    /// Where the third entry was drawn last.
    third: Rect,
    /// How far the entries reach past the right side of their room.
    over: f32,
    /// How tall the entries are together.
    tall: f32,
    /// The scroll areas the entries are in: egui's own, and ours.
    areas: usize,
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
            height: None,
            layouts: 0,
            painted: Vec::new(),
            third: Rect::NOTHING,
            over: 0.0,
            tall: 0.0,
            areas: 0,
            shown: Vec::new(),
        };
        bench.idle(2);
        bench
    }

    fn frame(&mut self, events: Vec<Event>) {
        let (mut shown, value, button, button_id) = (Vec::new(), &mut self.value, &mut self.button, &mut self.button_id);
        let (greyed, plain, mut layouts) = (self.greyed.then_some(*value), self.plain, 0);
        let height = self.height;
        let (choices_len, ending, third, mut over) = (self.choices, self.ending, &mut self.third, 0.0);
        let (mut all, mut areas) = (Rect::NOTHING, 0);
        self.painted = self.frames.shapes(events, |ui| {
            shown.clear(); // a pass before this one was not shown
            over = 0.0;
            all = Rect::NOTHING;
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
                    all |= entry.rect;
                    areas = ui.stack().iter().filter(|s| s.kind() == Some(egui::UiKind::ScrollArea)).count();
                    over = f32::max(over, entry.rect.right() - ui.clip_rect().right());
                    if !ui.is_sizing_pass() && ui.clip_rect().contains_rect(entry.rect) {
                        shown.push(i);
                    }
                }
            };
            let list = egui::ComboBox::from_id_salt("list").selected_text("list");
            let list = match (plain, height) {
                (true, None) => list.show_ui(ui, &mut choices),
                (true, Some(height)) => list.height(height).show_ui(ui, &mut choices),
                (false, None) => list.show_choices(ui, &mut choices),
                (false, Some(height)) => list.show_choices_within(ui, height, &mut choices),
            };
            (*button, *button_id) = (list.response.rect, list.response.id);
        });
        self.layouts = self.layouts.max(layouts);
        (self.shown, self.over) = (shown, over);
        (self.tall, self.areas) = (all.height(), areas);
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
        self.wheel(5000.0);
    }

    /// Up with a positive `points`.
    fn wheel(&mut self, points: f32) {
        let over = self.button.center_bottom() + egui::vec2(0.0, 60.0);
        self.frame(vec![
            Event::PointerMoved(over),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, points),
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
fn a_list_with_a_height_of_its_own_is_as_tall_as_egui_makes_it() {
    let usual = {
        let mut bench = Bench::new(30);
        bench.click(bench.button.center());
        bench.idle(60);
        bench.shown.len()
    };
    // (the last one is taller than the list needs)
    for (height, choices) in [(300.0, CHOICES), (320.0, CHOICES), (450.0, CHOICES), (450.0, 8)] {
        let [ours, egui] = [false, true].map(|plain| {
            let mut bench = Bench::new(choices - 2);
            (bench.plain, bench.choices, bench.height) = (plain, choices, Some(height));
            bench.click(bench.button.center());
            bench.idle(60);
            bench
        });
        assert_eq!(ours.list().height(), egui.list().height(), "{choices} entries in {height}");
        assert!(ours.shown.contains(&(choices - 2)), "the current choice is not in {:?}", ours.shown);
        assert!(ours.shown.len() > usual, "no more than usual: {:?}", ours.shown);
    }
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

#[test]
fn a_list_that_fits_is_in_no_scroll_area_of_ours() {
    for scale in [0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 2.0] {
        // the room, as much more than the entries take
        for more in [-1.0, 0.0, 1.0] {
            let open = |plain: bool, room: Option<f32>| {
                let mut bench = Bench::new(3);
                bench.frames.ctx.set_zoom_factor(scale);
                if let Some(room) = room {
                    bench.frames.ctx.all_styles_mut(|s| s.spacing.combo_height = room);
                }
                (bench.plain, bench.choices) = (plain, 4);
                bench.idle(2);
                bench.click(bench.button.center());
                bench
            };
            let mut measured = open(true, None);
            measured.idle(10);
            let room = Some(measured.tall + more);
            let [mut ours, mut egui] = [false, true].map(|plain| open(plain, room));
            for frame in 0..60 {
                ours.idle(1);
                egui.idle(1);
                let what = format!("frame {frame}, room {room:?}, scale {scale}");
                assert_eq!(ours.shown.is_empty(), egui.shown.is_empty(), "{what}");
                if ours.shown.is_empty() {
                    continue;
                }
                assert_eq!(ours.areas, if more < 0.0 { 2 } else { 1 }, "{what}");
                if more >= 0.0 {
                    assert_eq!(ours.look(0.0), egui.look(0.0), "{what}");
                }
            }
            assert!(ours.is_open());
        }
    }
}

#[test]
fn a_list_that_grows_while_open_gets_its_scroll_bar() {
    let open = |plain: bool| {
        let mut bench = Bench::new(0);
        (bench.plain, bench.choices) = (plain, 4);
        bench.idle(1);
        bench.open_with_keyboard();
        // to the second entry (in egui's list the first press goes to the first)
        for _ in 0..if plain { 2 } else { 1 } {
            bench.press(Key::ArrowDown);
            bench.idle(2);
        }
        bench.idle(20);
        bench
    };
    let (mut bench, mut egui) = (open(false), open(true));
    assert_eq!(bench.areas, 1);
    let entry = bench.frames.ctx.memory(|m| m.focused());
    assert!(entry.is_some_and(|entry| entry != bench.button_id));

    // egui keeps an open list as tall as it opened: the rest is scrolled to
    let opened = bench.list().height();
    (bench.choices, egui.choices) = (CHOICES, CHOICES);
    for frame in 0..60 {
        bench.idle(1);
        egui.idle(1);
        assert_eq!(bench.list().height(), opened, "frame {frame}");
        assert_eq!(egui.list().height(), opened, "frame {frame}, egui's");
        assert_eq!(bench.shown, egui.shown, "frame {frame}");
    }
    assert_eq!(bench.areas, 2);
    // (egui's drifts wider while the bar appears, ours stays)
    assert_eq!(bench.list().width(), bench.button.width());
    let wider = egui.list().width() - bench.list().width();
    assert_eq!(bench.look(0.0), egui.look(wider), "with its bar");
    assert_eq!(bench.frames.ctx.memory(|m| m.focused()), entry, "the arrows go on from there");
    bench.press(Key::Enter);
    assert_eq!(bench.value, 1);

    // short again, it stays as it is until it is closed
    bench.choices = 4;
    bench.idle(20);
    assert_eq!((bench.areas, bench.shown.len()), (2, 4));
    bench.click(egui::pos2(900.0, 700.0));
    bench.idle(2);
    bench.click(bench.button.center());
    bench.idle(10);
    assert_eq!((bench.areas, bench.shown.len()), (1, 4));
}

/// Sound devices are looked for while their list can already be open.
#[test]
fn a_current_choice_found_while_the_list_is_open_comes_into_view_once() {
    // (a list that all fitted until then, and one with a bar)
    for before in [1, 4, 20] {
        for keyboard in [false, true] {
            let mut bench = Bench::new(30);
            bench.choices = before;
            bench.idle(1);
            if keyboard {
                bench.open_with_keyboard();
            } else {
                bench.click(bench.button.center());
            }
            bench.idle(20);
            assert_eq!(bench.shown.first(), Some(&0));

            let what = format!("{before} entries, then {CHOICES}, keyboard {keyboard}");
            bench.choices = CHOICES;
            bench.idle(4);
            assert!(bench.shown.contains(&30), "{what}: 30 is not in {:?}", bench.shown);
            let found = bench.shown.clone();
            bench.idle(20);
            assert_eq!(bench.shown, found, "{what}: it stays there");

            // never again: neither after a scroll nor when it comes back
            bench.wheel_to_top();
            bench.idle(60);
            assert_eq!(bench.shown.first(), Some(&0), "{what}");
            bench.choices = 20;
            bench.idle(4);
            bench.choices = CHOICES;
            bench.idle(20);
            assert_eq!(bench.shown.first(), Some(&0), "{what}: found a second time");
            assert_eq!(bench.value, 30);
        }
    }
}

#[test]
fn a_current_choice_found_late_leaves_a_list_in_use_alone() {
    // scrolled
    let mut bench = Bench::new(35);
    bench.choices = 30;
    bench.idle(1);
    bench.click(bench.button.center());
    bench.idle(20);
    bench.wheel(-100.0);
    bench.idle(60);
    let scrolled = bench.shown.clone();
    assert!(scrolled.first().is_some_and(|first| *first > 0), "{scrolled:?}");
    bench.choices = CHOICES;
    bench.idle(20);
    assert_eq!(bench.shown, scrolled);

    // the arrows are on an entry
    for before in [4, 30] {
        let mut bench = Bench::new(35);
        bench.choices = before;
        bench.idle(1);
        bench.open_with_keyboard();
        bench.press(Key::ArrowDown);
        bench.idle(20);
        let entry = bench.frames.ctx.memory(|m| m.focused());
        bench.choices = CHOICES;
        bench.idle(20);
        assert_eq!(bench.shown.first(), Some(&0), "from {before} entries");
        assert_eq!(bench.frames.ctx.memory(|m| m.focused()), entry);
        bench.press(Key::Enter);
        assert_eq!(bench.value, 0);
    }
}

#[test]
fn an_open_list_follows_a_change_of_the_interface_scale() {
    for (choices, areas) in [(4, 1), (CHOICES, 2)] {
        let [mut ours, mut egui] = [false, true].map(|plain| {
            let mut bench = Bench::new(0);
            (bench.plain, bench.choices) = (plain, choices);
            bench.idle(1);
            bench.click(bench.button.center());
            bench.idle(20);
            bench
        });
        for scale in [0.9, 1.5, 0.75, 2.0, 1.0] {
            for bench in [&mut ours, &mut egui] {
                bench.frames.ctx.set_zoom_factor(scale);
                bench.idle(20);
            }
            let what = format!("{choices} entries at {scale}");
            assert_eq!(ours.is_open(), egui.is_open(), "{what}");
            assert_eq!(ours.shown, egui.shown, "{what}");
            assert_eq!(ours.areas, areas, "{what}");
        }
    }
}

#[test]
fn a_list_at_the_scale_of_the_bars_knows_its_scroll_bar() {
    // (`bar_scale` gives such a list's layer a transform)
    let mut bench = Bench::new(0);
    bench.click(bench.button.center());
    bench.idle(60);
    let scale = egui::emath::TSTransform::from_scaling(1.5);
    let layer = egui::LayerId::new(egui::Order::Foreground, bench.button_id.with("popup"));
    bench.frames.ctx.set_transform_layer(layer, scale);
    bench.idle(2);

    let bar = bench.frames.ctx.global_style().spacing.scroll.bar_width;
    let on_bar = bench.list().right_bottom() - egui::vec2(7.0 + bar / 2.0, 20.0);
    bench.click(scale * on_bar);
    bench.idle(60);
    assert!(bench.is_open());
    assert!(
        bench.shown.first().is_some_and(|first| *first > 0),
        "it moved on: {:?}",
        bench.shown
    );

    // an entry, where the bar would be without the scale
    bench.wheel_to_top();
    bench.idle(60);
    bench.click(egui::pos2(on_bar.x, (scale * bench.third.center()).y));
    bench.idle(2);
    assert_eq!((bench.is_open(), bench.value), (false, 2));
}

/// For a list drawn elsewhere: the texts on screen once `draw`'s list, whose
/// button reads `value`, is open.
pub(crate) fn opened(value: &str, mut draw: impl FnMut(&mut egui::Ui)) -> Vec<String> {
    let mut frames = Frames::new();
    crate::theme::Theme::default().apply(&frames.ctx, 1.0);
    let mut texts = Vec::new();
    for _ in 0..3 {
        texts = frames.run(Vec::new(), &mut draw);
    }
    let pos = texts.iter().find(|t| t.source == value).expect("the list's value").rect.center();
    for pressed in [true, false] {
        let click = Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frames.run(vec![Event::PointerMoved(pos), click], &mut draw);
    }
    for _ in 0..4 {
        texts = frames.run(Vec::new(), &mut draw);
    }
    texts.into_iter().map(|t| t.source).collect()
}

/// The current choice `value` is on screen twice, on the button and in the
/// open list; `first`, the list's first entry, is scrolled away.
pub(crate) fn assert_opens_on(texts: &[String], value: &str, first: &str) {
    assert_eq!(texts.iter().filter(|t| *t == value).count(), 2, "{value} is in view: {texts:?}");
    assert!(!texts.iter().any(|t| t == first), "the list is longer than it shows: {texts:?}");
}
