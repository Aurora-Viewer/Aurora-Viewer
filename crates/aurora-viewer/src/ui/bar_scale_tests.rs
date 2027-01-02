use super::*;
use crate::ui::login::test_output;
use egui::{Event, PointerButton, RawInput, pos2, vec2};

fn input(events: Vec<Event>) -> RawInput {
    RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0))),
        events,
        ..Default::default()
    }
}

fn island_layer() -> LayerId {
    LayerId::new(Order::Middle, Id::unique("test_island"))
}

/// An island of the bars: an area they place in their own points, with a
/// label and a button.
fn island(ctx: &Context, clicked: &mut bool) {
    egui::Area::new(island_layer().id)
        .order(Order::Middle)
        .fixed_pos(pos2(10.0, 10.0))
        .constrain(false)
        .show(ctx, |ui| {
            ui.label("Bars");
            *clicked |= ui.add_sized(vec2(50.0, 20.0), egui::Button::new("Go")).clicked();
        });
}

fn texts(output: &egui::FullOutput) -> Vec<egui::epaint::TextShape> {
    fn collect(shape: &Shape, out: &mut Vec<egui::epaint::TextShape>) {
        match shape {
            Shape::Text(text) => out.push(text.clone()),
            Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for clipped in &output.shapes {
        collect(&clipped.shape, &mut out);
    }
    out
}

/// A frame of the bars at `ratio`, the island drawn in a scope.
fn frame(ctx: &Context, ratio: f32, events: Vec<Event>, clicked: &mut bool) -> egui::FullOutput {
    set_ratio(ctx, ratio);
    test_output(ctx.run_ui(input(events), |ui| {
        scope(ui.ctx(), || island(ui.ctx(), clicked));
        end_frame(ui.ctx());
    }))
}

fn label(output: &egui::FullOutput) -> egui::epaint::TextShape {
    texts(output)
        .into_iter()
        .find(|t| t.galley.text() == "Bars")
        .expect("the island's label")
}

fn font_size(text: &egui::epaint::TextShape) -> f32 {
    text.galley.job.sections[0].format.font_id.size
}

#[test]
fn the_ratio_is_one_until_set_and_never_unusable() {
    let ctx = Context::default();
    assert_eq!(ratio(&ctx), 1.0);
    for wrong in [f32::NAN, f32::INFINITY, 0.0, -1.0] {
        set_ratio(&ctx, wrong);
        assert_eq!(ratio(&ctx), 1.0, "{wrong}");
    }
    set_ratio(&ctx, 1.5);
    assert_eq!(ratio(&ctx), 1.5);
}

/// At the windows' scale the bars draw as they always did: no transform,
/// their text as laid out.
#[test]
fn at_the_same_scale_nothing_is_scaled() {
    let ctx = Context::default();
    let mut clicked = false;
    for _ in 0..2 {
        frame(&ctx, 1.0, Vec::new(), &mut clicked);
    }
    let out = frame(&ctx, 1.0, Vec::new(), &mut clicked);
    assert_eq!(ctx.layer_transform_to_global(island_layer()), None);
    let body = ctx.global_style().text_styles[&egui::TextStyle::Body].size;
    assert_eq!(font_size(&label(&out)), body);
}

/// The bars at twice the windows' scale: their island is shown twice as
/// big from the screen's origin, its text laid out at twice its size (its
/// glyphs rasterized at the size shown), and a click lands on its button
/// where it is shown.
#[test]
fn the_bars_are_scaled_with_sharp_text_and_their_clicks() {
    let ctx = Context::default();
    let mut clicked = false;
    for _ in 0..2 {
        frame(&ctx, 1.0, Vec::new(), &mut clicked);
    }
    let plain = label(&frame(&ctx, 1.0, Vec::new(), &mut clicked));
    for _ in 0..2 {
        frame(&ctx, 2.0, Vec::new(), &mut clicked);
    }
    let out = frame(&ctx, 2.0, Vec::new(), &mut clicked);
    assert_eq!(ctx.layer_transform_to_global(island_layer()), Some(TSTransform::from_scaling(2.0)));
    let sharp = label(&out);
    assert_eq!(font_size(&sharp), font_size(&plain) * 2.0, "laid out at the size shown");
    assert_eq!(sharp.galley.pixels_per_point, plain.galley.pixels_per_point);
    assert!((sharp.pos - plain.pos * 2.0).length() < 0.5, "{:?} {:?}", sharp.pos, plain.pos);
    let (shown, twice) = (sharp.galley.rect.size(), plain.galley.rect.size() * 2.0);
    assert!((shown - twice).length() < 2.0, "shown {shown:?}, twice the plain one {twice:?}");
    // the button ends the island, in the bars' points: shown at twice that
    let button = ctx.memory(|m| m.area_rect(island_layer().id)).expect("the island's area").max - Vec2::splat(5.0);
    let at = button * 2.0;
    for pressed in [true, false] {
        let click = vec![
            Event::PointerMoved(at),
            Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            },
        ];
        frame(&ctx, 2.0, click, &mut clicked);
    }
    assert!(clicked, "the click on the button shown at {at:?} reached it");
}

/// A layer the bars no longer draw loses its scale.
#[test]
fn a_layer_no_longer_drawn_loses_its_scale() {
    let ctx = Context::default();
    let mut clicked = false;
    for _ in 0..2 {
        frame(&ctx, 1.5, Vec::new(), &mut clicked);
    }
    assert!(ctx.layer_transform_to_global(island_layer()).is_some());
    let _ = test_output(ctx.run_ui(input(Vec::new()), |ui| end_frame(ui.ctx())));
    assert_eq!(ctx.layer_transform_to_global(island_layer()), None);
    // back at the windows' scale, the island drawn again: nothing scaled
    frame(&ctx, 1.0, Vec::new(), &mut clicked);
    assert_eq!(ctx.layer_transform_to_global(island_layer()), None);
}

/// A window the bars paint on (a drop's mark) stays the window's.
#[test]
fn a_window_painted_on_by_the_bars_is_not_scaled() {
    let ctx = Context::default();
    set_ratio(&ctx, 2.0);
    let window = LayerId::new(Order::Middle, Id::unique("test_window"));
    for _ in 0..2 {
        let _ = test_output(ctx.run_ui(input(Vec::new()), |ui| {
            window_layer(ui.ctx(), window);
            scope(ui.ctx(), || {
                ui.ctx().layer_painter(window).rect_filled(
                    Rect::from_min_size(pos2(1.0, 1.0), Vec2::splat(4.0)),
                    0.0,
                    egui::Color32::RED, // theme-guard: content — a test's mark
                );
            });
            end_frame(ui.ctx());
        }));
    }
    assert_eq!(ctx.layer_transform_to_global(window), None);
}

/// The panels of the classic bars, laid out in their own points, keep their
/// room on the screen: a 20-point top bar at twice the scale takes 40.
#[test]
fn panels_keep_their_room_on_the_screen() {
    for (ratio, room) in [(1.0, 20.0), (2.0, 40.0), (0.75, 15.0)] {
        let ctx = Context::default();
        set_ratio(&ctx, ratio);
        let mut left = Rect::NOTHING;
        for _ in 0..2 {
            let _ = test_output(ctx.run_ui(input(Vec::new()), |ui| {
                show(ui, Id::unique("test_top_bar"), |ui| {
                    egui::Panel::top("test_bar")
                        .exact_size(20.0)
                        .resizable(false)
                        .show(ui, |ui| ui.label("Top"));
                });
                left = ui.available_rect_before_wrap();
                end_frame(ui.ctx());
            }));
        }
        assert!((left.top() - room).abs() < 1.0, "ratio {ratio}: the rest starts at {}", left.top());
    }
}

/// A popup egui placed by its widget is scaled from the corner at its
/// widget, and kept on the screen, on whole pixels.
#[test]
fn a_popup_grows_from_its_widget_and_stays_on_the_screen() {
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0));
    // a menu under a button of the top bar: its top left corner stays
    let menu = Rect::from_min_size(pos2(100.0, 40.0), vec2(200.0, 300.0));
    let corner = nearest_corner(menu, Some(pos2(110.0, 30.0)));
    assert_eq!(corner, (false, false));
    let shown = popup_transform(menu, corner, 1.5, screen, 1.0).mul_rect(menu);
    assert_eq!(shown.min, menu.min);
    assert_eq!(shown.size(), menu.size() * 1.5);
    // a menu over a button of the bottom bar: its bottom stays on the bar
    let menu = Rect::from_min_size(pos2(100.0, 460.0), vec2(200.0, 300.0));
    let corner = nearest_corner(menu, Some(pos2(110.0, 770.0)));
    assert_eq!(corner, (false, true));
    let shown = popup_transform(menu, corner, 1.5, screen, 1.0).mul_rect(menu);
    assert_eq!(shown.left_bottom(), menu.left_bottom());
    // too big for the room it opened in: brought back on the screen
    let menu = Rect::from_min_size(pos2(850.0, 40.0), vec2(120.0, 100.0));
    let shown = popup_transform(menu, (false, false), 2.0, screen, 1.0).mul_rect(menu);
    assert!(shown.right() <= screen.right() + 0.01 && shown.left() >= 0.0, "{shown:?}");
    // on whole pixels at 1.25 pixels per point
    let at = Rect::from_min_size(pos2(33.3, 17.7), vec2(50.0, 50.0));
    let px = popup_transform(at, (false, false), 1.3, screen, 1.25).translation * 1.25;
    assert_eq!(px, vec2(px.x.round(), px.y.round()));
}

