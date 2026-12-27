//! Windows drawn while photo mode is open (`PhotoWindows`).

use super::*;
use egui::{Id, LayerId, Order, Pos2, Rect};

const WINDOW: &str = "photo_windows_test";

/// A window shown frame after frame, and what became of it.
struct Shown {
    ctx: egui::Context,
    order: Option<Order>,
    open: bool,
    bodies: usize,
    frame: usize,
    /// Where the windows may be (the whole screen by default).
    room: Rect,
    /// Where it opens.
    at: Pos2,
}

const SCREEN: Rect = Rect {
    min: Pos2::ZERO,
    max: Pos2::new(1280.0, 720.0),
};

impl Shown {
    fn new(order: Option<Order>) -> Self {
        Shown {
            ctx: egui::Context::default(),
            order,
            open: true,
            bodies: 0,
            frame: 0,
            room: SCREEN,
            at: Pos2::new(200.0, 120.0),
        }
    }

    /// Three frames with the windows drawn that way, as a photo frame does:
    /// asked before the windows, put back after them.
    fn frames(&mut self, how: PhotoWindows) {
        let p = crate::theme::Theme::default().palette();
        self.bodies = 0;
        for _ in 0..3 {
            self.frame += 1;
            let (open, bodies) = (&mut self.open, &mut self.bodies);
            let (order, room, at) = (self.order, self.room, self.at);
            let output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(SCREEN),
                    time: Some(self.frame as f64 / 60.0),
                    ..Default::default()
                },
                |ui| {
                    let ctx = ui.ctx().clone();
                    crate::ui::layout::set_work_area(&ctx, room);
                    crate::ui::layout::set_move_area(&ctx, room);
                    set_photo_windows(&ctx, how);
                    let mut floater = Floater::new(WINDOW, "Test", at, egui::vec2(300.0, 200.0));
                    if let Some(order) = order {
                        floater.order = order;
                    }
                    floater.show(&ctx, &p, open, |ui| {
                        *bodies += 1;
                        ui.label("body");
                    });
                    set_photo_windows(&ctx, PhotoWindows::Ordinary);
                },
            );
            let _ = crate::ui::login::test_output(output);
        }
    }

    fn drawn(&self, order: Order) -> bool {
        let layer = LayerId::new(order, Id::unique(WINDOW));
        self.ctx.memory(|m| m.areas().is_visible(&layer))
    }

    fn place(&self) -> Option<Pos2> {
        egui::AreaState::load(&self.ctx, Id::unique(WINDOW)).map(|s| s.left_top_pos())
    }
}

#[test]
fn a_window_goes_above_the_viewfinder_only_while_raised() {
    let mut w = Shown::new(None);
    w.frames(PhotoWindows::Ordinary);
    assert!(w.drawn(Order::Middle) && !w.drawn(Order::Foreground));
    let place = w.place();
    assert!(place.is_some());

    w.frames(PhotoWindows::Raised);
    assert!(w.drawn(Order::Foreground) && !w.drawn(Order::Middle));
    assert!(w.bodies > 0);
    assert_eq!(w.place(), place, "raised where it was");

    w.frames(PhotoWindows::Ordinary);
    assert!(w.drawn(Order::Middle) && !w.drawn(Order::Foreground));
}

#[test]
fn a_window_inside_stays_open_but_undrawn_with_outside_only() {
    let mut w = Shown::new(None);
    w.frames(PhotoWindows::Ordinary);
    let place = w.place();
    w.frames(PhotoWindows::OutsideOnly);
    assert!(!w.drawn(Order::Middle) && !w.drawn(Order::Foreground));
    assert_eq!(w.bodies, 0, "its contents do not run");
    assert!(w.open, "it is put away, not closed");
    w.frames(PhotoWindows::Ordinary);
    assert!(w.drawn(Order::Middle));
    assert_eq!(w.place(), place, "back where it was");
}

/// The inventory on a second screen opens an item's properties: they show over
/// the picture, unlike what was open when the photo mode began.
#[test]
fn a_window_opened_since_shows_with_outside_only() {
    let mut w = Shown::new(None);
    w.open = false;
    w.frames(PhotoWindows::OutsideOnly);
    w.open = true;
    w.frames(PhotoWindows::OutsideOnly);
    assert!(w.drawn(Order::Foreground), "above the viewfinder's controls");
    assert!(w.bodies > 0);

    // put away with the rest when the inventory over the picture closes
    w.frames(PhotoWindows::Raised);
    w.frames(PhotoWindows::OutsideOnly);
    assert!(!w.drawn(Order::Foreground) && w.open);
    // asked to the front, it is wanted now
    bring_floater_front(&w.ctx, WINDOW);
    w.frames(PhotoWindows::OutsideOnly);
    assert!(w.drawn(Order::Foreground));
}

#[test]
fn the_next_photo_mode_starts_with_a_clear_view() {
    let mut w = Shown::new(None);
    w.open = false;
    w.frames(PhotoWindows::OutsideOnly);
    w.open = true;
    w.frames(PhotoWindows::OutsideOnly);
    end_photo_windows(&w.ctx);
    w.frames(PhotoWindows::Ordinary);
    w.frames(PhotoWindows::OutsideOnly);
    assert!(!w.drawn(Order::Middle) && !w.drawn(Order::Foreground), "open before it: put away");
}

/// The viewfinder leaves the inventory's keys alone, not those pressed in the
/// poser's window on the same screen.
#[test]
fn the_photo_modes_windows_outside_are_known_by_their_viewport() {
    let mut w = Shown::new(None);
    let window = Id::unique(WINDOW);
    let viewport = crate::outside::viewport(window);
    crate::outside::want(&w.ctx, window, true);
    w.frames(PhotoWindows::Ordinary);
    assert!(
        !photo_window_outside(&w.ctx, viewport),
        "drawn by the ordinary frame, or as the poser is"
    );
    w.frames(PhotoWindows::OutsideOnly);
    assert!(photo_window_outside(&w.ctx, viewport));
    end_photo_windows(&w.ctx);
    assert!(!photo_window_outside(&w.ctx, viewport));
}

/// The photo mode's dock takes a strip on the right (`windows_room`): a window
/// against that edge moves clear of it, and is back where it was afterwards.
#[test]
fn a_window_over_the_dock_moves_clear_and_comes_back() {
    let mut w = Shown::new(None);
    w.at = Pos2::new(SCREEN.right() - 310.0, 120.0);
    w.frames(PhotoWindows::Ordinary);
    let place = w.place().expect("shown");
    let right = |w: &Shown| {
        let state = egui::AreaState::load(&w.ctx, Id::unique(WINDOW)).expect("shown");
        state.left_top_pos().x + state.size.expect("measured").x
    };
    assert!(right(&w) > SCREEN.right() - 84.0, "it starts over the dock");

    w.room = Rect::from_min_max(SCREEN.min, Pos2::new(SCREEN.right() - 84.0, SCREEN.bottom()));
    w.frames(PhotoWindows::Raised);
    assert!(right(&w) <= SCREEN.right() - 84.0 + 0.5, "clear of it: {}", right(&w));

    w.room = SCREEN;
    w.frames(PhotoWindows::Ordinary);
    assert_eq!(w.place(), Some(place), "back where it was");
}

#[test]
fn a_window_that_chose_its_own_layer_keeps_it() {
    let mut w = Shown::new(Some(Order::Foreground));
    w.frames(PhotoWindows::Ordinary);
    assert!(w.drawn(Order::Foreground) && !w.drawn(Order::Middle));
}
