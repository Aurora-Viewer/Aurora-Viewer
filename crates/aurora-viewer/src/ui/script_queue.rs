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
//! Its rows hang under their objects, a tree that folds: each object says
//! how far it is, with its own Recompile (its target in a menu beside it)
//! and a button that takes it out of the list. An object opens by itself
//! when one of its scripts fails.

use super::widgets;
use crate::build::recompile::{Listing, Object, Outcome, Recompile, Step, outcome_label};
use crate::build::script_queue::ScriptQueue;
use crate::theme::Palette;
use aurora_net::scripts::CompileTarget;
use egui::{RichText, Vec2};

/// What the recompile's buttons ask of the app (copying is done here).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueEvent {
    /// Open the script of that row (its id), with its errors.
    Open(u64),
    OpenFailed,
    RetryFailed,
    /// Every object again, for that target, its contents listed afresh.
    Recompile(CompileTarget),
    /// One object again: for its own target (its failures when it has
    /// some, else all of it), or all of it for the target picked in its
    /// menu.
    RecompileObject(uuid::Uuid, Option<CompileTarget>),
    /// The object goes from the list (the last one closes the window).
    RemoveObject(uuid::Uuid),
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
            Some(r) => tree(&mut list, p, r, lua_scripts, &mut events),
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
                let close_label = aurora_i18n::tr!("common-close");
                let copy_label = aurora_i18n::tr!("script-queue-copy-report");
                let failed_label = aurora_i18n::tr!("script-queue-open-failed");
                let face = recompile.map(|r| recompile_face(ui, slot, r, lua_scripts));
                // too narrow for the labels: every button keeps its icon
                // alone, its label as a tooltip
                let mut widths = vec![widgets::action_button_fit(ui, "x", close_label)];
                if let Some(f) = &face {
                    widths.push(widgets::action_button_fit(ui, "copy-filled", copy_label));
                    widths.push(widgets::action_button_fit(ui, "external-link-filled", failed_label));
                    widths.push(widgets::split_action_button_fit(ui, &f.label));
                }
                let icons = !fits(&widths, ui.spacing().item_spacing.x, ui.available_width());
                let shown = |label: &'static str| if icons { "" } else { label };
                let tip = |resp: egui::Response, label: &str| if icons { resp.on_hover_text(label) } else { resp };
                if let (Some(r), Some(f)) = (recompile, face) {
                    let failed = r.rows.iter().any(|row| matches!(row.outcome, Some(Outcome::Failed { .. })));
                    let resp = widgets::action_button(ui, p, "copy-filled", shown(copy_label), widgets::ActionKind::Flat, size);
                    if tip(resp, copy_label).clicked() {
                        ui.ctx().copy_text(r.report());
                    }
                    let resp = widgets::action_button_if(
                        ui,
                        p,
                        "external-link-filled",
                        shown(failed_label),
                        widgets::ActionKind::Flat,
                        size,
                        failed,
                    );
                    if tip(resp, failed_label).clicked() {
                        events.push(QueueEvent::OpenFailed);
                    }
                    recompile_button(ui, p, slot, f, icons, done, lua_scripts, &mut events);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let resp = widgets::action_button_if(ui, p, "x", shown(close_label), widgets::ActionKind::Flat, size, done);
                    if tip(resp, close_label).clicked() {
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
    f: RecompileFace,
    icon_only: bool,
    done: bool,
    lua_scripts: bool,
    events: &mut Vec<QueueEvent>,
) {
    let RecompileFace {
        current,
        mut chosen,
        failed_only,
        label,
    } = f;
    let id = target_id(slot);
    let open_id = id.with("open");
    let open = ui.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
    let shown = if icon_only { "" } else { label.as_str() };
    let (face, arrow) = widgets::split_action_button(ui, p, "script_queue_recompile", "refresh", shown, done, open, 26.0);
    let face = if icon_only { face.on_hover_text(&label) } else { face };
    if face.clicked() {
        events.push(if failed_only {
            QueueEvent::RetryFailed
        } else {
            QueueEvent::Recompile(chosen)
        });
    }
    let arrow = arrow.on_hover_text(aurora_i18n::tr!("script-queue-recompile-target-hint"));
    let still_open = target_menu(&arrow, p, chosen, lua_scripts, |t| chosen = t);
    ui.data_mut(|d| {
        d.insert_temp(id, (current, chosen));
        d.insert_temp(open_id, still_open);
    });
}

/// What the footer's Recompile button runs and says.
struct RecompileFace {
    /// The target the last run used.
    current: CompileTarget,
    /// The target picked from the chevron's menu.
    chosen: CompileTarget,
    /// The face runs the failures again rather than every script.
    failed_only: bool,
    label: String,
}

fn recompile_face(ui: &egui::Ui, slot: usize, r: &Recompile, lua_scripts: bool) -> RecompileFace {
    let current = r.target;
    let mut chosen = ui
        .data(|d| d.get_temp::<(CompileTarget, CompileTarget)>(target_id(slot)))
        .filter(|(beside, _)| *beside == current)
        .map_or(current, |(_, chosen)| chosen);
    if !lua_scripts && lua(chosen) {
        chosen = CompileTarget::Mono;
    }
    let retry = r.rows.iter().any(|row| row.outcome.as_ref().is_some_and(Outcome::retryable));
    let failed_only = retry && chosen == current;
    let label = if failed_only {
        aurora_i18n::tr!("script-queue-retry-failed").to_string()
    } else {
        aurora_i18n::tr!("script-queue-recompile-for", target = short_target(chosen)).to_string()
    };
    RecompileFace {
        current,
        chosen,
        failed_only,
        label,
    }
}

/// Whether buttons of `widths`, `gap` apart, fit in `available`.
fn fits(widths: &[f32], gap: f32, available: f32) -> bool {
    let gaps = gap * widths.len().saturating_sub(1) as f32;
    widths.iter().sum::<f32>() + gaps <= available
}

/// The targets as a menu under `arrow`, `chosen` ticked; `pick` gets the
/// one clicked. The Lua targets only where the region runs SLua. True
/// while the menu is open.
fn target_menu(arrow: &egui::Response, p: &Palette, chosen: CompileTarget, lua_scripts: bool, mut pick: impl FnMut(CompileTarget)) -> bool {
    crate::ui::menu::dropdown(arrow, p, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
        for t in [
            CompileTarget::Mono,
            CompileTarget::Lsl2,
            CompileTarget::LslLuau,
            CompileTarget::Luau,
        ] {
            if lua(t) && !lua_scripts {
                continue;
            }
            if crate::ui::menu::check(ui, p, "file-code-filled", full_target(t), chosen == t, true) {
                pick(t);
            }
        }
    })
}

