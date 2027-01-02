use super::super::side_panel;
use super::*;

const SCREEN: Vec2 = Vec2::new(1600.0, 1060.0);

fn screen(height: f32) -> Rect {
    Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, height))
}

fn hiding(buttons: &[DockButton]) -> Prefs {
    Prefs {
        hidden_buttons: buttons.iter().map(|b| b.key().to_owned()).collect(),
        ..Default::default()
    }
}

#[test]
fn every_button_shows_by_default() {
    let read: Prefs = serde_json::from_str("{}").expect("settings of an older viewer");
    for prefs in [Prefs::default(), read] {
        for b in DockButton::ALL {
            assert!(shown(b, &prefs, DockTool::Closed, DockTool::Blocked), "{b:?}");
        }
    }
}

#[test]
fn the_choice_is_saved_and_an_unknown_name_is_kept() {
    let mut prefs: Prefs = serde_json::from_str(r#"{"hidden_buttons":["light","future"]}"#).expect("settings");
    let hidden: Vec<_> = DockButton::ALL
        .into_iter()
        .filter(|&b| !shown(b, &prefs, DockTool::Closed, DockTool::Closed))
        .collect();
    assert_eq!(hidden, [DockButton::Light]);
    assert!(pad_shown(&prefs) && !pad_shown(&hiding(&[DockButton::Pad])));
    let saved = serde_json::to_string(&prefs).expect("saved");
    assert_eq!(serde_json::from_str::<Prefs>(&saved).expect("read again"), prefs);
    show_all(&mut prefs);
    assert_eq!(prefs.hidden_buttons.iter().collect::<Vec<_>>(), ["future"]);
}

/// The names are in the users' settings: a change here loses their choice.
#[test]
fn the_saved_names_do_not_change() {
    let keys = DockButton::ALL.map(DockButton::key);
    assert_eq!(
        keys,
        [
            "menu",
            "settings",
            "display",
            "pad",
            "freeze-world",
            "light",
            "open-shutter",
            "isolate",
            "filters",
            "camera-presets",
            "poser",
            "inventory",
            "edit",
            "help"
        ]
    );
}

#[test]
fn the_dock_folds_in_two_when_the_window_is_too_short() {
    // a column of 12 is 726 points tall, of 15, 888
    assert_eq!(dock_columns(888.0, 15), 1);
    assert_eq!(dock_columns(887.0, 15), 2);
    assert_eq!(dock_columns(726.0, 12), 1);
    assert_eq!(dock_columns(725.0, 12), 2);
    let all = Prefs::default();
    let on = |height, tool| columns_on(screen(height), &all, tool, tool);
    assert_eq!(on(1004.0, DockTool::Closed), 1);
    assert_eq!(on(1003.0, DockTool::Closed), 2);
    assert_eq!(on(864.0, DockTool::Closed), 2, "a 1080p screen at 125 %");
    assert_eq!(on(864.0, DockTool::Absent), 1);
}

#[test]
fn the_dock_folds_by_the_buttons_shown_and_the_windows_follow() {
    let on = |prefs: &Prefs| columns_on(screen(864.0), prefs, DockTool::Closed, DockTool::Closed);
    let three = hiding(&[DockButton::Pad, DockButton::Poser, DockButton::Isolate]);
    assert_eq!(on(&hiding(&[DockButton::Pad, DockButton::Poser])), 2);
    assert_eq!(on(&three), 1);
    let right = |prefs: &Prefs| windows_room(screen(864.0), prefs, DockTool::Closed, DockTool::Closed).right();
    assert_eq!(right(&Prefs::default()), 1451.0);
    assert_eq!(right(&three), 1516.0);
}

#[test]
fn the_histogram_stands_clear_of_the_dock_and_the_panels() {
    for (w, h) in [(1280.0, 640.0), (1600.0, 900.0), (1920.0, 1080.0)] {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(w, h));
        for columns in [1, 2] {
            let place = histogram_place(screen, columns);
            assert_eq!(place.right(), dock_left(screen, columns));
            assert_eq!(place.size(), Vec2::new(150.0, 62.0));
            assert!(place.bottom() < screen.top() + side_panel::TOP);
        }
    }
}

