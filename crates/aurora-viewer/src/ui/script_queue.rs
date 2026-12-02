// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llcompilequeue.cpp, newview/llcompilequeue.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/skins/default/xui/en/floater_script_queue.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The progress window of a script action on a selection (floater_script_queue.xml,
//! LLFloaterScriptQueue): one line per step, "Close" once it is done. The
//! queue itself is `build::script_queue`.
//!
//! A recompile (`build::recompile`) shows one row per script instead of
//! Firestorm's list of lines: its result, and for a failure the compiler's
//! errors as text that can be selected and copied (Firestorm's list cannot
//! be copied from), a button to copy the row and one to open the script,
//! with "Copy report", "Open failed" and "Recompile failed" at the foot.

use super::widgets;
use crate::build::recompile::{Outcome, Recompile, Step, outcome_label};
use crate::build::script_queue::ScriptQueue;
use crate::theme::Palette;
use aurora_net::scripts::CompileTarget;
use egui::{RichText, Vec2};

/// What the recompile's buttons ask of the app (copying is done here).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueEvent {
    /// Open the script of that row, with its errors.
    Open(usize),
    OpenFailed,
    RetryFailed,
    /// Every script again, for that target: the queue starts over, its
    /// objects listed again.
    Recompile(aurora_net::scripts::CompileTarget),
}

/// Draw the window; false once it is closed (the queue stops there, like
/// the coroutine of a closed floater), with what its buttons asked for.
/// `lua_scripts`: the region runs SLua, so the Lua targets can be chosen.
pub fn show(
    ctx: &egui::Context,
    p: &Palette,
    slot: usize,
    queue: &ScriptQueue,
    recompile: Option<&Recompile>,
    lua_scripts: bool,
) -> (bool, Vec<QueueEvent>) {
    let mut open = true;
    let mut close = false;
    let mut events = Vec::new();
    let done = queue.done && recompile.is_none_or(Recompile::finished);
    let size = if recompile.is_some() {
        Vec2::new(540.0, 460.0)
    } else {
        Vec2::new(300.0, 400.0)
    };
    // one window per queue, as Firestorm's floater per action: the first
    // keeps the old id, the others open a step down and to the right
    let id = window_id(slot);
    let step = (slot % 8) as f32 * 28.0;
    let pos = egui::pos2(420.0 + step, 120.0 + step);
    widgets::Floater::new(&id, queue.kind.title(), pos, size).show(ctx, p, &mut open, |ui| {
        let (mut list, foot) = widgets::above_footer(ui);
        match recompile {
            Some(r) => rows(&mut list, p, queue, r, &mut events),
            None => {
                egui::ScrollArea::vertical()
                    .max_height(list.available_height())
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(&mut list, |ui| {
                        for line in &queue.lines {
                            ui.add(egui::Label::new(RichText::new(line).size(12.5).color(p.ink)).wrap());
                        }
                    });
            }
        }
        foot.show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let size = Vec2::new(0.0, 26.0);
                if let Some(r) = recompile {
                    let failed = r.rows.iter().any(|row| matches!(row.outcome, Some(Outcome::Failed { .. })));
                    let retry = r.rows.iter().any(|row| row.outcome.as_ref().is_some_and(Outcome::retryable));
                    let label = aurora_i18n::tr!("script-queue-copy-report");
                    if widgets::action_button(ui, p, "copy-filled", label, widgets::ActionKind::Flat, size).clicked() {
                        ui.ctx().copy_text(r.report());
                    }
                    let label = aurora_i18n::tr!("script-queue-open-failed");
                    if widgets::action_button_if(ui, p, "external-link-filled", label, widgets::ActionKind::Flat, size, failed).clicked() {
                        events.push(QueueEvent::OpenFailed);
                    }
                    recompile_button(ui, p, slot, r, retry, done, lua_scripts, &mut events);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = aurora_i18n::tr!("common-close");
                    if widgets::action_button_if(ui, p, "x", label, widgets::ActionKind::Flat, size, done).clicked() {
                        close = true;
                    }
                });
            });
        });
    });
    (open && !close, events)
}

