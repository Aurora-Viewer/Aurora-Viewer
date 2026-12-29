//! Aurora's scroll area driven by pointer events on a real egui context:
//! what the user does on the bar and with the middle button.

use super::*;
use crate::scroll_bars::{LINE, ScrollBars, Width};

const ROWS_TALL: f32 = 20.0;
const VIEW: f32 = 300.0;

/// Where the list is drawn.
#[derive(Clone, Copy, PartialEq)]
enum Host {
    /// A fixed area of its own.
    Area,
    /// A movable window without a title bar, as `widgets::Floater` makes
    /// them: dragging its body moves it.
    Window,
    /// The background layer (panels, windows moved outside the viewer).
    Background,
}

/// A list of `rows` rows of 20 points in a `view`-point area near (0, 0),
/// optionally inside a 400-point outer scroll area with more below it,
/// and optionally a window in front of it over (100, 100)–(180, 180).
struct Bench {
    ctx: egui::Context,
    time: f64,
    rows: usize,
    view: f32,
    host: Host,
    stick_to_bottom: bool,
    nested: bool,
    front: bool,
    modifiers: egui::Modifiers,
    pointer: egui::Pos2,
    /// The scroll area's inner rect and offset after the last frame,
    /// and the outer area's offset when nested.
    inner: egui::Rect,
    offset: f32,
    outer_offset: f32,
    /// Rows that act on a middle click by stopping the auto-scroll.
    middle_click_rows: bool,
    /// Primary clicks the rows received.
    clicks: usize,
    /// The list's layer drawn at this scale (a scaled panel), in a
    /// fixed area only.
    scale: f32,
    /// What the last frame drew.
    shapes: Vec<egui::epaint::ClippedShape>,
    /// The list hands back its offset every pass, as a table that keeps
    /// it itself.
    hands_back: bool,
    /// The first row is a text field (`field_text` holds its text),
    /// read-only when `read_only`.
    field: bool,
    read_only: bool,
    /// Rows from this one on take the middle press with `claim_middle`.
    claim_from: Option<usize>,
    /// The list is not shown.
    hidden: bool,
    /// The list brings this row into view, at its top, this frame.
    reveal: Option<usize>,
}

fn field_text(ctx: &egui::Context) -> String {
    ctx.data(|d| d.get_temp::<String>(egui::Id::unique("bench field")))
        .unwrap_or_default()
}

/// The list: its inner rect and offset.
fn list(ui: &mut egui::Ui, b: &Bench, clicks: &mut usize) -> (egui::Rect, f32) {
    let mut area = ScrollArea::vertical();
    if b.hands_back {
        area = area.vertical_scroll_offset(b.offset);
    }
    let out = area
        .id_salt("list")
        .max_height(b.view)
        .auto_shrink(false)
        .stick_to_bottom(b.stick_to_bottom)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            if b.field {
                let mut text = field_text(ui.ctx());
                if b.read_only {
                    let mut shown = text.as_str();
                    ui.add_sized(egui::vec2(180.0, ROWS_TALL), egui::TextEdit::singleline(&mut shown));
                } else {
                    ui.add_sized(egui::vec2(180.0, ROWS_TALL), egui::TextEdit::singleline(&mut text));
                }
                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("bench field"), text));
            }
            for row in 0..b.rows {
                let (rect, r) = ui.allocate_exact_size(egui::vec2(180.0, ROWS_TALL), egui::Sense::click());
                if b.reveal == Some(row) {
                    ui.scroll_to_rect(rect, Some(egui::Align::TOP));
                }
                if b.claim_from.is_some_and(|from| row >= from) {
                    claim_middle(ui, &r);
                }
                if b.middle_click_rows && r.middle_clicked() {
                    stop_autoscroll(ui.ctx());
                }
                if r.clicked() {
                    *clicks += 1;
                }
            }
        });
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("bench list id"), out.id));
    (out.inner_rect, out.state.clamped_offset().y)
}

/// The list, nested in an outer scroll area when asked: (inner rect,
/// offset, outer offset).
fn body(ui: &mut egui::Ui, b: &Bench, clicks: &mut usize) -> (egui::Rect, f32, f32) {
    ui.set_width(200.0);
    if !b.nested {
        let (inner, offset) = list(ui, b, clicks);
        return (inner, offset, 0.0);
    }
    let mut seen = (egui::Rect::NOTHING, 0.0);
    let out = ScrollArea::vertical()
        .id_salt("outer")
        .max_height(400.0)
        .auto_shrink(false)
        .show(ui, |ui| {
            seen = list(ui, b, clicks);
            ui.allocate_space(egui::vec2(180.0, 600.0));
        });
    (seen.0, seen.1, out.state.clamped_offset().y)
}

impl Bench {
    fn new(bars: ScrollBars, rows: usize) -> Self {
        Self::build(bars, rows, |_| {})
    }

