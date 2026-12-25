use super::*;

#[derive(Clone, Copy, Debug)]
enum Kind {
    Resizable,
    Fixed,
    Inspector,
    Minimized,
    Bare,
    LockedBare,
}

const WINDOW: &str = "movement_fixture";

struct Fixture {
    ctx: egui::Context,
    kind: Kind,
    frame: usize,
    button: egui::Rect,
    clicks: usize,
}

impl Fixture {
    fn new(kind: Kind, scale: f32) -> Self {
        let mut fixture = Self::not_shown_yet(kind, scale);
        fixture.show_frames();
        fixture
    }

    fn not_shown_yet(kind: Kind, scale: f32) -> Self {
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(scale);
        ctx.all_styles_mut(|s| {
            s.animation_time = 0.0;
            s.interaction.selectable_labels = false;
        });
        if matches!(kind, Kind::Minimized) {
            ctx.data_mut(|d| d.insert_persisted(egui::Id::unique((WINDOW, "minimized")), true));
        }
        Self {
            ctx,
            kind,
            frame: 0,
            button: egui::Rect::NOTHING,
            clicks: 0,
        }
    }

    fn show_frames(&mut self) {
        for _ in 0..8 {
            self.show(vec![]);
        }
    }

    fn show(&mut self, events: Vec<egui::Event>) -> egui::Rect {
        self.frame += 1;
        let mut output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 900.0))),
                time: Some(self.frame as f64 / 60.0),
                events,
                ..Default::default()
            },
            |ui| {
                let ctx = ui.ctx();
                let p = crate::theme::Theme::default().palette();
                let body = |ui: &mut egui::Ui| {
                    let button = ui.button("Activate");
                    self.button = button.rect;
                    self.clicks += usize::from(button.clicked());
                    ui.set_min_height(160.0);
                };
                let pos = egui::pos2(180.0, 140.0);
                let size = egui::vec2(360.0, 280.0);
                if matches!(self.kind, Kind::Bare | Kind::LockedBare) {
                    bare_window(
                        ctx,
                        &p,
                        WINDOW,
                        "Map",
                        egui::Frame::NONE,
                        egui::Rect::from_min_size(pos, size),
                        size,
                        matches!(self.kind, Kind::LockedBare),
                        false,
                        body,
                    );
                } else {
                    let mut floater = Floater::new(WINDOW, "Movement", pos, size);
                    if matches!(self.kind, Kind::Fixed) {
                        floater = floater.fixed();
                    } else if matches!(self.kind, Kind::Inspector) {
                        floater = floater.framed_header("cube").auto_height();
                    }
                    floater.show(ctx, &p, &mut true, body);
                }
            },
        );
        output.textures_delta.clear();
        self.ctx.memory(|m| m.area_rect(egui::Id::unique(WINDOW)).unwrap())
    }

    fn button(&mut self, pos: egui::Pos2, pressed: bool) -> egui::Rect {
        self.show(vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }])
    }

    fn grab(&mut self, pos: egui::Pos2) {
        self.show(vec![egui::Event::PointerMoved(pos)]);
        self.button(pos, true);
    }
}

#[test]
fn slight_motion_during_a_window_click_keeps_its_position_and_activates_the_button() {
    for kind in [Kind::Resizable, Kind::Fixed, Kind::Inspector, Kind::Bare] {
        for scale in [1.0, 1.5, 2.0] {
            let mut f = Fixture::new(kind, scale);
            let before = f.show(vec![]);
            let start = f.button.center();
            f.grab(start);
            let end = start + egui::vec2(3.0, 2.0);
            let held = f.show(vec![egui::Event::PointerMoved(end)]);
            assert_eq!(held, before, "{kind:?} at {scale}: click jitter moved the window");
            f.button(end, false);
            assert_eq!(f.show(vec![]), before);
            assert_eq!(f.clicks, 1, "{kind:?} at {scale}: button lost its click");
        }
    }
}