/// Recompile and its target, one split button: the face runs the
/// failures again ("Recompile failed") while there are some and the target
/// is the one they ran with; otherwise it runs every script for the chosen
/// target ("Recompile (Mono)"). The chevron's menu picks the target, kept
/// with the target it was chosen beside (a recompile started again from the
/// right-click menu shows its own). The Lua targets are listed where the
/// region runs SLua.
#[allow(clippy::too_many_arguments)]
fn recompile_button(
    ui: &mut egui::Ui,
    p: &Palette,
    slot: usize,
    r: &Recompile,
    retry: bool,
    done: bool,
    lua_scripts: bool,
    events: &mut Vec<QueueEvent>,
) {
    let id = target_id(slot);
    let current = r.target;
    let mut chosen = ui
        .data(|d| d.get_temp::<(CompileTarget, CompileTarget)>(id))
        .filter(|(beside, _)| *beside == current)
        .map_or(current, |(_, chosen)| chosen);
    let lua = |t: CompileTarget| matches!(t, CompileTarget::LslLuau | CompileTarget::Luau);
    if !lua_scripts && lua(chosen) {
        chosen = CompileTarget::Mono;
    }
    let failed_only = retry && chosen == current;
    let label = if failed_only {
        aurora_i18n::tr!("script-queue-retry-failed").to_string()
    } else {
        let short = match chosen {
            CompileTarget::Mono => aurora_i18n::tr!("script-queue-target-mono"),
            CompileTarget::Lsl2 => aurora_i18n::tr!("script-queue-target-lsl2"),
            CompileTarget::LslLuau => aurora_i18n::tr!("script-queue-target-lsl-luau"),
            CompileTarget::Luau => aurora_i18n::tr!("script-queue-target-luau"),
        };
        aurora_i18n::tr!("script-queue-recompile-for", target = short.to_string()).to_string()
    };
    let open_id = id.with("open");
    let open = ui.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
    let (face, arrow) = widgets::split_action_button(ui, p, "script_queue_recompile", "refresh", &label, done, open, 26.0);
    if face.clicked() {
        events.push(if failed_only {
            QueueEvent::RetryFailed
        } else {
            QueueEvent::Recompile(chosen)
        });
    }
    let arrow = arrow.on_hover_text(aurora_i18n::tr!("script-queue-recompile-target-hint"));
    let full = |t: CompileTarget| match t {
        CompileTarget::Mono => aurora_i18n::tr!("script-target-mono"),
        CompileTarget::Lsl2 => aurora_i18n::tr!("script-target-lsl2"),
        CompileTarget::LslLuau => aurora_i18n::tr!("script-target-lsl-luau"),
        CompileTarget::Luau => aurora_i18n::tr!("script-target-luau"),
    };
    let still_open = crate::ui::menu::dropdown(&arrow, p, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
        for t in [CompileTarget::Mono, CompileTarget::Lsl2, CompileTarget::LslLuau, CompileTarget::Luau] {
            if lua(t) && !lua_scripts {
                continue;
            }
            if crate::ui::menu::check(ui, p, "file-code-filled", full(t), chosen == t, true) {
                chosen = t;
            }
        }
    });
    ui.data_mut(|d| {
        d.insert_temp(id, (current, chosen));
        d.insert_temp(open_id, still_open);
    });
}

/// Forget the chosen target once the window is closed.
pub fn forget_target(ctx: &egui::Context, slot: usize) {
    ctx.data_mut(|d| d.remove::<(CompileTarget, CompileTarget)>(target_id(slot)));
}

fn target_id(slot: usize) -> egui::Id {
    egui::Id::unique(("script_queue_recompile_target", slot))
}

/// The window of `slot`: "script_queue" for the first, as before.
fn window_id(slot: usize) -> String {
    match slot {
        0 => "script_queue".into(),
        n => format!("script_queue_{}", n + 1),
    }
}

