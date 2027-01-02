//! The pointer follows a button its own click moved: "Show the members"
//! widens its window (`panel_room`) and the button goes with the edge, so
//! that the next click would press what stands there now (#7354). Aurora's
//! own: in the Second Life viewer and Alchemy the list's button goes away
//! with the edge of a torn-off window and the pointer stays
//! (LLFloaterIMSessionTab), and in Firestorm the window keeps its width. The
//! system's pointer goes by as much as the button did, only where the button
//! shows, and never when the hand has already taken it elsewhere.

use egui::{Pos2, Rect, Response, ViewportId};

/// How far the pointer may drift after the click, in points: past it, the
/// hand is going somewhere.
pub(crate) const DRIFT: f32 = 12.0;
/// How long the button may take to move, in seconds: the system sizes a
/// window outside the viewer in its own time.
const WAIT: f64 = 0.5;

/// A click on a button that may move.
#[derive(Clone, Copy)]
struct Click {
    at: Pos2,
    button: Rect,
    /// Where the button was at the last pass, once it moved.
    moved: Option<Rect>,
    until: f64,
}

/// Where the pointer goes, in the points of the window `viewport`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Jump {
    pub viewport: ViewportId,
    pub from: Pos2,
    pub to: Pos2,
}

fn jump_id() -> egui::Id {
    egui::Id::unique("aurora pointer jump")
}

/// The button `r`, at every pass that draws it.
pub(crate) fn follow(r: &Response) {
    let ctx = &r.ctx;
    let id = r.id.with("pointer_follow");
    let (pointer, down, now) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.any_down(), i.time));
    if r.clicked_by(egui::PointerButton::Primary) {
        // (a click of the keyboard or of a screen reader has no pointer there)
        if let Some(at) = pointer.filter(|at| r.rect.contains(*at)) {
            let click = Click {
                at,
                button: r.rect,
                moved: None,
                until: now + WAIT,
            };
            ctx.data_mut(|d| d.insert_temp(id, click));
            ctx.request_repaint();
        }
        return;
    }
    let Some(mut click) = ctx.data(|d| d.get_temp::<Click>(id)) else {
        return;
    };
    let left = down || now > click.until || pointer.is_none_or(|at| at.distance(click.at) > DRIFT);
    if left {
        ctx.data_mut(|d| d.remove::<Click>(id));
        return;
    }
    let by = r.rect.min - click.button.min;
    // still where it was, or still on its way
    if by.length() < 1.0 || click.moved.is_none_or(|last| last.min.distance(r.rect.min) > 0.5) {
        click.moved = (by.length() >= 1.0).then_some(r.rect);
        ctx.data_mut(|d| d.insert_temp(id, click));
        ctx.request_repaint();
        return;
    }
    let to = click.at + by;
    // (read first: the context's lock is taken once at a time)
    let viewport = ctx.viewport_id();
    ctx.data_mut(|d| {
        d.remove::<Click>(id);
        // (the part of the button the window shows)
        if r.interact_rect.contains(to) {
            let jump = Jump {
                viewport,
                from: click.at,
                to,
            };
            d.insert_temp(jump_id(), jump);
        }
    });
}

/// The jump asked for by this frame's passes.
pub(crate) fn take(ctx: &egui::Context) -> Option<Jump> {
    ctx.data_mut(|d| {
        let jump = d.get_temp::<Jump>(jump_id());
        d.remove::<Jump>(jump_id());
        jump
    })
}

/// Moves the system's pointer to `at`, in pixels of `window`, when that
/// point is in the window and on a screen. False when it stays: off every
/// screen, or a system that places no pointer (Wayland).
pub(crate) fn go(window: &winit::window::Window, at: winit::dpi::PhysicalPosition<f64>) -> bool {
    let size = window.inner_size();
    let Ok(origin) = window.inner_position() else {
        return false;
    };
    let screens: Vec<[f64; 4]> = window
        .available_monitors()
        .filter_map(|monitor| {
            let (min, size) = (monitor.position(), crate::screen_info::size(&monitor)?);
            Some([min.x, min.y, size.width as i32, size.height as i32].map(f64::from))
        })
        .collect();
    on_screen(
        (at.x, at.y),
        (f64::from(size.width), f64::from(size.height)),
        (f64::from(origin.x), f64::from(origin.y)),
        &screens,
    ) && window.set_cursor_position(at).is_ok()
}

