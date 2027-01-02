// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloatersearchreplace.cpp, newview/llfloatersearchreplace.h
//     Copyright (c) 2010-2013, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Script Ctrl+F belongs to the active editor, including its controls and
//! popups. LLFloaterSearchReplace::handleKeyHere routes through its editor
//! and parent chain; the requested window-wide activation outlives field focus.

use super::{Editors, WINDOW_ID};
use egui::{Id, LayerId};

#[derive(Clone)]
struct Claim {
    layer: LayerId,
    owner: Id,
    frame: u64,
}

#[derive(Clone, Default)]
struct State {
    claims: Vec<Claim>,
    /// Source fields that could complete on Ctrl+Space when last drawn:
    /// the source claims the chord only while it can complete.
    completion: Vec<(Id, u64)>,
    active: Option<Id>,
    keyboard: Option<Id>,
    frame: u64,
}

fn state_id() -> Id {
    Id::unique("script_editor_activation")
}

/// Register the editor, its find controls, or one of its popup menus.
pub(super) fn claim(ctx: &egui::Context, layer: LayerId, owner: Id) {
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ctx.data_mut(|d| {
        let state = d.get_temp_mut_or_default::<State>(state_id());
        state.claims.retain(|c| c.layer != layer && c.frame + 1 >= frame);
        state.claims.push(Claim { layer, owner, frame });
    });
}

fn resolve(ctx: &egui::Context, state: &State) -> Option<Id> {
    if ctx.memory(|m| m.top_modal_layer()).is_some() {
        return None;
    }
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    let owner = |layer| {
        state
            .claims
            .iter()
            .find(|c| c.layer == layer && c.frame + 1 >= frame)
            .map(|c| c.owner)
    };
    // Activation follows clicks, not hovering. A click outside our windows
    // releases the shortcut even if an old text field still has the keyboard.
    if let Some(at) = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten()) {
        return ctx.layer_id_at(at).and_then(owner);
    }
    let keyboard = ctx.memory(|m| m.focused());
    if keyboard != state.keyboard
        && let Some(field) = keyboard
    {
        return ctx.read_response(field).and_then(|r| owner(r.layer_id));
    }
    state.active
}

/// Register a source field that can complete while it has the focus.
pub(super) fn claim_completion(ctx: &egui::Context, owner: Id) {
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ctx.data_mut(|d| {
        let state = d.get_temp_mut_or_default::<State>(state_id());
        state.completion.retain(|(id, claimed)| *id != owner && claimed + 1 >= frame);
        state.completion.push((owner, frame));
    });
}

/// Drop a source's claim at once (the caret left a completable word), so
/// the chord is the viewer's again this frame, not after the tolerance.
pub(super) fn release_completion(ctx: &egui::Context, owner: Id) {
    ctx.data_mut(|d| {
        let state = d.get_temp_mut_or_default::<State>(state_id());
        state.completion.retain(|(id, _)| *id != owner);
    });
}

/// Whether the field with the keyboard focus is a source that claimed
/// Ctrl+Space for completion: a search field or a source that cannot
/// complete leaves the viewer's chord (the texture library) its own.
pub fn completion_source_focused(ctx: &egui::Context) -> bool {
    let state = ctx.data(|d| d.get_temp::<State>(state_id())).unwrap_or_default();
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    let focused = ctx.memory(|m| m.focused());
    focused.is_some_and(|field| state.completion.iter().any(|(id, claimed)| *id == field && claimed + 1 >= frame))
}

/// Used by the app's Ctrl+F arbitration before it runs the viewer shortcut.
pub fn editor_focused(ctx: &egui::Context) -> bool {
    let state = ctx.data(|d| d.get_temp::<State>(state_id())).unwrap_or_default();
    state.frame + 1 >= ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT) && resolve(ctx, &state).is_some()
}

/// Run once after the selected editor handled clicks, before drawing
/// the shared find. Every document keeps its own source field id, so a
/// claim still names its document: Ctrl+F shows that document's tab
/// (the one window expands) and binds Find to it there.
pub(super) fn find(ctx: &egui::Context, editors: &mut Editors) {
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    let owners: Vec<_> = editors
        .documents
        .iter()
        .map(|e| {
            let key = format!("script_editor_{}_{}", e.target.object, e.target.item);
            Id::unique((&key, "source_text"))
        })
        .collect();
    let mut state = ctx.data(|d| d.get_temp::<State>(state_id())).unwrap_or_default();
    state.claims.retain(|c| c.frame + 1 >= frame && owners.contains(&c.owner));
    state.active = resolve(ctx, &state).filter(|id| owners.contains(id));
    state.keyboard = ctx.memory(|m| m.focused());
    state.frame = frame;
    let active = state.active;
    ctx.data_mut(|d| d.insert_temp(state_id(), state));
    if let Some(owner) = active
        && crate::ui::find_shortcut::consume_find(ctx)
        && let Some(index) = owners.iter().position(|id| *id == owner)
        && editors.documents[index].loaded
    {
        egui::Popup::close_all(ctx);
        let target = editors.documents[index].target;
        if editors.single_window {
            crate::ui::widgets::expand_floater(ctx, WINDOW_ID);
            editors.select_tab(target);
        } else {
            let key = format!("script_editor_{}_{}", target.object, target.item);
            crate::ui::widgets::expand_floater(ctx, &key);
            editors.documents[index].raise = true;
        }
        let e = &editors.documents[index];
        let id = if e.tools.processed { owner.with("processed") } else { owner };
        let source: &str = if e.tools.processed { &e.tools.processed_source } else { &e.source };
        editors.panels.search.begin(ctx, owner, id, source);
    }
}
