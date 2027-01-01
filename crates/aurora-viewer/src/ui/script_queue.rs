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
//! when one of its scripts fails. A linkset is one object of the tree,
//! named for its root: its prims with scripts hang under it, each with
//! its scripts (the root's own scripts straight under it when no other
//! prim has any); its prims without scripts are not shown. Objects and
//! scripts have the inventory's icons before their names (an Aurora
//! addition), a linkset of several prims the one of several objects.

use super::widgets;
use crate::build::contents::AT_LSL_TEXT;
use crate::build::recompile::{Listing, Object, Outcome, Recompile, Step, outcome_label};
use crate::build::script_queue::ScriptQueue;
use crate::theme::Palette;
use crate::ui::inventory::{OBJECT_HAS_MULTIPLE_ITEMS, item_icon, item_icon_color};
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
                crate::ui::scroll_area::ScrollArea::vertical()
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
    if close {
        closed_by_user(ctx, slot);
    }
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

/// The user closed the window of `slot` by its Close button, or by taking
/// its last object out: it opens inside the viewer the next time.
pub fn closed_by_user(ctx: &egui::Context, slot: usize) {
    widgets::closed_by_user(ctx, &window_id(slot));
}

/// Forget the chosen target once the window is closed.
pub fn forget_target(ctx: &egui::Context, slot: usize) {
    ctx.data_mut(|d| {
        d.remove::<(CompileTarget, CompileTarget)>(target_id(slot));
        d.remove::<bool>(target_id(slot).with("open"));
    });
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
    crate::ui::scroll_area::ScrollArea::vertical()
        .max_height(ui.available_height())
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // an object's header and its scripts one row apart, the same
            // pitch for both; a little more between the objects
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.spacing_mut().interact_size.y = TREE_ROW;
            for (n, group) in linksets(&r.objects).iter().enumerate() {
                if n > 0 {
                    ui.add_space(OBJECT_GAP);
                }
                ui.push_id((r.run, group[0].linkset_id()), |ui| match group.as_slice() {
                    [o] => object(ui, p, r, o, lua_scripts, events),
                    prims => linkset(ui, p, r, prims, lua_scripts, events),
                });
            }
        });
}

/// The objects grouped by linkset, in the order their first prim came.
fn linksets(objects: &[Object]) -> Vec<Vec<&Object>> {
    let mut groups: Vec<Vec<&Object>> = Vec::new();
    for o in objects {
        match groups.iter_mut().find(|g| g[0].linkset_id() == o.linkset_id()) {
            Some(g) => g.push(o),
            None => groups.push(vec![o]),
        }
    }
    groups
}

/// How far some prims are: their rows counted, and the listing that
/// speaks for them all (one listing under way, else one missed).
struct Tally {
    total: usize,
    done: usize,
    compiled: usize,
    failed: usize,
    listing: Listing,
    /// The prims with a script to retry.
    retry: Vec<uuid::Uuid>,
}

fn tally(r: &Recompile, prims: &[&Object]) -> Tally {
    let mut t = Tally {
        total: 0,
        done: 0,
        compiled: 0,
        failed: 0,
        listing: Listing::Listed,
        retry: Vec::new(),
    };
    for o in prims {
        for (_, row) in r.object_rows(o.id) {
            t.total += 1;
            t.done += usize::from(row.outcome.is_some());
            t.compiled += usize::from(matches!(row.outcome, Some(Outcome::Compiled { .. })));
            t.failed += usize::from(matches!(row.outcome, Some(Outcome::Failed { .. } | Outcome::Error(_))));
        }
        if r.object_rows(o.id)
            .any(|(_, row)| row.outcome.as_ref().is_some_and(Outcome::retryable))
        {
            t.retry.push(o.id);
        }
        match (&t.listing, &o.listing) {
            (_, Listing::Asked(_) | Listing::Ready(..) | Listing::Stale(_)) => {
                t.listing = Listing::Asked(crate::build::recompile::Redo::All)
            }
            (Listing::Listed, Listing::Missed) => t.listing = Listing::Missed,
            _ => {}
        }
    }
    t
}

impl Tally {
    fn listing(&self) -> bool {
        matches!(self.listing, Listing::Asked(_))
    }

    /// The badge's words, as its tooltip.
    fn status(&self) -> String {
        match self.listing {
            Listing::Asked(_) | Listing::Ready(..) | Listing::Stale(_) => aurora_i18n::tr!("script-queue-object-listing").to_string(),
            Listing::Missed => aurora_i18n::tr!("script-queue-object-missed").to_string(),
            Listing::Listed if self.total == 0 => aurora_i18n::tr!("script-queue-object-none").to_string(),
            Listing::Listed => {
                let mut text = if self.done < self.total {
                    aurora_i18n::tr!("script-queue-object-progress", finished = self.done, total = self.total).to_string()
                } else {
                    aurora_i18n::tr!("script-queue-object-compiled", compiled = self.compiled, total = self.total).to_string()
                };
                if self.failed > 0 {
                    text.push_str(" · ");
                    text.push_str(&aurora_i18n::tr!("script-queue-object-failed", failed = self.failed));
                }
                text
            }
        }
    }