    /// A bench set up by `setup` before its first frames; scroll
    /// animations off unless `setup` asks for them.
    fn build(bars: ScrollBars, rows: usize, setup: impl FnOnce(&mut Self)) -> Self {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        ctx.all_styles_mut(|s| {
            s.spacing.scroll = crate::scroll_bars::style(&bars);
            s.scroll_animation = egui::style::ScrollAnimation::none();
        });
        install(&ctx, crate::scroll_bars::config(&bars, &p));
        let mut bench = Self {
            ctx,
            time: 0.0,
            rows,
            view: VIEW,
            host: Host::Area,
            stick_to_bottom: false,
            nested: false,
            front: false,
            modifiers: egui::Modifiers::NONE,
            pointer: egui::pos2(500.0, 500.0),
            inner: egui::Rect::NOTHING,
            offset: 0.0,
            outer_offset: 0.0,
            middle_click_rows: false,
            clicks: 0,
            scale: 1.0,
            shapes: Vec::new(),
            hands_back: false,
            read_only: false,
            field: false,
            claim_from: None,
            hidden: false,
            reveal: None,
        };
        setup(&mut bench);
        // (the bar takes its strip from the frame after the one that
        // measures the content)
        for _ in 0..6 {
            bench.frame(Vec::new());
        }
        bench
    }

    fn animated(&self) {
        self.ctx
            .all_styles_mut(|s| s.scroll_animation = egui::style::ScrollAnimation::default());
    }

    fn frame(&mut self, mut events: Vec<egui::Event>) {
        self.time += 1.0 / 60.0;
        events.insert(0, egui::Event::PointerMoved(self.pointer));
        events.insert(0, egui::Event::ModifiersChanged(self.modifiers));
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
            time: Some(self.time),
            predicted_dt: 1.0 / 60.0,
            events,
            ..Default::default()
        };
        let mut seen = (egui::Rect::NOTHING, 0.0, 0.0);
        let mut clicks = 0;
        let output = crate::ui::login::test_output(self.ctx.run_ui(input, |ui| {
            let ctx = ui.ctx().clone();
            match self.host {
                _ if self.hidden => {}
                Host::Area => {
                    let area = egui::Area::new(egui::Id::unique("bench list"))
                        .fixed_pos(egui::Pos2::ZERO)
                        .show(&ctx, |ui| seen = body(ui, self, &mut clicks));
                    if self.scale != 1.0 {
                        ctx.set_transform_layer(area.response.layer_id, egui::emath::TSTransform::from_scaling(self.scale));
                    }
                }
                Host::Window => {
                    egui::Window::new("bench window")
                        .title_bar(false)
                        .resizable(false)
                        .default_pos(egui::Pos2::ZERO)
                        .show(&ctx, |ui| seen = body(ui, self, &mut clicks));
                }
                Host::Background => {
                    let room = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 600.0));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| seen = body(ui, self, &mut clicks));
                }
            }
            if self.front {
                egui::Area::new(egui::Id::unique("bench front"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(egui::pos2(100.0, 100.0))
                    .show(&ctx, |ui| {
                        if ui.allocate_exact_size(egui::vec2(80.0, 80.0), egui::Sense::click()).1.clicked() {
                            clicks += 1;
                        }
                    });
            }
        }));
        self.shapes = output.shapes;
        if !self.hidden {
            (self.inner, self.offset, self.outer_offset) = seen;
        }
        self.clicks += clicks;
    }

    /// A middle click in place at `at`.
    fn middle_click(&mut self, at: egui::Pos2) {
        self.pointer = at;
        self.frame(Vec::new());
        self.button(egui::PointerButton::Middle, true);
        self.button(egui::PointerButton::Middle, false);
    }

    fn idle(&mut self, frames: usize) {
        for _ in 0..frames {
            self.frame(Vec::new());
        }
    }

    fn button(&mut self, button: egui::PointerButton, pressed: bool) {
        let event = egui::Event::PointerButton {
            pos: self.pointer,
            button,
            pressed,
            modifiers: self.modifiers,
        };
        self.frame(vec![event]);
    }

    fn move_to(&mut self, to: egui::Pos2, steps: usize) {
        let from = self.pointer;
        for i in 1..=steps {
            self.pointer = from + (to - from) * (i as f32 / steps as f32);
            self.frame(Vec::new());
        }
    }

    /// The middle of the bar's strip, beside the content.
    fn bar_x(&self) -> f32 {
        let s = self.ctx.global_style().spacing.scroll;
        self.inner.right() + s.bar_inner_margin + s.bar_width * 0.5
    }

    /// Grabs the handle at the top of the bar and drags it `by` points
    /// down; the offset the drag gave.
    fn drag_handle(&mut self, by: f32) -> f32 {
        let start = egui::pos2(self.bar_x(), self.inner.top() + 4.0) * self.scale;
        self.pointer = start;
        self.frame(Vec::new());
        self.button(egui::PointerButton::Primary, true);
        self.move_to(start + egui::vec2(0.0, by), 20);
        let offset = self.offset;
        self.button(egui::PointerButton::Primary, false);
        offset
    }
}

fn wide() -> ScrollBars {
    ScrollBars {
        width: Width::Wide,
        ..ScrollBars::DEFAULT
    }
}

