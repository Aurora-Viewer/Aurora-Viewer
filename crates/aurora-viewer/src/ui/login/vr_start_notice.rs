//! The login screen's card after the last session ended while the VR
//! runtime opened the graphics card (`app/vr_start.rs`, #6217): this start
//! opened without VR, "Set up VR at startup" is off, and the card says so,
//! with a way to turn it back on. Same caution card as `photo_quality_notice.rs`.
use crate::theme::Palette;
use crate::ui::{
    icons::Icons,
    widgets::{self, ActionKind},
};
use egui::{RichText, Sense, Vec2};

/// Draws the card; `Some(true)` to set VR up at startup again,
/// `Some(false)` when it was only read.
pub fn card(ui: &mut egui::Ui, p: &Palette, icons: &Icons, width: f32) -> Option<bool> {
    let mut answer = None;
    super::card_caution(ui, p, 16, |ui| {
        ui.set_width(width - 32.0);
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
            if let Some(icon) = icons.get("alert-triangle-filled") {
                egui::Image::new(icon).tint(p.amber).paint_at(ui, r);
            }
            ui.add(
                egui::Label::new(
                    RichText::new(aurora_i18n::tr!("login-vr-start-off-title"))
                        .size(15.0)
                        .strong()
                        .color(p.ink),
                )
                .wrap(),
            );
        });
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new(aurora_i18n::tr!("login-vr-start-off")).size(12.5).color(p.ink)).wrap());
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            let size = Vec2::new(0.0, 30.0);
            if widgets::action_button(ui, p, "check", aurora_i18n::tr!("login-vr-start-off-ok"), ActionKind::Caution, size).clicked() {
                answer = Some(false);
            }
            let back_on = aurora_i18n::tr!("login-vr-start-off-back-on");
            if widgets::action_button(ui, p, "device-vision-pro-filled", back_on, ActionKind::Flat, size).clicked() {
                answer = Some(true);
            }
        });
    });
    answer
}
