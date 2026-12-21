//! The removal from this computer (`uninstall.rs`): its confirmation, which
//! lists what will be removed, then the window of what was done, of the
//! folders left for the user to delete and, apart, of the user's own folders
//! Aurora saved files in, each with its "Open folder".

use super::widgets::{self, ActionKind, Floater, action_button};
use crate::theme::Palette;
use crate::uninstall::{Done, Kind, Part, Plan, Report, Secret};
use egui::{RichText, Vec2};
use std::path::{Path, PathBuf};

/// The result window's id.
pub const WINDOW: &str = "uninstall_result";
const BUTTON: Vec2 = Vec2::new(0.0, 26.0);

#[derive(Default)]
pub struct UninstallUi {
    /// The confirmation, open with what it will remove.
    pub confirm: Option<Plan>,
    /// The result window, and its report once the removal finished.
    pub open: bool,
    pub report: Option<Report>,
    /// The folders paths are shown from (`uninstall::shown`).
    pub bases: Vec<(&'static str, PathBuf)>,
    /// Frames left to scroll the finished report to the folders left (the
    /// demo; a new window's first frame only measures it).
    pub scroll_to_left: u8,
}

#[derive(Debug, PartialEq)]
pub enum Action {
    /// Removal confirmed.
    Run(Plan),
    OpenFolder(PathBuf),
    Quit,
}

pub fn show(ctx: &egui::Context, p: &Palette, st: &mut UninstallUi) -> Vec<Action> {
    let mut actions = Vec::new();
    confirm(ctx, p, st, &mut actions);
    result(ctx, p, st, &mut actions);
    actions
}

fn confirm(ctx: &egui::Context, p: &Palette, st: &mut UninstallUi, actions: &mut Vec<Action>) {
    use aurora_i18n::tr;
    let Some(plan) = &st.confirm else { return };
    let mut close = false;
    let modal = widgets::Modal::new(egui::Id::unique("uninstall_confirm")).show(ctx, |ui| {
        ui.set_width(460.0);
        ui.label(RichText::new(tr!("uninstall-title")).size(15.0).strong().color(p.ink));
        ui.add_space(6.0);
        ui.add(
            egui::Label::new(RichText::new(tr!("uninstall-text")).size(12.5).color(p.muted))
                .wrap()
                .selectable(true),
        );
        ui.add_space(8.0);
        crate::ui::scroll_area::ScrollArea::vertical()
            .max_height(280.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for part in &plan.parts {
                    part_row(ui, p, part, "trash-filled", p.muted);
                }
            });
        // The revision files stay for the user to delete, but without
        // their key they can never be read again: say so before the hop.
        if plan.parts.iter().any(|part| matches!(part, Part::Secret(Secret::ScriptHistoryKey))) {
            ui.add_space(8.0);
            ui.add(
                egui::Label::new(RichText::new(tr!("uninstall-script-history-key-warning")).size(12.5).color(p.warn))
                    .wrap()
                    .selectable(true),
            );
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if action_button(ui, p, "trash-filled", tr!("uninstall-confirm"), ActionKind::Danger, BUTTON).clicked() {
                actions.push(Action::Run(plan.clone()));
                close = true;
            }
            if action_button(ui, p, "x", tr!("common-cancel"), ActionKind::Flat, BUTTON).clicked() {
                close = true;
            }
        });
    });
    if close || modal.should_close() {
        st.confirm = None;
    }
}

/// One part: its icon and name, and where it is under it.
fn part_row(ui: &mut egui::Ui, p: &Palette, part: &Part, icon: &str, tint: egui::Color32) {
    ui.horizontal(|ui| {
        if let Some(t) = super::icons::global(icon) {
            ui.add(egui::Image::new(&t).fit_to_exact_size(Vec2::splat(14.0)).tint(tint));
        }
        ui.add(egui::Label::new(RichText::new(crate::uninstall::part_label(part)).size(12.5).color(p.ink)).wrap());
    });
    for place in crate::uninstall::part_places(part) {
        ui.indent(("place", place.as_str()), |ui| {
            ui.add(egui::Label::new(RichText::new(place.as_str()).size(11.5).color(p.muted)).wrap());
        });
    }
}

