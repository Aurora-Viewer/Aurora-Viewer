//! The viewfinder's light panel: the photo's light (sky, water, day cycle,
//! sun, exposure) left of the dock, its only place (the drawer of every
//! setting leaves it out; `ui::snapshot::light_rows`).

use super::controls::segmented;
use super::{Frame, Out, Viewfinder, bold, widgets};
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
        egui::Area::new(Id::unique("vf_light"))
            .order(Order::Foreground)
            .fade_in(false)
            .pivot(Align2::RIGHT_CENTER)
            .fixed_pos(Pos2::new(screen.right() - 84.0, screen.center().y))
            .show(ctx, |ui| {
                widgets::overlay(ui, p, egui::Margin::same(12), |ui| {
                    ui.set_width(WIDTH);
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
                    // (an area hung by its middle only offers half the
                    // screen: the height is asked for, and scrolls past it)
                    let room = (screen.height() - 150.0).max(80.0);
                    crate::ui::scroll_area::ScrollArea::vertical()
                        .id_salt(("vf_light_scroll", studio.is_some()))
                        .max_height(room)
                        .min_scrolled_height(room)
                        .show(ui, |ui| match studio {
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
            });
    }
}
