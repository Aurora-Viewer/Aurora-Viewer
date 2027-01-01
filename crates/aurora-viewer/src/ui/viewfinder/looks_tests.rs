use super::*;
use crate::ui::notification_center::ROOM_NARROWEST;
use crate::ui::photo_reel::{tray_fraction, tray_place};

/// The filters' panel alone in a window, run frame by frame.
struct Panel {
    ctx: egui::Context,
    p: Palette,
    screen: Rect,
    v: Viewfinder,
    s: Settings,
    panel: SnapshotUi,
    time: f64,
}

impl Panel {
    /// Open, its left edge moved to `x` in a window of `size`, the dock in
    /// `columns`.
    fn new(size: Vec2, columns: usize, x: f32) -> Panel {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let screen = Rect::from_min_size(Pos2::ZERO, size);
        let mut panel = Panel {
            p: theme.palette(),
            ctx,
            screen,
            v: Viewfinder {
                columns,
                looks: true,
                ..Default::default()
            },
            s: Settings::default(),
            panel: SnapshotUi::default(),
            time: 0.0,
        };
        let at = tray_place(None, screen, Vec2::new(side_panel::OUTER, TITLE_ROOM), Pos2::new(x, 140.0));
        panel.s.viewfinder.filters_at = Some(tray_fraction(at, screen));
        panel.frames(3);
        panel
    }

    fn frame(&mut self, events: Vec<egui::Event>) {
        self.time += 0.1;
        let input = egui::RawInput {
            screen_rect: Some(self.screen),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        crate::ui::login::test_output(self.ctx.run_ui(input, |ui| {
            self.v
                .looks_panel(ui.ctx(), &self.p, self.screen, &mut self.s, &mut self.panel, &mut Vec::new());
        }));
    }

    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.frame(Vec::new());
        }
    }

    /// A scripted object's window comes out, or the last one goes.
    fn menu(&mut self, out: bool) {
        self.v.notices = out.then(|| Rect::from_min_size(Pos2::new(300.0, 130.0), Vec2::new(240.0, 200.0)));
    }

    fn rect(&self) -> Rect {
        self.ctx.memory(|m| m.area_rect(Id::unique("vf_looks"))).expect("the panel")
    }

    fn press(&mut self, at: Pos2, pressed: bool) {
        self.frame(vec![
            egui::Event::PointerMoved(at),
            egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
    }
}

/// Wherever the panel was moved, a script menu has the room it needs beside
/// it or the dock, down to the smallest window: the panel steps aside while
/// the menu is out, still clear of the dock, and is back after. Where it was
/// moved stays as saved.
#[test]
fn the_panel_steps_aside_for_a_script_menu() {
    for (w, h, columns) in [
        (800.0, 560.0, 2),
        (900.0, 500.0, 2),
        (1000.0, 1000.0, 1),
        (1100.0, 700.0, 2),
        (1280.0, 720.0, 2),
        (1600.0, 1000.0, 1),
    ] {
        let size = Vec2::new(w, h);
        for x in [0.0, 88.0, 160.0, 240.0, 320.0, 500.0, 900.0] {
            let case = format!("{w} x {h}, panel at {x}");
            let mut t = Panel::new(size, columns, x);
            let (own, saved) = (t.rect(), t.s.viewfinder.filters_at);
            assert!((own.width() - side_panel::OUTER).abs() < 0.5, "{case}: {own:?}");
            t.menu(true);
            t.frames(3);
            let (room, now) = (t.v.notices_room(&t.ctx), t.rect());
            assert!(room.width() >= ROOM_NARROWEST - 0.5, "{case}: {room:?}");
            let menu = Rect::from_min_max(Pos2::new(room.right() - ROOM_NARROWEST, room.top()), room.max);
            assert!(!menu.intersects(now), "{case}: {menu:?} over {now:?}");
            assert!(
                now.right() <= dock_left(t.screen, columns).max(own.right()) + 0.5,
                "{case}: {now:?} over the dock"
            );
            t.menu(false);
            t.frames(30);
            assert_eq!(t.rect(), own, "{case}: back");
            assert_eq!(t.s.viewfinder.filters_at, saved, "{case}");
        }
    }
}

/// The panel moved to the other side: the room of the script menus starts
/// after it, for those the user widened (`NotifUi::width`), and still holds
/// one of the usual width. Closed, the panel gives its room back.
#[test]
fn a_widened_script_menu_stops_at_the_panel() {
    use crate::ui::notification_center::WIDTH;
    for (w, h, columns) in [(1280.0, 720.0, 2), (1600.0, 1000.0, 1), (1920.0, 700.0, 2)] {
        for x in [0.0, 150.0, 300.0] {
            let case = format!("{w} x {h}, panel at {x}");
            let mut t = Panel::new(Vec2::new(w, h), columns, x);
            t.menu(true);
            t.frames(3);
            let (room, panel) = (t.v.notices_room(&t.ctx), t.rect());
            assert_eq!(panel.left(), x, "{case}: it has no need to move");
            assert!(room.left() > panel.right(), "{case}: {room:?} over {panel:?}");
            assert!(room.width() >= WIDTH + 12.0, "{case}: {room:?}");
            assert_eq!(room.right(), dock_left(t.screen, columns), "{case}");
            t.v.looks = false;
            assert_eq!(t.v.notices_room(&t.ctx).left(), 0.0, "{case}: closed");
        }
    }
}

/// A menu whose button brings the next one does not send the panel back and
/// forth between the two.
#[test]
fn the_panel_waits_for_the_next_menu() {
    let mut t = Panel::new(Vec2::new(900.0, 500.0), 2, 88.0);
    let own = t.rect();
    t.menu(true);
    t.frames(3);
    let aside = t.rect();
    assert_ne!(aside, own);
    t.menu(false);
    t.frames(8);
    assert_eq!(t.rect(), aside, "the next menu may be on its way");
    t.menu(true);
    t.frames(3);
    assert_eq!(t.rect(), aside);
}

/// The panel never moves under a pressed button, which would change the
/// setting held: a menu that comes then waits for the release. Dragged while
/// a menu is out, it follows the pointer, and steps aside from where it is
/// dropped.
#[test]
fn the_panel_stays_under_a_pressed_button() {
    let mut t = Panel::new(Vec2::new(900.0, 500.0), 2, 88.0);
    let own = t.rect();
    // (its left margin: nothing there but the panel)
    let grip = own.left_center() + Vec2::new(5.0, 0.0);
    t.press(grip, true);
    t.menu(true);
    t.frames(5);
    assert_eq!(t.rect(), own, "held");
    t.press(grip, false);
    assert_eq!(t.rect(), own, "the frame of the release still reads the pointer");
    t.frames(3);
    let aside = t.rect();
    assert!(aside.left() > own.left() + 50.0, "{aside:?}");

    let grip = aside.left_center() + Vec2::new(5.0, 0.0);
    t.frame(vec![egui::Event::PointerMoved(grip)]);
    t.press(grip, true);
    let to = grip - Vec2::new(150.0, 0.0);
    for step in 1..=5 {
        t.frame(vec![egui::Event::PointerMoved(grip + (to - grip) * (step as f32 / 5.0))]);
    }
    t.frames(1);
    assert!(
        (t.rect().left() - (aside.left() - 150.0)).abs() < 1.0,
        "follows the pointer: {:?}",
        t.rect()
    );
    t.press(to, false);
    t.frames(3);
    assert_eq!(t.rect().left(), aside.left(), "aside again");
    t.menu(false);
    t.frames(30);
    assert!((t.rect().left() - (aside.left() - 150.0)).abs() < 1.0, "where it was dropped");
}