/// A job at twice its size: fonts, spacing, width and strokes, nothing else.
#[test]
fn a_job_is_scaled_whole() {
    let white = egui::Color32::WHITE; // theme-guard: content — a test's text
    let mut job = LayoutJob::single_section("Hi".into(), egui::TextFormat::simple(egui::FontId::proportional(12.0), white));
    job.wrap.max_width = 100.0;
    job.first_row_min_height = 10.0;
    let format = &mut job.sections[0].format;
    format.extra_letter_spacing = 1.0;
    format.line_height = Some(16.0);
    format.underline = egui::Stroke::new(1.0, white);
    let scaled = scaled_job(&job, 2.0);
    let format = &scaled.sections[0].format;
    assert_eq!(format.font_id.size, 24.0);
    assert_eq!(
        (format.extra_letter_spacing, format.line_height, format.underline.width),
        (2.0, Some(32.0), 2.0)
    );
    assert_eq!((scaled.wrap.max_width, scaled.first_row_min_height), (200.0, 20.0));
    assert_eq!(scaled.text, job.text);
    // an unwrapped job stays unwrapped
    assert_eq!(scaled_job(&LayoutJob::default(), 2.0).wrap.max_width, f32::INFINITY);
}

/// Outside a scope positions are the screen's; inside, the bars' own.
#[test]
fn coordinates_are_the_screens_outside_the_bars() {
    let ctx = Context::default();
    set_ratio(&ctx, 2.0);
    let _ = test_output(ctx.run_ui(input(Vec::new()), |ui| {
        let ctx = ui.ctx();
        assert!(!inside(ctx));
        assert_eq!(screen(ctx), ctx.content_rect());
        assert_eq!(to_screen_coord(ctx, 10.0), 10.0);
        scope(ctx, || {
            assert!(inside(ctx));
            assert_eq!(screen(ctx).size(), ctx.content_rect().size() / 2.0);
            assert_eq!(to_screen_coord(ctx, 10.0), 20.0);
            assert_eq!(local_pos(ctx, pos2(40.0, 60.0)), pos2(20.0, 30.0));
            let rect = Rect::from_min_size(pos2(5.0, 5.0), Vec2::splat(10.0));
            assert_eq!(to_local(ctx, to_screen(ctx, rect)), rect);
        });
        end_frame(ctx);
    }));
}

