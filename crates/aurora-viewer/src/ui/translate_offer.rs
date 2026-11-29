//! The card that offers, once, to download a translation model: when chat
//! translation is used (incoming translation on, a field's translate
//! button) with no model file. "Download a model…" opens Preferences › Chat
//! › Translation on the choice of a model, its sizes shown before anything
//! starts (`ui/options/translate_download.rs`); "Not now" leaves that
//! button. Answered either way, it does not come again
//! (`translate.download_offered`). The same dialog as the media plugins'
//! (`media_pack.rs`). The Legacy Viewer translates with web services and
//! asks for their keys instead.

use super::icons::Icons;
use super::widgets::{self, flat_button_sized, primary_button_sized};
use crate::theme::Palette;
use crate::translate::{catalog, download};
use egui::{RichText, Sense, Vec2};

const ID: &str = "translate_model_offer";

/// Draws the card; `Some(true)` for "Download a model…", `Some(false)`
/// for Not now (Escape and a click beside the card count as Not now:
/// nothing is downloaded without the user's choice).
pub fn card(ctx: &egui::Context, p: &Palette, icons: &Icons) -> Option<bool> {
    let width = (ctx.content_rect().width() - 64.0).clamp(280.0, 480.0);
    let mut answer = None;
    aurora_render::blurred_backdrop(ctx, egui::Modal::default_area(egui::Id::unique(ID)).layer());
    let response = widgets::Modal::new(egui::Id::unique(ID)).transparent_backdrop().show(ctx, |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing = Vec2::new(10.0, 9.0);
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
            ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.field);
            if let Some(texture) = icons.get("download-filled") {
                egui::Image::new(texture).tint(p.violet_light).paint_at(ui, rect.shrink(10.0));
            }
            ui.add(
                egui::Label::new(
                    RichText::new(aurora_i18n::tr!("ui-chat-translate-offer-title"))
                        .size(19.0)
                        .strong()
                        .color(p.ink),
                )
                .wrap(),
            );
        });
        let model = catalog::recommended();
        let text = aurora_i18n::tr!(
            "ui-chat-translate-offer",
            name = model.name,
            size = download::megabytes(model.total_size())
        );
        ui.add(egui::Label::new(RichText::new(text).size(13.0).color(p.ink)).wrap());
        ui.add(
            egui::Label::new(
                RichText::new(aurora_i18n::tr!("ui-chat-translate-offer-later-hint"))
                    .size(12.0)
                    .color(p.muted),
            )
            .wrap(),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let size = Vec2::new((width - 10.0) / 2.0, 34.0);
            if flat_button_sized(ui, p, aurora_i18n::tr!("ui-chat-translate-offer-later"), size).clicked() {
                answer = Some(false);
            }
            if primary_button_sized(ui, p, aurora_i18n::tr!("ui-options-translate-model-download"), size).clicked() {
                answer = Some(true);
            }
        });
    });
    if answer.is_none() && response.should_close() {
        answer = Some(false);
    }
    answer
}