    fn badge(&self) -> Badge {
        object_badge(&self.listing, self.total, self.done, self.compiled, self.failed)
    }
}

/// The buttons of a node: the prims they act on, the target of their last
/// run and the node's name; `remove`: an object of the tree, with its ✕
/// (a prim of a linkset has Recompile alone, in line with its linkset's).
struct Buttons<'a> {
    prims: Vec<uuid::Uuid>,
    compile: CompileTarget,
    name: &'a str,
    remove: bool,
}

/// A node of the tree: its header (name, how far, the object's buttons
/// when it has them), then, unfolded, `body`. It opens by itself when one
/// of its scripts fails.
#[allow(clippy::too_many_arguments)]
fn node(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: &str,
    name: String,
    t: &Tally,
    buttons: Option<Buttons>,
    lua_scripts: bool,
    events: &mut Vec<QueueEvent>,
    body: impl FnOnce(&mut egui::Ui, &mut Vec<QueueEvent>),
) {
    let id = ui.make_persistent_id("object");
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
    let seen_id = id.with("failed");
    let seen = ui.data(|d| d.get_temp::<usize>(seen_id)).unwrap_or(0);
    if t.failed > seen {
        state.set_open(true);
    }
    ui.data_mut(|d| d.insert_temp(seen_id, t.failed));
    let header = state.show_header(ui, |ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some(b) = &buttons {
                object_buttons(ui, p, id, b, t, lua_scripts, events);
            }
            draw_badge(ui, p, &t.badge()).on_hover_text(t.status());
            let text = RichText::new(name).size(12.5).color(p.ink);
            let text = if buttons.as_ref().is_some_and(|b| b.remove) {
                text.strong()
            } else {
                text
            };
            name_rest(ui, |ui| {
                type_icon(ui, icon, item_icon_color(AT_OBJECT, AT_OBJECT, p));
                ui.add(egui::Label::new(text).truncate())
            });
        });
    });
    header.body(|ui| body(ui, events));
}

/// An object's ✕ and its split Recompile button, right to left.
fn object_buttons(ui: &mut egui::Ui, p: &Palette, id: egui::Id, b: &Buttons, t: &Tally, lua_scripts: bool, events: &mut Vec<QueueEvent>) {
    if b.remove {
        let remove = aurora_i18n::tr!("script-queue-object-remove", object = b.name.to_string());
        if widgets::icon_button(ui, p, "x", &remove, true) {
            events.extend(b.prims.iter().map(|&o| QueueEvent::RemoveObject(o)));
        }
    } else {
        // the ✕'s room, so that Recompile stands under its linkset's
        ui.scope(|ui| {
            ui.set_invisible();
            widgets::icon_button(ui, p, "x", "", false);
        });
    }
    let listing = t.listing();
    let open_id = id.with("menu");
    let open = ui.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
    let (face, arrow) = widgets::split_action_button(ui, p, "object_recompile", "refresh", "", !listing, open, 22.0);
    let tip = if t.retry.is_empty() {
        aurora_i18n::tr!(
            "script-queue-object-recompile",
            object = b.name.to_string(),
            target = short_target(b.compile)
        )
    } else {
        aurora_i18n::tr!(
            "script-queue-object-recompile-failed",
            object = b.name.to_string(),
            target = short_target(b.compile)
        )
    };
    if face.on_hover_text(tip).clicked() {
        // its failures when it has some, else all of it
        let prims = if t.retry.is_empty() { &b.prims } else { &t.retry };
        events.extend(prims.iter().map(|&o| QueueEvent::RecompileObject(o, None)));
    }
    let arrow = arrow.on_hover_text(aurora_i18n::tr!("script-queue-object-target-hint", object = b.name.to_string()));
    let mut picked = None;
    let still_open = target_menu(&arrow, p, b.compile, lua_scripts, |t| picked = Some(t));
    if let Some(target) = picked
        && !listing
    {
        events.extend(b.prims.iter().map(|&o| QueueEvent::RecompileObject(o, Some(target))));
    }
    ui.data_mut(|d| d.insert_temp(open_id, still_open && picked.is_none()));
}

/// The name of an object, with the target of its last run when it is not
/// the window's ("Lamp · Legacy").
fn titled(r: &Recompile, name: &str, compile: CompileTarget) -> String {
    if compile == r.target {
        name.to_string()
    } else {
        format!("{name} · {}", short_target(compile))
    }
}