/// A popup egui opens from the bars (an area over the windows they do not
/// place themselves) is scaled from its corner at the pointer, its text
/// laid out again too.
#[test]
fn a_popup_opened_from_the_bars_grows_from_its_corner() {
    let ctx = Context::default();
    set_ratio(&ctx, 2.0);
    let popup = LayerId::new(Order::Foreground, Id::unique("test_popup"));
    let mut last = None;
    for _ in 0..3 {
        let out = test_output(ctx.run_ui(input(vec![Event::PointerMoved(pos2(95.0, 95.0))]), |ui| {
            scope(ui.ctx(), || {
                egui::Area::new(popup.id)
                    .order(Order::Foreground)
                    .fixed_pos(pos2(100.0, 100.0))
                    .show(ui.ctx(), |ui| ui.label("Menu"));
            });
            end_frame(ui.ctx());
        }));
        last = Some(out);
    }
    let shown = ctx.layer_transform_to_global(popup).expect("the popup is scaled");
    assert_eq!(shown.scaling, 2.0);
    assert_eq!(shown * pos2(100.0, 100.0), pos2(100.0, 100.0), "its corner at the pointer stays");
    let text = texts(&last.expect("a frame"))
        .into_iter()
        .find(|t| t.galley.text() == "Menu")
        .expect("the popup's text");
    let body = ctx.global_style().text_styles[&egui::TextStyle::Body].size;
    assert_eq!(font_size(&text), body * 2.0);
}

