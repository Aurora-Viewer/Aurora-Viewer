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
/// The room around a tile's name, over its line of text.
const NAME_ROOM: f32 = 5.0;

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
    // (the text follows the size chosen in Preferences)
    let font = egui::FontId::proportional(11.5);
    let line = ui.fonts_mut(|f| f.row_height(&font)) + NAME_ROOM;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, width + line), Sense::click());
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
            (false, false) => widgets::border_stroke(p, Stroke::new(1.0, p.raised)),
        };
        ui.painter().rect_stroke(picture, radius, edge, StrokeKind::Inside);
        let at = egui::pos2(rect.left(), rect.bottom() - line * 0.5);
        let ink = if selected { p.ink } else { p.muted };
        widgets::paint_elided(ui, gobo.name(), at, width, font, ink);
    }
    response.on_hover_text(gobo.name())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The name stays in its tile, under the picture, at every size of the
    /// text in Preferences: larger, it ran over the next tiles.
    #[test]
    fn a_name_stays_in_its_tile_at_every_text_size() {
        const WIDTH: f32 = 120.0;
        for scale in [0.5, 1.0, 2.0, 4.0] {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            crate::ui::fonts::apply(&ctx, crate::ui::fonts::INTER);
            crate::ui::fonts::set_scale(&ctx, scale);
            let p = theme.palette();
            let mut rect = egui::Rect::NOTHING;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let (images, mut wanted) = (HashMap::new(), HashSet::new());
                rect = tile(ui, &p, &images, &mut wanted, Gobo::Star, false, WIDTH).rect;
            });
            out.textures_delta.clear();
            let names = out.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.visual_bounding_rect()),
                _ => None,
            });
            let names: Vec<egui::Rect> = names.collect();
            assert_eq!(names.len(), 1, "at {scale}");
            let picture = rect.top() + WIDTH;
            assert!(
                names[0].top() >= picture - 0.5 && names[0].bottom() <= rect.bottom() + 0.5,
                "at {scale}: {:?} under {picture} in {rect:?}",
                names[0]
            );
        }
    }
}
