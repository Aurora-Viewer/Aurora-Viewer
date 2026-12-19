// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llpreviewscript.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Object-script association selector, following LLLiveLSLEditor (Firestorm
//! indra/newview/llpreviewscript.cpp, originally LGPL 2.1). A single selector
//! includes "None" so removing an association is explicit and easy to find.

use crate::{theme::Palette, ui::widgets::flat_button};
use aurora_net::scripts::experiences::{ScriptExperience, ScriptExperiences};
use uuid::Uuid;

#[derive(Default)]
pub(super) struct State {
    pub selected: Option<Uuid>,
    pub baseline: Option<Uuid>,
    pub loading: Option<Uuid>,
    choices: Vec<ScriptExperience>,
    errors: Vec<String>,
    /// Picker rect from the last frame, for tests to click and measure.
    pub combo_rect: Option<egui::Rect>,
}

impl State {
    pub fn dirty(&self) -> bool {
        self.selected != self.baseline
    }

    pub fn begin(&mut self) -> Option<Uuid> {
        if self.loading.is_some() {
            return None;
        }
        let request = Uuid::new_v4();
        self.loading = Some(request);
        self.errors.clear();
        Some(request)
    }

    pub fn loaded(&mut self, request: Uuid, result: ScriptExperiences) {
        if self.loading != Some(request) {
            return;
        }
        self.loading = None;
        match result.associated {
            Ok(id) => {
                if !self.dirty() {
                    self.selected = Some(id);
                }
                self.baseline = Some(id);
            }
            Err(error) => {
                // #4993: LLScriptEdCore::mAssociatedExperience starts null and
                // a failed fetchAssociatedExperience leaves it so: Save never
                // waits on the association, the script saves with no
                // experience. The warning and Retry stay shown below.
                log::warn!("script experience association unavailable: {error}");
                if self.selected.is_none() {
                    self.selected = Some(Uuid::nil());
                    self.baseline = Some(Uuid::nil());
                }
                self.errors.push(error);
            }
        }
        match result.available {
            Ok(choices) => self.choices = choices,
            Err(error) => self.errors.push(error),
        }
    }