/// Shift makes a drag slower than a plain one on a short list as on a
/// long one: on a short list, one line per point (the first rule) was
/// faster than the plain drag.
#[test]
fn shift_drags_slower_than_a_plain_drag_on_short_and_long_lists() {
    for rows in [30, 2000] {
        let plain = Bench::new(wide(), rows).drag_handle(40.0);
        let mut fine = Bench::new(wide(), rows);
        fine.modifiers = egui::Modifiers::SHIFT;
        let fine = fine.drag_handle(40.0);
        assert!(plain > 0.0, "{rows} rows: the plain drag scrolls");
        assert!(fine > 0.0, "{rows} rows: the fine drag scrolls");
        assert!(fine < plain * 0.5, "{rows} rows: Shift {fine} against plain {plain}");
        assert!(fine <= 40.0 * LINE + 1.0, "{rows} rows: at most a line per point");
    }
}

/// Without Shift, the plain drag is the drag of before: the handle
/// follows the pointer.
#[test]
fn without_fine_control_shift_changes_nothing() {
    let bars = ScrollBars {
        fine_drag: false,
        ..wide()
    };
    let plain = Bench::new(bars, 30).drag_handle(40.0);
    let mut shifted = Bench::new(bars, 30);
    shifted.modifiers = egui::Modifiers::SHIFT;
    assert_eq!(shifted.drag_handle(40.0), plain);
}

/// A press on the track below the handle moves one page (the view less
/// a line), not the handle under the pointer; off, it jumps there.
#[test]
fn a_press_on_the_track_moves_a_page() {
    let mut b = Bench::new(wide(), 100);
    b.pointer = egui::pos2(b.bar_x(), b.inner.bottom() - 4.0);
    b.frame(Vec::new());
    b.button(egui::PointerButton::Primary, true);
    assert_eq!(b.offset, VIEW - LINE, "one page, the view less a line");
    b.button(egui::PointerButton::Primary, false);

    let jump = ScrollBars {
        track_click_pages: false,
        ..wide()
    };
    let mut b = Bench::new(jump, 100);
    b.pointer = egui::pos2(b.bar_x(), b.inner.bottom() - 4.0);
    b.frame(Vec::new());
    b.button(egui::PointerButton::Primary, true);
    b.frame(Vec::new());
    assert!(b.offset > VIEW, "the handle jumps under the pointer: {}", b.offset);
}

/// A list that grows while its handle is held does not slide under the
/// pointer: the scroll range stays the one the drag started with.
#[test]
fn a_list_that_grows_during_a_drag_stays_under_the_pointer() {
    let mut b = Bench::new(wide(), 60);
    let start = egui::pos2(b.bar_x(), b.inner.top() + 4.0);
    b.pointer = start;
    b.frame(Vec::new());
    b.button(egui::PointerButton::Primary, true);
    b.move_to(start + egui::vec2(0.0, 60.0), 20);
    let held = b.offset;
    assert!(held > 0.0);
    b.rows = 120;
    for _ in 0..3 {
        b.frame(Vec::new());
    }
    assert_eq!(b.offset, held, "the rows doubled under a still pointer");
}

fn autoscroll() -> ScrollBars {
    ScrollBars {
        middle_click_autoscroll: true,
        ..ScrollBars::DEFAULT
    }
}

/// A middle click in place keeps the list scrolling towards the pointer
/// until the next press; it starts only with the setting on.
#[test]
fn a_middle_click_scrolls_towards_the_pointer_until_the_next_press() {
    for (bars, on) in [(autoscroll(), true), (ScrollBars::DEFAULT, false)] {
        let mut b = Bench::new(bars, 200);
        b.pointer = egui::pos2(60.0, 60.0);
        b.frame(Vec::new());
        b.button(egui::PointerButton::Middle, true);
        b.button(egui::PointerButton::Middle, false);
        b.move_to(egui::pos2(60.0, 160.0), 10);
        for _ in 0..10 {
            b.frame(Vec::new());
        }
        if !on {
            assert_eq!(b.offset, 0.0, "off by default");
            continue;
        }
        assert!(b.offset > 0.0, "scrolls down towards the pointer");
        b.button(egui::PointerButton::Primary, true);
        let stopped = b.offset;
        for _ in 0..10 {
            b.frame(Vec::new());
        }
        assert_eq!(b.offset, stopped, "the next press stops it");
    }
}

/// A middle click on a window in front of the list does not scroll the
/// list behind it, and a clicked auto-scroll stops when the pointer goes
/// over that window.
#[test]
fn the_auto_scroll_stays_on_its_own_window() {
    let mut b = Bench::new(autoscroll(), 200);
    b.front = true;
    b.pointer = egui::pos2(140.0, 140.0);
    b.frame(Vec::new());
    b.button(egui::PointerButton::Middle, true);
    b.button(egui::PointerButton::Middle, false);
    b.move_to(egui::pos2(140.0, 175.0), 5);
    for _ in 0..10 {
        b.frame(Vec::new());
    }
    assert_eq!(b.offset, 0.0, "the list behind the front window");

    b.pointer = egui::pos2(40.0, 40.0);
    b.frame(Vec::new());
    b.button(egui::PointerButton::Middle, true);
    b.button(egui::PointerButton::Middle, false);
    b.move_to(egui::pos2(40.0, 250.0), 10);
    assert!(b.offset > 0.0, "the list itself scrolls");
    b.move_to(egui::pos2(140.0, 140.0), 3);
    let left = b.offset;
    for _ in 0..10 {
        b.frame(Vec::new());
    }
    assert_eq!(b.offset, left, "over the front window it stops");
}

