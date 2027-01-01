// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] llui/llmenugl.cpp, llui/llmenugl.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Torn-off menus: the sub-menus of the wolf menu taken out into windows of
//! their own, which stay open while their entries are used. Port of
//! LLTearOffMenu and LLMenuItemTearOffGL::onCommit (Firestorm,
//! indra/llui/llmenugl.cpp, originally LGPL 2.1): the window takes the
//! menu's label as its title, opens where the menu was and as wide, has no
//! minimize button, and closes with its cross (the reference's tear-off row
//! is the menu's heading here, `menu::tear_heading`, left out of the window,
//! whose title says the same). One window per sub-menu; a sub-menu of a
//! torn-off window can be torn off in turn. They last for the session, as in
//! Firestorm (nothing restores them at the next login); `ui_layout.ron`
//! remembers where each was.
//!
//! A window draws the whole menu again from the main menu's catalogue
//! (`toolbar::commands::show`, with the user's own arrangement) through
//! `menu::scoped`, which keeps only the rows of its sub-menu: every entry
//! keeps its rules (greyed, checked), and a click asks for its command as a
//! click in the wolf menu does (`bars::dispatch_menu` runs it).

use crate::theme::Palette;
use crate::ui::toolbar::{ToolbarSettings, ToolbarUi, commands};
use crate::ui::{menu, widgets};
use egui::{Pos2, Rect, Vec2};

/// Where a window's body starts from its top-left corner, at `scale`: its
/// left margin and its title bar, and the room under that, not scaled.
fn body_offset(scale: f32) -> Vec2 {
    Vec2::new(10.0, 33.0) * scale + Vec2::new(0.0, 7.0)
}

/// The torn-off windows of the session.
#[derive(Default)]
pub(crate) struct TornMenus {
    windows: Vec<Torn>,
}

/// One torn-off sub-menu: its path of labels, its window id, its width
/// (the menu it came from, widened until its widest entry fits) at the
/// windows' scale, shown at the bars' (`bar_scale`).
struct Torn {
    path: Vec<String>,
    id: String,
    width: f32,
}

impl TornMenus {
    /// Tear off the sub-menu `path`, whose entries started at `row` (their
    /// top and width on the screen, at the bars' `scale`); a sub-menu
    /// already torn off closes instead. Returns the new window's id.
    fn toggle(&mut self, path: Vec<String>, row: Rect, scale: f32) -> Option<String> {
        if let Some(i) = self.windows.iter().position(|w| w.path == path) {
            self.windows.remove(i);
            return None;
        }
        let id = menu::torn_window_id(&path);
        self.windows.push(Torn {
            path,
            id: id.clone(),
            width: row.width() / scale,
        });
        Some(id)
    }

    /// Whether a sub-menu is torn off: its window needs the catalogue.
    pub(crate) fn any(&self) -> bool {
        !self.windows.is_empty()
    }

    fn paths(&self) -> Vec<Vec<String>> {
        self.windows.iter().map(|w| w.path.clone()).collect()
    }

    /// The windows of the session, when it ends, and a heading clicked
    /// but not taken yet, which would open one in the next session.
    pub(crate) fn clear(&mut self, ctx: &egui::Context) {
        self.windows.clear();
        menu::take_tear_request(ctx);
        menu::set_torn(ctx, Vec::new());
    }
}

/// Where the window of a menu whose entries started at `row` opens: its
/// first entry where the menu's was.
fn window_pos(row: Rect, scale: f32) -> Pos2 {
    row.min - body_offset(scale)
}

/// How much wider a window gets when its entries, `drawn` wide, do not fit
/// in its body's `room` (its margins, a longer label than the menu it came
/// from had, a demo's guess); `None` when they fit. The rows fill the room
/// they are given, so the window only ever widens to its widest entry. What
/// is missing, never the entries' own width: a floater's width counts its
/// margins, and a window as wide as its entries never had the room for them.
fn widen(room: f32, drawn: f32) -> Option<f32> {
    (drawn > room + 0.5).then(|| (drawn - room).ceil())
}

/// Draw the window of `w`, its entries by `entries` (whether its sub-menu
/// was found); whether it stays open.
fn window(ctx: &egui::Context, p: &Palette, w: &mut Torn, scale: f32, entries: &mut dyn FnMut(&mut egui::Ui, &[String]) -> bool) -> bool {
    let mut open = true;
    let mut found = true;
    let mut missing = None;
    let title = w.path.last().cloned().unwrap_or_default();
    // the widest a floater is drawn: its body never gets more than that,
    // less its margins
    let widest = crate::ui::layout::work_area(ctx).width();
    widgets::Floater::new(&w.id, title, Pos2::new(200.0, 120.0), Vec2::new(w.width * scale, 120.0))
        .auto_height()
        .no_minimize()
        .scale(scale)
        // its sub-menus open beside it, in the viewer's window
        .stays_inside()
        .show(ctx, p, &mut open, |ui| {
            let room = ui.available_width();
            let most = room + (widest - w.width * scale).max(0.0);
            let drawn = menu::at_most(ui, most, |ui| entries(ui, &w.path));
            found = drawn.inner;
            missing = widen(room, drawn.response.rect.width());
        });
    if let Some(missing) = missing {
        w.width = (w.width + missing / scale).min(widest / scale);
    }
    open && found
}