fn result(ctx: &egui::Context, p: &Palette, st: &mut UninstallUi, actions: &mut Vec<Action>) {
    use aurora_i18n::tr;
    if !st.open {
        return;
    }
    let screen = ctx.content_rect();
    let size = Vec2::new(560.0, 520.0)
        .min(screen.size() - Vec2::new(40.0, 80.0))
        .max(Vec2::new(380.0, 300.0));
    let mut open = st.open;
    let mut close = false;
    let bases = &st.bases;
    let report = st.report.as_ref();
    let scroll_to_left = report.is_some() && st.scroll_to_left > 0;
    if scroll_to_left {
        st.scroll_to_left -= 1;
    }
    Floater::new(
        WINDOW,
        tr!("uninstall-window"),
        egui::pos2(
            screen.center().x - size.x / 2.0,
            (screen.center().y - size.y / 2.0).max(screen.top() + 40.0),
        ),
        size,
    )
    .steady_size()
    .show(ctx, p, &mut open, |ui| {
        let (mut list, footer) = widgets::above_footer(ui);
        let outer = ui;
        crate::ui::scroll_area::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(&mut list, |ui| match report {
                None => {
                    widgets::busy_button(ui, p, tr!("uninstall-running"));
                }
                Some(report) => report_body(ui, p, report, bases, scroll_to_left, actions),
            });
        footer.show(outer, |ui| {
            ui.horizontal(|ui| {
                let finished = report.is_some();
                if widgets::action_button_if(ui, p, "power", tr!("uninstall-quit"), ActionKind::Primary, BUTTON, finished).clicked() {
                    actions.push(Action::Quit);
                }
                if action_button(ui, p, "x", tr!("common-close"), ActionKind::Flat, BUTTON).clicked() {
                    close = true;
                }
            });
        });
    });
    if close {
        widgets::closed_by_user(ctx, WINDOW);
    }
    // closed while it runs: the app opens it again with the result
    st.open = open && !close;
}

