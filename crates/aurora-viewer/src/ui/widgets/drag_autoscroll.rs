// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/llscrollcontainer.cpp, llui/llscrollcontainer.h, llui/lltextbase.cpp,
//   llui/lltextbase.h, llui/lltexteditor.cpp, llui/lltexteditor.h
//     Copyright (C) 2009-2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! A mouse selection held past the edge of a text field's view scrolls it,
//! like LLScrollContainer::autoScroll (indra/llui/llscrollcontainer.cpp),
//! which every LLTextEditor calls while it selects (LLTextEditor::handleHover
//! and handleMouseUp, indra/llui/lltexteditor.cpp). egui 0.37 only scrolls a
//! TextEdit to its cursor after a keyboard change, so a drag never reached
//! the lines outside the view.

/// Within 16 px of an edge, or past it, the view scrolls towards the pointer.
/// `visible` is the text's visible area and `content` the whole laid-out
/// text, both on screen; `horizontal` also scrolls sideways (text without
/// word wrap). The rate starts at 260 px/s and gains 156 px/s every second,
/// up to 1040 px/s: the text editor's scroller (200 and 800 px/s in
/// LLTextBase::LLTextBase, indra/llui/lltextbase.cpp, with
/// AUTO_SCROLL_RATE_ACCEL's 120) made 30% faster, a visible difference asked
/// for in the script editor and kept the same in every text field.
pub(crate) fn drag_autoscroll(ui: &egui::Ui, response: &egui::Response, visible: egui::Rect, content: egui::Rect, horizontal: bool) {
    const MIN_RATE: f32 = 260.0;
    const MAX_RATE: f32 = 1040.0;
    const ACCELERATION: f32 = 156.0;
    const ZONE: f32 = 16.0;
    let rate_id = response.id.with("drag_autoscroll_rate");
    let pointer = response.dragged().then(|| ui.input(|i| i.pointer.interact_pos())).flatten();
    let mut direction = egui::Vec2::ZERO;
    if let Some(pointer) = pointer {
        for axis in [0, 1] {
            if axis == 0 && !horizontal {
                continue;
            }
            let zone = ZONE.min(visible.size()[axis] / 3.0);
            // Content moving down shows what is above the view.
            if pointer[axis] < visible.min[axis] + zone && content.min[axis] < visible.min[axis] - 0.5 {
                direction[axis] = 1.0;
            } else if pointer[axis] > visible.max[axis] - zone && content.max[axis] > visible.max[axis] + 0.5 {
                direction[axis] = -1.0;
            }
        }
    }
    if direction == egui::Vec2::ZERO {
        ui.ctx().data_mut(|d| d.remove::<f32>(rate_id));
        return;
    }
    let dt = ui.input(|i| i.stable_dt).min(0.1);
    let rate = ui.ctx().data_mut(|d| {
        let rate = d.get_temp_mut_or(rate_id, MIN_RATE);
        let now = *rate;
        *rate = (*rate + dt * ACCELERATION).min(MAX_RATE);
        now
    });
    ui.scroll_with_delta_animation(direction * rate * dt, egui::style::ScrollAnimation::none());
    // The pointer may stay still: the next frame extends the selection.
    ui.ctx().request_repaint();
}

/// [`drag_autoscroll`] for a word-wrapped multi-line field, called with the
/// `Ui` it was added to: the field's own rect is its text, and the scroll
/// area around it (the field's, or the window's) is the view. Outside any
/// scroll area nothing scrolls, so that egui's scroll delta, which the next
/// scroll area to end in the frame takes, cannot move an unrelated one.
pub(crate) fn text_drag_autoscroll(ui: &egui::Ui, response: &egui::Response) {
    let visible = ui.clip_rect();
    let scrolls = response.dragged() && ui.stack().iter().any(|frame| frame.kind() == Some(egui::UiKind::ScrollArea));
    drag_autoscroll(ui, response, visible, if scrolls { response.rect } else { visible }, false);
}

/// `ui.add(edit)` for a multi-line field, with [`text_drag_autoscroll`].
pub(crate) fn text_edit(ui: &mut egui::Ui, edit: egui::TextEdit<'_>) -> egui::Response {
    let response = ui.add(edit);
    text_drag_autoscroll(ui, &response);
    response
}

/// `edit.show(ui)` for a multi-line field, with [`text_drag_autoscroll`].
pub(crate) fn text_edit_output(ui: &mut egui::Ui, edit: egui::TextEdit<'_>) -> egui::text_edit::TextEditOutput {
    let output = edit.show(ui);
    text_drag_autoscroll(ui, &output.response);
    output
}