#[test]
fn panels_and_windows_stop_at_the_dock() {
    let tall = Rect::from_min_size(Pos2::ZERO, Vec2::new(1536.0, 1080.0));
    let short = Rect::from_min_size(Pos2::ZERO, Vec2::new(1536.0, 800.0));
    assert_eq!(dock_left(tall, 1), 1452.0);
    assert_eq!(dock_left(short, 2), 1387.0);
    for (screen, right) in [(tall, 1452.0), (short, 1387.0)] {
        let room = windows_room(screen, &Prefs::default(), DockTool::Open, DockTool::Open);
        assert_eq!(room, Rect::from_min_max(screen.min, Pos2::new(right, screen.bottom())));
    }
}

/// The scripted objects' windows unroll left of the dock, in one column or
/// two, or of the panel open beside it, under the histogram and above the
/// hints, whatever the window's size.
#[test]
fn the_script_windows_keep_clear_of_the_dock_its_panels_and_the_bars() {
    for (w, h) in [(1600.0, 900.0), (1280.0, 720.0), (900.0, 500.0), (200.0, 120.0)] {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(w, h));
        for columns in [1, 2] {
            let case = format!("{w} x {h}, {columns} columns");
            let dock = dock_left(screen, columns);
            let panel = dock - side_panel::OUTER;
            for (beside, limit) in [(None, dock), (Some(panel), panel)] {
                let room = notices_room(screen, columns, beside);
                assert!(room.right() <= limit.max(screen.left()), "{case}: {room:?}");
                assert!(room.top() > histogram_place(screen, columns).bottom(), "{case}: {room:?}");
                assert!(room.height() > 0.0 && room.width() >= 0.0, "{case}: {room:?}");
            }
        }
    }
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 1000.0));
    let room = |panel| notices_room(screen, 1, panel);
    assert_eq!(room(None), Rect::from_min_max(Pos2::new(0.0, 122.0), Pos2::new(1516.0, 780.0)));
    assert_eq!(room(Some(1130.0)).right(), 1122.0);
}

/// Any panel open beside the dock pushes them to its left, the filters only
/// where they still stand there; closed, they come back to the dock.
#[test]
fn the_script_windows_give_way_to_the_panel_open() {
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1600.0, 1000.0));
    let left = dock_left(screen, 1) - side_panel::OUTER;
    let filters = |x: f32, y: f32| Some(Rect::from_min_size(Pos2::new(x, y), Vec2::new(side_panel::OUTER, 400.0)));
    let closed = Viewfinder {
        columns: 1,
        ..Default::default()
    };
    assert_eq!(
        closed.panel_left(screen, filters(left, 128.0)),
        None,
        "closed, their last place does not count"
    );
    for panel in [
        DockButton::Drawer,
        DockButton::Light,
        DockButton::OpenShutter,
        DockButton::Isolate,
        DockButton::Presets,
    ] {
        let (mut v, mut s, mut ui, mut out) = (Viewfinder::default(), Settings::default(), SnapshotUi::default(), Vec::new());
        v.columns = 1;
        v.press(panel, &mut s, &mut ui, &mut out);
        assert_eq!(v.panel_left(screen, None), Some(left), "{panel:?}");
        v.press(panel, &mut s, &mut ui, &mut out);
        assert_eq!(v.panel_left(screen, None), None, "{panel:?} closed");
    }
    let looks = Viewfinder {
        columns: 1,
        looks: true,
        ..Default::default()
    };
    assert_eq!(looks.panel_left(screen, None), None, "not laid out yet");
    assert_eq!(looks.panel_left(screen, filters(left, 128.0)), Some(left));
    assert_eq!(looks.panel_left(screen, filters(left - 200.0, 300.0)), Some(left - 200.0));
    assert_eq!(looks.panel_left(screen, filters(40.0, 128.0)), None, "moved to the other side");
}

