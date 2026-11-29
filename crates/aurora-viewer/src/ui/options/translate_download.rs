//! Preferences › Chat › Translation: the download of a model of the
//! catalogue (`translate/catalog.rs`), under the model row's buttons. The
//! models with their size and what they are, the recommended one first;
//! the size is on the button that starts it. Then its progress and Cancel.
//! A model already downloaded, or the one in use, is not downloaded again.
//! The app does what is asked (`app/translate.rs`): the download, and the
//! model setting once it is there.

use crate::theme::Palette;
use crate::translate::catalog::{self, Model};
use crate::translate::download::{Failure, State, megabytes};
use crate::ui::widgets::{self, ActionKind, action_button};
use aurora_i18n::tr;
use egui::{RichText, Vec2};

/// What the panel asks the app, taken each frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Download the model of that id.
    Start(&'static str),
    /// Use that model, already downloaded.
    Use(&'static str),
    Cancel,
    /// The choice closed: a failure shown is forgotten.
    Close,
}

/// The panel's state, in `OptionsUi`; the app gives it the download's.
#[derive(Debug, Default)]
pub struct DownloadUi {
    /// The choice of a model is shown.
    pub open: bool,
    /// The model picked; none: the recommended one.
    pub choice: Option<&'static str>,
    pub ask: Option<Ask>,
    /// Each catalogue model is downloaded, by its place in the catalogue.
    pub present: Vec<bool>,
    /// The catalogue model this run uses.
    pub in_use: Option<&'static str>,
    pub state: State,
}

impl DownloadUi {
    /// The model picked, the recommended one at first.
    pub fn chosen(&self) -> &'static Model {
        self.choice.and_then(catalog::get).unwrap_or_else(catalog::recommended)
    }

    fn present(&self, model: &Model) -> bool {
        catalog::MODELS
            .iter()
            .position(|m| m.id == model.id)
            .and_then(|i| self.present.get(i).copied())
            .unwrap_or(false)
    }

    /// The last download's failure, for the status line.
    pub fn failure(&self) -> Option<Failure> {
        match self.state {
            State::Failed { failure, .. } => Some(failure),
            _ => None,
        }
    }

    /// Opens the choice on the recommended model (the offer's card).
    pub fn open_choice(&mut self) {
        self.open = true;
        self.choice = None;
    }
}

const BUTTON: Vec2 = Vec2::new(0.0, 24.0);

/// The choice of a model, or the download under way.
pub fn panel(ui: &mut egui::Ui, p: &Palette, st: &mut DownloadUi) {
    match st.state {
        State::Running { model, progress } => {
            let fraction = progress.received as f32 / progress.total.max(1) as f32;
            let text = if progress.checking {
                tr!("ui-options-translate-download-resuming").to_owned()
            } else {
                tr!(
                    "ui-options-translate-download-progress",
                    name = model.name,
                    received = megabytes(progress.received),
                    total = megabytes(progress.total)
                )
            };
            let width = ui.available_width().min(360.0);
            widgets::progress(ui, p, "translate_model_download", fraction, width, &text, None);
            if action_button(ui, p, "x", tr!("common-cancel"), ActionKind::Flat, BUTTON).clicked() {
                st.ask = Some(Ask::Cancel);
            }
        }
        _ if st.open => choice(ui, p, st),
        _ => {}
    }
}

fn choice(ui: &mut egui::Ui, p: &Palette, st: &mut DownloadUi) {
    let chosen = st.chosen();
    // the descriptions line up with the names, after the radio's mark
    let indent = ui.spacing().icon_width + ui.spacing().icon_spacing;
    for model in catalog::ordered() {
        ui.horizontal(|ui| {
            let name = RichText::new(model.name).size(12.5).color(p.ink);
            if widgets::radio(ui, p, chosen.id == model.id, name).clicked() {
                st.choice = Some(model.id);
            }
            let size = tr!("ui-options-translate-download-size", size = megabytes(model.total_size()));
            ui.label(RichText::new(size).size(11.5).color(p.muted));
            if model.recommended {
                tag(ui, p, tr!("ui-options-translate-download-recommended"), true);
            }
            if st.in_use == Some(model.id) {
                tag(ui, p, tr!("ui-options-translate-download-in-use"), false);
            } else if st.present(model) {
                tag(ui, p, tr!("ui-options-translate-download-downloaded"), false);
            }
        });
        ui.horizontal(|ui| {
            ui.add_space(indent);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add(egui::Label::new(RichText::new(model.description()).size(11.5).color(p.muted)).wrap());
                let source = tr!("ui-options-translate-download-source", license = model.license, source = model.repo);
                ui.add(egui::Label::new(RichText::new(source).size(11.0).color(p.muted_dim)).wrap());
            });
        });
    }
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        if st.in_use == Some(chosen.id) {
            // nothing to download nor to use: it is the one
        } else if st.present(chosen) {
            if action_button(
                ui,
                p,
                "circle-check-filled",
                tr!("ui-options-translate-download-use"),
                ActionKind::Primary,
                BUTTON,
            )
            .clicked()
            {
                st.ask = Some(Ask::Use(chosen.id));
            }
        } else {
            let label = tr!("ui-options-translate-download-start", size = megabytes(chosen.total_size()));
            if action_button(ui, p, "download-filled", &label, ActionKind::Primary, BUTTON).clicked() {
                st.ask = Some(Ask::Start(chosen.id));
            }
        }
        if action_button(ui, p, "x", tr!("common-close"), ActionKind::Flat, BUTTON).clicked() {
            st.ask = Some(Ask::Close);
        }
    });
    ui.add(egui::Label::new(RichText::new(tr!("ui-options-translate-download-note")).size(11.0).color(p.muted)).wrap());
}

/// A row's small tag (`widgets::paint_row_tag`), in the line.
fn tag(ui: &mut egui::Ui, p: &Palette, text: &str, active: bool) {
    let width = widgets::row_tag_width(ui, text);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 18.0), egui::Sense::hover());
    widgets::paint_row_tag(ui, p, text, active, rect.left(), rect.center().y);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_recommended_model_is_chosen_until_another_is() {
        let mut st = DownloadUi::default();
        assert_eq!(st.chosen().id, catalog::recommended().id);
        let other = catalog::ordered().nth(1).expect("a second model");
        st.choice = Some(other.id);
        assert_eq!(st.chosen().id, other.id);
        st.open_choice();
        assert!(st.open);
        assert_eq!(st.chosen().id, catalog::recommended().id);
        // an id no longer in the catalogue
        st.choice = Some("gone");
        assert_eq!(st.chosen().id, catalog::recommended().id);
    }

    #[test]
    fn a_model_is_downloaded_by_its_place_in_the_catalogue() {
        let mut st = DownloadUi::default();
        assert!(!st.present(&catalog::MODELS[0]), "nothing known yet");
        st.present = vec![false, true];
        assert!(!st.present(&catalog::MODELS[0]));
        assert!(st.present(&catalog::MODELS[1]));
        assert_eq!(st.failure(), None);
        st.state = State::Failed {
            model: &catalog::MODELS[0],
            failure: Failure::Integrity,
        };
        assert_eq!(st.failure(), Some(Failure::Integrity));
    }
}