/// A row that gives the middle click its own meaning (the inventory
/// explorer's tab behind) wins: no auto-scroll after it.
#[test]
fn a_row_that_takes_the_middle_click_stops_the_auto_scroll() {
    let mut b = Bench::new(autoscroll(), 200);
    b.middle_click_rows = true;
    b.pointer = egui::pos2(60.0, 60.0);
    b.frame(Vec::new());
    b.button(egui::PointerButton::Middle, true);
    b.button(egui::PointerButton::Middle, false);
    b.move_to(egui::pos2(60.0, 250.0), 10);
    for _ in 0..10 {
        b.frame(Vec::new());
    }
    assert_eq!(b.offset, 0.0);
}

/// Auto-scroll works in a movable window (the viewer's windows: their
/// body drags them) and on the background layer (panels, windows moved
/// outside the viewer), not only in a fixed area.
#[test]
fn auto_scroll_works_in_movable_windows_and_on_the_background() {
    for host in [Host::Window, Host::Background] {
        let mut b = Bench::build(autoscroll(), 200, |b| b.host = host);
        let at = b.inner.left_top() + egui::vec2(60.0, 60.0);
        b.middle_click(at);
        b.move_to(at + egui::vec2(0.0, 150.0), 10);
        b.idle(10);
        assert!(b.offset > 0.0, "the list scrolls");
    }
}

/// The press that ends a clicked auto-scroll does nothing else, as in
/// web browsers: the row under it gets no click.
#[test]
fn the_click_that_stops_the_auto_scroll_clicks_nothing() {
    let mut b = Bench::new(autoscroll(), 200);
    b.middle_click(egui::pos2(60.0, 60.0));
    b.move_to(egui::pos2(60.0, 200.0), 5);
    b.button(egui::PointerButton::Primary, true);
    b.button(egui::PointerButton::Primary, false);
    assert_eq!(b.clicks, 0, "the stopping click reaches no row");
    b.idle(2);
    b.button(egui::PointerButton::Primary, true);
    b.button(egui::PointerButton::Primary, false);
    assert_eq!(b.clicks, 1, "the next click does");
}

/// In a list inside another scroll area, the middle click that stops the
/// inner list's auto-scroll does not start the outer one's.
#[test]
fn stopping_a_nested_list_does_not_start_the_outer_one() {
    let mut b = Bench::build(autoscroll(), 200, |b| b.nested = true);
    let at = b.inner.left_top() + egui::vec2(60.0, 60.0);
    b.middle_click(at);
    b.move_to(at + egui::vec2(0.0, 120.0), 5);
    b.idle(5);
    assert!(b.offset > 0.0, "the inner list scrolls");
    b.middle_click(at + egui::vec2(0.0, 120.0));
    b.move_to(at + egui::vec2(0.0, 200.0), 5);
    b.idle(10);
    assert_eq!(b.outer_offset, 0.0, "the outer area stays");
}

/// A list that sticks to its bottom (chat) pages up with the animation
/// on, from the bottom.
#[test]
fn a_list_stuck_to_its_bottom_pages_up_with_the_glide() {
    let mut b = Bench::build(wide(), 100, |b| b.stick_to_bottom = true);
    b.animated();
    b.idle(3);
    let bottom = b.offset;
    assert!(bottom > 0.0, "starts at the bottom");
    b.pointer = egui::pos2(b.bar_x(), b.inner.top() + 4.0);
    b.frame(Vec::new());
    b.button(egui::PointerButton::Primary, true);
    b.button(egui::PointerButton::Primary, false);
    b.idle(40);
    assert_eq!(b.offset, bottom - (VIEW - LINE), "one page up");
}

/// A high-visibility handle (40 points at least) on a bar shortened by
/// its arrow buttons stays within its track: dragging it down scrolls
/// down, and a press just beside it in jump mode does not panic.
#[test]
fn a_long_handle_on_a_short_bar_still_drags_the_right_way() {
    let bars = ScrollBars {
        high_visibility: true,
        arrow_buttons: true,
        track_click_pages: false,
        ..wide()
    };
    let mut b = Bench::build(bars, 200, |b| b.view = 70.0);
    let top = b.inner.top() + 20.0;
    b.pointer = egui::pos2(b.bar_x(), top);
    b.frame(Vec::new());
    b.button(egui::PointerButton::Primary, true);
    b.move_to(egui::pos2(b.bar_x(), top + 10.0), 10);
    b.button(egui::PointerButton::Primary, false);
    assert!(b.offset > 0.0, "down is down: {}", b.offset);
}

