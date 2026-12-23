//! The card at the top of a LiveMesh row's settings (human design,
//! 2026-12-04): what the row follows in Blender and where it stands, with
//! Follow Blender. The row stops following once its price confirmation
//! appears, so what is paid for is what was priced (`imports::live`).

use super::*;
use crate::imports::live::LiveStatus;
use mesh_panel::card_frame as card;

pub(super) fn show(ui: &mut egui::Ui, p: &Palette, entry: &mut Entry, status: &LiveStatus, actions: &mut Vec<Action>) {
    let (note, line, tone) = match status {
        LiveStatus::UpToDate => (
            aurora_i18n::tr!("import-live-note-live"),
            aurora_i18n::tr!("import-live-up-to-date").to_owned(),
            p.teal,
        ),
        LiveStatus::Waiting => (
            aurora_i18n::tr!("import-live-note-changed"),
            aurora_i18n::tr!("import-live-waiting").to_owned(),
            p.teal,
        ),
        LiveStatus::Updating => (
            aurora_i18n::tr!("import-live-note-updating"),
            aurora_i18n::tr!("import-live-updating").to_owned(),
            p.teal,
        ),
        LiveStatus::Held => (
            aurora_i18n::tr!("import-live-note-snapshot"),
            aurora_i18n::tr!("import-live-held").to_owned(),
            p.violet_light,
        ),
        LiveStatus::Gone => (
            aurora_i18n::tr!("import-live-note-gone"),
            aurora_i18n::tr!("import-live-gone").to_owned(),
            p.muted,
        ),
        LiveStatus::Paused => (
            aurora_i18n::tr!("import-live-note-paused"),
            aurora_i18n::tr!("import-live-paused").to_owned(),
            p.muted,
        ),
        LiveStatus::Unverified => (
            aurora_i18n::tr!("import-live-note-unverified"),
            aurora_i18n::tr!("import-live-unverified").to_owned(),
            p.amber,
        ),
        LiveStatus::Failed(message) => (
            aurora_i18n::tr!("import-live-note-failed"),
            aurora_i18n::tr!("import-live-failed", error = message.as_str()),
            p.danger,
        ),
    };
    card(ui, p, aurora_i18n::tr!("blender-live-title"), note, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if *status == LiveStatus::Updating {
                ui.add(egui::Spinner::new().size(12.0).color(tone));
            } else {
                widgets::status_dot(ui, tone);
            }
            ui.add(egui::Label::new(RichText::new(&line).color(p.ink)).wrap());
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            widgets::switch_labeled(ui, p, &mut entry.live_follow, aurora_i18n::tr!("import-live-follow"))
                .on_hover_text(aurora_i18n::tr!("import-live-follow-help"));
            if matches!(status, LiveStatus::Failed(_) | LiveStatus::Unverified)
                && let Some(source) = entry.live_source
            {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if action_button(
                        ui,
                        p,
                        "refresh",
                        aurora_i18n::tr!("import-live-retry"),
                        ActionKind::Flat,
                        Vec2::new(0.0, 24.0),
                    )
                    .clicked()
                    {
                        actions.push(Action::AskLive(source));
                    }
                });
            }
        });
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                RichText::new(aurora_i18n::tr!("blender-live-upload-materials"))
                    .small()
                    .color(p.muted),
            )
            .wrap(),
        );
    });
    ui.add_space(8.0);
    #[cfg(test)]
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique("import_live_card"), line));
}

#[cfg(test)]
mod tests {
    use super::super::try_band::tests::Fixture;
    use super::*;

    fn line(f: &mut Fixture) -> String {
        for _ in 0..3 {
            f.frame(Vec::new());
        }
        f.ctx_line()
    }

    #[test]
    fn the_card_says_where_the_row_stands_and_a_streamed_object_is_added_with_a_press() {
        let (row, source) = crate::imports::live::fixture_row();
        let mut f = Fixture::with(row);
        let id = f.id;
        let other = Uuid::new_v4();
        let now = std::time::Instant::now();
        f.imports.report_streamed(
            [
                (source.id, source.name.clone(), source.digest, false, 12),
                (other, "Chest shell".into(), 5, true, 30),
            ],
            now,
        );
        assert_eq!(line(&mut f), aurora_i18n::tr!("import-live-up-to-date"));
        // the object no row holds: listed, and Add asks Blender for it
        let added = f.click(aurora_i18n::tr!("import-live-add"));
        assert!(added.iter().any(|a| matches!(a, Action::AskLive(source) if *source == other)));
        // changed in Blender
        f.imports.report_streamed(
            [
                (source.id, source.name.clone(), source.digest + 1, false, 12),
                (other, "Chest shell".into(), 5, true, 30),
            ],
            now,
        );
        assert_eq!(line(&mut f), aurora_i18n::tr!("import-live-waiting"));
        // the confirmation: the snapshot
        f.imports.confirm = true;
        assert_eq!(line(&mut f), aurora_i18n::tr!("import-live-held"));
        f.imports.confirm = false;
        // Follow Blender, turned off with a press on its label
        f.click(aurora_i18n::tr!("import-live-follow"));
        assert!(!f.imports.entries.iter().find(|e| e.id == id).expect("row").live_follow);
        assert_eq!(line(&mut f), aurora_i18n::tr!("import-live-paused"));
    }
}