/// A button opens its panel and closes the one that was open.
#[test]
fn one_panel_at_a_time() {
    let panels = [
        DockButton::Drawer,
        DockButton::Light,
        DockButton::OpenShutter,
        DockButton::Isolate,
        DockButton::Looks,
        DockButton::Presets,
    ];
    let open = |v: &Viewfinder| [v.drawer, v.light, v.open_shutter, v.isolate, v.looks, v.presets];
    for (i, first) in panels.into_iter().enumerate() {
        for (j, second) in panels.into_iter().enumerate() {
            let (mut v, mut s, mut panel, mut out) = (Viewfinder::default(), Settings::default(), SnapshotUi::default(), Vec::new());
            v.press(first, &mut s, &mut panel, &mut out);
            assert!(out.is_empty(), "{first:?}");
            assert_eq!(open(&v), std::array::from_fn(|n| n == i));
            v.press(second, &mut s, &mut panel, &mut out);
            assert_eq!(open(&v), std::array::from_fn(|n| i != j && n == j), "{first:?} then {second:?}");
            // the choosing in the scene ends with the isolation panel
            let ended: &[Out] = if first == DockButton::Isolate {
                &[Out::Isolate(Isolate::Picking(false))]
            } else {
                &[]
            };
            assert_eq!(out, ended, "{first:?} then {second:?}");
        }
    }
}

/// The dock alone in a window, run frame by frame.
struct Run {
    ctx: egui::Context,
    p: Palette,
    screen: Rect,
    v: Viewfinder,
    s: Settings,
    panel: SnapshotUi,
    inventory: DockTool,
    edit: DockTool,
    out: Vec<Out>,
    time: f64,
    texts: Vec<(String, Rect)>,
}

impl Run {
    fn new(prefs: Prefs) -> Run {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let mut run = Run {
            p: theme.palette(),
            ctx,
            screen: Rect::from_min_size(Pos2::ZERO, SCREEN),
            v: Viewfinder::default(),
            s: Settings::default(),
            panel: SnapshotUi::default(),
            inventory: DockTool::Closed,
            edit: DockTool::Closed,
            out: Vec::new(),
            time: 0.0,
            texts: Vec::new(),
        };
        run.s.viewfinder = prefs;
        run.idle();
        run
    }