/// With Shift held, moving onto the handle and pressing in the same
/// frame scrolls nothing: only the drag after the press counts.
#[test]
fn the_move_before_a_fine_press_is_no_drag() {
    let mut b = Bench::new(wide(), 2000);
    b.modifiers = egui::Modifiers::SHIFT;
    b.pointer = egui::pos2(b.bar_x() - 80.0, b.inner.top() + 2.0);
    b.frame(Vec::new());
    b.pointer = egui::pos2(b.bar_x(), b.inner.top() + 8.0);
    b.button(egui::PointerButton::Primary, true);
    b.frame(Vec::new());
    assert_eq!(b.offset, 0.0);
}

/// In a panel drawn at twice its size, a fine drag moves the list as
/// far as the same drag in the panel's own points does unscaled; and
/// auto-scroll starts and scrolls there.
#[test]
fn a_scaled_panel_drags_and_auto_scrolls_in_its_own_points() {
    let mut fine = Bench::new(wide(), 2000);
    fine.modifiers = egui::Modifiers::SHIFT;
    let unscaled = fine.drag_handle(20.0);
    let mut scaled = Bench::build(wide(), 2000, |b| b.scale = 2.0);
    scaled.modifiers = egui::Modifiers::SHIFT;
    let doubled = scaled.drag_handle(40.0);
    assert!(unscaled > 0.0);
    assert!((doubled - unscaled).abs() <= LINE, "scaled {doubled} against {unscaled}");

    let bars = ScrollBars {
        middle_click_autoscroll: true,
        ..wide()
    };
    let mut b = Bench::build(bars, 200, |b| b.scale = 2.0);
    let at = egui::pos2(60.0, 60.0) * 2.0;
    b.middle_click(at);
    b.move_to(at + egui::vec2(0.0, 200.0), 10);
    b.idle(10);
    assert!(b.offset > 0.0, "auto-scroll in the scaled panel");
}

/// The filled rectangles with some colour drawn within `rect`.
fn painted_in(shapes: &[egui::epaint::ClippedShape], rect: egui::Rect) -> usize {
    fn count(shape: &egui::Shape, rect: egui::Rect) -> usize {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().map(|s| count(s, rect)).sum(),
            egui::Shape::Rect(r) => usize::from(r.fill.a() > 0 && rect.contains_rect(r.rect)),
            _ => 0,
        }
    }
    shapes.iter().map(|c| count(&c.shape, rect)).sum()
}

/// egui's own bar is not drawn under Aurora's: on the bar's strip only
/// Aurora's track and handle have colour.
#[test]
fn only_aurora_paints_the_bar() {
    let mut b = Bench::new(wide(), 100);
    b.idle(1);
    let strip = egui::Rect::from_x_y_ranges(b.inner.right()..=b.inner.right() + 40.0, b.inner.y_range());
    assert_eq!(painted_in(&b.shapes, strip), 2, "a track and a handle");
}

impl Bench {
    /// A press and its release in one frame at `at` (a tap, a quick click
    /// at a low frame rate).
    fn tap(&mut self, button: egui::PointerButton, at: egui::Pos2) {
        self.pointer = at;
        self.frame(Vec::new());
        let event = |pressed| egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: self.modifiers,
        };
        self.frame(vec![event(true), event(false)]);
    }

    fn list_id(&self) -> egui::Id {
        self.ctx
            .data(|d| d.get_temp::<egui::Id>(egui::Id::unique("bench list id")))
            .expect("the list was shown")
    }
}

/// A tap on the track pages, as a press held over frames does.
#[test]
fn a_tap_on_the_track_moves_a_page() {
    let mut b = Bench::new(wide(), 100);
    let at = egui::pos2(b.bar_x(), b.inner.bottom() - 4.0);
    b.tap(egui::PointerButton::Primary, at);
    b.idle(2);
    assert_eq!(b.offset, VIEW - LINE);
}

/// A middle tap is a click in place: the auto-scroll goes on, and the next
/// click ends it without clicking the row under it.
#[test]
fn a_middle_tap_starts_a_clicked_auto_scroll() {
    let mut b = Bench::new(autoscroll(), 200);
    b.tap(egui::PointerButton::Middle, egui::pos2(60.0, 60.0));
    b.move_to(egui::pos2(60.0, 200.0), 5);
    b.idle(5);
    assert!(b.offset > 0.0, "it scrolls");
    b.button(egui::PointerButton::Primary, true);
    b.button(egui::PointerButton::Primary, false);
    let stopped = b.offset;
    b.idle(5);
    assert_eq!(b.offset, stopped, "the click ended it");
    assert_eq!(b.clicks, 0, "and clicked nothing");
}

/// The bar is no keyboard focus stop, as egui's was not.
#[test]
fn the_bar_is_no_tab_stop() {
    let b = Bench::new(wide(), 100);
    let bar = b.ctx.read_response(bar_id(b.list_id(), 1)).expect("the bar is shown");
    assert!(bar.sense.senses_drag() && bar.sense.senses_click());
    assert!(!bar.sense.is_focusable());
}