/// Take the heading clicked this frame, then draw the torn-off
/// windows; their entries ask for their command (`commands::request`).
pub(crate) fn show(ctx: &egui::Context, p: &Palette, menus: &mut TornMenus, toolbar: &mut ToolbarUi, settings: &ToolbarSettings) {
    // the bars' scale, as the menu it came from
    let scale = crate::ui::bar_scale::ratio(ctx);
    if let Some(request) = menu::take_tear_request(ctx)
        && let Some(id) = menus.toggle(request.path, request.rect, scale)
    {
        // where the menu was, whatever place it had the last time
        widgets::move_floater(ctx, &id, window_pos(request.rect, scale));
    }
    menus.windows.retain_mut(|w| {
        window(ctx, p, w, scale, &mut |ui, path| {
            menu::scoped(ui, p, path, |ui| commands::show(ui, p, toolbar, settings, ""))
        })
    });
    menu::set_torn(ctx, menus.paths());
}

/// `AURORA_DEMO_MENU_TEAROFF=<menus>`: the sub-menus named, by their labels
/// in the interface's language joined with `/` (`World/Sun position`) and
/// separated by `;`, torn off at frame 400, side by side; capture frame
/// 620.
pub(crate) fn demo(ctx: &egui::Context, menus: &mut TornMenus, frame: u64) {
    static PATHS: std::sync::OnceLock<Vec<Vec<String>>> = std::sync::OnceLock::new();
    if frame != 400 {
        return;
    }
    let paths = PATHS.get_or_init(|| {
        std::env::var("AURORA_DEMO_MENU_TEAROFF")
            .map(|v| demo_paths(&v))
            .unwrap_or_default()
    });
    let scale = crate::ui::bar_scale::ratio(ctx);
    let mut x = 300.0;
    for path in paths {
        let row = Rect::from_min_size(Pos2::new(x, 160.0), Vec2::new(220.0, 10.0) * scale);
        if let Some(id) = menus.toggle(path.clone(), row, scale) {
            widgets::move_floater(ctx, &id, window_pos(row, scale));
        }
        x += 320.0 * scale;
    }
}