/// The point `at` of a window of the size `size` at `origin` is in the
/// window and on one of `screens` (left, top, width, height).
fn on_screen(at: (f64, f64), size: (f64, f64), origin: (f64, f64), screens: &[[f64; 4]]) -> bool {
    let within = |(x, y): (f64, f64), [left, top, width, height]: [f64; 4]| x >= left && y >= top && x < left + width && y < top + height;
    let global = (origin.0 + at.0, origin.1 + at.1);
    within(at, [0.0, 0.0, size.0, size.1]) && screens.iter().any(|screen| within(global, *screen))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pointer_goes_only_where_a_screen_shows_the_button() {
        let screens = [[0.0, 0.0, 1920.0, 1080.0], [1920.0, 200.0, 1280.0, 720.0]];
        let go = |at, origin| on_screen(at, (800.0, 600.0), origin, &screens);
        assert!(go((700.0, 40.0), (100.0, 100.0)));
        assert!(!go((820.0, 40.0), (100.0, 100.0)), "past the window's edge");
        assert!(go((700.0, 40.0), (1300.0, 300.0)), "on the second screen");
        assert!(!go((700.0, 40.0), (1300.0, 20.0)), "above the second screen");
        assert!(!go((700.0, 40.0), (2600.0, 300.0)), "past the last screen");
        assert!(!go((20.0, 40.0), (-60.0, 100.0)), "left of the first screen");
    }

    /// A button drawn at `x`, given `events`.
    fn frame(ctx: &egui::Context, time: f64, x: f32, clip: f32, events: Vec<egui::Event>) -> Option<Jump> {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 200.0))),
            time: Some(time),
            events,
            ..Default::default()
        };
        crate::ui::login::test_output(ctx.run_ui(raw, |ui| {
            ui.set_clip_rect(Rect::from_min_size(Pos2::ZERO, egui::vec2(clip, 200.0)));
            let rect = Rect::from_min_size(egui::pos2(x, 20.0), egui::vec2(30.0, 30.0));
            follow(&ui.interact(rect, egui::Id::unique("followed"), egui::Sense::click()));
        }));
        take(ctx)
    }

    fn press(pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: egui::pos2(110.0, 30.0),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    /// The button clicked at x = 100, in its tenth of a second.
    fn clicked() -> egui::Context {
        let ctx = egui::Context::default();
        frame(&ctx, 0.0, 100.0, 800.0, vec![egui::Event::PointerMoved(egui::pos2(110.0, 30.0))]);
        frame(&ctx, 0.02, 100.0, 800.0, vec![press(true)]);
        assert_eq!(frame(&ctx, 0.04, 100.0, 800.0, vec![press(false)]), None);
        ctx
    }

    fn jumps(ctx: &egui::Context, x: f32, clip: f32) -> Option<Jump> {
        (0..5).find_map(|n| frame(ctx, 0.06 + 0.02 * f64::from(n), x, clip, Vec::new()))
    }

    #[test]
    fn the_pointer_keeps_its_place_in_the_button_that_moved() {
        let ctx = clicked();
        let jump = jumps(&ctx, 240.0, 800.0).expect("a jump");
        assert_eq!((jump.from, jump.to), (egui::pos2(110.0, 30.0), egui::pos2(250.0, 30.0)));
        assert_eq!(jump.viewport, ViewportId::ROOT);
        assert_eq!(jumps(&ctx, 240.0, 800.0), None, "once");
    }

    #[test]
    fn a_button_on_its_way_is_waited_for() {
        let ctx = clicked();
        for (n, x) in [140.0, 190.0, 230.0].into_iter().enumerate() {
            assert_eq!(frame(&ctx, 0.06 + 0.02 * n as f64, x, 800.0, Vec::new()), None);
        }
        assert_eq!(jumps(&ctx, 240.0, 800.0).map(|j| j.to), Some(egui::pos2(250.0, 30.0)));
    }

    #[test]
    fn the_pointer_stays_where_the_hand_or_the_window_wants_it() {
        // a button that did not move, or only long after
        let ctx = clicked();
        assert_eq!(jumps(&ctx, 100.0, 800.0), None);
        assert_eq!(frame(&ctx, 1.0, 240.0, 800.0, Vec::new()), None);
        assert_eq!(jumps(&ctx, 240.0, 800.0), None, "too late");
        // a button the window cuts
        assert_eq!(jumps(&clicked(), 240.0, 245.0), None);
        // a pointer already gone elsewhere
        let ctx = clicked();
        frame(&ctx, 0.05, 100.0, 800.0, vec![egui::Event::PointerMoved(egui::pos2(160.0, 90.0))]);
        assert_eq!(jumps(&ctx, 240.0, 800.0), None);
    }
}