/// The handle held at the bottom of a list stuck to its bottom (chat) that
/// grows follows the bottom, and the list stays stuck after the release.
#[test]
fn a_handle_held_at_the_bottom_of_a_growing_chat_keeps_it_stuck() {
    let mut b = Bench::build(wide(), 60, |b| b.stick_to_bottom = true);
    let bottom = b.inner.bottom() - 4.0;
    b.pointer = egui::pos2(b.bar_x(), bottom);
    b.frame(Vec::new());
    b.button(egui::PointerButton::Primary, true);
    b.move_to(egui::pos2(b.bar_x(), bottom + 2.0), 3);
    b.rows = 80;
    b.idle(3);
    b.button(egui::PointerButton::Primary, false);
    b.rows = 100;
    b.idle(3);
    assert_eq!(b.offset, 100.0 * ROWS_TALL - VIEW, "at the new bottom");
}

/// With paging off, a Shift press on the track still jumps the handle
/// under the pointer; Shift slows the drag that follows.
#[test]
fn a_shift_press_on_the_track_jumps_like_a_plain_one() {
    let jump = ScrollBars {
        track_click_pages: false,
        ..wide()
    };
    let mut b = Bench::new(jump, 100);
    b.modifiers = egui::Modifiers::SHIFT;
    b.pointer = egui::pos2(b.bar_x(), b.inner.bottom() - 4.0);
    b.frame(Vec::new());
    b.button(egui::PointerButton::Primary, true);
    b.frame(Vec::new());
    assert!(b.offset > VIEW, "the handle jumps under the pointer: {}", b.offset);
}

/// The press that stops a clicked auto-scroll does not move the list on
/// its own pass either.
#[test]
fn the_press_that_stops_the_auto_scroll_moves_nothing() {
    let mut b = Bench::new(autoscroll(), 200);
    b.middle_click(egui::pos2(60.0, 60.0));
    b.move_to(egui::pos2(60.0, 250.0), 5);
    b.idle(3);
    let before = b.offset;
    assert!(before > 0.0, "it scrolls");
    b.button(egui::PointerButton::Primary, true);
    assert_eq!(b.offset, before);
}

/// A list whose caller hands its offset back every pass (a table that keeps
/// it itself) still pages from the track; a new offset from the caller
/// still moves it.
#[test]
fn a_list_that_hands_its_offset_back_still_pages() {
    let mut b = Bench::build(wide(), 100, |b| b.hands_back = true);
    b.pointer = egui::pos2(b.bar_x(), b.inner.bottom() - 4.0);
    b.frame(Vec::new());
    b.button(egui::PointerButton::Primary, true);
    b.button(egui::PointerButton::Primary, false);
    b.idle(2);
    assert_eq!(b.offset, VIEW - LINE);
}

/// A middle press that pastes the primary selection into a text field
/// (X11, Wayland) pastes and starts no auto-scroll; once one runs, the
/// press that stops it pastes nothing.
#[test]
fn a_middle_press_that_pastes_starts_no_auto_scroll() {
    let paste = |at| egui::Event::MiddleClickPaste {
        pos: at,
        text: "pasted".to_owned(),
    };
    let middle = |at, pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Middle,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let mut b = Bench::build(autoscroll(), 200, |b| b.field = true);
    let on_field = egui::pos2(60.0, ROWS_TALL * 0.5);
    b.pointer = on_field;
    b.frame(Vec::new());
    b.frame(vec![middle(on_field, true), paste(on_field)]);
    b.frame(vec![middle(on_field, false)]);
    b.move_to(egui::pos2(60.0, 250.0), 5);
    b.idle(5);
    assert_eq!(b.offset, 0.0, "no auto-scroll");
    assert_eq!(field_text(&b.ctx), "pasted");

    // a run started below the field, stopped by a middle press over it
    let mut b = Bench::build(autoscroll(), 200, |b| b.field = true);
    b.middle_click(egui::pos2(60.0, 120.0));
    b.pointer = on_field;
    b.idle(2);
    b.frame(vec![middle(on_field, true), paste(on_field)]);
    b.frame(vec![middle(on_field, false)]);
    b.idle(2);
    assert_eq!(field_text(&b.ctx), "", "the stopping press pastes nothing");
}

/// A widget that claims the middle press (an explorer folder, a tab, a 3D
/// view) keeps the auto-scroll from starting while the button is held.
#[test]
fn a_widget_that_claims_the_middle_press_starts_no_auto_scroll() {
    let mut b = Bench::build(autoscroll(), 200, |b| b.claim_from = Some(0));
    b.pointer = egui::pos2(60.0, 60.0);
    b.frame(Vec::new());
    b.button(egui::PointerButton::Middle, true);
    b.move_to(egui::pos2(60.0, 250.0), 10);
    b.idle(5);
    assert_eq!(b.offset, 0.0);
    let run = b
        .ctx
        .data(|d| d.get_temp::<Autoscroll>(autoscroll_key(egui::ViewportId::ROOT)))
        .and_then(|a| a.run);
    assert!(run.is_none(), "no run, so no mark nor auto-scroll cursor");
    b.button(egui::PointerButton::Middle, false);
}