    fn frame(&mut self, events: Vec<egui::Event>) {
        self.time += 0.1;
        let input = egui::RawInput {
            screen_rect: Some(self.screen),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let tools = Tools {
            posing: false,
            isolating: false,
            inventory: self.inventory,
            edit: self.edit,
            menu_key: "Tab",
        };
        self.v.columns = columns_on(self.screen, &self.s.viewfinder, self.inventory, self.edit);
        let output = crate::ui::login::test_output(self.ctx.run_ui(input, |ui| {
            self.v
                .dock(ui.ctx(), &self.p, self.screen, &mut self.s, &mut self.panel, &tools, &mut self.out);
        }));
        self.texts = output
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.visual_bounding_rect())),
                _ => None,
            })
            .collect();
    }

    fn idle(&mut self) {
        for _ in 0..4 {
            self.frame(Vec::new());
        }
    }

    fn click(&mut self, at: Pos2, button: egui::PointerButton) {
        self.frame(vec![egui::Event::PointerMoved(at)]);
        for pressed in [true, false] {
            self.frame(vec![egui::Event::PointerButton {
                pos: at,
                button,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        self.idle();
    }

    fn left(&mut self, at: Pos2) {
        self.click(at, egui::PointerButton::Primary);
    }

    fn right(&mut self, at: Pos2) {
        self.click(at, egui::PointerButton::Secondary);
    }

    fn dock(&self) -> Rect {
        self.ctx.memory(|m| m.area_rect(Id::unique("vf_dock"))).expect("the dock")
    }

    /// The nth thing of the only column from its top, the shutter aside.
    fn slot(&self, n: usize) -> Pos2 {
        let dock = self.dock();
        let above = DockButton::ALL[..ABOVE]
            .iter()
            .filter(|&&b| shown(b, &self.s.viewfinder, self.inventory, self.edit))
            .count();
        let mut y = dock.top() + n as f32 * (DOCK_SIDE + DOCK_GAP) + DOCK_SIDE / 2.0;
        if n >= above {
            y += SHUTTER_SIDE + DOCK_GAP + 2.0 * SHUTTER_ROOM;
        }
        Pos2::new(dock.center().x, y)
    }

    fn shutter(&self) -> Pos2 {
        let dock = self.dock();
        let above = ABOVE as f32 * (DOCK_SIDE + DOCK_GAP) + SHUTTER_ROOM + SHUTTER_SIDE / 2.0;
        Pos2::new(dock.center().x, dock.top() + above)
    }

    fn name(&self, b: DockButton) -> Option<Pos2> {
        self.text(b.name())
    }

    fn text(&self, text: &str) -> Option<Pos2> {
        self.texts.iter().find(|(t, _)| t == text).map(|(_, r)| r.center())
    }

    fn switch(&self, b: DockButton) -> Pos2 {
        let menu = self.ctx.memory(|m| m.area_rect(Id::unique("vf_dock_menu"))).expect("the menu");
        Pos2::new(menu.right() - 25.0, self.name(b).expect("its row").y)
    }

    fn hidden(&self) -> Vec<&str> {
        self.s.viewfinder.hidden_buttons.iter().map(String::as_str).collect()
    }
}

#[test]
fn a_right_click_anywhere_on_the_dock_opens_the_menu() {
    let run = Run::new(Prefs::default());
    let first = run.slot(0);
    let gap = first + Vec2::Y * (DOCK_SIDE + DOCK_GAP) / 2.0;
    let places = [
        ("a button", first),
        ("a gap", gap),
        ("the shutter", run.shutter()),
        ("Inventory, greyed", run.slot(11)),
        ("Exit", run.slot(14)),
    ];
    for (what, at) in places {
        let mut run = Run::new(Prefs::default());
        run.inventory = DockTool::Blocked;
        let before = run.s.clone();
        run.right(at);
        assert!(run.v.dock_menu.is_some(), "{what}");
        for b in DockButton::ALL {
            assert!(run.name(b).is_some(), "{what}: {b:?} is listed");
        }
        assert!(run.out.is_empty(), "{what}: {:?}", run.out);
        assert_eq!(run.s, before, "{what}");
        assert!(!run.v.menu, "{what}: nothing is pressed");
        // beside the dock, which stays in sight
        let menu = run.ctx.memory(|m| m.area_rect(Id::unique("vf_dock_menu"))).expect("the menu");
        assert!(menu.right() <= run.dock().left(), "{what}: {menu:?}");
        assert!(run.screen.contains_rect(menu), "{what}: {menu:?}");
    }
    let mut run = Run::new(Prefs::default());
    run.right(Pos2::new(400.0, 400.0));
    assert!(run.v.dock_menu.is_none(), "the picture is not the dock");
    run.left(first);
    assert!(run.v.dock_menu.is_none() && run.v.menu);
}

#[test]
fn only_the_left_button_presses_the_shutter() {
    let mut run = Run::new(Prefs::default());
    let at = run.shutter();
    run.right(at);
    assert!(run.out.is_empty(), "{:?}", run.out);
    let mut run = Run::new(Prefs::default());
    run.left(at);
    assert_eq!(run.out, [Out::HalfPress, Out::Release]);
}

/// The left button holds the shutter, focusing: a right click meanwhile
/// neither takes the photo nor opens the menu.
#[test]
fn a_right_click_leaves_the_held_shutter_alone() {
    let mut run = Run::new(Prefs::default());
    let at = run.shutter();
    let button = |button, pressed| {
        vec![egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }]
    };
    run.frame(vec![egui::Event::PointerMoved(at)]);
    run.frame(button(egui::PointerButton::Primary, true));
    run.idle();
    run.right(at);
    assert_eq!(run.out, [Out::HalfPress]);
    assert!(run.v.dock_menu.is_none());
    run.frame(button(egui::PointerButton::Primary, false));
    run.idle();
    assert_eq!(run.out, [Out::HalfPress, Out::Release]);
}

/// 864 points high, three buttons hidden: one column. All shown again, the
/// second one comes back where the menu stood: the menu moves clear of it.
#[test]
fn the_menu_moves_clear_of_a_second_column_that_comes_back() {
    let mut run = Run::new(hiding(&[DockButton::Pad, DockButton::Poser, DockButton::Isolate]));
    run.screen = screen(864.0);
    run.idle();
    run.right(run.slot(0));
    assert_eq!(run.v.columns, 1);
    run.left(run.text(tr!("photo-vf-dock-show-all")).expect("listed"));
    assert_eq!(run.v.columns, 2);
    let place = |id| run.ctx.memory(|m| m.area_rect(Id::unique(id))).expect("drawn");
    let (menu, second) = (place("vf_dock_menu"), place("vf_dock_scene"));
    assert!(menu.right() <= second.left(), "{menu:?} {second:?}");
}

/// The first column short of its buttons starts lower: the second one, whole,
/// still ends above the bottom bar.
#[test]
fn the_second_column_stays_above_the_bottom_bar() {
    for (height, hidden) in [(720.0, 4), (640.0, 5), (620.0, 6), (640.0, 0)] {
        let mut run = Run::new(hiding(&DockButton::ALL[..hidden]));
        run.screen = screen(height);
        run.idle();
        assert_eq!(run.v.columns, 2, "{height}, {hidden} hidden");
        let second = run.ctx.memory(|m| m.area_rect(Id::unique("vf_dock_scene"))).expect("two columns");
        assert!(
            second.bottom() <= height - DOCK_CLEAR && second.top() >= DOCK_CLEAR,
            "{height}: {second:?}"
        );
    }
}

/// Escape is the menu's alone, Edit on or off: what reads it from egui (a
/// placement, a picker) does not see that press.
#[test]
fn escape_closes_the_menu_first() {
    let key = |key| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let mut run = Run::new(Prefs::default());
    run.right(run.slot(0));
    let mut events = vec![key(egui::Key::Escape), key(egui::Key::A)];
    assert!(run.v.escape_dock_menu(Some(&mut events)));
    assert_eq!(events, [key(egui::Key::A)]);
    assert!(run.v.dock_menu.is_none());
    // the next one is photo mode's
    let mut events = vec![key(egui::Key::Escape)];
    assert!(!run.v.escape_dock_menu(Some(&mut events)));
    assert_eq!(events.len(), 1);
}

#[test]
fn the_arrow_keys_leave_the_keyboard_to_the_shutter() {
    let mut run = Run::new(Prefs::default());
    run.right(run.slot(0));
    for key in [egui::Key::ArrowDown, egui::Key::ArrowUp] {
        run.frame(vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        run.idle();
        assert!(run.ctx.memory(|m| m.focused()).is_none(), "{key:?}");
    }
    assert!(run.v.dock_menu.is_some());
}

#[test]
fn a_switch_hides_its_button_and_the_menu_stays() {
    let mut run = Run::new(Prefs::default());
    // the very button the menu was asked on
    run.right(run.slot(0));
    run.left(run.switch(DockButton::Menu));
    assert_eq!(run.hidden(), ["menu"]);
    assert!(run.v.dock_menu.is_some());
    assert!(!run.v.menu, "its name was not pressed");
    run.left(run.switch(DockButton::Poser));
    assert_eq!(run.hidden(), ["menu", "poser"]);
    run.left(run.switch(DockButton::Menu));
    assert_eq!(run.hidden(), ["poser"]);
    assert!(run.v.dock_menu.is_some());
    assert!(run.ctx.memory(|m| m.focused()).is_none(), "Enter stays the shutter's");
}

#[test]
fn a_name_presses_the_button_hidden_or_not_and_closes_the_menu() {
    for prefs in [Prefs::default(), hiding(&[DockButton::Light, DockButton::Poser])] {
        let mut run = Run::new(prefs);
        run.right(run.shutter() + Vec2::Y * 200.0);
        run.left(run.name(DockButton::Light).expect("listed"));
        assert!(run.v.light);
        assert!(run.v.dock_menu.is_none());
        run.right(run.slot(0));
        run.left(run.name(DockButton::Poser).expect("listed"));
        assert_eq!(run.out, [Out::Poser]);
        assert!(run.ctx.memory(|m| m.focused()).is_none(), "Enter stays the shutter's");
    }
}

#[test]
fn hidden_buttons_leave_the_others_in_order() {
    let mut run = Run::new(hiding(&[DockButton::Menu, DockButton::Isolate, DockButton::Edit]));
    // the first of the dock is All settings now, the first under the
    // shutter the filters
    run.left(run.slot(0));
    assert!(run.v.drawer && !run.v.menu);
    run.left(run.slot(6));
    assert!(run.v.looks && !run.v.isolate);
    run.left(run.slot(8));
    run.left(run.slot(9));
    run.left(run.slot(11));
    assert_eq!(run.out, [Out::Poser, Out::Inventory, Out::Exit]);
}

#[test]
fn show_all_brings_every_button_back() {
    let mut prefs = hiding(&DockButton::ALL);
    prefs.hidden_buttons.insert("future".to_owned());
    let mut run = Run::new(prefs);
    // the shutter and Exit alone
    let dock = run.dock();
    assert_eq!(dock.height(), SHUTTER_SIDE + DOCK_SIDE + 2.0 * SHUTTER_ROOM + DOCK_GAP);
    run.right(Pos2::new(dock.center().x, dock.top() + SHUTTER_ROOM + SHUTTER_SIDE / 2.0));
    run.left(run.text(tr!("photo-vf-dock-show-all")).expect("listed"));
    assert_eq!(run.hidden(), ["future"]);
    assert!(run.v.dock_menu.is_some());
    assert!(run.out.is_empty(), "{:?}", run.out);
}

#[test]
fn a_locked_tool_is_greyed_and_its_switch_works() {
    let mut run = Run::new(Prefs::default());
    run.inventory = DockTool::Blocked;
    run.left(run.slot(11));
    assert!(run.out.is_empty(), "a greyed button takes no click");
    run.right(run.slot(0));
    run.left(run.name(DockButton::Inventory).expect("listed"));
    assert!(run.out.is_empty());
    assert!(run.v.dock_menu.is_some());
    run.left(run.switch(DockButton::Inventory));
    assert_eq!(run.hidden(), ["inventory"]);
}

/// The outfit's square photo mode has neither the inventory nor Edit.
#[test]
fn absent_tools_are_in_neither_the_dock_nor_the_menu() {
    let all = Prefs::default();
    assert!(!shown(DockButton::Edit, &all, DockTool::Absent, DockTool::Absent));
    assert!(!shown(DockButton::OpenShutter, &all, DockTool::Absent, DockTool::Absent));
    let mut run = Run::new(all);
    (run.inventory, run.edit) = (DockTool::Absent, DockTool::Absent);
    run.idle();
    run.right(run.slot(0));
    assert!(run.name(DockButton::Poser).is_some());
    assert!(run.name(DockButton::Inventory).is_none() && run.name(DockButton::Edit).is_none());
}

#[test]
fn a_click_elsewhere_closes_the_menu() {
    let mut run = Run::new(Prefs::default());
    run.right(run.slot(0));
    run.left(Pos2::new(400.0, 400.0));
    assert!(run.v.dock_menu.is_none());
}

/// In two columns, a short window's, the second one opens it too.
#[test]
fn the_second_column_opens_the_menu() {
    let mut run = Run::new(Prefs::default());
    run.screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 640.0));
    run.idle();
    let second = run.ctx.memory(|m| m.area_rect(Id::unique("vf_dock_scene"))).expect("two columns");
    run.right(second.center());
    let menu = run.ctx.memory(|m| m.area_rect(Id::unique("vf_dock_menu"))).expect("the menu");
    assert!(menu.right() <= second.left() && run.screen.contains_rect(menu), "{menu:?}");
}