/// What the bars paint on the root's layer (a Legacy bar's slot) leaves it
/// unscaled: the world's labels and the HUD are drawn there.
#[test]
fn the_root_layer_is_never_scaled() {
    let ctx = Context::default();
    set_ratio(&ctx, 2.0);
    for _ in 0..2 {
        let _ = test_output(ctx.run_ui(input(Vec::new()), |ui| {
            let ctx = ui.ctx().clone();
            scope(&ctx, || {
                ui.label("Thumbnails");
            });
            end_frame(&ctx);
        }));
    }
    assert_eq!(ui_layer(&ctx), None);
}

fn ui_layer(ctx: &Context) -> Option<TSTransform> {
    ctx.layer_transform_to_global(LayerId::background())
}

/// A frame of a menu of `rows` sub-menus opened from the bars at `ratio`:
/// each row (its id, where it is on the screen), and the sub-menus shown.
fn menu_frame(ctx: &Context, ratio: f32, rows: usize, events: Vec<Event>) -> (Vec<(Id, Rect)>, Vec<usize>) {
    let p = crate::theme::Theme::default().palette();
    set_ratio(ctx, ratio);
    let mut placed = Vec::new();
    let mut shown = Vec::new();
    let _ = test_output(ctx.run_ui(input(events), |ui| {
        placed.clear();
        shown.clear();
        scope(ui.ctx(), || {
            let mut open = true;
            crate::ui::menu::popup_at(
                ui.ctx(),
                Id::unique("test_menu"),
                local_pos(ctx, pos2(100.0, 60.0)),
                &mut open,
                &p,
                |ui| {
                    for i in 0..rows {
                        let row = crate::ui::menu::submenu_heading(ui, &p, "copy", &format!("Menu {i}"), true, |ui| {
                            for entry in 0..6 {
                                crate::ui::menu::item(ui, &p, "copy", &format!("Entry {i}.{entry}"));
                            }
                            shown.push(i);
                        });
                        placed.push((row.id, layer_rect_on_screen(ui.ctx(), row.layer_id, row.rect)));
                    }
                },
            );
        });
        end_frame(ui.ctx());
    }));
    (placed, shown)
}

