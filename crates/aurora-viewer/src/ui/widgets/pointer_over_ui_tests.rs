//! A press is the interface's where a window lies under the cursor, whatever
//! egui's own pointer says (#6657): after typing, which clears egui's pointer
//! (`PointerGone`, app/typing_pointer.rs) until the mouse moves, and before
//! egui's next pass has seen a pointer that just moved. `pointer_over_ui`
//! decides every button and the wheel (app.rs, `WindowEvent::MouseInput` and
//! `MouseWheel`); a press on bare world stays the world's.

use super::*;

const SCREEN: egui::Rect = egui::Rect {
    min: egui::Pos2::ZERO,
    max: egui::pos2(800.0, 600.0),
};
/// The window (a Build window's transform rows), at its top the field.
const WINDOW: egui::Rect = egui::Rect {
    min: egui::pos2(100.0, 100.0),
    max: egui::pos2(400.0, 300.0),
};
const FIELD: egui::Pos2 = egui::pos2(160.0, 112.0);
/// Bare world, beside the window.
const WORLD: egui::Pos2 = egui::pos2(600.0, 450.0);

struct Fixture {
    ctx: egui::Context,
    text: String,
    time: f64,
}

impl Fixture {
    fn new() -> Self {
        Self {
            ctx: egui::Context::default(),
            text: String::from("0.0"),
            time: 0.0,
        }
    }

    /// One pass, as the app runs it: the window with its field, then the
    /// root's free room recorded at the end of the root closure.
    fn pass(&mut self, events: Vec<egui::Event>) {
        self.time += 1.0 / 60.0;
        let text = &mut self.text;
        let mut output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(SCREEN),
                time: Some(self.time),
                events,
                ..Default::default()
            },
            |ui| {
                let ctx = ui.ctx().clone();
                egui::Area::new(egui::Id::unique("transform_window"))
                    .order(egui::Order::Middle)
                    .fixed_pos(WINDOW.min)
                    .show(&ctx, |ui| {
                        ui.set_min_size(WINDOW.size());
                        ui.add(egui::TextEdit::singleline(text).desired_width(120.0));
                    });
                record_root_room(ui);
            },
        );
        // no renderer takes the font atlas here
        output.textures_delta.clear();
    }

    /// The pointer on the field, a click into it, then a number typed with
    /// the mouse left still: typing_pointer.rs hides the pointer, and egui
    /// has none until the mouse moves.
    fn typed_in_the_field() -> Self {
        let mut f = Self::new();
        for _ in 0..3 {
            f.pass(vec![egui::Event::PointerMoved(FIELD)]);
        }
        f.pass(click(FIELD, egui::PointerButton::Primary));
        f.pass(vec![]);
        assert!(f.ctx.text_edit_focused(), "the click puts the field in typing");
        f.pass(vec![egui::Event::Text("45".into()), egui::Event::PointerGone]);
        // (egui forgets the interaction position one pass later; the app
        // keeps drawing passes while the mouse rests)
        f.pass(vec![]);
        assert!(!f.ctx.input(|i| i.pointer.has_pointer()), "typing leaves egui with no pointer");
        assert!(!f.ctx.is_pointer_over_egui(), "egui's own test no longer sees the window");
        f
    }
}

fn click(pos: egui::Pos2, button: egui::PointerButton) -> Vec<egui::Event> {
    [true, false]
        .into_iter()
        .map(|pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        })
        .collect()
}

const BUTTONS: [egui::PointerButton; 3] = [
    egui::PointerButton::Primary,
    egui::PointerButton::Secondary,
    egui::PointerButton::Middle,
];

#[test]
fn a_field_keeps_its_press_after_typing_with_the_pointer_still() {
    for button in BUTTONS {
        let mut f = Fixture::typed_in_the_field();
        // the press reaches winit before egui's next pass: the app decides it now
        assert!(pointer_over_ui(&f.ctx, FIELD), "{button:?}: the window keeps its press");
        // egui then gets the press there, and agrees
        f.pass(click(FIELD, button));
        assert!(f.ctx.is_pointer_over_egui(), "{button:?}");
        assert!(pointer_over_ui(&f.ctx, FIELD), "{button:?}");
    }
}

#[test]
fn the_wheel_over_the_window_after_typing_stays_the_windows() {
    let f = Fixture::typed_in_the_field();
    // MouseWheel zooms the camera only when the interface does not take it
    assert!(pointer_over_ui(&f.ctx, FIELD));
    assert!(pointer_over_ui(&f.ctx, egui::pos2(380.0, 280.0)), "anywhere on the window");
}