    /// The widgets lay out inline in the caller's row: the picker, a
    /// fixed-height button that fits its text, and a retry when errors
    /// are present. With no experience the picker shows "No experience"
    /// in the muted tone, like a placeholder: it has no label, and no
    /// other control looks like that. The button is drawn by hand
    /// because `ComboBox` takes its height from the theme and cannot
    /// match the toolbar's 24pt controls; the popup stays `egui`'s own.
    pub fn show(&mut self, ui: &mut egui::Ui, p: &Palette, editable: bool) -> bool {
        let none = matches!(self.selected, Some(id) if id.is_nil());
        let name = match self.selected {
            Some(id) if id.is_nil() => aurora_i18n::tr!("script-experience-none").to_owned(),
            Some(id) => self
                .choices
                .iter()
                .find(|e| e.id == id)
                .map(|e| e.name.clone())
                .unwrap_or_else(|| id.to_string()),
            None if self.loading.is_some() => aurora_i18n::tr!("common-loading-2").to_owned(),
            None => aurora_i18n::tr!("script-experience-choose").to_owned(),
        };
        // Text and chevron kept tight and a touch smaller than the toolbar
        // buttons: a small side padding and a narrow gap to the chevron.
        let font = crate::ui::widgets::control_font(ui, 12.0);
        let ink = if none { p.muted } else { p.ink };
        // Room for the longest entry, so the popup's rows stay on one
        // line instead of wrapping under a short selection.
        let mut widest = ui
            .painter()
            .layout_no_wrap(name.clone(), font.clone(), egui::Color32::PLACEHOLDER)
            .size()
            .x
            .max(
                ui.painter()
                    .layout_no_wrap(
                        aurora_i18n::tr!("script-experience-none").to_owned(),
                        font.clone(),
                        egui::Color32::PLACEHOLDER,
                    )
                    .size()
                    .x,
            );
        for choice in &self.choices {
            widest = widest.max(
                ui.painter()
                    .layout_no_wrap(choice.name.clone(), font.clone(), egui::Color32::PLACEHOLDER)
                    .size()
                    .x,
            );
        }
        let label = name.clone();
        let width = (widest + 4.0 + 13.0 + 12.0).clamp(96.0, 240.0);
        // The name truncates with an ellipsis inside the capped width,
        // chevron space reserved, so a long experience name cannot paint
        // over the toolbar controls after the picker.
        let mut job = egui::text::LayoutJob::single_section(
            name,
            egui::TextFormat {
                font_id: font,
                // Placeholder: the faded ink is the painter's fallback.
                color: egui::Color32::PLACEHOLDER,
                ..Default::default()
            },
        );
        job.wrap.max_width = (width - 29.0).max(0.0);
        job.wrap.max_rows = 1;
        job.wrap.overflow_character = Some('…');
        let galley = ui.painter().layout_job(job);
        let enabled = editable && ui.is_enabled();
        let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
        // The toolbar's script controls stand 24 points tall, unless
        // enlarged text needs more room than that.
        let height = (galley.size().y + 8.0).max(24.0);
        let (rect, response) = ui.allocate_exact_size(egui::Vec2::new(width, height), sense);
        self.combo_rect = Some(rect);
        let fade = if enabled { 1.0 } else { 0.45 };
        let hot = enabled && response.hovered();
        let focused = enabled && response.has_focus();
        let fill = if hot || focused {
            p.raised.lerp_to_gamma(p.ink, 0.16)
        } else {
            p.raised
        };
        ui.painter()
            .rect_filled(rect, ui.visuals().widgets.inactive.corner_radius, fill.gamma_multiply(fade));
        // No border in the usual theme (the face alone), the high-contrast
        // boundary when that theme asks for one.
        ui.painter().rect_stroke(
            rect,
            ui.visuals().widgets.inactive.corner_radius,
            crate::ui::widgets::border_stroke(p, egui::Stroke::NONE),
            egui::StrokeKind::Inside,
        );
        let left = rect.left() + 6.0;
        let painter = ui.painter().with_clip_rect(rect);
        painter.galley(
            egui::pos2(left, rect.center().y - galley.size().y / 2.0),
            galley,
            ink.gamma_multiply(fade),
        );
        if let Some(chevron) = crate::ui::icons::global("chevron-down") {
            let at = egui::pos2(rect.right() - 6.0 - 13.0 / 2.0, rect.center().y);
            painter.image(
                chevron.id(),
                egui::Rect::from_center_size(at, egui::Vec2::splat(13.0)),
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                ink.gamma_multiply(fade),
            );
        }
        if hot {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let popup_id = egui::Popup::default_response_id(&response);
        if egui::Popup::is_id_open(ui.ctx(), popup_id) || focused {
            ui.painter().rect_stroke(
                rect,
                ui.visuals().widgets.inactive.corner_radius,
                egui::Stroke::new(1.0, p.violet_light.gamma_multiply(0.5)),
                egui::StrokeKind::Inside,
            );
        }
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, label.as_str()));
        egui::Popup::menu(&response).width(rect.width()).show(|ui| {
            // Aurora's scroll area (the theme guard keeps egui's own out):
            // a long list stays reachable instead of clipping at the
            // screen edge, as the old ComboBox bounded it.
            crate::ui::scroll_area::ScrollArea::vertical()
                .max_height(ui.spacing().combo_height)
                .show(ui, |ui| {
                    ui.add_enabled_ui(editable, |ui| {
                        ui.selectable_value(&mut self.selected, Some(Uuid::nil()), aurora_i18n::tr!("script-experience-none"));
                        for choice in &self.choices {
                            ui.add_enabled_ui(choice.selectable, |ui| {
                                ui.selectable_value(&mut self.selected, Some(choice.id), &choice.name);
                            });
                        }
                    });
                });
        });
        let mut retry = false;
        if !self.errors.is_empty() && self.loading.is_none() {
            retry = flat_button(ui, p, aurora_i18n::tr!("script-retry")).clicked();
        }
        for error in &self.errors {
            ui.label(egui::RichText::new(error).color(p.warn));
        }
        retry
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(id: Uuid) -> ScriptExperiences {
        ScriptExperiences {
            associated: Ok(id),
            available: Err("list unavailable".into()),
        }
    }

    #[test]
    fn replies_preserve_user_choice_and_ignore_stale_requests() {
        let mut state = State::default();
        let request = state.begin().expect("request");
        state.loaded(Uuid::new_v4(), reply(Uuid::from_u128(1)));
        assert_eq!(state.selected, None);
        state.selected = Some(Uuid::nil());
        state.loaded(request, reply(Uuid::from_u128(2)));
        assert_eq!(state.selected, Some(Uuid::nil()));
        assert_eq!(state.baseline, Some(Uuid::from_u128(2)));
        assert!(state.dirty());
    }

    #[test]
    fn a_failed_association_read_defaults_to_none_like_firestorm_and_a_retry_still_applies() {
        let failed = || ScriptExperiences {
            associated: Err("metadata failed".into()),
            available: Err("list unavailable".into()),
        };
        let mut state = State::default();
        let request = state.begin().expect("request");
        state.loaded(request, failed());
        assert_eq!(state.selected, Some(Uuid::nil()), "saves with no experience");
        assert!(!state.dirty(), "nothing to save until the script changes");
        let retry = state.begin().expect("retry");
        state.loaded(retry, reply(Uuid::from_u128(7)));
        assert_eq!(state.selected, Some(Uuid::from_u128(7)));
        assert!(!state.dirty());
        // a choice made before the failure is kept
        let mut chosen = State::default();
        let request = chosen.begin().expect("request");
        chosen.selected = Some(Uuid::from_u128(8));
        chosen.loaded(request, failed());
        assert_eq!(chosen.selected, Some(Uuid::from_u128(8)));
    }

    #[test]
    fn list_failure_preserves_loaded_association_and_can_be_retried() {
        let mut state = State::default();
        let request = state.begin().expect("request");
        state.loaded(request, reply(Uuid::from_u128(2)));
        assert_eq!(state.selected, Some(Uuid::from_u128(2)));
        assert!(!state.dirty());
        assert!(state.begin().is_some());
        assert!(state.begin().is_none());
    }
}
