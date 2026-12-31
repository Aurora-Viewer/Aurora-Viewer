// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/llbutton.cpp, llui/llbutton.h, llui/lllineeditor.cpp,
//   llui/lllineeditor.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! A visible destination for Tab and Shift+Tab, including painter-drawn
//! controls. The Legacy Viewer's LLButton::draw and LLLineEditor::draw
//! (indra/llui/llbutton.cpp, lllineeditor.cpp) outline the focused control.
//! Aurora shows this extra outline after keyboard navigation, until the
//! next pointer press; ordinary mouse focus and text carets keep their look.
//!
//! Observe input only. egui and the widgets still decide what Tab does,
//! which control takes the focus, and whether a text editor inserts a tab.

use std::collections::HashSet;

use egui::{Context, Event, Key, Painter, Rect, Stroke, StrokeKind, TouchPhase, Ui, ViewportId, WidgetRect};

use crate::theme::Palette;

/// Every interface context, including login and native secondary windows,
/// receives this plugin through the theme. Reloading the skin updates the
/// colors without resetting how the user is navigating.
pub fn install(ctx: &Context, palette: &Palette) {
    ctx.add_plugin(KeyboardFocus {
        palette: *palette,
        keyboard: HashSet::new(),
    });
    if let Some(plugin) = ctx.plugin_opt::<KeyboardFocus>() {
        plugin.lock().palette = *palette;
    }
}

/// Turn on the keyboard focus ring for the current viewport (for example
/// after jumping directly to a control via Quick-Jump `Ctrl+/`).
pub fn show_for_viewport(ctx: &Context) {
    let viewport = ctx.viewport_id();
    if let Some(plugin) = ctx.plugin_opt::<KeyboardFocus>() {
        plugin.lock().keyboard.insert(viewport);
    }
}

struct KeyboardFocus {
    palette: Palette,
    keyboard: HashSet<ViewportId>,
}

impl egui::Plugin for KeyboardFocus {
    fn debug_name(&self) -> &'static str {
        "keyboard_focus"
    }

    fn on_begin_pass(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx();
        let viewport = ctx.viewport_id();
        let navigated = ctx.input(|input| {
            let mut navigated = false;
            for event in &input.events {
                match event {
                    Event::Key {
                        key: Key::Tab,
                        pressed: true,
                        modifiers,
                        ..
                    } if !modifiers.alt && !modifiers.ctrl && !modifiers.command => {
                        self.keyboard.insert(viewport);
                        navigated = true;
                    }
                    Event::PointerButton { pressed: true, .. }
                    | Event::Touch {
                        phase: TouchPhase::Start, ..
                    } => {
                        self.keyboard.remove(&viewport);
                    }
                    _ => {}
                }
            }
            navigated
        });
        if navigated {
            // egui applies Shift+Tab's destination at the next pass so that
            // the previous widget receives gained_focus then.
            ctx.request_repaint();
        }
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx();
        if !self.keyboard.contains(&ctx.viewport_id()) || !ctx.input(|input| input.focused) {
            return;
        }
        let Some(id) = ctx.memory(|memory| memory.focused()) else {
            return;
        };
        // Current pass only: read_response also finds last pass's widget,
        // which could belong to a window just closed. Neither inspecting
        // the widget nor drawing its outline may change keyboard focus.
        let Some((widget, parent)) = ctx.viewport(|viewport| {
            let widgets = &viewport.this_pass.widgets;
            let widget = *widgets.get(id)?;
            Some((widget, widgets.get(widget.parent_id).copied()))
        }) else {
            return;
        };
        if !widget.enabled
            || !widget.visible
            || !widget.interact_rect.is_positive()
            || !ctx.memory(|memory| memory.allows_interaction(widget.layer_id))
            || super::menu::is_menu_row(ctx, id)
        {
            return;
        }
        // Prefer outside the control: a thick inside stroke covers glyphs
        // of tight labels, links and text fields. Keep the parent's visible bounds
        // and every side already cut by the control's own clip. The layer
        // still lets covering windows/popups obscure the outline.
        let clip = outline_clip(widget, parent);
        let visible = widget.rect.intersect(clip);
        if !visible.is_positive() {
            return;
        }
        let painter = Painter::new(ctx.clone(), widget.layer_id, clip);
        let radius = ui.visuals().widgets.inactive.corner_radius;
        if clip.left() < widget.rect.left()
            || clip.top() < widget.rect.top()
            || clip.right() > widget.rect.right()
            || clip.bottom() > widget.rect.bottom()
        {
            painter.rect_stroke(widget.rect, radius, Stroke::new(4.0, self.palette.bar), StrokeKind::Outside);
            painter.rect_stroke(widget.rect, radius, Stroke::new(2.0, self.palette.ink), StrokeKind::Outside);
        } else {
            // add_sized/scope can give a control a parent exactly its size.
            // An outside stroke would then be entirely clipped. Keep a thin
            // inset indicator, without the thick backing that covers text,
            // inside the visible portion. This also respects a scroll edge.
            painter.rect_stroke(visible, radius, Stroke::new(1.0, self.palette.ink), StrokeKind::Inside);
        }
    }
}

fn outline_clip(widget: WidgetRect, parent: Option<WidgetRect>) -> Rect {
    let mut clip = parent
        .filter(|parent| parent.layer_id == widget.layer_id && parent.interact_rect.is_positive())
        .map_or(widget.interact_rect, |parent| parent.interact_rect);
    if widget.interact_rect.left() > widget.rect.left() {
        clip.min.x = clip.min.x.max(widget.interact_rect.left());
    }
    if widget.interact_rect.top() > widget.rect.top() {
        clip.min.y = clip.min.y.max(widget.interact_rect.top());
    }
    if widget.interact_rect.right() < widget.rect.right() {
        clip.max.x = clip.max.x.min(widget.interact_rect.right());
    }
    if widget.interact_rect.bottom() < widget.rect.bottom() {
        clip.max.y = clip.max.y.min(widget.interact_rect.bottom());
    }
    clip
}

#[cfg(test)]
mod tests;
