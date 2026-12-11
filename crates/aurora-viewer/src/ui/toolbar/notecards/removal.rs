//! A saved interface leaves the PC's list only once its deletion is
//! confirmed: the list has no Trash to take it back from. No inventory
//! notecard is touched (human request, 2026-12-03).
use crate::{theme::Palette, ui::widgets};
use uuid::Uuid;

#[derive(Default)]
pub(super) struct State {
    /// The interface whose deletion is asked, and its name.
    asked: Option<(Uuid, String)>,
}

impl State {
    pub fn active(&self) -> bool {
        self.asked.is_some()
    }

    pub fn ask(&mut self, item: Uuid, name: String) {
        self.asked = Some((item, name));
    }

    /// The answer given without the dialog (the demo's).
    pub fn approve(&mut self) -> Option<Uuid> {
        self.asked.take().map(|(item, _)| item)
    }

    /// The interface whose deletion was confirmed this frame.
    pub fn show(&mut self, ctx: &egui::Context, p: &Palette) -> Option<Uuid> {
        let (_, name) = self.asked.as_ref()?;
        let mut cancel = false;
        let mut approve = false;
        let modal = widgets::Modal::new(egui::Id::unique("toolbar_interface_delete_confirm")).show(ctx, |ui| {
            ui.set_width(400.0);
            crate::ui::widgets::dialog_text(ui, aurora_i18n::tr!("toolbar-saved-delete-confirm", name = name.as_str()));
            ui.horizontal(|ui| {
                let button = ui.button(aurora_i18n::tr!("common-cancel"));
                #[cfg(test)]
                ctx.data_mut(|data| data.insert_temp(egui::Id::unique("toolbar_interface_delete_cancel"), button.rect));
                cancel = button.clicked();
                let button = widgets::action_button(
                    ui,
                    p,
                    "trash-filled",
                    aurora_i18n::tr!("common-delete"),
                    widgets::ActionKind::Danger,
                    egui::vec2(130.0, 30.0),
                );
                #[cfg(test)]
                ctx.data_mut(|data| data.insert_temp(egui::Id::unique("toolbar_interface_delete_confirm"), button.rect));
                approve = button.clicked();
            });
        });
        if approve {
            return self.approve();
        }
        if cancel || modal.should_close() {
            self.asked = None;
        }
        None
    }
}
