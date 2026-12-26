//! The place and the size of a [`searchable`] menu once a broad query lists
//! more entries than the window holds, frame by frame (#6968): the popup and
//! every text in it stand still, wherever its button is.

use super::*;
use crate::ui::bar_scale;
use crate::ui::widgets::elide_tests::Frames;
use egui::{Pos2, Rect, RectAlign};

/// Where the button stands on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    TopLeft,
    TopMiddle,
    TopRight,
    BottomLeft,
    BottomMiddle,
    BottomRight,
    /// On a side, this far down the screen.
    Left(f32),
    Right(f32),
    /// A floating block in the middle.
    Middle,
}

#[derive(Clone, Copy, Debug)]
struct Case {
    at: At,
    align: RectAlign,
    gap: f32,
    /// The bars' scale over the windows' (Preferences › Interface).
    ratio: f32,
    screen: Vec2,
    /// Rows the query finds, or `None` for the real menu's.
    found: Option<usize>,
    /// The text sizes' own scale.
    font: f32,
    /// The windows' scale (egui's zoom): what is placed on whole pixels.
    zoom: f32,
}

const SIDE: f32 = 34.0;
const EDGE: f32 = 8.0;

impl Case {
    fn new(at: At, align: RectAlign) -> Self {
        Self {
            at,
            align,
            gap: 10.0,
            ratio: 1.0,
            screen: Vec2::new(1280.0, 720.0),
            found: Some(200),
            font: 1.0,
            zoom: 1.0,
        }
    }

    /// The button on the screen.
    fn button(&self) -> Rect {
        let side = SIDE * self.ratio;
        let (w, h) = (self.screen.x, self.screen.y);
        let (right, bottom) = (w - EDGE - side, h - EDGE - side);
        let pos = match self.at {
            At::TopLeft => (EDGE, EDGE),
            At::TopMiddle => (w * 0.5, EDGE),
            At::TopRight => (right, EDGE),
            At::BottomLeft => (EDGE, bottom),
            At::BottomMiddle => (w * 0.5, bottom),
            At::BottomRight => (right, bottom),
            At::Left(down) => (EDGE, h * down),
            At::Right(down) => (right, h * down),
            At::Middle => ((w - side) * 0.5, (h - side) * 0.5),
        };
        Rect::from_min_size(pos.into(), Vec2::splat(side))
    }
}

/// A frame of the open menu, as it is on the screen.
#[derive(Clone, Debug, PartialEq)]
struct Shot {
    menu: Rect,
    texts: Vec<(String, Rect)>,
    focus: Option<Id>,
}

