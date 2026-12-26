//! A selection held past a text field's scroll area scrolls it (#4913), and
//! only that scroll area.

use super::{text_edit, text_edit_output};

const SCREEN: egui::Vec2 = egui::vec2(600.0, 400.0);
const VIEW_HEIGHT: f32 = 150.0;

fn long_text() -> String {
    (0..200).map(|i| format!("Line {i} of a long text\n")).collect()
}

struct Harness {
    ctx: egui::Context,
    time: f64,
}

impl Harness {
    fn new() -> Self {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        Self { ctx, time: 0.0 }
    }

    /// One frame; returns the scroll offset `ui` reports.
    fn frame(&mut self, events: Vec<egui::Event>, mut ui: impl FnMut(&mut egui::Ui) -> f32) -> f32 {
        self.time += 1.0 / 60.0;
        let mut offset = 0.0;
        self.ctx
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
                    focused: true,
                    time: Some(self.time),
                    predicted_dt: 1.0 / 60.0,
                    events,
                    ..Default::default()
                },
                |root| offset = ui(root),
            )
            .textures_delta
            .clear();
        offset
    }
}

fn press(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn selection(ctx: &egui::Context, id: egui::Id) -> egui::text::CCursorRange {
    egui::TextEdit::load_state(ctx, id)
        .and_then(|state| state.cursor.char_range())
        .expect("a selection")
}

#[test]
fn a_selection_held_past_a_scroll_area_scrolls_it_faster_while_held_and_both_ways() {
    let mut h = Harness::new();
    let mut text = long_text();
    let id = egui::Id::unique("field");
    let field = |ui: &mut egui::Ui, text: &mut String| {
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt("area")
            .max_height(VIEW_HEIGHT)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                text_edit(ui, egui::TextEdit::multiline(text).id(id).desired_width(f32::INFINITY));
            })
            .state
            .clamped_offset()
            .y
    };
    let mut run = |h: &mut Harness, events| h.frame(events, |ui| field(ui, &mut text));
    for _ in 0..3 {
        run(&mut h, Vec::new());
    }
    let start = egui::pos2(100.0, 30.0);
    run(&mut h, vec![egui::Event::PointerMoved(start)]);
    run(&mut h, vec![press(start, true)]);
    let anchor = selection(&h.ctx, id).secondary.index;

    // inside the view, away from its edges: nothing scrolls
    run(&mut h, vec![egui::Event::PointerMoved(egui::pos2(100.0, 80.0))]);
    let mut offset = 0.0;
    for _ in 0..10 {
        offset = run(&mut h, Vec::new());
    }
    assert_eq!(offset, 0.0);

    // held below it: it scrolls, faster the longer it is held
    run(&mut h, vec![egui::Event::PointerMoved(egui::pos2(100.0, VIEW_HEIGHT + 40.0))]);
    let mut steps = Vec::new();
    for _ in 0..90 {
        let now = run(&mut h, Vec::new());
        steps.push(now - offset);
        offset = now;
    }
    assert!(steps.iter().all(|s| *s > 0.0), "{steps:?}");
    assert!(steps[80] > steps[5] * 1.5, "it speeds up: {steps:?}");
    let held = selection(&h.ctx, id);
    assert_eq!(held.secondary.index, anchor, "the selection keeps its start");
    assert!(held.primary.index.0 > anchor.0 + 200, "the selection follows: {held:?}");

    // above it: back up
    let low = run(&mut h, vec![egui::Event::PointerMoved(egui::pos2(100.0, 2.0))]);
    assert!(run(&mut h, Vec::new()) < low);

    // released: nothing moves any more
    let released = run(&mut h, vec![press(egui::pos2(100.0, 2.0), false)]);
    for _ in 0..10 {
        offset = run(&mut h, Vec::new());
    }
    assert_eq!(offset, released);
}

#[test]
fn a_field_outside_any_scroll_area_never_scrolls_another_one() {
    let mut h = Harness::new();
    let mut text = long_text();
    let mut other = long_text();
    let id = egui::Id::unique("clipped");
    // a field clipped by its panel, not by a scroll area, drawn before an
    // unrelated scroll area that would take egui's scroll delta
    let draw = |ui: &mut egui::Ui, text: &mut String, other: &mut String| {
        ui.scope(|ui| {
            ui.set_clip_rect(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(SCREEN.x, VIEW_HEIGHT)));
            text_edit_output(ui, egui::TextEdit::multiline(text).id(id).desired_width(f32::INFINITY));
        });
        egui::Area::new(egui::Id::unique("other_area"))
            .fixed_pos(egui::pos2(0.0, 250.0))
            .show(ui.ctx(), |ui| {
                crate::ui::scroll_area::ScrollArea::vertical()
                    .id_salt("other")
                    .max_height(100.0)
                    .show(ui, |ui| {
                        ui.add(egui::TextEdit::multiline(other).desired_width(300.0));
                    })
                    .state
                    .clamped_offset()
                    .y
            })
            .inner
    };
    let mut run = |h: &mut Harness, events| h.frame(events, |ui| draw(ui, &mut text, &mut other));
    for _ in 0..3 {
        run(&mut h, Vec::new());
    }
    let start = egui::pos2(100.0, 30.0);
    run(&mut h, vec![egui::Event::PointerMoved(start)]);
    run(&mut h, vec![press(start, true)]);
    run(&mut h, vec![egui::Event::PointerMoved(egui::pos2(100.0, VIEW_HEIGHT - 2.0))]);
    let mut offset = 0.0;
    for _ in 0..30 {
        offset = run(&mut h, Vec::new());
    }
    assert_eq!(offset, 0.0);
    assert!(selection(&h.ctx, id).primary.index.0 > 0, "the field still selects");
}
