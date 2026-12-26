//! The viewfinder's light panel: the photo's light (sky, water, day cycle,
//! sun, exposure) left of the dock, its only place (the drawer of every
//! setting leaves it out; `ui::snapshot::light_rows`).

use super::controls::segmented;
use super::{Frame, Out, Viewfinder, bold, dock_left, widgets};
use crate::theme::Palette;
use crate::ui::snapshot::{SnapshotUi, View};
use egui::{Align2, Id, Order, Pos2, Rect};

const WIDTH: f32 = 360.0;

impl Viewfinder {
    /// The panel, left of the dock, in two pages: the photo's light, and the
    /// studio lights. (One under the other, the studio lights were under the
    /// fold of most screens, where no one would look for them.)
    #[allow(clippy::too_many_arguments)]
    pub(super) fn light_panel(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        screen: Rect,
        panel: &mut SnapshotUi,
        view: &View,
        f: &Frame,
        out: &mut Vec<Out>,
    ) {
        shell(ctx, p, screen, dock_left(screen, self.columns), &mut |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(aurora_i18n::tr!("photo-section-light"))
                        .font(bold(ctx, 14.0))
                        .color(p.ink),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::icon_button(ui, p, "x", aurora_i18n::tr!("common-close"), true) {
                        self.light = false;
                    }
                });
            });
            // (no studio lights in the Avatar Studio: one page)
            let studio = f.placed.as_ref().filter(|_| self.studio);
            if f.placed.is_some() {
                let pages = [
                    (aurora_i18n::tr!("photo-light-sky"), !self.studio, ""),
                    (
                        aurora_i18n::tr!("photo-placed-title"),
                        self.studio,
                        aurora_i18n::tr!("photo-placed-none"),
                    ),
                ];
                if let Some(page) = segmented(ui, p, &pages, Some(ui.available_width())) {
                    self.studio = page == 1;
                }
                ui.add_space(4.0);
            }
            let mut actions = Vec::new();
            let salt = if studio.is_some() { "studio" } else { "sky" };
            page(ui, screen, salt, &mut |ui| match studio {
                Some(placed) => {
                    let mut textures = super::placed_lights::Textures {
                        shown: f.placed_texture.as_ref(),
                        images: f.images,
                        pick: &mut panel.placed_texture,
                    };
                    super::placed_lights::section(ui, p, &mut panel.placed, placed, &mut textures);
                }
                None => panel.light_only(ui, p, view, &mut actions),
            });
            out.extend(actions.into_iter().map(Out::Panel));
        });
    }
}

/// Where the panel starts: under the histogram, as the drawer.
const TOP: f32 = 128.0;

/// The panel's surface, hung by its top: opening a light's row makes it
/// longer, and the row must stay under the pointer. `right`: the dock's left.
fn shell(ctx: &egui::Context, p: &Palette, screen: Rect, right: f32, body: &mut dyn FnMut(&mut egui::Ui)) {
    egui::Area::new(Id::unique("vf_light"))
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

/// The page shown, which scrolls in what is left down to the screen's bottom.
fn page(ui: &mut egui::Ui, screen: Rect, salt: &str, body: &mut dyn FnMut(&mut egui::Ui)) {
    let room = (screen.bottom() - 24.0 - ui.cursor().top()).max(80.0);
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt(("vf_light_scroll", salt))
        .max_height(room)
        .min_scrolled_height(room)
        .show(ui, |ui| body(ui));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The panel's top, and its bottom, with a page `height` points high.
    fn drawn(screen: Rect, height: f32) -> (f32, f32) {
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
                shell(ui.ctx(), &p, screen, dock_left(screen, 1), &mut |ui| {
                    ui.label("Light");
                    page(ui, screen, "test", &mut |ui| {
                        ui.allocate_space(egui::vec2(WIDTH, height));
                    });
                });
            }));
        }
        let rect = ctx.memory(|m| m.area_rect(Id::unique("vf_light"))).expect("drawn");
        (rect.top(), rect.bottom())
    }

    /// A row opened or closed changes the page's height: what is above it
    /// stays under the pointer, and the panel stays on the screen.
    #[test]
    fn the_panel_grows_from_its_top_and_stays_on_the_screen() {
        for screen in [egui::vec2(1280.0, 640.0), egui::vec2(1600.0, 900.0)] {
            let screen = Rect::from_min_size(Pos2::ZERO, screen);
            let (top, short) = drawn(screen, 80.0);
            for height in [300.0, 2000.0] {
                let (at, bottom) = drawn(screen, height);
                assert_eq!(at, top, "{height}");
                assert!(bottom > short && bottom <= screen.bottom() - 8.0, "{height}: {bottom}");
            }
        }
    }
}