fn lua(t: CompileTarget) -> bool {
    matches!(t, CompileTarget::LslLuau | CompileTarget::Luau)
}

/// A target in a word, for a button ("Mono", "Legacy").
fn short_target(t: CompileTarget) -> String {
    match t {
        CompileTarget::Mono => aurora_i18n::tr!("script-queue-target-mono"),
        CompileTarget::Lsl2 => aurora_i18n::tr!("script-queue-target-lsl2"),
        CompileTarget::LslLuau => aurora_i18n::tr!("script-queue-target-lsl-luau"),
        CompileTarget::Luau => aurora_i18n::tr!("script-queue-target-luau"),
    }
    .to_string()
}

fn full_target(t: CompileTarget) -> &'static str {
    match t {
        CompileTarget::Mono => aurora_i18n::tr!("script-target-mono"),
        CompileTarget::Lsl2 => aurora_i18n::tr!("script-target-lsl2"),
        CompileTarget::LslLuau => aurora_i18n::tr!("script-target-lsl-luau"),
        CompileTarget::Luau => aurora_i18n::tr!("script-target-luau"),
    }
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

/// The recompile: how far it is, then its objects, each with its scripts.
fn tree(ui: &mut egui::Ui, p: &Palette, r: &Recompile, lua_scripts: bool, events: &mut Vec<QueueEvent>) {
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
    ui.add_space(4.0);
    egui::ScrollArea::vertical()
        .max_height(ui.available_height())
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for o in &r.objects {
                ui.push_id(o.id, |ui| object(ui, p, r, o, lua_scripts, events));
            }
        });
}