/// The scripts of a prim, each a row.
fn scripts(ui: &mut egui::Ui, p: &Palette, r: &Recompile, o: &Object, events: &mut Vec<QueueEvent>) {
    for (i, row) in r.object_rows(o.id) {
        ui.push_id(row.id, |ui| script_row(ui, p, r, i, row, events));
    }
}

/// An object alone (a prim of its own, or the one prim of a linkset in
/// the window): its header, then its scripts.
fn object(ui: &mut egui::Ui, p: &Palette, r: &Recompile, o: &Object, lua_scripts: bool, events: &mut Vec<QueueEvent>) {
    let t = tally(r, &[o]);
    let buttons = Buttons {
        prims: vec![o.id],
        compile: o.compile,
        name: &o.name,
        remove: true,
    };
    node(
        ui,
        p,
        item_icon(AT_OBJECT, AT_OBJECT, 0),
        titled(r, &o.name, o.compile),
        &t,
        Some(buttons),
        lua_scripts,
        events,
        |ui, events| scripts(ui, p, r, o, events),
    );
}

/// A linkset of several prims in the window: one object named for its
/// root, its buttons acting on every prim; under it its prims that have
/// scripts, each a node of its own with its own Recompile, or the root's scripts straight under
/// it when no other prim has any.
fn linkset(ui: &mut egui::Ui, p: &Palette, r: &Recompile, prims: &[&Object], lua_scripts: bool, events: &mut Vec<QueueEvent>) {
    let root = prims[0].linkset_id();
    let name = prims
        .iter()
        .find_map(|o| o.linkset.as_ref().map(|(_, n)| n.clone()))
        .or_else(|| prims.iter().find(|o| o.id == root).map(|o| o.name.clone()))
        .unwrap_or_default();
    let t = tally(r, prims);
    // the target of the root's last run, else of the first prim's
    let compile = prims.iter().find(|o| o.id == root).unwrap_or(&prims[0]).compile;
    let buttons = Buttons {
        prims: prims.iter().map(|o| o.id).collect(),
        compile,
        name: &name,
        remove: true,
    };
    // a prim listed without scripts is left out
    let shown: Vec<&Object> = prims
        .iter()
        .copied()
        .filter(|o| !matches!(o.listing, Listing::Listed) || r.object_rows(o.id).next().is_some())
        .collect();
    node(
        ui,
        p,
        item_icon(AT_OBJECT, AT_OBJECT, OBJECT_HAS_MULTIPLE_ITEMS),
        titled(r, &name, compile),
        &t,
        Some(buttons),
        lua_scripts,
        events,
        |ui, events| match shown.as_slice() {
            [o] if o.id == root => scripts(ui, p, r, o, events),
            shown => {
                for o in shown {
                    ui.push_id(o.id, |ui| {
                        let t = tally(r, &[o]);
                        let buttons = Buttons {
                            prims: vec![o.id],
                            compile: o.compile,
                            name: &o.name,
                            remove: false,
                        };
                        node(
                            ui,
                            p,
                            item_icon(AT_OBJECT, AT_OBJECT, 0),
                            titled(r, &o.name, o.compile),
                            &t,
                            Some(buttons),
                            lua_scripts,
                            events,
                            |ui, events| scripts(ui, p, r, o, events),
                        );
                    });
                }
            }
        },
    );
}

