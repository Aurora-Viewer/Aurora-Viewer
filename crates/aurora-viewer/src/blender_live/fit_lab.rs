//! The Avatar tab's Fit lab: which mannequins stand in front of us and what
//! they play (`world::mannequins` makes and dresses them). Session state
//! only, like the rest of LiveMesh: nothing is saved.

use crate::theme::Palette;
use crate::ui::widgets::{self, ActionKind, ChoiceList as _};
use crate::world::fit_poses::Pose;
use crate::world::mannequins::{Body, Motion};
use egui::Vec2;

/// The clipping map's reach: the body up to 3 cm in front of the garment's
/// surface is through it; farther, it is another part of the body in front
/// of it (an arm before the chest).
pub const CLIP_REACH: f32 = 0.03;
/// The band either side of the garment's surface where body and garment
/// meet (3 mm): amber rather than red.
pub const CLIP_TOUCH: f32 = 0.003;

#[derive(Debug, Clone, PartialEq)]
pub struct FitLab {
    /// Whether the mannequins stand in the world.
    pub shown: bool,
    /// The bodies chosen, in `Body::ALL`'s order.
    pub bodies: [bool; Body::ALL.len()],
    pub motion: Motion,
    /// The clipping map, on our avatar and the mannequins.
    pub clip: bool,
    /// Bring the row in front of us again (taken by the app).
    pub place: bool,
    /// The Fit lab's own clips are in the scene's animations.
    pub poses_registered: bool,
}

impl Default for FitLab {
    fn default() -> Self {
        Self {
            shown: false,
            bodies: Body::ALL.map(|body| matches!(body, Body::Slim | Body::Curvy | Body::Full)),
            motion: Motion::Stand,
            clip: false,
            place: false,
            poses_registered: false,
        }
    }
}

impl FitLab {
    /// The row to stand: empty while the Fit lab is off.
    pub fn wanted(&self) -> Vec<Body> {
        if !self.shown {
            return Vec::new();
        }
        Body::ALL
            .into_iter()
            .zip(self.bodies)
            .filter_map(|(body, on)| on.then_some(body))
            .collect()
    }
}

/// The inside of the Avatar tab's Fit lab card: the bodies as chips, the
/// motion, the clipping map, then Show or the row standing with Bring here
/// and Remove. `primary`: Show is the window's violet button (the preview
/// runs, so no other one is).
pub(super) fn section(fit: &mut FitLab, ui: &mut egui::Ui, p: &Palette, primary: bool) {
    super::ui::note(ui, p, aurora_i18n::tr!("fit-lab-bodies"));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        for (body, on) in Body::ALL.into_iter().zip(fit.bodies.iter_mut()) {
            if crate::ui::board::pill(ui, p, body.label(), *on) {
                *on = !*on;
            }
        }
    });
    super::ui::note(ui, p, aurora_i18n::tr!("fit-lab-motion"));
    let mut index = Motion::ALL
        .iter()
        .position(|motion| std::mem::discriminant(motion) == std::mem::discriminant(&fit.motion))
        .unwrap_or(0);
    let labels = Motion::ALL.map(|motion| (motion.short_label(), true));
    // one switch where it fits; chips that wrap in a narrow window or a
    // longer language
    let picked = if widgets::segmented_size(ui, &labels).x <= ui.available_width() {
        widgets::segmented(ui, p, &mut index, &labels)
    } else {
        let mut picked = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            for (i, (label, _)) in labels.iter().enumerate() {
                if crate::ui::board::pill(ui, p, label, i == index) {
                    index = i;
                    picked = true;
                }
            }
        });
        picked
    };
    if picked {
        let chosen = Motion::ALL[index.min(Motion::ALL.len() - 1)];
        if std::mem::discriminant(&chosen) != std::mem::discriminant(&fit.motion) {
            fit.motion = chosen;
        }
    }
    if let Motion::Range(pose) = &mut fit.motion {
        widgets::form_row(ui, p, aurora_i18n::tr!("fit-lab-pose"), |ui| {
            let all = aurora_i18n::tr!("fit-lab-pose-all");
            egui::ComboBox::from_id_salt("fit_lab_pose")
                .selected_text((*pose).map_or(all, Pose::label))
                .width(ui.available_width().min(220.0))
                .show_choices(ui, |ui| {
                    widgets::choice_value(ui, pose, None, all);
                    for each in Pose::ALL {
                        widgets::choice_value(ui, pose, Some(each), each.label());
                    }
                });
        });
    }
    widgets::switch_labeled(ui, p, &mut fit.clip, aurora_i18n::tr!("fit-lab-clip"));
    if fit.clip {
        // the map's two colours, each with its meaning
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            for (color, label) in [
                (p.danger, aurora_i18n::tr!("fit-lab-clip-out")),
                (p.amber, aurora_i18n::tr!("fit-lab-clip-meet")),
            ] {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    let (swatch, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                    ui.painter().rect_filled(swatch, ui.visuals().widgets.inactive.corner_radius, color);
                    ui.label(egui::RichText::new(label).size(11.0).color(p.muted));
                });
            }
        })
        .response
        .on_hover_text(aurora_i18n::tr!("fit-lab-clip-note"));
    }
    let any = fit.bodies.iter().any(|on| *on);
    let height = ui.spacing().interact_size.y.max(26.0);
    let button = |ui: &mut egui::Ui, icon: &str, label: &str, kind: ActionKind, enabled: bool| {
        // never wider than the room it has (`super::ui::action`)
        let size = Vec2::new(widgets::action_button_fit(ui, icon, label).min(ui.available_width()), height);
        widgets::action_button_if(ui, p, icon, label, kind, size, enabled)
    };
    if !fit.shown {
        ui.horizontal(|ui| {
            let kind = if primary { ActionKind::Primary } else { ActionKind::Flat };
            if button(ui, "hanger-2-filled", aurora_i18n::tr!("fit-lab-show"), kind, any)
                .on_hover_text(aurora_i18n::tr!("fit-lab-help"))
                .clicked()
            {
                fit.shown = true;
            }
            if !any {
                super::ui::note(ui, p, aurora_i18n::tr!("fit-lab-choose"));
            }
        });
        return;
    }
    let standing = fit.wanted().len();
    super::ui::well(ui, p)
        .inner_margin(egui::Margin {
            left: 10,
            right: 6,
            top: 6,
            bottom: 6,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                widgets::status_dot(ui, if any { p.teal } else { p.muted });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if button(ui, "trash-filled", aurora_i18n::tr!("common-remove"), ActionKind::Flat, true)
                        .on_hover_text(aurora_i18n::tr!("fit-lab-remove"))
                        .clicked()
                    {
                        fit.shown = false;
                    }
                    if button(
                        ui,
                        "current-location-filled",
                        aurora_i18n::tr!("fit-lab-place-short"),
                        ActionKind::Flat,
                        any,
                    )
                    .on_hover_text(aurora_i18n::tr!("fit-lab-place"))
                    .clicked()
                    {
                        fit.place = true;
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let text = if any {
                            aurora_i18n::tr!("fit-lab-standing", count = standing)
                        } else {
                            aurora_i18n::tr!("fit-lab-choose").to_owned()
                        };
                        ui.add(egui::Label::new(egui::RichText::new(text).size(12.0).color(p.ink)).wrap());
                    });
                });
            });
        });
}