/// An object of the tree: its header (name, how far, its buttons), then,
/// unfolded, its scripts.
fn object(ui: &mut egui::Ui, p: &Palette, r: &Recompile, o: &Object, lua_scripts: bool, events: &mut Vec<QueueEvent>) {
    let rows: Vec<_> = r.object_rows(o.id).collect();
    let total = rows.len();
    let done = rows.iter().filter(|(_, row)| row.outcome.is_some()).count();
    let compiled = rows
        .iter()
        .filter(|(_, row)| matches!(row.outcome, Some(Outcome::Compiled { .. })))
        .count();
    let failed = rows
        .iter()
        .filter(|(_, row)| matches!(row.outcome, Some(Outcome::Failed { .. } | Outcome::Error(_))))
        .count();
    let listing = matches!(o.listing, Listing::Asked(_) | Listing::Ready(..) | Listing::Stale(_));
    let status = match o.listing {
        Listing::Asked(_) | Listing::Ready(..) | Listing::Stale(_) => aurora_i18n::tr!("script-queue-object-listing").to_string(),
        Listing::Missed => aurora_i18n::tr!("script-queue-object-missed").to_string(),
        Listing::Listed if total == 0 => aurora_i18n::tr!("script-queue-object-none").to_string(),
        Listing::Listed => {
            let mut text = if done < total {
                aurora_i18n::tr!("script-queue-object-progress", finished = done, total = total).to_string()
            } else {
                aurora_i18n::tr!("script-queue-object-compiled", compiled = compiled, total = total).to_string()
            };
            if failed > 0 {
                text.push_str(" · ");
                text.push_str(&aurora_i18n::tr!("script-queue-object-failed", failed = failed));
            }
            text
        }
    };
    let color = if failed > 0 || matches!(o.listing, Listing::Missed) {
        p.danger
    } else if total > 0 && compiled == total {
        p.success
    } else {
        p.muted
    };
    let id = ui.make_persistent_id("object");
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
    // an object opens by itself when one of its scripts fails
    let seen_id = id.with("failed");
    let seen = ui.data(|d| d.get_temp::<usize>(seen_id)).unwrap_or(0);
    if failed > seen {
        state.set_open(true);
    }
    ui.data_mut(|d| d.insert_temp(seen_id, failed));
    let name = if o.compile == r.target {
        o.name.clone()
    } else {
        format!("{} · {}", o.name, short_target(o.compile))
    };
    let header = state.show_header(ui, |ui| {
        ui.label(RichText::new(name).size(12.5).strong().color(p.ink));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let remove = aurora_i18n::tr!("script-queue-object-remove", object = o.name.clone());
            if widgets::icon_button(ui, p, "x", &remove, true) {
                events.push(QueueEvent::RemoveObject(o.id));
            }
            let retry = rows.iter().any(|(_, row)| row.outcome.as_ref().is_some_and(Outcome::retryable));
            let open_id = id.with("menu");
            let open = ui.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
            let (face, arrow) = widgets::split_action_button(ui, p, "object_recompile", "refresh", "", !listing, open, 22.0);
            let tip = if retry {
                aurora_i18n::tr!(
                    "script-queue-object-recompile-failed",
                    object = o.name.clone(),
                    target = short_target(o.compile)
                )
            } else {
                aurora_i18n::tr!(
                    "script-queue-object-recompile",
                    object = o.name.clone(),
                    target = short_target(o.compile)
                )
            };
            if face.on_hover_text(tip).clicked() {
                events.push(QueueEvent::RecompileObject(o.id, None));
            }
            let arrow = arrow.on_hover_text(aurora_i18n::tr!("script-queue-object-target-hint", object = o.name.clone()));
            let mut picked = None;
            let still_open = target_menu(&arrow, p, o.compile, lua_scripts, |t| picked = Some(t));
            if let Some(t) = picked
                && !listing
            {
                events.push(QueueEvent::RecompileObject(o.id, Some(t)));
            }
            ui.data_mut(|d| d.insert_temp(open_id, still_open && picked.is_none()));
            ui.label(RichText::new(status).size(12.0).color(color));
        });
    });
    header.body(|ui| {
        // the scripts close together under their object; the objects keep
        // the window's spacing between them
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.spacing_mut().interact_size.y = SCRIPT_ROW;
        for (i, row) in rows {
            ui.push_id(row.id, |ui| script_row(ui, p, r, i, row, events));
        }
    });
}