/// A script of an object: its name (a click opens it), its result with
/// Copy and Open, then its errors and warnings as text to select.
fn script_row(ui: &mut egui::Ui, p: &Palette, r: &Recompile, i: usize, row: &crate::build::recompile::Row, events: &mut Vec<QueueEvent>) {
    ui.horizontal(|ui| {
        let status = match (&row.outcome, r.step_of(i)) {
            (None, Step::Waiting) => outcome_label(None, row.compile),
            (None, Step::Checking) => aurora_i18n::tr!("script-queue-compile-checking").into(),
            (None, Step::Loading) => aurora_i18n::tr!("script-queue-compile-loading").into(),
            (None, Step::Preprocessing) => aurora_i18n::tr!("script-queue-compile-preprocessing").into(),
            (None, Step::Compiling) => aurora_i18n::tr!("script-queue-compile-compiling").into(),
            (Some(outcome), _) => outcome_label(Some(outcome), row.compile),
        };
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::icon_button(ui, p, "external-link-filled", aurora_i18n::tr!("script-queue-open"), true) {
                events.push(QueueEvent::Open(row.id));
            }
            let copy = row.outcome.is_some();
            if widgets::icon_button(ui, p, "copy-filled", aurora_i18n::tr!("script-queue-copy"), copy) {
                ui.ctx().copy_text(row.text());
            }
            // Copy is narrower than the object's Recompile above it: the
            // statuses stand in one column all the same
            ui.add_space(widgets::split_action_button_fit(ui, "") - ICON_BUTTON);
            draw_badge(ui, p, &script_badge(row.outcome.as_ref(), r.step_of(i))).on_hover_text(status);
            let name = name_rest(ui, |ui| {
                let script = i32::from(AT_LSL_TEXT);
                type_icon(ui, item_icon(script, script, row.flags()), item_icon_color(script, script, p));
                ui.add(
                    egui::Label::new(RichText::new(&row.script).size(12.5).color(p.ink))
                        .truncate()
                        .sense(egui::Sense::click()),
                )
            });
            if name.on_hover_text(aurora_i18n::tr!("script-queue-open")).clicked() {
                events.push(QueueEvent::Open(row.id));
            }
        });
    });
    // the compiler's errors and the preprocessor's warnings, as text that
    // can be selected and copied
    let (errors, warnings): (&[String], &[String]) = match &row.outcome {
        Some(Outcome::Failed { errors, warnings }) => (errors, warnings),
        Some(Outcome::Compiled { warnings } | Outcome::Saved { warnings }) => (&[], warnings),
        _ => (&[], &[]),
    };
    let note = row_note(row.outcome.as_ref(), row.compile);
    if note.is_none() && errors.is_empty() && warnings.is_empty() {
        return;
    }
    // under the name, past the icon
    let margin = egui::Margin {
        left: (TYPE_ICON + TYPE_ICON_GAP) as i8,
        bottom: 4,
        ..egui::Margin::ZERO
    };
    egui::Frame::NONE.inner_margin(margin).show(ui, |ui| {
        if let Some((text, t)) = &note {
            ui.add(
                egui::Label::new(RichText::new(text).size(12.0).color(tone(p, *t)))
                    .selectable(true)
                    .wrap(),
            );
        }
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
}

/// What a script's badge cannot say, written under its row: why it was not
/// saved (an error, a time out) or skipped, or that it failed when the
/// compiler gave no lines. The compiler's own lines follow it.
fn row_note(outcome: Option<&Outcome>, compile: CompileTarget) -> Option<(String, Tone)> {
    let label = || crate::build::recompile::outcome_label(outcome, compile);
    match outcome? {
        Outcome::Error(_) => Some((label(), Tone::Danger)),
        Outcome::Failed { errors, .. } if errors.is_empty() => Some((label(), Tone::Danger)),
        Outcome::Skipped(_) => Some((label(), Tone::Muted)),
        Outcome::Saved { .. } => Some((label(), Tone::Caution)),
        Outcome::Failed { .. } | Outcome::Compiled { .. } => None,
    }
}

/// How a status shows in the tree: an icon or a count in its tone, or a
/// spinner while the work is under way; its words are the tooltip.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Badge {
    Icon(&'static str, Tone),
    /// A count, "2/3", in its tone.
    Count(String, Tone),
    /// The failed scripts of an object: ✕ and their number.
    Failed(usize),
    Spinner,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Success,
    Caution,
    Danger,
    Muted,
}

/// A script's badge: a clock while it waits, a spinner while it is
/// checked, loaded, preprocessed or compiled, then a green check, an amber
/// warning when it compiled with warnings, a red cross when it failed and a
/// grey minus when it was skipped.
fn script_badge(outcome: Option<&Outcome>, step: Step) -> Badge {
    match (outcome, step) {
        (None, Step::Waiting) => Badge::Icon("clock-filled", Tone::Muted),
        (None, _) => Badge::Spinner,
        (Some(Outcome::Compiled { warnings }), _) if warnings.is_empty() => Badge::Icon("circle-check-filled", Tone::Success),
        (Some(Outcome::Compiled { .. } | Outcome::Saved { .. }), _) => Badge::Icon("alert-triangle-filled", Tone::Caution),
        (Some(Outcome::Failed { .. } | Outcome::Error(_)), _) => Badge::Icon("circle-x-filled", Tone::Danger),
        (Some(Outcome::Skipped(_)), _) => Badge::Icon("circle-minus", Tone::Muted),
    }
}

/// An object's badge: a spinner while its contents are listed, "2/3" while
/// its scripts run, then a green check when all compiled, ✕ and the number
/// of the failed ones, or how many compiled when some were skipped.
fn object_badge(listing: &Listing, total: usize, done: usize, compiled: usize, failed: usize) -> Badge {
    match listing {
        Listing::Asked(_) | Listing::Ready(..) | Listing::Stale(_) => Badge::Spinner,
        Listing::Missed => Badge::Icon("alert-triangle-filled", Tone::Danger),
        Listing::Listed if total == 0 => Badge::Icon("circle-minus", Tone::Muted),
        Listing::Listed if failed > 0 => Badge::Failed(failed),
        Listing::Listed if compiled == total => Badge::Icon("circle-check-filled", Tone::Success),
        Listing::Listed if done < total => Badge::Count(format!("{done}/{total}"), Tone::Muted),
        Listing::Listed => Badge::Count(format!("{compiled}/{total}"), Tone::Muted),
    }
}

fn tone(p: &Palette, tone: Tone) -> egui::Color32 {
    match tone {
        Tone::Success => p.success,
        Tone::Caution => p.amber,
        Tone::Danger => p.danger,
        Tone::Muted => p.muted,
    }
}

/// Draw `badge` in a right-to-left row; its response takes the tooltip.
fn draw_badge(ui: &mut egui::Ui, p: &Palette, badge: &Badge) -> egui::Response {
    const SIDE: f32 = 16.0;
    match badge {
        Badge::Icon(icon, t) => badge_icon(ui, p, icon, tone(p, *t), SIDE),
        Badge::Count(text, t) => ui.label(RichText::new(text).size(12.0).color(tone(p, *t))),
        Badge::Failed(n) => {
            let color = p.danger;
            // right to left: the cross in the column of the statuses, the
            // number before it
            let icon = badge_icon(ui, p, "circle-x-filled", color, SIDE);
            icon.union(ui.label(RichText::new(n.to_string()).size(12.0).color(color)))
        }
        Badge::Spinner => {
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(SIDE), egui::Sense::hover());
            egui::Spinner::new().size(SIDE - 2.0).color(p.violet_light).paint_at(ui, rect);
            resp
        }
    }
}