fn report_body(
    ui: &mut egui::Ui,
    p: &Palette,
    report: &Report,
    bases: &[(&'static str, PathBuf)],
    scroll_to_left: bool,
    actions: &mut Vec<Action>,
) {
    use aurora_i18n::tr;
    if report.dry_run {
        ui.add(egui::Label::new(RichText::new(tr!("uninstall-dry-run")).size(12.0).color(p.muted)).wrap());
        ui.add_space(6.0);
    }
    ui.label(RichText::new(tr!("uninstall-done")).size(13.5).strong().color(p.ink));
    ui.add_space(4.0);
    for (part, done) in &report.steps {
        let (icon, tint) = match done {
            Done::Removed => ("circle-check-filled", p.success),
            Done::Absent => ("circle-minus", p.muted),
            Done::Failed(_) => ("alert-triangle-filled", p.danger),
        };
        part_row(ui, p, part, icon, tint);
        let mut notes = vec![crate::uninstall::done_label(done)];
        if *part == Part::BlenderAddon {
            notes.extend(
                report
                    .blender
                    .iter()
                    .flat_map(|b| b.removed.iter().map(|path| path.display().to_string())),
            );
        }
        ui.indent(("done", crate::uninstall::part_label(part)), |ui| {
            for note in notes {
                let color = if matches!(done, Done::Failed(_)) { p.danger } else { p.muted };
                ui.add(egui::Label::new(RichText::new(note).size(11.5).color(color)).wrap());
            }
        });
        ui.add_space(2.0);
    }
    ui.add_space(10.0);
    let left = ui.label(RichText::new(tr!("uninstall-left")).size(13.5).strong().color(p.ink));
    if scroll_to_left {
        left.scroll_to_me(Some(egui::Align::TOP));
    }
    ui.add_space(2.0);
    ui.add(egui::Label::new(RichText::new(tr!("uninstall-left-text")).size(12.0).color(p.muted)).wrap());
    ui.add_space(6.0);
    let open = tr!("uninstall-open-folder");
    for place in &report.remaining {
        if place_row(ui, p, &place.kinds, &place.path, &[], bases, open) {
            actions.push(Action::OpenFolder(place.folder(Path::is_dir)));
        }
    }
    if report.kept.is_empty() {
        return;
    }
    ui.add_space(10.0);
    ui.label(RichText::new(tr!("uninstall-kept")).size(13.5).strong().color(p.ink));
    ui.add_space(2.0);
    ui.add(egui::Label::new(RichText::new(tr!("uninstall-kept-text")).size(12.0).color(p.muted)).wrap());
    ui.add_space(6.0);
    for kept in &report.kept {
        let notes = crate::uninstall::kept_notes(kept, |path| crate::uninstall::shown(path, bases));
        if place_row(ui, p, &kept.kinds, &kept.path, &notes, bases, open) {
            actions.push(Action::OpenFolder(kept.path.clone()));
        }
    }
}

/// One folder: what it holds, where it is, what is to be said of it, and
/// its "Open folder" (`open`; true when pressed). The text leaves the
/// button its width in every language: a wider row would widen the list, and
/// push the next rows' buttons out of the window.
fn place_row(
    ui: &mut egui::Ui,
    p: &Palette,
    kinds: &[Kind],
    path: &Path,
    notes: &[String],
    bases: &[(&'static str, PathBuf)],
    open: &str,
) -> bool {
    const ICON: &str = "folder-open-filled";
    let button = widgets::action_button_keyed_content(ui, ICON, open, None) + widgets::KEYED_PAD + ui.spacing().item_spacing.x;
    let pressed = ui
        .horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width((ui.available_width() - button.ceil()).max(120.0));
                ui.label(RichText::new(crate::uninstall::kinds_label(kinds)).size(12.5).color(p.ink));
                let shown = crate::uninstall::shown(path, bases);
                ui.add(egui::Label::new(RichText::new(shown).size(11.5).color(p.muted)).wrap())
                    .on_hover_text(path.display().to_string());
                for note in notes {
                    ui.add(egui::Label::new(RichText::new(note).size(11.5).color(p.ink)).wrap());
                }
            });
            action_button(ui, p, ICON, open, ActionKind::Flat, BUTTON).clicked()
        })
        .inner;
    ui.add_space(4.0);
    pressed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::uninstall::{Kept, Remaining, Secret};

    fn report() -> Report {
        Report {
            steps: vec![
                (
                    Part::Links(vec![r"HKEY_CURRENT_USER\Software\Classes\secondlife".into()]),
                    Done::Removed,
                ),
                (Part::Secret(Secret::CacheKey), Done::Absent),
                (Part::Secret(Secret::CrashReports), Done::Failed("store locked".into())),
                (Part::BlenderAddon, Done::Removed),
            ],
            blender: Vec::new(),
            remaining: (0..12)
                .map(|i| Remaining {
                    kinds: vec![Kind::Settings, Kind::Logs],
                    path: PathBuf::from(format!("folder-{i}/with a rather long name inside it")),
                })
                .collect(),
            kept: (0..3)
                .map(|i| Kept {
                    kinds: vec![Kind::Transcripts],
                    path: PathBuf::from(format!("documents-{i}")),
                    own: vec![PathBuf::from(format!("documents-{i}/an account/chat_logs"))],
                    shared: true,
                    inside: true,
                })
                .collect(),
            dry_run: true,
        }
    }

    #[test]
    fn the_result_window_keeps_its_size_while_running_and_finished() {
        for finished in [false, true] {
            crate::ui::widgets::steady_tests::assert_window_steady(
                WINDOW,
                &[Vec2::new(560.0, 520.0), Vec2::new(380.0, 300.0)],
                aurora_i18n::tr!("common-close"),
                || UninstallUi {
                    open: true,
                    report: finished.then(report),
                    ..Default::default()
                },
                |st, ctx, p| {
                    show(ctx, p, st);
                },
            );
        }
    }

    #[test]
    fn a_long_button_never_widens_the_list() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        for open in ["Open folder", "Ouvrir le dossier", "A label longer than any of today's"] {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.allocate_ui(Vec2::new(520.0, 400.0), |ui| {
                    let right = ui.max_rect().right();
                    for row in 0..4 {
                        let notes = ["a note long enough to be wrapped beside the button, twice over: ".repeat(3)];
                        place_row(ui, &p, &[Kind::Transcripts], Path::new("Documents"), &notes, &[], open);
                        assert!(ui.min_rect().right() <= right + 0.5, "{open}: row {row} is wider than the list");
                    }
                });
            });
            output.textures_delta.clear();
        }
    }

    #[test]
    fn confirming_hands_the_plan_over_once() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let plan = Plan {
            parts: vec![Part::Secret(Secret::CacheKey)],
        };
        let mut st = UninstallUi {
            confirm: Some(plan),
            ..Default::default()
        };
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            assert!(show(ui.ctx(), &p, &mut st).is_empty(), "nothing runs before the click");
        });
        output.textures_delta.clear();
        assert!(st.confirm.is_some(), "the confirmation stays open");
    }
}