/// A script of an object: its name (a click opens it), its result with
/// Copy and Open, then its errors and warnings as text to select.
fn script_row(ui: &mut egui::Ui, p: &Palette, r: &Recompile, i: usize, row: &crate::build::recompile::Row, events: &mut Vec<QueueEvent>) {
    ui.horizontal(|ui| {
        let color = match &row.outcome {
            Some(Outcome::Compiled { .. }) => p.success,
            Some(Outcome::Failed { .. } | Outcome::Error(_)) => p.danger,
            Some(Outcome::Skipped(_)) | None => p.muted,
        };
        let status = match (&row.outcome, r.step_of(i)) {
            (None, Step::Waiting) => outcome_label(None, row.compile),
            (None, Step::Checking) => aurora_i18n::tr!("script-queue-compile-checking").into(),
            (None, Step::Loading) => aurora_i18n::tr!("script-queue-compile-loading").into(),
            (None, Step::Preprocessing) => aurora_i18n::tr!("script-queue-compile-preprocessing").into(),
            (None, Step::Compiling) => aurora_i18n::tr!("script-queue-compile-compiling").into(),
            (Some(outcome), _) => outcome_label(Some(outcome), row.compile),
        };
        if ui
            .add(egui::Label::new(RichText::new(&row.script).size(12.5).color(p.ink)).sense(egui::Sense::click()))
            .on_hover_text(aurora_i18n::tr!("script-queue-open"))
            .clicked()
        {
            events.push(QueueEvent::Open(row.id));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::icon_button(ui, p, "external-link-filled", aurora_i18n::tr!("script-queue-open"), true) {
                events.push(QueueEvent::Open(row.id));
            }
            let copy = row.outcome.is_some();
            if widgets::icon_button(ui, p, "copy-filled", aurora_i18n::tr!("script-queue-copy"), copy) {
                ui.ctx().copy_text(row.text());
            }
            ui.label(RichText::new(status).size(12.0).color(color));
        });
    });
    // the compiler's errors and the preprocessor's warnings, as text that
    // can be selected and copied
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
    if !errors.is_empty() || !warnings.is_empty() {
        ui.add_space(4.0);
    }
}