/// Once the list that ran a clicked auto-scroll is no longer shown, the
/// next click reaches what is under it.
#[test]
fn a_click_after_the_auto_scroll_list_went_away_is_not_taken() {
    let mut b = Bench::build(autoscroll(), 200, |b| b.front = true);
    b.middle_click(egui::pos2(60.0, 60.0));
    b.idle(2);
    // gone for one pass, the pointer goes to the window in front, and the
    // click comes on the very next pass
    b.hidden = true;
    b.pointer = egui::pos2(140.0, 140.0);
    b.frame(Vec::new());
    b.button(egui::PointerButton::Primary, true);
    b.button(egui::PointerButton::Primary, false);
    assert_eq!(b.clicks, 1, "the click reaches the window in front");
}

/// A read-only text field takes no paste: a middle press on it starts the
/// auto-scroll as anywhere else.
#[test]
fn a_middle_press_on_a_read_only_field_starts_the_auto_scroll() {
    let mut b = Bench::build(autoscroll(), 200, |b| {
        b.field = true;
        b.read_only = true;
    });
    let on_field = egui::pos2(60.0, ROWS_TALL * 0.5);
    b.pointer = on_field;
    b.frame(Vec::new());
    let middle = |pressed| egui::Event::PointerButton {
        pos: on_field,
        button: egui::PointerButton::Middle,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    b.frame(vec![
        middle(true),
        egui::Event::MiddleClickPaste {
            pos: on_field,
            text: "pasted".to_owned(),
        },
    ]);
    b.frame(vec![middle(false)]);
    b.move_to(egui::pos2(60.0, 250.0), 5);
    b.idle(5);
    assert!(b.offset > 0.0, "the auto-scroll runs");
}

/// A held auto-scroll started away from a widget that claims the middle
/// press goes on when the pointer passes over that widget.
#[test]
fn a_held_auto_scroll_goes_on_over_a_claiming_widget() {
    let mut b = Bench::build(autoscroll(), 200, |b| b.claim_from = Some(5));
    b.pointer = egui::pos2(60.0, 30.0);
    b.frame(Vec::new());
    b.button(egui::PointerButton::Middle, true);
    b.move_to(egui::pos2(60.0, 250.0), 10);
    let over = b.offset;
    b.idle(5);
    assert!(b.offset > over, "it still scrolls over the claiming rows");
    b.button(egui::PointerButton::Middle, false);
}

/// The auto-scroll's speed is read with the context's lock taken once. Taken
/// again inside, it hangs as soon as another thread waits to write, which
/// froze the viewer on any scroll area (#6806).
#[test]
fn the_auto_scroll_speed_is_read_while_another_thread_writes() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::RecvTimeoutError;

    // Readings that a write came between. Not all readings: a busy machine
    // lets one thread run while the other waits for its turn, and they never
    // meet. (With the old lock 100 missed it once in 444 runs, 300 never; each
    // takes a tenth of a second where 40 of these tests run at once.)
    const MEETINGS: usize = 300;
    let writes = Arc::new(AtomicUsize::new(0));
    let (done, finished) = std::sync::mpsc::channel();
    // on its own thread: a deadlock fails the test instead of hanging it
    std::thread::spawn({
        let writes = writes.clone();
        move || {
            let ctx = egui::Context::default();
            // (dropped by a panic too: the writer never outlives the reader)
            let reads = Arc::new(());
            let writer = std::thread::spawn({
                let (ctx, writes, reads) = (ctx.clone(), writes.clone(), Arc::downgrade(&reads));
                move || {
                    while reads.strong_count() > 0 {
                        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("bench writer"), 0_u8));
                        writes.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let (mut met, mut seen) = (0, None);
                while met < MEETINGS {
                    autoscroll_velocity(ui, egui::Id::unique("list"), &Bar::default());
                    let now = writes.load(Ordering::Relaxed);
                    met += usize::from(seen.is_some_and(|before| before != now));
                    seen = Some(now);
                }
            });
            crate::ui::login::test_output(output);
            drop(reads);
            writer.join().expect("the writer ends without a panic");
            let _ = done.send(());
        }
    });
    // A deadlock is a minute without one write, not a test that takes long, as
    // on a busy Mac. (With debug assertions egui gives up by itself after 10
    // seconds, and the thread ends.)
    let mut before = 0;
    loop {
        match finished.recv_timeout(std::time::Duration::from_secs(60)) {
            Ok(()) => return,
            Err(RecvTimeoutError::Disconnected) => panic!("deadlock on the context's lock"),
            Err(RecvTimeoutError::Timeout) => {
                let now = writes.load(Ordering::Relaxed);
                assert_ne!(now, before, "deadlock on the context's lock");
                before = now;
            }
        }
    }
}

