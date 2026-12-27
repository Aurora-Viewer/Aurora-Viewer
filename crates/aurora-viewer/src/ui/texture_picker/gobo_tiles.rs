//! The Gobos tab of the texture picker, for a studio spot of the photo mode:
//! the pictures built into the viewer (`snapshot::gobos`), a tile for each,
//! under their maker's name as the creators' LUT packs.

use crate::snapshot::gobos::{Gobo, SETS};
use crate::theme::Palette;
use crate::ui::widgets;
use egui::{RichText, Sense, Stroke, StrokeKind, Vec2};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

const COLUMNS: usize = 3;
const GAP: f32 = 8.0;
/// The line of a tile's name.
const NAME: f32 = 20.0;

/// The tiles in the `height` there is; the one clicked, and whether it was
/// clicked twice (which confirms, as a row of the list).
pub(super) fn show(
    ui: &mut egui::Ui,
    p: &Palette,
    images: &HashMap<Uuid, egui::TextureHandle>,
    wanted: &mut HashSet<Uuid>,
    filter: &str,
    selected: Option<Gobo>,
    height: f32,
) -> Option<(Gobo, bool)> {
    let mut clicked = None;
    let muted = |text: &str| egui::Label::new(RichText::new(text).size(11.0).color(p.muted)).wrap();
    crate::ui::scroll_area::ScrollArea::vertical()
        .auto_shrink([false, false])
        .max_height(height)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(GAP);
            ui.add(muted(aurora_i18n::tr!("picker-gobos-hint")));
            let mut found = false;
            for set in SETS {
                let whole = set.creator.to_lowercase().contains(filter);
                let named = |gobo: &&Gobo| whole || gobo.name().to_lowercase().contains(filter);
                let gobos: Vec<Gobo> = set.gobos.iter().filter(named).copied().collect();
                if gobos.is_empty() {
                    continue;
                }
                found = true;
                let maker = aurora_i18n::tr!("photo-lut-pack", creator = set.creator);
                ui.label(RichText::new(maker).size(11.5).strong().color(p.muted));
                let width = ((ui.available_width() - GAP * (COLUMNS - 1) as f32) / COLUMNS as f32).floor();
                for row in gobos.chunks(COLUMNS) {
                    ui.horizontal(|ui| {
                        for &gobo in row {
                            let response = tile(ui, p, images, wanted, gobo, selected == Some(gobo), width.max(40.0));
                            if response.clicked() {
                                // (Enter and the other keys stay the photo
                                // mode's)
                                response.surrender_focus();
                                clicked = Some((gobo, response.double_clicked()));
                            }
                        }
                    });
                }
            }
            if !found {
                ui.add(muted(aurora_i18n::tr!("picker-gobos-none")));
            }
        });
    clicked
}

/// A gobo's picture and its name.
fn tile(
    ui: &mut egui::Ui,
    p: &Palette,
    images: &HashMap<Uuid, egui::TextureHandle>,
    wanted: &mut HashSet<Uuid>,
    gobo: Gobo,
    selected: bool,
    width: f32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, width + NAME), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, gobo.name()));
    if ui.is_rect_visible(rect) {
        let picture = egui::Rect::from_min_size(rect.min, Vec2::splat(width));
        let radius = ui.visuals().widgets.inactive.corner_radius;
        ui.painter().rect_filled(picture, radius, p.field);
        wanted.insert(gobo.asset());
        if let Some(image) = images.get(&gobo.asset()) {
            let whole = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
            ui.painter().image(image.id(), picture, whole, widgets::PICTURE_TINT);
        }
        let edge = match (selected, response.hovered()) {
            (true, _) => Stroke::new(2.0, p.violet),
            (false, true) => Stroke::new(1.0, p.ink),
            (false, false) => Stroke::new(1.0, p.raised),
        };
        ui.painter().rect_stroke(picture, radius, edge, StrokeKind::Inside);
        let at = egui::pos2(rect.left(), rect.bottom() - NAME * 0.5);
        let ink = if selected { p.ink } else { p.muted };
        widgets::paint_elided(ui, gobo.name(), at, width, egui::FontId::proportional(11.5), ink);
    }
    response.on_hover_text(gobo.name())
}