/// The menu opened by a click at frame 5, `query` typed at frame 20, up to
/// frame 100. `pointer`: where the pointer then rests (on the button if
/// `None`).
fn shots(case: Case, query: &str, pointer: Option<Pos2>) -> Vec<Shot> {
    let p = crate::theme::Theme::default().palette();
    let mut frames = Frames::new();
    frames.screen_size = case.screen;
    let ctx = frames.ctx.clone();
    crate::theme::Theme::default().apply(&ctx, case.font);
    ctx.set_zoom_factor(case.zoom);
    let settings = crate::ui::toolbar::ToolbarSettings::default();
    let mut toolbar = crate::ui::toolbar::ToolbarUi::default();
    let mut panels = crate::ui::Panels::from_settings(&crate::settings::Settings::default());
    let status = crate::ui::bars::islands::tests::status(true, true);
    let button = case.button();
    let mut popup = Id::NULL;
    let mut out = Vec::new();
    for frame in 0..100 {
        let press = |pressed| egui::Event::PointerButton {
            pos: button.center(),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let events = match frame {
            4 => vec![egui::Event::PointerMoved(button.center())],
            5 => vec![press(true)],
            6 => vec![press(false)],
            10 => pointer.map(egui::Event::PointerMoved).into_iter().collect(),
            20 => vec![egui::Event::Text(query.to_owned())],
            _ => Vec::new(),
        };
        let painted = frames.run(events, |ui| {
            bar_scale::set_ratio(ui.ctx(), case.ratio);
            toolbar.prepare(ui.ctx(), &settings);
            if case.found.is_none() {
                crate::ui::bars::collect_menu(ui, &p, &mut panels, &status);
            }
            bar_scale::scope(&ui.ctx().clone(), || {
                let local = bar_scale::to_local(ui.ctx(), button);
                egui::Area::new(Id::unique("test bar"))
                    .order(egui::Order::Middle)
                    .fixed_pos(local.min)
                    .constrain(false)
                    .show(ui.ctx(), |ui| {
                        // (egui clips to the screen in its own points,
                        // smaller than the bars' at a scale under 1)
                        ui.set_clip_rect(Rect::EVERYTHING);
                        let (rect, resp) = ui.allocate_exact_size(local.size(), Sense::click());
                        // (a layer with nothing painted is not scaled)
                        ui.painter().rect_filled(rect, 0.0, p.raised);
                        popup = Popup::default_response_id(&resp);
                        let place = Some((case.align, case.gap));
                        dropdown_placed(&resp, &p, PopupCloseBehavior::CloseOnClickOutside, place, |ui| {
                            searchable(ui, &p, |ui| match case.found {
                                None => crate::ui::toolbar::commands::show(ui, &p, &mut toolbar, &settings, ""),
                                Some(found) => made_menu(ui, &p, found),
                            });
                        });
                    });
            });
            bar_scale::end_frame(ui.ctx());
        });
        let layer = LayerId::new(egui::Order::Foreground, popup);
        let menu = ctx.memory(|m| m.area_rect(popup)).unwrap_or(Rect::NOTHING);
        out.push(Shot {
            menu: bar_scale::layer_rect_on_screen(&ctx, layer, menu),
            texts: painted.into_iter().map(|t| (t.source, t.rect)).collect(),
            focus: ctx.memory(|m| m.focused()),
        });
    }
    out
}

/// Eight sub-menus sharing `found` entries with an "e" in their label, of
/// every width, among others without.
fn made_menu(ui: &mut Ui, p: &Palette, found: usize) {
    for group in 0..8 {
        submenu(ui, p, "copy", &format!("Group {group}"), true, |ui| {
            for i in (group..found).step_by(8) {
                item(ui, p, "copy", &format!("Entry {i}{}", " wide".repeat(i % 7)));
                item(ui, p, "copy", &format!("Ruby {i}"));
            }
        });
    }
}

/// What is wrong with the menu 60 frames after the query, if anything.
fn wrong(case: Case, query: &str, pointer: Option<Pos2>) -> Option<String> {
    let shots = shots(case, query, pointer);
    let last = &shots[99];
    let steady = &shots[80..];
    if last.texts.iter().filter(|(text, _)| text != query).count() < 3 {
        return Some(format!("the menu shows nothing: {:?}", last.menu));
    }
    let moves = steady.windows(2).filter(|w| w[0].menu != w[1].menu).count();
    if moves > 0 {
        let seen: Vec<_> = steady[..4].iter().map(|s| s.menu).collect();
        return Some(format!("the menu moves in {moves} frames of 19: {seen:?}"));
    }
    if steady.iter().any(|s| s.texts != last.texts) {
        return Some("its texts change".into());
    }
    let screen = Rect::from_min_size(Pos2::ZERO, case.screen);
    // (to the pixel: egui rounds the place of a popup)
    if !screen.expand(1.0 / case.zoom).contains_rect(last.menu) {
        return Some(format!("it leaves the screen: {:?}", last.menu));
    }
    // (the whole menu of enlarged bars, before any query, can be taller than
    // the room on both sides of its button, and lie over it)
    let covers = |shot: &Shot| shot.menu.shrink(1.0).intersects(case.button());
    if !covers(&shots[19])
        && let Some(frame) = (20..shots.len()).find(|&i| covers(&shots[i]))
    {
        return Some(format!(
            "it covers its button in frame {frame}: {:?} {:?}",
            shots[frame].menu,
            case.button()
        ));
    }
    if shots[15..].iter().any(|s| s.focus.is_none() || s.focus != last.focus) {
        return Some("the field loses the keyboard".into());
    }
    if !last.texts.iter().any(|(text, _)| text == query) {
        return Some("the query is not shown".into());
    }
    None
}

fn check(cases: impl IntoIterator<Item = Case>, query: &str) {
    let mut count = 0;
    let wrong: Vec<String> = cases
        .into_iter()
        .inspect(|_| count += 1)
        .filter_map(|case| wrong(case, query, None).map(|why| format!("{case:?}: {why}")))
        .collect();
    assert!(wrong.is_empty(), "{} of {count} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

const SCREENS: [Vec2; 4] = [
    Vec2::new(800.0, 560.0),
    Vec2::new(1280.0, 720.0),
    Vec2::new(1920.0, 1080.0),
    Vec2::new(2560.0, 1440.0),
];

/// Each place of the button with the sides its bar opens its menus on.
fn everywhere(places: &[(At, RectAlign)]) -> Vec<Case> {
    let mut cases = Vec::new();
    for &(at, align) in places {
        for screen in SCREENS {
            for ratio in [1.0, 1.5, 0.75] {
                cases.push(Case {
                    ratio,
                    screen,
                    ..Case::new(at, align)
                });
            }
        }
    }
    cases
}

#[test]
fn a_broad_search_stands_still_under_a_top_button() {
    check(
        everywhere(&[
            (At::TopLeft, RectAlign::BOTTOM_START),
            (At::TopMiddle, RectAlign::BOTTOM_START),
            (At::TopRight, RectAlign::BOTTOM_START),
        ]),
        "e",
    );
}

#[test]
fn a_broad_search_stands_still_above_a_bottom_button() {
    check(
        everywhere(&[
            (At::BottomLeft, RectAlign::TOP),
            (At::BottomMiddle, RectAlign::TOP),
            (At::BottomRight, RectAlign::TOP),
            (At::BottomLeft, RectAlign::BOTTOM_START),
            (At::BottomMiddle, RectAlign::BOTTOM_START),
        ]),
        "e",
    );
}

#[test]
fn a_broad_search_stands_still_beside_a_side_button() {
    let mut places = Vec::new();
    for down in [0.05, 0.3, 0.5, 0.7, 0.9] {
        places.push((At::Left(down), RectAlign::RIGHT));
        places.push((At::Right(down), RectAlign::LEFT));
        places.push((At::Left(down), RectAlign::BOTTOM_START));
    }
    // a floating block asks for the right wherever it is
    places.push((At::Right(0.5), RectAlign::RIGHT));
    places.push((At::Left(0.5), RectAlign::LEFT));
    // in the middle of a small window neither side is wide enough
    places.push((At::Middle, RectAlign::RIGHT));
    places.push((At::Middle, RectAlign::LEFT));
    places.push((At::Middle, RectAlign::BOTTOM_START));
    let mut cases = everywhere(&places);
    // the menu fits beside its button, its results are too wide to
    for align in [RectAlign::RIGHT, RectAlign::LEFT] {
        cases.push(Case {
            screen: Vec2::new(640.0, 560.0),
            ..Case::new(At::Middle, align)
        });
    }
    check(cases, "e");
}

/// The real menu under the default place of its button, at the scales and
/// text sizes a user can choose, with every letter: nothing but the place of
/// the popup may move it either.
#[test]
fn the_aurora_menu_stands_still_for_every_letter() {
    let mut wrongs = Vec::new();
    for letter in 'a'..='z' {
        let case = Case {
            found: None,
            ..Case::new(At::TopLeft, RectAlign::BOTTOM_START)
        };
        // the pointer on the list too: a row under it lights up
        for pointer in [None, Some(egui::pos2(120.0, 300.0))] {
            wrongs.extend(wrong(case, &letter.to_string(), pointer).map(|why| format!("{letter} {pointer:?}: {why}")));
        }
    }
    assert!(wrongs.is_empty(), "{}", wrongs.join("\n"));
    let mut cases = Vec::new();
    for screen in SCREENS {
        for font in [0.8, 1.0, 1.3, 1.6] {
            for (at, align) in [
                (At::TopLeft, RectAlign::BOTTOM_START),
                (At::BottomLeft, RectAlign::TOP),
                (At::Left(0.5), RectAlign::RIGHT),
            ] {
                cases.push(Case {
                    found: None,
                    font,
                    screen,
                    ..Case::new(at, align)
                });
            }
        }
    }
    check(cases, "e");
}

/// Popups stand on whole pixels: the scales where a point is not one.
#[test]
fn a_broad_search_stands_still_at_every_window_scale() {
    let mut cases = Vec::new();
    for zoom in [0.75, 0.9, 1.1, 1.25, 1.33, 1.5, 1.75, 2.0] {
        for ratio in [1.0, 0.8, 1.25] {
            for (at, align) in [
                (At::TopLeft, RectAlign::BOTTOM_START),
                (At::BottomMiddle, RectAlign::TOP),
                (At::Left(0.5), RectAlign::RIGHT),
            ] {
                cases.push(Case {
                    zoom,
                    ratio,
                    screen: Vec2::new(1917.0, 1053.0) / zoom,
                    ..Case::new(at, align)
                });
            }
        }
    }
    check(cases, "e");
}

/// Around the number of entries that just fills the room, where the scroll
/// bar comes and goes.
#[test]
fn a_search_that_just_fits_stands_still() {
    let mut cases = Vec::new();
    for found in (8..=40).step_by(1) {
        for (at, align) in [
            (At::TopLeft, RectAlign::BOTTOM_START),
            (At::BottomLeft, RectAlign::TOP),
            (At::Left(0.5), RectAlign::RIGHT),
            (At::Left(0.6), RectAlign::BOTTOM_START),
        ] {
            cases.push(Case {
                found: Some(found),
                ..Case::new(at, align)
            });
        }
    }
    check(cases, "e");
}

/// A menu that opened above its button stays there when the search leaves so
/// few entries that they would fit below it, the side asked for.
#[test]
fn a_narrow_search_keeps_the_side_of_its_menu() {
    for ratio in [1.0, 1.5] {
        let case = Case {
            ratio,
            found: Some(2),
            ..Case::new(At::Left(0.68), RectAlign::BOTTOM_START)
        };
        assert_eq!(wrong(case, "entry", None), None, "at {ratio}");
        let shots = shots(case, "entry", None);
        let above = |shot: &Shot| shot.menu.bottom() <= case.button().top();
        assert!(above(&shots[19]), "at {ratio}: opened above, {:?}", shots[19].menu);
        assert!(shots[20..].iter().all(above), "at {ratio}: stays above, {:?}", shots[99].menu);
    }
}

/// A floating block at the window's edge asks for the side with no room: the
/// results take the other one, and the window's whole height there too.
#[test]
fn a_search_with_no_room_on_its_side_is_as_tall_on_the_other() {
    for (at, asked, other) in [
        (At::Right(0.5), RectAlign::RIGHT, RectAlign::LEFT),
        (At::Left(0.5), RectAlign::LEFT, RectAlign::RIGHT),
    ] {
        for ratio in [1.0, 1.5, 0.75] {
            let last = |align| {
                let case = Case {
                    ratio,
                    ..Case::new(at, align)
                };
                assert_eq!(wrong(case, "e", None), None, "{at:?} {align:?} at {ratio}");
                shots(case, "e", None)[99].menu
            };
            assert_eq!(last(asked), last(other), "{at:?} at {ratio}");
        }
    }
}

/// With enlarged bars, results that fit beside their button only before they
/// are scaled go below or above it, clear of it.
#[test]
fn results_too_wide_once_scaled_go_below_or_above_their_button() {
    let mut count = 0;
    for asked in [RectAlign::RIGHT, RectAlign::LEFT] {
        for ratio in [1.25, 1.5, 1.75] {
            for wide in [640.0, 700.0, 760.0, 800.0, 860.0, 920.0] {
                let case = Case {
                    ratio,
                    screen: Vec2::new(wide, 900.0),
                    ..Case::new(At::Middle, asked)
                };
                let (button, menu) = (case.button(), shots(case, "e", None)[99].menu);
                let room = button.left() - case.gap;
                if menu.width() <= room || menu.width() / ratio > room {
                    // wide enough beside it, or too narrow at any scale
                    continue;
                }
                count += 1;
                assert_eq!(wrong(case, "e", None), None, "{asked:?} at {ratio}, {wide} wide");
                assert!(
                    menu.top() >= button.bottom() || menu.bottom() <= button.top(),
                    "{asked:?} at {ratio}, {wide} wide: {menu:?} over {button:?}"
                );
            }
        }
    }
    assert!(count >= 6, "{count} cases");
}

/// Results that grow too wide for the side asked for, then narrow again, as
/// letters are typed: the menu crosses its button once, and stays there.
#[test]
fn a_search_whose_width_comes_and_goes_stays_on_its_side() {
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));
    // 536 points free at its right, 690 at its left
    let anchor = Rect::from_min_max(Pos2::new(700.0, 300.0), Pos2::new(734.0, 334.0));
    for (asked, other) in [(RectAlign::RIGHT, RectAlign::LEFT), (RectAlign::LEFT, RectAlign::RIGHT)] {
        let anchor = if asked == RectAlign::RIGHT {
            anchor
        } else {
            Rect::from_min_max(Pos2::new(1280.0 - 734.0, 300.0), Pos2::new(1280.0 - 700.0, 334.0))
        };
        let mut kept = Some(asked);
        let mut sides = Vec::new();
        for width in [530.0, 550.0, 530.0, 550.0, 200.0] {
            let places = searched_beside(asked, kept, anchor, width, 10.0, screen).expect("room on a side");
            // (egui may take any of the three: all are on the same side)
            kept = Some(places[2]);
            sides.push(places[0]);
        }
        assert_eq!(sides, [asked, other, other, other, other]);
        assert!(
            searched_beside(asked, kept, anchor, 700.0, 10.0, screen).is_none(),
            "no side is wide enough"
        );
    }
}

/// Without a search, a menu opens where egui places it: a menu asked for at
/// the right of a floating block in the top right corner goes below it.
#[test]
fn a_menu_without_a_search_keeps_the_place_egui_gives_it() {
    let case = Case {
        ratio: 1.5,
        screen: Vec2::new(800.0, 560.0),
        ..Case::new(At::TopMiddle, RectAlign::RIGHT)
    };
    let menu = shots(case, "", None)[99].menu;
    assert!(menu.top() >= case.button().bottom(), "{menu:?} {:?}", case.button());
}

/// The search field keeps the keyboard while the menu starts to scroll, and
/// while its results come and go: letters typed one at a time all arrive.
#[test]
fn a_menu_that_scrolls_keeps_the_keyboard_in_its_search() {
    let mut wrongs = Vec::new();
    for height in [900.0, 260.0] {
        let p = crate::theme::Theme::default().palette();
        let mut frames = Frames::new();
        frames.screen_size = Vec2::new(900.0, height);
        let ctx = frames.ctx.clone();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let button = Rect::from_min_size(Pos2::new(EDGE, EDGE), Vec2::splat(SIDE));
        let mut popup = Id::NULL;
        let text = |t: &str| vec![egui::Event::Text(t.to_owned())];
        let back = |pressed| egui::Event::Key {
            key: egui::Key::Backspace,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let press = |pressed| egui::Event::PointerButton {
            pos: button.center(),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut typed = Vec::new();
        let mut scrolled = false;
        for frame in 0..90 {
            let events = match frame {
                4 => vec![egui::Event::PointerMoved(button.center())],
                5 => vec![press(true)],
                6 => vec![press(false)],
                20 => text("e"),
                30 => text("n"),
                40 | 50 => vec![back(true), back(false)],
                60 => text("t"),
                _ => Vec::new(),
            };
            frames.run(events, |ui| {
                let resp = ui.interact(button, Id::unique("search keyboard button"), Sense::click());
                popup = Popup::default_response_id(&resp);
                let place = Some((RectAlign::BOTTOM_START, 10.0));
                dropdown_placed(&resp, &p, PopupCloseBehavior::CloseOnClickOutside, place, |ui| {
                    searchable(ui, &p, |ui| {
                        for i in 0..16 {
                            item(ui, &p, "copy", &format!("Entry {i}"));
                        }
                    });
                });
            });
            if frame == 19 {
                scrolled = ctx.data(|d| d.get_temp::<(u64, ScrollParts)>(scroll_parts_id())).is_some();
            }
            if matches!(frame, 25 | 35 | 45 | 55 | 65) {
                let state = ctx.data(|d| d.get_temp::<SearchState>(popup.with("aurora_menu_search")));
                typed.push(state.map_or_else(|| "(closed)".to_owned(), |s| s.query));
            }
        }
        assert_eq!(scrolled, height < 500.0, "{height}: only the menu of the short window scrolls");
        if typed != ["e", "en", "e", "", "t"] {
            wrongs.push(format!("height {height}: {typed:?}"));
        }
    }
    assert!(wrongs.is_empty(), "{}", wrongs.join("\n"));
}