#[test]
fn window_background_and_title_wait_for_motion_then_follow_the_full_drag() {
    for kind in [Kind::Resizable, Kind::Fixed, Kind::Inspector, Kind::Minimized, Kind::Bare] {
        for scale in [1.0, 1.5, 2.0] {
            let mut f = Fixture::new(kind, scale);
            let before = f.show(vec![]);
            let start = if matches!(kind, Kind::Bare) {
                before.center()
            } else {
                f.ctx
                    .read_response(egui::Id::unique(WINDOW).with("title_double_click"))
                    .unwrap()
                    .rect
                    .center()
            };
            f.grab(start);
            for jitter in [egui::vec2(2.0, 1.0), egui::vec2(-2.0, -1.0), egui::vec2(3.0, 2.0)] {
                assert_eq!(
                    f.show(vec![egui::Event::PointerMoved(start + jitter)]),
                    before,
                    "{kind:?} at {scale}"
                );
            }
            let delta = egui::vec2(42.0, 30.0);
            let end = start + delta;
            let moved = f.show(vec![egui::Event::PointerMoved(end)]);
            assert!(
                (moved.min - before.min - delta).length() < 1.0,
                "{kind:?} at {scale}: {before:?} -> {moved:?}"
            );
            let returned = start + egui::vec2(1.0, 0.0);
            let moved = f.show(vec![egui::Event::PointerMoved(returned)]);
            assert!(
                (moved.min - before.min - egui::vec2(1.0, 0.0)).length() < 1.0,
                "an active drag must keep following inside the tolerance"
            );
            f.button(returned, false);
            let dropped = f.show(vec![]);
            assert_eq!(
                f.show(vec![egui::Event::PointerMoved(end)]),
                dropped,
                "movement must stop on release"
            );
        }
    }
}

#[test]
fn a_locked_bare_window_neither_moves_nor_resizes() {
    for scale in [1.0, 1.5, 2.0] {
        let mut f = Fixture::new(Kind::LockedBare, scale);
        let before = f.show(vec![]);
        // its background, then its bottom right corner (the resize handle)
        for start in [before.center(), before.right_bottom() - egui::vec2(1.0, 1.0)] {
            f.grab(start);
            for step in 1..=4 {
                f.show(vec![egui::Event::PointerMoved(start + egui::vec2(15.0, 10.0) * step as f32)]);
                // the layout moves the glued windows with any drag of the move ID
                assert_ne!(
                    f.ctx.dragged_id(),
                    Some(egui::Id::unique(WINDOW).with("move")),
                    "locked at {scale}: dragged from {start:?}"
                );
            }
            f.button(start + egui::vec2(60.0, 40.0), false);
            assert_eq!(f.show(vec![]), before, "locked at {scale}: dragged from {start:?}");
        }
    }
}

#[test]
fn a_bare_window_reset_takes_its_default_size_and_place_in_one_frame() {
    // the mini-map's "Reset position and size", left larger than its
    // default: egui kept it in reach with the old size, pushing it off its
    // default place until a second reset
    let mut f = Fixture::new(Kind::Bare, 1.0);
    let id = egui::Id::unique(WINDOW);
    let mut state = egui::AreaState::load(&f.ctx, id).expect("shown");
    state.size = Some(egui::vec2(1200.0, 860.0));
    f.ctx
        .memory_mut(|m| m.areas_mut().set_state(egui::LayerId::new(egui::Order::Middle, id), state));
    reset_window(&f.ctx, WINDOW);
    let rect = f.show(vec![]);
    let default = egui::Rect::from_min_size(egui::pos2(180.0, 140.0), egui::vec2(360.0, 280.0));
    assert_eq!(rect, default, "one reset, its default rect");
    assert_eq!(f.show(vec![]), default, "and it stays");
}

/// A window made larger grows around its middle and stays in the room the
/// bars leave: its corner alone kept, it stood past the right edge.
#[test]
fn a_window_made_larger_stays_in_the_room() {
    let mut f = Fixture::new(Kind::Resizable, 1.0);
    let room = crate::ui::layout::work_area(&f.ctx);
    let before = f.show(vec![]);
    let mut grown = |size: egui::Vec2| {
        grow_floater(&f.ctx, WINDOW, size);
        f.show(vec![]);
        let rect = f.show(vec![]);
        assert!((rect.size() - size).length() < 1.0, "{size:?}: {rect:?}");
        assert!(room.expand(0.5).contains_rect(rect), "{size:?}: {rect:?} in {room:?}");
        rect
    };
    let rect = grown(egui::vec2(480.0, 380.0));
    assert!((rect.center() - before.center()).length() < 1.5, "{before:?} -> {rect:?}");
    let rect = grown(egui::vec2(1180.0, 700.0));
    assert!((rect.left() - room.left()).abs() < 1.0, "moved no further than it takes: {rect:?}");
    // asked before the first frame, which says how large the room is: in
    // its middle
    let mut f = Fixture::not_shown_yet(Kind::Resizable, 1.0);
    grow_floater(&f.ctx, WINDOW, egui::vec2(1180.0, 700.0));
    f.show_frames();
    let rect = f.show(vec![]);
    assert!((rect.center() - room.center()).length() < 1.5, "{rect:?} in {room:?}");
}