/// The rest of a right-to-left row, from its left edge: a name shortened to
/// the room left.
fn name_rest(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> egui::Response) -> egui::Response {
    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), add).inner
}

/// The icon of an object or a script before its name, as the inventory
/// draws it.
fn type_icon(ui: &mut egui::Ui, icon: &str, color: egui::Color32) {
    ui.spacing_mut().item_spacing.x = TYPE_ICON_GAP;
    status_icon(ui, icon, color, TYPE_ICON);
}

/// The lines of a badge's mark, from the middle of its circle in points.
type Mark = &'static [&'static [(f32, f32)]];

/// The marks of the two results, larger than those cut out of their icons,
/// which are hard to tell at this size.
fn mark(icon: &str) -> Option<Mark> {
    match icon {
        "circle-x-filled" => Some(&[&[(-2.6, -2.6), (2.6, 2.6)], &[(2.6, -2.6), (-2.6, 2.6)]]),
        "circle-check-filled" => Some(&[&[(-3.4, 0.2), (-1.1, 2.5), (3.4, -2.3)]]),
        _ => None,
    }
}

/// The circle of Tabler's filled icons, 10 of their 24 units.
const CIRCLE: f32 = 10.0 / 24.0;
/// The width of a mark's lines.
const MARK_WIDTH: f32 = 1.8;

/// A status: its circle with its mark, or the icon as it is.
fn badge_icon(ui: &mut egui::Ui, p: &Palette, icon: &str, color: egui::Color32, side: f32) -> egui::Response {
    let Some(lines) = mark(icon) else {
        return status_icon(ui, icon, color, side);
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), egui::Sense::hover());
    let painter = ui.painter();
    painter.circle_filled(rect.center(), side * CIRCLE, color);
    // the window's own colour, as if cut out
    let stroke = egui::Stroke::new(MARK_WIDTH, p.panel.to_opaque());
    for line in lines {
        let points = line.iter().map(|&(x, y)| rect.center() + Vec2::new(x, y)).collect();
        painter.add(egui::Shape::line(points, stroke));
    }
    resp
}

/// A status as its icon alone, tinted with its colour.
fn status_icon(ui: &mut egui::Ui, icon: &str, color: egui::Color32, side: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), egui::Sense::hover());
    if let Some(texture) = crate::ui::icons::global(icon) {
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        ui.painter().image(texture.id(), rect, uv, color);
    }
    resp
}

/// The height of a row of the tree, an object's header or one of its
/// scripts: the header's 22 px split button with a point above and below.
const TREE_ROW: f32 = 24.0;

/// The side of `widgets::icon_button`.
const ICON_BUTTON: f32 = 20.0;

/// The side of an object's or a script's icon, as in the Contents tab.
const TYPE_ICON: f32 = 16.0;

/// Between that icon and the name.
const TYPE_ICON_GAP: f32 = 6.0;

/// AT_OBJECT, and IT_OBJECT: the kind whose icon and colour objects have.
const AT_OBJECT: i32 = 6;