/// A menu of sub-menus opened from the bars: the sub-menu that opens is the
/// one of the row under the pointer, as shown on the screen, at every scale
/// (#6015).
#[test]
fn the_sub_menu_of_the_row_under_the_pointer_opens() {
    const ROWS: usize = 10;
    for ratio in [0.75, 1.0, 1.5, 2.0] {
        let ctx = Context::default();
        let draw = |events: Vec<Event>| menu_frame(&ctx, ratio, ROWS, events);
        // the pointer away from the menu, so that it grows from its corner
        for _ in 0..4 {
            draw(vec![Event::PointerMoved(pos2(90.0, 50.0))]);
        }
        for i in [1, 4, ROWS - 1, 6, 0] {
            let (rows, _) = draw(Vec::new());
            let row = rows[i].1;
            // along the left of the menu: not towards the open sub-menu
            let at = pos2(row.left() + 12.0, row.center().y);
            draw(vec![Event::PointerMoved(at)]);
            let mut shown = Vec::new();
            for _ in 0..20 {
                shown = draw(Vec::new()).1;
            }
            assert_eq!(shown, vec![i], "the pointer on row {i} at {ratio}");
        }
    }
}

/// A sub-menu entered with the keyboard stays open while the pointer rests
/// on another row, even when the pointer moved before the key; it closes
/// once the pointer moves again.
#[test]
fn a_sub_menu_entered_with_the_keyboard_ignores_a_resting_pointer() {
    const ROWS: usize = 10;
    for ratio in [0.75, 1.0, 1.5, 2.0] {
        for key in [egui::Key::Enter, egui::Key::ArrowRight] {
            let ctx = Context::default();
            let draw = |events: Vec<Event>| menu_frame(&ctx, ratio, ROWS, events);
            for _ in 0..4 {
                draw(vec![Event::PointerMoved(pos2(90.0, 50.0))]);
            }
            let (rows, _) = draw(Vec::new());
            let (id, row) = rows[1];
            let next = rows[2].1;
            let start = pos2(row.left() + 12.0, row.center().y);
            draw(vec![Event::PointerMoved(start)]);
            for _ in 0..20 {
                draw(Vec::new());
            }
            ctx.memory_mut(|mem| mem.request_focus(id));
            // on its way to the sub-menu, the pointer comes to the next row
            let end = pos2(next.right() - 12.0, next.top() + 4.0);
            let mut shown = Vec::new();
            for step in 1..=6 {
                shown = draw(vec![Event::PointerMoved(start.lerp(end, step as f32 / 6.0))]).1;
            }
            assert_eq!(shown, vec![1], "on the way to the sub-menu at {ratio}");
            // and rests there as the key enters the sub-menu
            draw(vec![Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            for _ in 0..20 {
                shown = draw(Vec::new()).1;
            }
            assert_eq!(shown, vec![1], "entered with {key:?} at {ratio}");
            // along the row, away from the sub-menu
            draw(vec![Event::PointerMoved(pos2(next.left() + 12.0, next.center().y))]);
            for _ in 0..20 {
                shown = draw(Vec::new()).1;
            }
            assert_eq!(shown, vec![2], "the pointer moved after {key:?} at {ratio}");
        }
    }
}

/// A sub-menu of the wolf menu starts with a heading, which stands above
/// the row pointed at: its first entry is level with that row, a short
/// sub-menu's too, at every scale. A click on the heading asks for a window
/// there, from the first entry on.
#[test]
fn the_first_entry_of_a_sub_menu_with_a_heading_is_level_with_its_row() {
    let p = crate::theme::Theme::default().palette();
    for ratio in [0.75, 1.0, 1.5, 2.0] {
        for entries in [1, 2, 8] {
            let ctx = Context::default();
            // (the rows on the screen, where the entries of the sub-menu start)
            let draw = |events: Vec<Event>| {
                set_ratio(&ctx, ratio);
                let (mut rows, mut first) = (Vec::new(), None);
                let _ = test_output(ctx.run_ui(input(events), |ui| {
                    rows.clear();
                    first = None;
                    scope(ui.ctx(), || {
                        let at = local_pos(&ctx, pos2(100.0, 60.0));
                        crate::ui::menu::popup_at(ui.ctx(), Id::unique("test_menu"), at, &mut true, &p, |ui| {
                            crate::ui::menu::tearable(ui, |ui| {
                                for i in 0..5 {
                                    let row = crate::ui::menu::command_submenu(ui, &p, "copy", &format!("Menu {i}"), true, |ui| {
                                        let top = Rect::from_min_size(ui.cursor().min, vec2(1.0, 0.0));
                                        first = Some(layer_rect_on_screen(ui.ctx(), ui.layer_id(), top).min);
                                        for entry in 0..entries {
                                            crate::ui::menu::item(ui, &p, "copy", &format!("Entry {entry}"));
                                        }
                                    });
                                    rows.push(layer_rect_on_screen(ui.ctx(), row.layer_id, row.rect));
                                }
                            });
                        });
                    });
                    end_frame(ui.ctx());
                }));
                (rows, first)
            };
            for _ in 0..4 {
                draw(vec![Event::PointerMoved(pos2(90.0, 50.0))]);
            }
            let row = draw(Vec::new()).0[3];
            draw(vec![Event::PointerMoved(pos2(row.left() + 12.0, row.center().y))]);
            let mut first = None;
            for _ in 0..20 {
                first = draw(Vec::new()).1;
            }
            let first = first.expect("the sub-menu opened");
            assert!(
                (first.y - row.top()).abs() < 1.0,
                "{entries} entries from {} for a row at {} at {ratio}",
                first.y,
                row.top()
            );
            let heading = pos2(first.x + 40.0, first.y - 8.0);
            let click = |pressed| Event::PointerButton {
                pos: heading,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            draw(vec![Event::PointerMoved(heading)]);
            draw(vec![click(true)]);
            draw(vec![click(false)]);
            let request = crate::ui::menu::take_tear_request(&ctx).expect("the heading detaches the sub-menu");
            assert_eq!(request.path, vec!["Menu 3".to_owned()]);
            assert!(
                (request.rect.min - first).length() < 1.0,
                "{:?} for {first:?} at {ratio}",
                request.rect
            );
        }
    }
}

/// The ratios the reports and the settings give: smaller bars, bars barely
/// larger (the smallest step), larger ones; and the same scale.
const RATIOS: [f32; 4] = [0.8, 1.0, 1.01, 1.25];

/// Which bars show in a frame of [`bars_frame`]: the interface hidden and
/// mouselook take them all away, the settings one of them.
#[derive(Clone, Copy)]
struct Shown {
    bottom: bool,
    sides: bool,
}

const ALL: Shown = Shown { bottom: true, sides: true };
const NONE: Shown = Shown {
    bottom: false,
    sides: false,
};

#[derive(Default)]
struct Buttons {
    clicked: Vec<&'static str>,
    hovered: Vec<&'static str>,
    /// Those whose rect egui finds under the pointer, asked by layer
    /// (`Context::layer_id_at`).
    under: Vec<&'static str>,
    /// Each button, on the screen.
    placed: HashMap<&'static str, Rect>,
}

impl Buttons {
    fn add(&mut self, ui: &mut Ui, name: &'static str) {
        let button = ui.add_sized(vec2(40.0, 24.0), egui::Button::new(name));
        self.placed
            .insert(name, layer_rect_on_screen(ui.ctx(), button.layer_id, button.rect));
        if button.clicked() {
            self.clicked.push(name);
        }
        if button.contains_pointer() {
            self.hovered.push(name);
        }
        if ui.rect_contains_pointer(button.rect) {
            self.under.push(name);
        }
    }
}

/// A frame of the bars in the order the viewer draws them (`app.rs`): the
/// bottom bar in its group, or an island drawn from it (`islands`), then the
/// side toolbars in theirs. A bar's group is given the whole room left.
fn bars_frame(ctx: &Context, ratio: f32, islands: bool, bars: Shown, events: Vec<Event>) -> Buttons {
    let mut buttons = Buttons::default();
    set_ratio(ctx, ratio);
    let _ = test_output(ctx.run_ui(input(events), |ui| {
        buttons = Buttons::default();
        if bars.bottom {
            show(ui, Id::unique("bars_scaled_bottom"), |ui| {
                if islands {
                    egui::Area::new(Id::unique("test_dock"))
                        .order(Order::Middle)
                        .fixed_pos(pos2(300.0, 300.0))
                        .constrain(false)
                        .show(ui.ctx(), |ui| buttons.add(ui, "bottom"));
                    return;
                }
                egui::Panel::bottom("test_bottom")
                    .exact_size(30.0)
                    .resizable(false)
                    .show(ui, |ui| ui.horizontal(|ui| buttons.add(ui, "bottom")));
            });
        }
        // the viewer runs this group whether or not a side bar shows
        show(ui, Id::unique("bars_scaled_sides"), |ui| {
            if bars.sides {
                egui::Panel::left("test_left")
                    .exact_size(50.0)
                    .resizable(false)
                    .show(ui, |ui| buttons.add(ui, "left"));
                egui::Panel::right("test_right")
                    .exact_size(50.0)
                    .resizable(false)
                    .show(ui, |ui| buttons.add(ui, "right"));
            }
        });
        end_frame(ui.ctx());
    }));
    buttons
}

fn press(at: Pos2, pressed: bool) -> Vec<Event> {
    vec![
        Event::PointerMoved(at),
        Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        },
    ]
}

/// Every button of the bars answers the pointer where it is shown.
fn every_button_answers(ctx: &Context, ratio: f32, islands: bool, when: &str) {
    for name in ["left", "right", "bottom"] {
        for _ in 0..3 {
            bars_frame(ctx, ratio, islands, ALL, Vec::new());
        }
        let at = bars_frame(ctx, ratio, islands, ALL, Vec::new()).placed[name].center();
        bars_frame(ctx, ratio, islands, ALL, vec![Event::PointerMoved(at)]);
        let over = bars_frame(ctx, ratio, islands, ALL, Vec::new());
        assert_eq!(
            over.hovered,
            [name],
            "{when}, at {ratio}, islands {islands}: the pointer over {name}"
        );
        let mut clicked = bars_frame(ctx, ratio, islands, ALL, press(at, true)).clicked;
        clicked.extend(bars_frame(ctx, ratio, islands, ALL, press(at, false)).clicked);
        assert_eq!(clicked, [name], "{when}, at {ratio}, islands {islands}: a click on {name}");
    }
}

/// The memory as `ui_layout.ron` keeps it (`ui::layout`), in a new viewer.
fn restarted(ctx: &Context) -> Context {
    let saved = ron::to_string(&ctx.memory(|m| m.clone())).expect("the memory is saved");
    let ctx = Context::default();
    ctx.memory_mut(|m| *m = ron::from_str(&saved).expect("the memory is read"));
    ctx
}

/// The side toolbars answer after the bars were hidden and shown again
/// (mouselook, the interface hidden, the bottom bar alone), and in the next
/// session (#7004).
#[test]
fn the_side_bars_answer_after_the_bars_were_hidden() {
    for islands in [false, true] {
        for ratio in RATIOS {
            for (hidden, when) in [
                (NONE, "all the bars hidden, then shown"),
                (Shown { bottom: false, ..ALL }, "the bottom bar hidden, then shown"),
                (Shown { sides: false, ..ALL }, "the side bars hidden, then shown"),
            ] {
                let ctx = Context::default();
                every_button_answers(&ctx, ratio, islands, "fresh");
                for _ in 0..3 {
                    bars_frame(&ctx, ratio, islands, hidden, Vec::new());
                }
                every_button_answers(&ctx, ratio, islands, when);
                every_button_answers(&restarted(&ctx), ratio, islands, &format!("{when}, after a restart"));
            }
        }
    }
}

/// A floating block of the bars (`widgets::toolstrip`) opens in the middle of
/// the screen, stays on it wherever it is put, and is recorded where it is
/// shown, whatever the bars' scale.
#[test]
fn a_floating_block_is_placed_on_the_screen() {
    const BLOCK: &str = "test_block";
    let id = Id::unique(BLOCK);
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0));
    for ratio in RATIOS {
        let ctx = Context::default();
        set_ratio(&ctx, ratio);
        let frame = |events: Vec<Event>| {
            let _ = test_output(ctx.run_ui(input(events), |ui| {
                scope(ui.ctx(), || {
                    crate::ui::widgets::toolstrip(ui.ctx(), BLOCK, egui::Align2::CENTER_CENTER, screen.center(), |ui| {
                        let (rect, _) = ui.allocate_exact_size(vec2(200.0, 40.0), egui::Sense::hover());
                        ui.put(rect, egui::Label::new("Block"));
                    });
                });
                end_frame(ui.ctx());
            }));
            let rect = ctx.memory(|m| m.area_rect(id)).expect("the block");
            layer_rect_on_screen(&ctx, LayerId::new(Order::Middle, id), rect)
        };
        for _ in 0..4 {
            frame(Vec::new());
        }
        let shown = frame(Vec::new());
        assert!((shown.size() - vec2(200.0, 40.0) * ratio).length() < 1.0, "{shown:?} at {ratio}");
        assert!(
            (shown.center() - screen.center()).length() < 2.0,
            "{shown:?} in the middle at {ratio}"
        );
        for corner in [pos2(4000.0, 4000.0), pos2(-4000.0, -4000.0)] {
            crate::ui::widgets::move_floater(&ctx, BLOCK, corner);
            for _ in 0..3 {
                frame(Vec::new());
            }
            let shown = frame(Vec::new());
            let room = crate::ui::layout::move_area(&ctx);
            assert!(room.expand(1.0).contains_rect(shown), "{shown:?} on the screen at {ratio}");
            let end = if corner.x > 0.0 {
                room.max - shown.max
            } else {
                shown.min - room.min
            };
            assert!(end.length() < 2.0, "{shown:?} reaches the corner at {ratio}");
            let recorded = crate::ui::layout::placed_rect(&ctx, id).expect("recorded");
            assert!(
                (recorded.min - shown.min).length() < 1.0 && (recorded.max - shown.max).length() < 1.0,
                "recorded {recorded:?}, shown {shown:?} at {ratio}"
            );
        }
    }
}