/// The height of a script's row under its object: its 20 px buttons with a
/// point above and below.
const SCRIPT_ROW: f32 = 22.0;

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

    /// A recompile of three objects: one listed with a failure (opened by
    /// itself), one for another target, one still listing.
    fn recompile() -> (ScriptQueue, Recompile) {
        use crate::build::recompile::{Candidate, Redo};
        use aurora_net::scripts::ScriptTarget;
        use uuid::Uuid;
        let mut r = Recompile::new(CompileTarget::Mono, Default::default(), Uuid::from_u128(7), "Pip".into());
        let objects = [
            (100, "Door", CompileTarget::Mono, 3),
            (200, "Lamp", CompileTarget::Lsl2, 2),
            (300, "Bell", CompileTarget::Mono, 0),
        ];
        for (n, name, compile, scripts) in objects {
            let id = Uuid::from_u128(n);
            r.queue_object(id, name.into(), compile, Redo::All);
            if scripts == 0 {
                continue;
            }
            let list = (0..scripts)
                .map(|s| Candidate {
                    target: ScriptTarget {
                        object: id,
                        item: Uuid::from_u128(n + s + 1),
                    },
                    object: name.into(),
                    name: format!("script {s}.lsl"),
                    flags: 0,
                    can_edit: true,
                    experiences: false,
                })
                .collect();
            r.listed(id, list);
        }
        r.poll(std::time::Instant::now(), |_| None);
        r.rows[0].outcome = Some(Outcome::Compiled { warnings: vec![] });
        r.rows[1].outcome = Some(Outcome::Failed {
            errors: vec!["(12, 4) : ERROR : Syntax error".into()],
            warnings: vec![],
        });
        let queue = ScriptQueue::new(QueueKind::Compile(CompileTarget::Mono), Vec::new());
        (queue, r)
    }

    #[test]
    fn the_recompile_tree_keeps_its_size() {
        let close = aurora_i18n::tr!("common-close");
        crate::ui::widgets::steady_tests::assert_window_steady_at_scales(
            "script_queue",
            &[Vec2::new(540.0, 460.0), Vec2::new(300.0, 260.0)],
            &[(1.0, 1.0), (1.25, 1.0), (1.5, 1.0), (1.0, 1.4), (1.0, 2.0)],
            recompile,
            |(queue, r), ctx, p| {
                show(ctx, p, 0, queue, Some(r), true);
            },
            |_, _, case, window, texts| {
                // the footer is the bottom-most: Close by its label or, too
                // narrow for the labels, the footer's buttons by their icons
                // alone, whose labels are drawn empty (an "x" of the tree may
                // be scrolled out of sight, clipped but still painted)
                let bottom = texts
                    .iter()
                    .filter(|t| t.source == close || t.source.is_empty())
                    .map(|t| t.rect.bottom())
                    .fold(f32::NEG_INFINITY, f32::max);
                assert!(bottom.is_finite(), "{case}: Close is drawn");
                assert!(bottom <= window.bottom(), "{case}: Close at {bottom} in {window:?}");
            },
        );
    }

    /// Wide, the footer's buttons say what they do; too narrow for that,
    /// they keep their icons alone.
    #[test]
    fn a_narrow_window_keeps_the_footer_icons_alone() {
        let close = aurora_i18n::tr!("common-close");
        let copy = aurora_i18n::tr!("script-queue-copy-report");
        for (size, labels) in [(Vec2::new(540.0, 460.0), true), (Vec2::new(300.0, 260.0), false)] {
            crate::ui::widgets::steady_tests::assert_window_steady_at_scales(
                "script_queue",
                &[size],
                &[(1.0, 1.0)],
                recompile,
                |(queue, r), ctx, p| {
                    show(ctx, p, 0, queue, Some(r), true);
                },
                |_, _, case, _, texts| {
                    let drawn = |text: &str| texts.iter().any(|t| t.source == text);
                    assert_eq!(drawn(close), labels, "{case}: Close by its label");
                    assert_eq!(drawn(copy), labels, "{case}: Copy report by its label");
                },
            );
        }
    }

    #[test]
    fn an_object_with_a_failure_opens_and_one_for_another_target_says_it() {
        crate::ui::widgets::steady_tests::assert_window_steady_at_scales(
            "script_queue",
            &[Vec2::new(540.0, 460.0)],
            &[(1.0, 1.0)],
            recompile,
            |(queue, r), ctx, p| {
                show(ctx, p, 0, queue, Some(r), true);
            },
            |_, _, case, _, texts| {
                let drawn = |text: &str| texts.iter().filter(|t| t.source == text).count();
                assert_eq!(drawn("(12, 4) : ERROR : Syntax error"), 1, "{case}: the door opened by itself");
                assert_eq!(drawn("script 0.lsl"), 1, "{case}: the lamp stays folded");
                assert_eq!(drawn("Lamp · Legacy"), 1, "{case}: the lamp's own target");
                assert_eq!(drawn("Door"), 1, "{case}: the window's target is not repeated");
                assert_eq!(
                    drawn(aurora_i18n::tr!("script-queue-object-listing")),
                    1,
                    "{case}: the bell is listing"
                );
            },
        );
    }

    /// The footer keeps its labels while they fit, gaps counted, and
    /// falls back to icons one pixel short.
    #[test]
    fn footer_labels_fit_with_their_gaps() {
        assert!(fits(&[100.0, 50.0], 8.0, 158.0));
        assert!(!fits(&[100.0, 50.0], 8.0, 157.0));
        assert!(fits(&[], 8.0, 0.0));
    }
}
