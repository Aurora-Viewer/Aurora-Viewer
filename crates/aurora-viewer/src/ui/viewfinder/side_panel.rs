//! The surface the viewfinder's panels share (Light, All settings, Isolate,
//! Camera presets): one place left of the dock, one width, a title with its
//! cross, and a page that scrolls. The filters take the same width and
//! starting place, then stay where they are moved (`looks.rs`).

use super::{bold, widgets};
use crate::theme::Palette;
use egui::{Align2, Id, Order, Pos2, Rect};

pub(in crate::ui) const WIDTH: f32 = 360.0;
/// The width of the whole panel, with its margins and its edge.
pub(super) const OUTER: f32 = WIDTH + 26.0;
/// Where the panels start, under the screen's top: below the top bar and
/// the message.
pub(in crate::ui) const TOP: f32 = 128.0;
/// Kept clear under a page: the panel's margin, and the screen's.
const BOTTOM: f32 = 24.0;

/// A panel's surface, hung by its top: what opens in it makes it longer, and
/// what is above must stay under the pointer. `right`: the dock's left.
pub(in crate::ui) fn shell(ctx: &egui::Context, p: &Palette, id: &str, screen: Rect, right: f32, body: &mut dyn FnMut(&mut egui::Ui)) {
    egui::Area::new(Id::unique(id))
        .order(Order::Foreground)
        .fade_in(false)
        .pivot(Align2::RIGHT_TOP)
        .fixed_pos(Pos2::new(right, screen.top() + TOP))
        .show(ctx, |ui| {
            widgets::overlay(ui, p, egui::Margin::same(12), |ui| {
                ui.set_width(WIDTH);
                body(ui);
            });
        });
}

/// A panel's title and its cross; true when it is closed.
pub(in crate::ui) fn title(ui: &mut egui::Ui, p: &Palette, text: &str) -> bool {
    let mut closed = false;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(text).font(bold(ui.ctx(), 14.0)).color(p.ink));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            closed = widgets::icon_button(ui, p, "x", aurora_i18n::tr!("common-close"), true);
        });
    });
    closed
}

/// The page shown, which scrolls in what is left down to the screen's
/// bottom, `under` points kept for what follows it.
pub(in crate::ui) fn page(ui: &mut egui::Ui, screen: Rect, salt: &str, under: f32, body: &mut dyn FnMut(&mut egui::Ui)) {
    let under = if under > 0.0 { under + ui.spacing().item_spacing.y } else { 0.0 };
    let room = (screen.bottom() - BOTTOM - under - ui.cursor().top()).max(80.0);
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt(("vf_panel_scroll", salt))
        .max_height(room)
        .min_scrolled_height(room)
        .show(ui, |ui| body(ui));
}

#[cfg(test)]
mod tests {
    use super::super::dock_left;
    use super::*;

    const PANELS: [&str; 4] = ["vf_light", "vf_drawer", "vf_isolate", "vf_presets"];

    /// The panel `id` with a page `height` points high, and `under` points
    /// after it.
    fn drawn(id: &str, screen: Rect, height: f32, under: f32) -> Rect {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                shell(ui.ctx(), &p, id, screen, dock_left(screen, 1), &mut |ui| {
                    title(ui, &p, "Panel");
                    page(ui, screen, "test", under, &mut |ui| {
                        ui.allocate_space(egui::vec2(ui.available_width(), height));
                    });
                    if under > 0.0 {
                        ui.allocate_space(egui::vec2(WIDTH, under));
                    }
                });
            }));
        }
        ctx.memory(|m| m.area_rect(Id::unique(id))).expect("drawn")
    }

    fn screens() -> [Rect; 2] {
        [egui::vec2(1280.0, 640.0), egui::vec2(1600.0, 900.0)].map(|size| Rect::from_min_size(Pos2::ZERO, size))
    }

    /// A row opened or closed changes the page's height: what is above it
    /// stays under the pointer, and the panel stays on the screen, at the
    /// place and width of the others.
    #[test]
    fn the_panel_grows_from_its_top_and_stays_on_the_screen() {
        for screen in screens() {
            let first = drawn(PANELS[0], screen, 80.0, 0.0);
            assert_eq!(first.right(), dock_left(screen, 1));
            assert_eq!(first.width(), OUTER);
            for id in PANELS {
                let short = drawn(id, screen, 80.0, 0.0);
                assert_eq!(short, first, "{id}");
                for height in [300.0, 2000.0] {
                    let tall = drawn(id, screen, height, 0.0);
                    assert_eq!((tall.top(), tall.x_range()), (short.top(), short.x_range()), "{id}, {height}");
                    assert!(
                        tall.bottom() > short.bottom() && tall.bottom() <= screen.bottom() - 8.0,
                        "{id}, {height}: {tall:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn what_is_under_the_page_stays_on_the_screen() {
        for screen in screens() {
            let panel = drawn("vf_drawer", screen, 2000.0, 120.0);
            assert!(panel.bottom() <= screen.bottom() - 8.0, "{panel:?}");
        }
    }
}