/// Between one object (its scripts included) and the next.
const OBJECT_GAP: f32 = 6.0;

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

    /// Moved outside the viewer, then closed by its Close button: each
    /// window forgets it for itself.
    #[test]
    fn closed_by_its_close_button_it_opens_inside_the_next_time() {
        let mut frames = widgets::elide_tests::Frames::new();
        let theme = crate::theme::Theme::default();
        theme.apply(&frames.ctx, 1.0);
        let ctx = frames.ctx.clone();
        let [first, second] = [0, 1].map(|slot| egui::Id::unique(window_id(slot).as_str()));
        for window in [first, second] {
            crate::outside::want(&ctx, window, true);
        }
        crate::outside::set_native(&ctx, second, true);
        let mut queue = ScriptQueue::new(QueueKind::Reset, Vec::new());
        queue.done = true;
        let mut open = true;
        let mut frame = |events, open: &mut bool| {
            frames.run(events, |ui| {
                *open &= show(ui.ctx(), &theme.palette(), 1, &queue, None, false).0;
            })
        };
        let mut texts = Vec::new();
        for _ in 0..8 {
            texts = frame(Vec::new(), &mut open);
        }
        assert!(open && crate::outside::wanted(&ctx, second));
        let label = aurora_i18n::tr!("common-close");
        let close = texts
            .iter()
            .find(|text| text.source == label)
            .expect("the Close button")
            .rect
            .center();
        for pressed in [true, false] {
            frame(
                vec![
                    egui::Event::PointerMoved(close),
                    egui::Event::PointerButton {
                        pos: close,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                &mut open,
            );
        }
        assert!(!open);
        assert!(!crate::outside::wanted(&ctx, second));
        assert!(crate::outside::wanted(&ctx, first), "the first window was not closed");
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
                    drawn(aurora_i18n::tr!("script-queue-compiled")),
                    0,
                    "{case}: a status is its badge, not words"
                );
            },
        );
    }

    /// Linksets: prims (id, name, scripts, whether the first fails) under
    /// the root `prims[0]`, named `root`.
    fn linkset_recompile(prims: &[(u128, &str, u128, bool)]) -> (ScriptQueue, Recompile) {
        use crate::build::recompile::{Candidate, Redo};
        use aurora_net::scripts::ScriptTarget;
        use uuid::Uuid;
        let mut r = Recompile::new(CompileTarget::Mono, Default::default(), Uuid::from_u128(7), "Pip".into());
        let root = Uuid::from_u128(prims[0].0);
        for &(n, name, scripts, _) in prims {
            let id = Uuid::from_u128(n);
            r.queue_object(id, name.into(), CompileTarget::Mono, Redo::All);
            r.set_linkset(id, root, prims[0].1.into());
            let list = (0..scripts)
                .map(|s| Candidate {
                    target: ScriptTarget {
                        object: id,
                        item: Uuid::from_u128(n * 100 + s),
                    },
                    object: name.into(),
                    name: format!("{name} {s}.lsl"),
                    flags: 0,
                    can_edit: true,
                    experiences: false,
                })
                .collect();
            r.listed(id, list);
        }
        r.poll(std::time::Instant::now(), |_| None);
        for &(n, _, scripts, fails) in prims {
            if fails && scripts > 0 {
                let row = r
                    .rows
                    .iter_mut()
                    .find(|row| row.target.object == Uuid::from_u128(n))
                    .expect("its first row");
                row.outcome = Some(Outcome::Failed {
                    errors: vec![format!("(1, 1) : ERROR : in prim {n}")],
                    warnings: vec![],
                });
            }
        }
        (ScriptQueue::new(QueueKind::Compile(CompileTarget::Mono), Vec::new()), r)
    }

    /// A linkset is one object named for its root: its prims with scripts
    /// hang under it (a failing one opened), those without are left out.
    #[test]
    fn a_linkset_hangs_its_prims_with_scripts_under_its_root() {
        crate::ui::widgets::steady_tests::assert_window_steady_at_scales(
            "script_queue",
            &[Vec2::new(540.0, 600.0)],
            &[(1.0, 1.0)],
            || linkset_recompile(&[(10, "HUD", 1, false), (11, "Hanger", 0, false), (12, "Browser", 2, true)]),
            |(queue, r), ctx, p| {
                show(ctx, p, 0, queue, Some(r), true);
            },
            |_, _, case, _, texts| {
                let drawn = |text: &str| texts.iter().filter(|t| t.source == text).count();
                assert_eq!(drawn("HUD"), 2, "{case}: the linkset, then its root prim");
                assert_eq!(drawn("Browser"), 1, "{case}: a child prim with scripts");
                assert_eq!(drawn("Hanger"), 0, "{case}: a prim without scripts is left out");
                assert_eq!(drawn("(1, 1) : ERROR : in prim 12"), 1, "{case}: the failing prim opened");
                assert_eq!(drawn("Browser 1.lsl"), 1, "{case}: its scripts under it");
            },
        );
        // only the root has scripts: they hang straight under the linkset
        crate::ui::widgets::steady_tests::assert_window_steady_at_scales(
            "script_queue",
            &[Vec2::new(540.0, 460.0)],
            &[(1.0, 1.0)],
            || linkset_recompile(&[(20, "Box", 2, true), (21, "Lid", 0, false)]),
            |(queue, r), ctx, p| {
                show(ctx, p, 0, queue, Some(r), true);
            },
            |_, _, case, _, texts| {
                let drawn = |text: &str| texts.iter().filter(|t| t.source == text).count();
                assert_eq!(drawn("Box"), 1, "{case}: the root is not repeated");
                assert_eq!(drawn("Lid"), 0, "{case}: nor a prim without scripts");
                assert_eq!(drawn("Box 1.lsl"), 1, "{case}: the root's scripts under the linkset");
            },
        );
    }

    /// The linkset's buttons act on each of its prims: Recompile on the
    /// failing ones (all when none fails), ✕ on all of them.
    #[test]
    fn a_linkset_tally_counts_every_prim_and_retries_the_failing_ones() {
        let (_, r) = linkset_recompile(&[(10, "HUD", 1, false), (11, "Hanger", 0, false), (12, "Browser", 2, true)]);
        let groups = linksets(&r.objects);
        assert_eq!(groups.len(), 1, "one linkset");
        let t = tally(&r, &groups[0]);
        assert_eq!((t.total, t.done, t.failed), (3, 1, 1));
        assert_eq!(t.retry, vec![uuid::Uuid::from_u128(12)]);
        assert_eq!(t.badge(), Badge::Failed(1));
    }

    /// An object's first script sits as far under its header as the next
    /// script sits under it (the opened door: its header, script 0, script 1).
    #[test]
    fn the_marks_fill_their_circle_and_stay_inside() {
        for icon in ["circle-x-filled", "circle-check-filled"] {
            let points: Vec<_> = mark(icon).expect("drawn").iter().flat_map(|line| line.iter()).collect();
            let far = points.iter().map(|(x, y)| x.hypot(*y)).fold(0.0, f32::max);
            assert!(far + MARK_WIDTH / 2.0 < 16.0 * CIRCLE - 0.5, "{icon}: {far}");
            // the icon's own mark is 4 points wide
            let wide = points.iter().map(|(x, _)| x.abs()).fold(0.0, f32::max) * 2.0;
            assert!(wide > 5.0, "{icon}: {wide}");
        }
        assert!(mark("clock-filled").is_none());
    }

    #[test]
    fn an_object_and_its_scripts_share_one_pitch() {
        crate::ui::widgets::steady_tests::assert_window_steady_at_scales(
            "script_queue",
            &[Vec2::new(540.0, 460.0)],
            &[(1.0, 1.0), (1.0, 1.4)],
            recompile,
            |(queue, r), ctx, p| {
                show(ctx, p, 0, queue, Some(r), true);
            },
            |_, _, case, _, texts| {
                let middle = |text: &str| {
                    texts
                        .iter()
                        .find(|t| t.source == text)
                        .unwrap_or_else(|| panic!("{case}: {text:?} is drawn"))
                        .rect
                        .center()
                        .y
                };
                let (door, first, second) = (middle("Door"), middle("script 0.lsl"), middle("script 1.lsl"));
                assert!(
                    ((first - door) - (second - first)).abs() < 0.5,
                    "{case}: header to first script {}, between scripts {}",
                    first - door,
                    second - first
                );
            },
        );
    }

    /// The errors start under the script's name, not under its icon.
    #[test]
    fn errors_stand_under_the_name_of_their_script() {
        crate::ui::widgets::steady_tests::assert_window_steady_at_scales(
            "script_queue",
            &[Vec2::new(540.0, 460.0)],
            &[(1.0, 1.0), (1.0, 1.4)],
            recompile,
            |(queue, r), ctx, p| {
                show(ctx, p, 0, queue, Some(r), true);
            },
            |_, _, case, _, texts| {
                let left = |text: &str| texts.iter().find(|t| t.source == text).expect("drawn").rect.left();
                let (name, error) = (left("script 1.lsl"), left("(12, 4) : ERROR : Syntax error"));
                assert!((name - error).abs() < 1.5, "{case}: name at {name}, its error at {error}");
            },
        );
    }

    #[test]
    fn the_trees_icons_are_the_inventorys() {
        let script = i32::from(AT_LSL_TEXT);
        for name in [
            item_icon(AT_OBJECT, AT_OBJECT, 0),
            item_icon(AT_OBJECT, AT_OBJECT, OBJECT_HAS_MULTIPLE_ITEMS),
            item_icon(script, script, 0),
            item_icon(script, script, 1),
        ] {
            assert_ne!(name, "Inv_Invalid");
        }
    }

    /// Every state of a script has its own badge, its words in the tooltip.
    #[test]
    fn each_script_state_has_its_badge() {
        let compiled = Outcome::Compiled { warnings: vec![] };
        let warned = Outcome::Compiled {
            warnings: vec!["w".into()],
        };
        let failed = Outcome::Failed {
            errors: vec!["e".into()],
            warnings: vec![],
        };
        let error = Outcome::Error("e".into());
        let skipped = Outcome::Skipped(crate::build::recompile::Skip::Permissions);
        assert_eq!(script_badge(None, Step::Waiting), Badge::Icon("clock-filled", Tone::Muted));
        for step in [Step::Checking, Step::Loading, Step::Preprocessing, Step::Compiling] {
            assert_eq!(script_badge(None, step), Badge::Spinner, "{step:?}");
        }
        assert_eq!(
            script_badge(Some(&compiled), Step::Waiting),
            Badge::Icon("circle-check-filled", Tone::Success)
        );
        assert_eq!(
            script_badge(Some(&warned), Step::Waiting),
            Badge::Icon("alert-triangle-filled", Tone::Caution)
        );
        assert_eq!(
            script_badge(Some(&failed), Step::Waiting),
            Badge::Icon("circle-x-filled", Tone::Danger)
        );
        assert_eq!(
            script_badge(Some(&error), Step::Waiting),
            Badge::Icon("circle-x-filled", Tone::Danger)
        );
        assert_eq!(
            script_badge(Some(&skipped), Step::Waiting),
            Badge::Icon("circle-minus", Tone::Muted)
        );
    }

    /// Under its row, a script says why it was not saved or skipped, and
    /// that it failed when the compiler gave no lines; its lines say the rest.
    #[test]
    fn a_script_that_did_not_compile_says_why_under_its_row() {
        use crate::build::recompile::Skip;
        let note = |o: &Outcome| row_note(Some(o), CompileTarget::Mono);
        assert_eq!(
            note(&Outcome::Error("Upload timed out".into())),
            Some(("Upload timed out".into(), Tone::Danger))
        );
        let bare = Outcome::Failed {
            errors: vec![],
            warnings: vec![],
        };
        assert_eq!(note(&bare).map(|(_, t)| t), Some(Tone::Danger));
        assert_eq!(note(&Outcome::Skipped(Skip::Permissions)).map(|(_, t)| t), Some(Tone::Muted));
        let failed = Outcome::Failed {
            errors: vec!["(12, 4) : ERROR".into()],
            warnings: vec![],
        };
        assert_eq!(note(&failed), None, "its errors are listed");
        assert_eq!(note(&Outcome::Saved { warnings: vec![] }).map(|(_, t)| t), Some(Tone::Caution));
        assert_eq!(note(&Outcome::Compiled { warnings: vec![] }), None);
        assert_eq!(row_note(None, CompileTarget::Mono), None);
    }

    /// An object: a spinner while listed, a count while running, then a
    /// check, the failures, or how many compiled beside skipped ones.
    #[test]
    fn each_object_state_has_its_badge() {
        assert_eq!(
            object_badge(&Listing::Missed, 0, 0, 0, 0),
            Badge::Icon("alert-triangle-filled", Tone::Danger)
        );
        assert_eq!(object_badge(&Listing::Listed, 0, 0, 0, 0), Badge::Icon("circle-minus", Tone::Muted));
        assert_eq!(object_badge(&Listing::Listed, 3, 1, 1, 0), Badge::Count("1/3".into(), Tone::Muted));
        assert_eq!(object_badge(&Listing::Listed, 3, 2, 1, 1), Badge::Failed(1));
        assert_eq!(
            object_badge(&Listing::Listed, 3, 3, 3, 0),
            Badge::Icon("circle-check-filled", Tone::Success)
        );
        assert_eq!(object_badge(&Listing::Listed, 3, 3, 2, 0), Badge::Count("2/3".into(), Tone::Muted));
    }

    /// A closed window forgets its target and whether its menu was open,
    /// so the next window in its slot starts afresh.
    #[test]
    fn a_closed_window_forgets_its_target_menu() {
        let ctx = egui::Context::default();
        let id = target_id(0);
        ctx.data_mut(|d| {
            d.insert_temp(id, (CompileTarget::Mono, CompileTarget::Lsl2));
            d.insert_temp(id.with("open"), true);
        });
        forget_target(&ctx, 0);
        assert!(ctx.data(|d| d.get_temp::<(CompileTarget, CompileTarget)>(id)).is_none());
        assert!(ctx.data(|d| d.get_temp::<bool>(id.with("open"))).is_none());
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
