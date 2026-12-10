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

    pub fn show(&mut self, ui: &mut egui::Ui, p: &Palette, editable: bool) -> bool {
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
        let mut retry = false;
        ui.horizontal(|ui| {
            ui.label(aurora_i18n::tr!("script-experience"));
            ui.add_enabled_ui(editable, |ui| {
                egui::ComboBox::from_id_salt("experience")
                    .width(270.0)
                    .selected_text(name)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.selected, Some(Uuid::nil()), aurora_i18n::tr!("script-experience-none"));
                        for choice in &self.choices {
                            ui.add_enabled_ui(choice.selectable, |ui| {
                                ui.selectable_value(&mut self.selected, Some(choice.id), &choice.name);
                            });
                        }
                    });
            });
            if !self.errors.is_empty() && self.loading.is_none() {
                retry = flat_button(ui, p, aurora_i18n::tr!("script-retry")).clicked();
            }
        });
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