/// The recompile's rows: how far it is, then each script and its result.
fn rows(ui: &mut egui::Ui, p: &Palette, queue: &ScriptQueue, r: &Recompile, events: &mut Vec<QueueEvent>) {
    let finished = r.rows.iter().filter(|row| row.outcome.is_some()).count();
    let count = |f: fn(&Outcome) -> bool| r.rows.iter().filter(|row| row.outcome.as_ref().is_some_and(f)).count();
    let summary = aurora_i18n::tr!(
        "script-queue-compile-summary",
        compiled = count(|o| matches!(o, Outcome::Compiled { .. })),
        failed = count(|o| matches!(o, Outcome::Failed { .. } | Outcome::Error(_))),
        skipped = count(|o| matches!(o, Outcome::Skipped(_))),
    );
    let fraction = if r.rows.is_empty() {
        0.0
    } else {
        finished as f32 / r.rows.len() as f32
    };
    let width = ui.available_width();
    widgets::progress(ui, p, "script_queue_progress", fraction, width, &summary, None);
    // the listing's own lines (loading, timeouts) while objects are listed
    if !queue.done
        && let Some(line) = queue.lines.last()
    {
        ui.label(RichText::new(line).size(12.0).color(p.muted));
    }
    ui.add_space(4.0);
    egui::ScrollArea::vertical()
        .max_height(ui.available_height())
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (i, row) in r.rows.iter().enumerate() {
                ui.push_id(i, |ui| {
                    ui.horizontal(|ui| {
                        let color = match &row.outcome {
                            Some(Outcome::Compiled { .. }) => p.success,
                            Some(Outcome::Failed { .. } | Outcome::Error(_)) => p.danger,
                            Some(Outcome::Skipped(_)) | None => p.muted,
                        };
                        let status = match (&row.outcome, r.step_of(i)) {
                            (None, Step::Waiting) => outcome_label(None, r.target),
                            (None, Step::Checking) => aurora_i18n::tr!("script-queue-compile-checking").into(),
                            (None, Step::Loading) => aurora_i18n::tr!("script-queue-compile-loading").into(),
                            (None, Step::Preprocessing) => aurora_i18n::tr!("script-queue-compile-preprocessing").into(),
                            (None, Step::Compiling) => aurora_i18n::tr!("script-queue-compile-compiling").into(),
                            (Some(outcome), _) => outcome_label(Some(outcome), r.target),
                        };
                        let name = format!("{} › {}", row.object, row.script);
                        if ui
                            .add(egui::Label::new(RichText::new(name).size(12.5).color(p.ink)).sense(egui::Sense::click()))
                            .on_hover_text(aurora_i18n::tr!("script-queue-open"))
                            .clicked()
                        {
                            events.push(QueueEvent::Open(i));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if widgets::icon_button(ui, p, "external-link-filled", aurora_i18n::tr!("script-queue-open"), true) {
                                events.push(QueueEvent::Open(i));
                            }
                            let copy = row.outcome.is_some();
                            if widgets::icon_button(ui, p, "copy-filled", aurora_i18n::tr!("script-queue-copy"), copy) {
                                ui.ctx().copy_text(row.text(r.target));
                            }
                            ui.label(RichText::new(status).size(12.0).color(color));
                        });
                    });
                    // the compiler's errors and the preprocessor's warnings,
                    // as text that can be selected and copied
                    let (errors, warnings): (&[String], &[String]) = match &row.outcome {
                        Some(Outcome::Failed { errors, warnings }) => (errors, warnings),
                        Some(Outcome::Compiled { warnings }) => (&[], warnings),
                        _ => (&[], &[]),
                    };
                    for (lines, color) in [(errors, p.danger), (warnings, p.amber)] {
                        for line in lines {
                            ui.add(
                                egui::Label::new(RichText::new(line).monospace().size(12.0).color(color))
                                    .selectable(true)
                                    .wrap(),
                            );
                        }
                    }
                });
                ui.add_space(2.0);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::script_queue::QueueKind;

    #[test]
    fn the_window_keeps_its_size() {
        crate::ui::widgets::steady_tests::assert_window_steady(
            "script_queue",
            &[Vec2::new(300.0, 400.0), Vec2::new(240.0, 220.0)],
            aurora_i18n::tr!("common-close"),
            || {
                let objects = (0..30).map(|i| (uuid::Uuid::from_u128(i), format!("Box {i}"))).collect();
                let mut queue = ScriptQueue::new(QueueKind::Reset, objects);
                queue.lines.extend((0..30).map(|i| format!("Loading inventory for: Box {i}")));
                queue
            },
            |queue, ctx, p| {
                show(ctx, p, 0, queue, None, false);
            },
        );
    }
}
