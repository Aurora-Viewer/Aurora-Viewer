// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llviewermenufile.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Compact import entry point. Typed pickers follow llviewermenufile.cpp;
//! the movable icon strip and shared upload queue are Aurora additions.

use super::*;

pub(crate) const WINDOW: &str = crate::imports::LAUNCHER_WINDOW;

/// The quick import bar is a floating block of the toolbars
/// (`ui::toolbar::floating`, without the grip it had: its glass moves it);
/// Esc still hides it while no import window is open.
pub(super) fn show(ctx: &egui::Context, imports: &mut Imports) {
    if imports.launcher_open
        && !widgets::interface_hidden(ctx)
        && !imports.open
        && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        imports.launcher_open = false;
    }
}

pub(super) fn keep_accessible(ctx: &egui::Context, imports: &Imports) {
    let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::unique(WINDOW));
    let shown = |id| ctx.memory(|memory| memory.area_rect(egui::Id::unique(id)));
    if imports.launcher_open
        && imports.open
        && let (Some(bar), Some(window)) = (shown(WINDOW), shown(super::WINDOW))
        // (the bar is at the bars' scale)
        && crate::ui::bar_scale::layer_rect_on_screen(ctx, layer, bar).intersects(window)
    {
        ctx.move_to_top(layer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bar rises over the import window it overlaps, and over nothing
    /// else when the window is elsewhere.
    #[test]
    fn the_bar_rises_only_over_the_import_window_it_overlaps() {
        let bar = egui::LayerId::new(egui::Order::Middle, egui::Id::unique(WINDOW));
        for (window_at, raised) in [(egui::pos2(600.0, 600.0), false), (egui::pos2(50.0, 50.0), true)] {
            let ctx = egui::Context::default();
            let imports = Imports {
                open: true,
                launcher_open: true,
                ..Imports::default()
            };
            let area = |ctx: &egui::Context, id: &str, pos: egui::Pos2| {
                egui::Area::new(egui::Id::unique(id)).fixed_pos(pos).show(ctx, |ui| {
                    ui.allocate_space(egui::vec2(120.0, 120.0));
                });
            };
            for keep in [false, false, true] {
                crate::ui::login::test_output(ctx.run_ui(Default::default(), |ui| {
                    let ctx = ui.ctx();
                    area(ctx, WINDOW, egui::pos2(0.0, 0.0));
                    area(ctx, super::super::WINDOW, window_at);
                    // another window over the bar, drawn last
                    area(ctx, "inventory_over_the_bar", egui::pos2(20.0, 20.0));
                    if keep {
                        keep_accessible(ctx, &imports);
                    }
                }));
            }
            let top = ctx.memory(|memory| memory.areas().top_layer_id(egui::Order::Middle));
            assert_eq!(top == Some(bar), raised, "import window at {window_at:?}");
        }
    }
}
