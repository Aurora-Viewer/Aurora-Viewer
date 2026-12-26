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
}

impl Shown {
    fn new(order: Option<Order>) -> Self {
        Shown {
            ctx: egui::Context::default(),
            order,
            open: true,
            bodies: 0,
            frame: 0,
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
            let order = self.order;
            let output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 720.0))),
                    time: Some(self.frame as f64 / 60.0),
                    ..Default::default()
                },
                |ui| {
                    let ctx = ui.ctx().clone();
                    set_photo_windows(&ctx, how);
                    let mut floater = Floater::new(WINDOW, "Test", Pos2::new(200.0, 120.0), egui::vec2(300.0, 200.0));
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

#[test]
fn a_window_that_chose_its_own_layer_keeps_it() {
    let mut w = Shown::new(Some(Order::Foreground));
    w.frames(PhotoWindows::Ordinary);
    assert!(w.drawn(Order::Foreground) && !w.drawn(Order::Middle));
}