/// A page glide that reaches the bottom of a list stuck to its bottom
/// (Script Debug, chat) while rows arrive leaves it stuck to the new
/// bottom: it follows the next rows.
#[test]
fn a_glide_to_the_bottom_while_rows_arrive_keeps_following() {
    let mut b = Bench::build(wide(), 30, |b| b.stick_to_bottom = true);
    b.animated();
    // up a page, then back down to the end with the glide
    b.pointer = egui::pos2(b.bar_x(), b.inner.top() + 4.0);
    b.frame(Vec::new());
    b.button(egui::PointerButton::Primary, true);
    b.button(egui::PointerButton::Primary, false);
    b.idle(40);
    b.pointer = egui::pos2(b.bar_x(), b.inner.bottom() - 4.0);
    b.frame(Vec::new());
    b.button(egui::PointerButton::Primary, true);
    b.button(egui::PointerButton::Primary, false);
    for _ in 0..40 {
        b.rows += 1;
        b.frame(Vec::new());
    }
    b.rows += 5;
    b.idle(3);
    assert_eq!(b.offset, b.rows as f32 * ROWS_TALL - VIEW, "at the bottom of the grown list");
}

/// A reveal the list asks for during a page glide (a section picked) wins:
/// the glide does not carry on from where the reveal lands.
#[test]
fn a_reveal_during_a_glide_wins() {
    let mut b = Bench::new(wide(), 200);
    b.animated();
    b.pointer = egui::pos2(b.bar_x(), b.inner.bottom() - 4.0);
    b.frame(Vec::new());
    b.button(egui::PointerButton::Primary, true);
    b.button(egui::PointerButton::Primary, false);
    b.reveal = Some(100);
    b.frame(Vec::new());
    b.reveal = None;
    b.idle(40);
    // (the reveal lands with egui's own scroll animation)
    assert!((b.offset - 100.0 * ROWS_TALL).abs() < 10.0, "row 100 at the top: {}", b.offset);
}

/// Content that fills the room it is given never widens the area, whatever
/// the scale and the margins around it (#7113). The three ways to show one,
/// with Aurora's bars as in the viewer.
#[test]
fn content_as_wide_as_its_room_stays_in_the_area_at_every_scale() {
    for percent in 75..=200 {
        let ctx = Bench::build(ScrollBars::default(), 0, |_| {}).ctx;
        ctx.set_zoom_factor(percent as f32 / 100.0);
        for _ in 0..4 {
            crate::ui::login::test_output(ctx.run_ui(egui::RawInput::default(), |ui| {
                for way in 0..3 {
                    let fill = |ui: &mut egui::Ui| {
                        let size = egui::vec2(ui.available_width(), 500.0);
                        ui.allocate_exact_size(size, egui::Sense::hover());
                    };
                    let room = egui::Rect::from_min_size(egui::pos2(15.0, 15.0), egui::vec2(333.0, 200.0));
                    let taken = ui
                        .scope_builder(egui::UiBuilder::new().max_rect(room), |ui| {
                            let area = ScrollArea::vertical().id_salt(way).auto_shrink(false);
                            match way {
                                0 => _ = area.show(ui, fill),
                                1 => _ = area.show_viewport(ui, |ui, _| fill(ui)),
                                _ => _ = area.show_rows(ui, 20.0, 50, |ui, _| fill(ui)),
                            }
                            ui.min_rect().width()
                        })
                        .inner;
                    assert!(taken <= room.width() + 0.01, "{percent} %, way {way}: {taken} in {}", room.width());
                }
            }));
        }
    }
}

/// A room narrower than the bar's strip leaves the view less than nothing:
/// egui is never asked for a negative width, which it asserts against in the
/// builds with debug assertions (the merge queue's).
#[test]
fn a_room_narrower_than_its_bar_is_drawn() {
    let ctx = Bench::build(ScrollBars::default(), 0, |_| {}).ctx;
    for _ in 0..4 {
        crate::ui::login::test_output(ctx.run_ui(egui::RawInput::default(), |ui| {
            for width in [0.0, 1.0, 4.0, 12.0] {
                let room = egui::Rect::from_min_size(egui::pos2(15.0, 15.0), egui::vec2(width, 100.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| {
                    ScrollArea::vertical().id_salt(width as u32).auto_shrink(false).show(ui, |ui| {
                        assert!(ui.max_rect().width() >= 0.0, "{width}: {:?}", ui.max_rect());
                        ui.allocate_exact_size(egui::vec2(1.0, 500.0), egui::Sense::hover());
                    });
                });
            }
        }));
    }
}

/// `show_rows` draws the rows in view, one more under a cut one, and the
/// last ones when the list got shorter than where it was scrolled to.
#[test]
fn show_rows_draws_the_rows_in_view() {
    let ctx = egui::Context::default();
    let frame = |total: usize, offset: f32| {
        let mut shown = 0..0;
        let mut height = 0.0;
        crate::ui::login::test_output(ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.spacing_mut().item_spacing.y = 5.0;
            let out = ScrollArea::vertical()
                .max_height(100.0)
                .vertical_scroll_offset(offset)
                .show_rows(ui, 20.0, total, |ui, rows| {
                    shown = rows.clone();
                    for _ in rows {
                        ui.allocate_space(egui::vec2(50.0, 20.0));
                    }
                });
            height = out.content_size.y;
        }));
        (shown, height)
    };
    assert_eq!(frame(40, 0.0), (0..5, 995.0));
    assert_eq!(frame(40, 260.0), (10..16, 995.0));
    assert_eq!(frame(8, 260.0), (2..8, 195.0));
}
