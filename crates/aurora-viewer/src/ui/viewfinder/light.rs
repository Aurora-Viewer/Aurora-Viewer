//! The viewfinder's light panel: the photo's light (sky, water, day cycle,
//! sun, exposure) left of the dock, its only place (the drawer of every
//! setting leaves it out; `ui::snapshot::light_rows`).

use super::controls::segmented;
use super::{Frame, Out, Viewfinder, dock_left, side_panel};
use crate::theme::Palette;
use crate::ui::snapshot::{SnapshotUi, View};
use egui::Rect;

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
        side_panel::shell(ctx, p, "vf_light", screen, dock_left(screen, self.columns), &mut |ui| {
            if side_panel::title(ui, p, aurora_i18n::tr!("photo-section-light")) {
                self.light = false;
            }
            // (one page where there are none: out of the world)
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
            side_panel::page(ui, screen, salt, 0.0, &mut |ui| match studio {
                Some(placed) => {
                    let mut textures = super::placed_lights::Textures {
                        shown: f.placed_texture.as_ref(),
                        images: f.images,
                        pick: &mut panel.placed_texture,
                    };
                    let asked = super::placed_lights::section(ui, p, &mut panel.placed, placed, &mut textures);
                    // (the Director's track is never edited here)
                    if asked.settings {
                        out.push(Out::LightSettings);
                    }
                }
                None => panel.light_only(ui, p, view, &mut actions),
            });
            out.extend(actions.into_iter().map(Out::Panel));
        });
    }
}