/// What the bars anchor by hand is found on the screen from the first frame,
/// before their layers have their transform.
#[test]
fn a_rect_of_the_bars_layers_is_known_on_the_screen_from_their_first_frame() {
    for ratio in RATIOS {
        let ctx = Context::default();
        set_ratio(&ctx, ratio);
        let rect = Rect::from_min_size(pos2(100.0, 40.0), vec2(30.0, 20.0));
        let _ = test_output(ctx.run_ui(input(Vec::new()), |ui| {
            show(ui, Id::unique("bars_scaled_top"), |ui| {
                let shown = layer_rect_on_screen(ui.ctx(), ui.layer_id(), rect);
                assert_eq!(shown, scaled(rect, ratio), "a classic bar's at {ratio}");
            });
            scope(ui.ctx(), || {
                let shown = layer_rect_on_screen(ui.ctx(), island_layer(), rect);
                assert_eq!(shown, scaled(rect, ratio), "an island's at {ratio}");
                let popup = LayerId::new(Order::Foreground, Id::unique("test_popup"));
                assert_eq!(layer_rect_on_screen(ui.ctx(), popup, rect), rect, "a popup's at {ratio}");
            });
            assert_eq!(
                layer_rect_on_screen(ui.ctx(), ui.layer_id(), rect),
                rect,
                "outside the bars at {ratio}"
            );
            end_frame(ui.ctx());
        }));
    }
}

/// The bars find the pointer over their rects by layer (the chat bar's
/// "shown when typing", the scrolling of a toolbar, the favourites).
#[test]
fn the_layer_of_the_bars_is_found_under_the_pointer() {
    for ratio in RATIOS {
        for name in ["left", "right", "bottom"] {
            let ctx = Context::default();
            for _ in 0..3 {
                bars_frame(&ctx, ratio, false, ALL, Vec::new());
            }
            let at = bars_frame(&ctx, ratio, false, ALL, Vec::new()).placed[name].center();
            bars_frame(&ctx, ratio, false, ALL, vec![Event::PointerMoved(at)]);
            assert_eq!(bars_frame(&ctx, ratio, false, ALL, Vec::new()).under, [name], "at {ratio}");
        }
    }
}
