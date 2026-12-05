//! The Avatar tab: three cards. The weight check bends our elbows and knees
//! (and Quick look's rigged objects with them), the Fit lab stands
//! mannequins in other bodies, and the shape transfer sends our shape to
//! the plug-in.

use super::*;

pub(super) fn show(live: &mut Live, ui: &mut egui::Ui, p: &Palette) {
    weights(live, ui, p);
    // the window's one violet button: Enable preview while it is off
    let primary = live.running();
    card(
        ui,
        p,
        Some((
            "hanger-2-filled",
            aurora_i18n::tr!("fit-lab-section"),
            aurora_i18n::tr!("fit-lab-note"),
        )),
        |ui| super::super::fit_lab::section(&mut live.fit, ui, p, primary),
    );
    shape(live, ui, p);
}

/// Check the weights: the elbows and knees bent, only for us.
fn weights(live: &mut Live, ui: &mut egui::Ui, p: &Palette) {
    card(
        ui,
        p,
        Some((
            "bone-filled",
            aurora_i18n::tr!("blender-live-bend-section"),
            aurora_i18n::tr!("livemesh-bend-only-you"),
        )),
        |ui| {
            let max = crate::scene::anim::PreviewBend::MAX;
            for (label, value) in [
                (aurora_i18n::tr!("blender-live-elbows"), &mut live.bend.elbows),
                (aurora_i18n::tr!("blender-live-knees"), &mut live.bend.knees),
            ] {
                widgets::form_row(ui, p, label, |ui| {
                    ui.spacing_mut().slider_width = (ui.available_width() - 64.0).clamp(80.0, 240.0);
                    ui.add(
                        egui::Slider::new(value, 0.0..=max)
                            .custom_parser(aurora_i18n::parse_number)
                            .fixed_decimals(0)
                            .suffix("°")
                            .trailing_fill(true),
                    );
                });
            }
            widgets::switch_labeled(ui, p, &mut live.bend.hold, aurora_i18n::tr!("blender-live-bend-hold"));
            if live.bend.active() {
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if widgets::flat_button(ui, p, aurora_i18n::tr!("common-reset")).clicked() {
                            live.bend = Default::default();
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let text = aurora_i18n::tr!(
                                "livemesh-bend-shown",
                                elbows = live.bend.elbows.round() as i64,
                                knees = live.bend.knees.round() as i64
                            );
                            ui.add(egui::Label::new(RichText::new(text).size(11.5).color(p.teal)).wrap());
                        });
                    });
                });
            }
            note(ui, p, aurora_i18n::tr!("blender-live-bend-note"));
        },
    );
}

/// Our shape in Blender or Maya: whether the worn shape may be sent, then
/// its two actions.
fn shape(live: &mut Live, ui: &mut egui::Ui, p: &Palette) {
    card(ui, p, Some(("man-filled", aurora_i18n::tr!("livemesh-shape-section"), "")), |ui| {
        let busy = live.shape.busy();
        for (action, icon, title, detail, label, tooltip, blocked) in [
            (
                shape::Action::Create,
                "man-filled",
                aurora_i18n::tr!("livemesh-shape-create-title"),
                aurora_i18n::tr!("livemesh-shape-create-text"),
                aurora_i18n::tr!("blender-shape-send"),
                aurora_i18n::tr!("livemesh-shape-tooltip"),
                live.shape.blocked.clone(),
            ),
            (
                shape::Action::Apply,
                "refresh",
                aurora_i18n::tr!("livemesh-shape-apply-title"),
                aurora_i18n::tr!("livemesh-shape-apply-text"),
                aurora_i18n::tr!("blender-shape-apply"),
                aurora_i18n::tr!("livemesh-shape-apply-tooltip"),
                live.shape.apply_blocked.clone(),
            ),
        ] {
            let enabled = blocked.is_none() && !busy;
            let tip = match &blocked {
                Some(reason) => reason.as_str(),
                None if busy => aurora_i18n::tr!("blender-shape-sending"),
                None => tooltip,
            };
            if action_row(
                ui,
                p,
                icon,
                title,
                detail,
                Some((icon, label, widgets::ActionKind::Flat, enabled)),
                Some(tip),
            ) {
                live.shape.requested = Some(action);
            }
        }
        if busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(aurora_i18n::tr!("blender-shape-sending"));
            });
        }
        if let Some(reason) = &live.shape.blocked {
            note(ui, p, reason);
        }
        if !live.shape.message.is_empty() {
            ui.colored_label(if live.shape.error { p.danger } else { p.success }, &live.shape.message);
        }
    });
}