#[test]
fn a_press_on_bare_world_after_typing_is_still_the_worlds() {
    // the mouse moved to the world after typing: the press comes before
    // egui's next pass has seen the move
    let f = Fixture::typed_in_the_field();
    assert!(!pointer_over_ui(&f.ctx, WORLD));
    // typing with the pointer resting on the world (a field focused from the
    // keyboard): the world keeps its press, as before
    let mut f = Fixture::new();
    f.pass(vec![egui::Event::PointerMoved(FIELD)]);
    f.pass(click(FIELD, egui::PointerButton::Primary));
    f.pass(vec![egui::Event::PointerMoved(WORLD)]);
    f.pass(vec![egui::Event::Text("4".into()), egui::Event::PointerGone]);
    f.pass(vec![]);
    for button in BUTTONS {
        assert!(!pointer_over_ui(&f.ctx, WORLD), "{button:?}");
    }
    // and once egui sees a press there, it agrees
    f.pass(click(WORLD, egui::PointerButton::Primary));
    assert!(!f.ctx.is_pointer_over_egui());
}

#[test]
fn a_press_made_as_the_pointer_reaches_the_window_is_the_windows() {
    // low frame rate: the pointer moves from the world onto the field and
    // presses before egui's next pass, which still has it on the world
    let mut f = Fixture::new();
    for _ in 0..3 {
        f.pass(vec![egui::Event::PointerMoved(WORLD)]);
    }
    assert!(!f.ctx.is_pointer_over_egui(), "egui still has the pointer on the world");
    assert!(pointer_over_ui(&f.ctx, FIELD));
    // the reverse: the pointer left the window for the world, egui still has
    // it on the window; a press on the world is the world's
    let mut f = Fixture::new();
    for _ in 0..3 {
        f.pass(vec![egui::Event::PointerMoved(FIELD)]);
    }
    assert!(f.ctx.is_pointer_over_egui(), "egui still has the pointer on the window");
    assert!(!pointer_over_ui(&f.ctx, WORLD));
}

/// egui's rule for a background area (`Context::is_pointer_over_egui`): the
/// interface only outside the room the root Ui left free.
#[test]
fn a_background_area_follows_egui_s_rule_at_the_cursor() {
    const STRIP: egui::Rect = egui::Rect {
        min: egui::Pos2::ZERO,
        max: egui::pos2(800.0, 40.0),
    };
    const LINES: egui::Rect = egui::Rect {
        min: egui::pos2(20.0, 400.0),
        max: egui::pos2(300.0, 500.0),
    };
    let ctx = egui::Context::default();
    let pass = |events: Vec<egui::Event>| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(SCREEN),
                events,
                ..Default::default()
            },
            |ui| {
                let ctx = ui.ctx().clone();
                // a strip the root Ui lays out (as a top panel would)...
                ui.allocate_space(STRIP.size());
                // ...and background areas, over it and in the free room
                for (name, rect) in [("bg_over_strip", STRIP), ("bg_lines", LINES)] {
                    egui::Area::new(egui::Id::unique(name))
                        .order(egui::Order::Background)
                        .fixed_pos(rect.min)
                        .show(&ctx, |ui| {
                            ui.allocate_exact_size(rect.size(), Sense::click());
                        });
                }
                record_root_room(ui);
            },
        );
        output.textures_delta.clear();
    };
    for _ in 0..3 {
        pass(vec![]);
    }
    let on_strip = egui::pos2(400.0, 20.0);
    let on_lines = egui::pos2(150.0, 450.0);
    let bare = egui::pos2(600.0, 300.0);
    assert!(interface_at(&ctx, on_strip), "outside the free room: the interface's");
    assert!(!interface_at(&ctx, on_lines), "in the free room: the world's");
    assert!(!interface_at(&ctx, bare));
    // the same answers egui gives once its pointer is there
    for pos in [on_strip, on_lines, bare] {
        pass(vec![egui::Event::PointerMoved(pos)]);
        assert_eq!(interface_at(&ctx, pos), ctx.is_pointer_over_egui(), "at {pos:?}");
    }
}

/// A tablet's screen keeps an edge for its status bar: the bars are laid out
/// in a child of the root (app.rs), whose room is the one recorded, so a
/// finger on such a bar is on the interface.
#[test]
fn a_bar_laid_out_inside_the_screens_insets_is_the_interfaces() {
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let content = egui::Rect::from_min_max(egui::pos2(0.0, 40.0), screen.max);
    for _ in 0..2 {
        let input = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        crate::ui::login::test_output(ctx.run_ui(input, |ui| {
            let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(content));
            egui::Panel::top("inset_bar").exact_size(30.0).show(&mut inner, |_| {});
            record_root_room(&inner);
        }));
    }
    assert!(point_over_ui(&ctx, egui::pos2(400.0, 55.0)), "on the bar");
    assert!(point_over_ui(&ctx, egui::pos2(400.0, 20.0)), "on the screen's own edge");
    assert!(!point_over_ui(&ctx, egui::pos2(400.0, 300.0)), "on the world");
}