/// The paths of `AURORA_DEMO_MENU_TEAROFF`.
fn demo_paths(value: &str) -> Vec<Vec<String>> {
    value
        .split(';')
        .map(|path| {
            path.split('/')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|path| !path.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(labels: &[&str]) -> Vec<String> {
        labels.iter().map(|s| (*s).to_owned()).collect()
    }

    fn row() -> Rect {
        Rect::from_min_size(Pos2::new(100.0, 200.0), Vec2::new(200.0, 10.0))
    }

    #[test]
    fn a_sub_menu_is_torn_off_once_and_its_row_closes_it() {
        let mut menus = TornMenus::default();
        let id = menus.toggle(path(&["World"]), row(), 1.0).expect("torn off");
        assert_eq!(id, menu::torn_window_id(&path(&["World"])));
        assert_eq!(menus.paths(), vec![path(&["World"])]);
        // a sub-menu of it is a window of its own
        assert!(menus.toggle(path(&["World", "Sun position"]), row(), 1.0).is_some());
        assert_eq!(menus.paths().len(), 2);
        // the tear-off row of the window closes it, the other stays
        assert!(menus.toggle(path(&["World"]), row(), 1.0).is_none());
        assert_eq!(menus.paths(), vec![path(&["World", "Sun position"])]);
    }

    /// The end of the session closes the windows and forgets a tear-off row
    /// clicked in its last frame: the next session opens nothing.
    #[test]
    fn the_end_of_the_session_leaves_nothing_torn_off() {
        let ctx = egui::Context::default();
        let mut menus = TornMenus::default();
        menus.toggle(path(&["World"]), row(), 1.0);
        let request = menu::TearRequest {
            path: path(&["Help"]),
            rect: row(),
        };
        menu::ask_tear_off(&ctx, request);
        menus.clear(&ctx);
        assert!(menus.paths().is_empty());
        assert!(menu::take_tear_request(&ctx).is_none(), "the next session would open Help");
    }

    /// A menu taller than the room scrolls in a window that stays in the
    /// room, its margins at the bars' scale included.
    #[test]
    fn a_tall_window_stays_in_the_room_at_any_scale() {
        let p = crate::theme::Theme::default().palette();
        let work = Rect::from_min_max(Pos2::new(0.0, 50.0), Pos2::new(1280.0, 840.0));
        for scale in [1.0, 1.5, 2.0] {
            let ctx = egui::Context::default();
            let mut menus = TornMenus::default();
            let id = menus.toggle(path(&["World"]), row(), scale).expect("torn off");
            for _ in 0..8 {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 900.0))),
                    ..Default::default()
                };
                let _output = crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                    crate::ui::layout::set_work_area(ui.ctx(), work);
                    window(ui.ctx(), &p, &mut menus.windows[0], scale, &mut |ui, _| {
                        ui.allocate_exact_size(Vec2::new(ui.available_width(), 3000.0), egui::Sense::hover());
                        true
                    });
                }));
            }
            let shown = ctx.memory(|m| m.area_rect(egui::Id::unique(&id))).expect("the window");
            assert!(
                shown.height() <= work.height() + 1.0,
                "{} tall in a room of {} at {scale}",
                shown.height(),
                work.height()
            );
        }
    }

    #[test]
    fn a_torn_off_window_opens_where_its_menu_was_and_as_wide() {
        let mut menus = TornMenus::default();
        menus.toggle(path(&["Me"]), row(), 1.0);
        assert_eq!(menus.windows[0].width, 200.0);
        assert_eq!(window_pos(row(), 1.0), Pos2::new(90.0, 160.0));
        // kept at the windows' scale: the bars' is applied as it is drawn
        menus.toggle(path(&["World"]), row(), 2.0);
        assert_eq!(menus.windows[1].width, 100.0);
    }

    #[test]
    fn a_window_widens_to_its_widest_entry_only() {
        assert_eq!(widen(200.0, 200.0), None);
        assert_eq!(widen(200.0, 200.3), None);
        assert_eq!(widen(200.0, 263.4), Some(64.0));
    }

    /// The window settles with the room its widest entry needs, whatever
    /// its margins take: its rows then share one right edge.
    #[test]
    fn a_window_settles_with_room_for_its_widest_entry() {
        let p = crate::theme::Theme::default().palette();
        for scale in [1.0, 1.5] {
            let ctx = egui::Context::default();
            let mut menus = TornMenus::default();
            menus.toggle(path(&["World"]), row(), scale);
            let input = || egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 900.0))),
                ..Default::default()
            };
            let entry = 246.0 * scale;
            let (mut room, mut width) = (0.0, 0.0);
            for _ in 0..8 {
                width = menus.windows[0].width;
                let _output = crate::ui::login::test_output(ctx.run_ui(input(), |ui| {
                    assert!(window(ui.ctx(), &p, &mut menus.windows[0], scale, &mut |ui, _| {
                        room = ui.available_width();
                        ui.allocate_exact_size(Vec2::new(entry.max(room), 22.0), egui::Sense::hover());
                        true
                    }));
                }));
            }
            assert!(room + 0.5 >= entry, "{room} for an entry of {entry} at {scale}");
            assert!(room < entry + 4.0, "{room} is too wide for {entry} at {scale}");
            assert_eq!(menus.windows[0].width, width, "still widening at {scale}");
        }
    }

    /// An entry longer than the viewer's window: its label is cut to what the
    /// window's body can have, and the width stops there, whatever the
    /// margins take at the bars' scale.
    #[test]
    fn a_window_settles_with_an_entry_longer_than_the_room() {
        let p = crate::theme::Theme::default().palette();
        let long = "A label that never ends ".repeat(20);
        let work = Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 700.0));
        for scale in [1.0, 1.5, 2.0] {
            let ctx = egui::Context::default();
            let mut menus = TornMenus::default();
            menus.toggle(path(&["World"]), row(), scale);
            let (mut room, mut drawn) = (0.0, 0.0);
            let mut widths = Vec::new();
            for _ in 0..10 {
                let input = egui::RawInput {
                    screen_rect: Some(work),
                    ..Default::default()
                };
                let _output = crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                    crate::ui::layout::set_work_area(ui.ctx(), work);
                    assert!(window(ui.ctx(), &p, &mut menus.windows[0], scale, &mut |ui, path| {
                        room = ui.available_width();
                        let rows = ui.scope(|ui| {
                            menu::scoped(ui, &p, path, |ui| {
                                menu::submenu(ui, &p, "world", "World", true, |ui| {
                                    menu::item(ui, &p, "map", &long);
                                });
                            })
                        });
                        drawn = rows.response.rect.width();
                        rows.inner
                    }));
                }));
                widths.push(menus.windows[0].width);
            }
            assert_eq!(widths[5], widths[9], "still widening at {scale}: {widths:?}");
            assert!(
                widths[9] * scale <= work.width() + 0.5,
                "wider than the room at {scale}: {widths:?}"
            );
            assert!(drawn <= room + 0.5, "a row of {drawn} past a body of {room} at {scale}");
        }
    }

    #[test]
    fn demo_paths_are_labels_joined_with_slashes() {
        assert_eq!(
            demo_paths("World; Me/Avatar health ;;"),
            vec![path(&["World"]), path(&["Me", "Avatar health"])]
        );
        assert!(demo_paths("").is_empty());
    }
}
