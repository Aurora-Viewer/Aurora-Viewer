// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/llsearcheditor.cpp, llui/llsearcheditor.h,
//   newview/llviewerfoldertype.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The pieces of the inventory tree that other trees of inventory reuse (the
//! Marketplace listings window): the caret and the type icon of a row, its
//! label, the list frame and its scrolling, the filter field and the outline
//! of a drop target. One look for every inventory tree.

use super::super::icons::Icons;
use super::category::{self, Category};
use crate::theme::Palette;
use egui::Vec2;

/// Row spacing of the tree (compact rows of 20 points).
pub fn spacing(ui: &mut egui::Ui) {
    super::super::widgets::inventory_spacing(ui);
}

/// The room of [`caret`], kept before a folder that has none.
pub const CARET: Vec2 = Vec2::splat(12.0);

/// The open / closed triangle before a folder; clicked to toggle it.
pub fn caret(ui: &mut egui::Ui, p: &Palette, open: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(CARET, egui::Sense::click());
    let c = r.center();
    let pts = if open {
        vec![c + egui::vec2(-4.0, -2.0), c + egui::vec2(4.0, -2.0), c + egui::vec2(0.0, 3.0)]
    } else {
        vec![c + egui::vec2(-2.0, -4.0), c + egui::vec2(3.0, 0.0), c + egui::vec2(-2.0, 4.0)]
    };
    ui.painter().add(egui::Shape::convex_polygon(pts, p.muted, egui::Stroke::NONE));
    resp
}

/// The icon of a folder by its preferred type: a system folder shows its
/// category's symbol (llviewerfoldertype.cpp, see `category`).
pub fn folder_icon(type_default: i32, open: bool) -> &'static str {
    // stock and version folders keep their Legacy names (see `category`)
    if let Some((_, closed, opened)) = category::MARKETPLACE_SUBFOLDERS.iter().find(|(t, _, _)| *t == type_default) {
        return if open { opened } else { closed };
    }
    match type_default {
        14 => "Inv_TrashClosed",
        // FT_MY_SUITCASE (llviewerfoldertype.cpp: Inv_SuitcaseOpen / Closed)
        100 if open => "Inv_SuitcaseOpen",
        100 => "Inv_SuitcaseClosed",
        _ => match Category::of_folder(type_default) {
            Some(category) if open => category.row().open,
            Some(category) => category.row().closed,
            None if open => "Inv_FolderOpen",
            None => "Inv_FolderClosed",
        },
    }
}

/// The type icon of a row: folders in the light accent, items in ink, or
/// `tint` when given (a state the row shows by its icon).
pub fn icon(ui: &mut egui::Ui, icons: &Icons, name: &str, p: &Palette, tint: Option<egui::Color32>) {
    if let Some(t) = icons.get(name) {
        let tint = tint.unwrap_or(if category::is_folder_icon(name) { p.violet_light } else { p.ink });
        // a folder is drawn larger than the 16-point slot, in the row's
        // height; its slot widens to the folder's own width (5/6 of the
        // icon: Tabler's margins) so it keeps its gap to the caret and label
        let size = category::row_icon_size(name, 16.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new((size * 5.0 / 6.0).max(16.0), 16.0), egui::Sense::hover());
        let shown = egui::Rect::from_center_size(rect.center(), Vec2::splat(size));
        let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
        ui.painter().image(t.id(), shown, uv, tint);
    } else {
        ui.add_space(16.0);
    }
}

/// The label of a row: the whole width, selected or not, in the row font.
pub fn label(
    ui: &mut egui::Ui,
    label: egui::text::LayoutJob,
    selected: bool,
    sense: egui::Sense,
    bold_name: Option<std::sync::Arc<egui::Galley>>,
) -> egui::Response {
    let response = super::super::widgets::inventory_item_label(ui, label, selected, sense, bold_name);
    super::super::widgets::reveal_search_selection(ui, &response, selected);
    response
}

/// A name in the row font, for `label`.
pub fn name(name: &str, p: &Palette) -> egui::text::LayoutJob {
    super::super::widgets::name_with_suffix(name, "", font(), p.ink)
}

pub fn font() -> egui::FontId {
    egui::FontId::proportional(13.0)
}

/// The frame the tree scrolls in.
pub fn frame<R>(ui: &mut egui::Ui, p: &Palette, body: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    frame_with(ui, p, ui.visuals().window_corner_radius, body)
}

/// The frame the tree scrolls in, with a square top-left corner: a card
/// that stands directly under a tab strip meets the strip's edge with no
/// notch, where the tabs start.
pub fn frame_flush_top<R>(ui: &mut egui::Ui, p: &Palette, body: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    let mut radius = ui.visuals().window_corner_radius;
    radius.nw = 0;
    frame_with(ui, p, radius, body)
}

fn frame_with<R>(
    ui: &mut egui::Ui,
    p: &Palette,
    radius: egui::CornerRadius,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    egui::Frame::new()
        .fill(p.field.gamma_multiply(0.72))
        .corner_radius(radius)
        .inner_margin(4)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui)
        })
}

pub fn scroll(ui: &mut egui::Ui, height: f32) -> egui::ScrollArea {
    // (egui's own salt: the area keeps its saved offset)
    crate::ui::widgets::scroll_offset::show(ui, egui::ScrollArea::both(), "scroll_area")
        .auto_shrink([false, false])
        .max_width(ui.available_width())
        .max_height(height)
        .min_scrolled_height((height - ui.spacing().scroll.allocated_width()).max(40.0))
}

/// The height left to the list above the one-line footer.
pub fn height(ui: &egui::Ui) -> f32 {
    // One fixed-height footer, including the frame margins and layout spacing.
    // Async messages share this row so fetching never enlarges the floater.
    (ui.available_height() - 58.0).max(40.0)
}

/// The filter field (LLSearchEditor, indra/llui/llsearcheditor.cpp): the
/// clear action inside the field, its text padding kept even before typing.
/// Returns the field and whether the clear action was clicked.
pub fn search_field(
    ui: &mut egui::Ui,
    p: &Palette,
    text: &mut String,
    hint: &str,
    width: f32,
    clear_shown: bool,
    clear_tip: &str,
) -> (egui::Response, bool) {
    let centre = crate::ui::widgets::field_text_margin(ui.ctx(), &egui::TextStyle::Body.resolve(ui.style()));
    let field = ui.add_sized(
        [width, ui.spacing().interact_size.y],
        egui::TextEdit::singleline(text)
            .hint_text(hint)
            .align(egui::Align2::LEFT_CENTER)
            .margin(egui::Margin {
                left: 5,
                right: 28,
                ..centre
            }),
    );
    crate::ui::widgets::select_on_focus(ui, &field, text);
    if !clear_shown {
        return (field, false);
    }
    let rect = egui::Rect::from_center_size(field.rect.right_center() - Vec2::new(14.0, 0.0), Vec2::splat(20.0));
    // Not a Tab stop, like the clear button of LLSearchEditor (`tab_stop(false)`,
    // indra/llui/llsearcheditor.cpp): Tab leaves the field for the next control.
    // `Sense::click()` would make it focusable.
    let clear = ui
        .interact(rect, field.id.with("clear"), egui::Sense::CLICK)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(clear_tip);
    clear.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), clear_tip));
    let color = if clear.hovered() { p.ink } else { p.muted };
    if let Some(icon) = crate::ui::icons::global("x") {
        ui.painter().image(
            icon.id(),
            egui::Rect::from_center_size(rect.center(), Vec2::splat(12.0)),
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            color,
        );
    } else {
        ui.painter().line_segment(
            [rect.center() - Vec2::splat(3.0), rect.center() + Vec2::splat(3.0)],
            egui::Stroke::new(1.0, color),
        );
        ui.painter().line_segment(
            [rect.center() + Vec2::new(-3.0, 3.0), rect.center() + Vec2::new(3.0, -3.0)],
            egui::Stroke::new(1.0, color),
        );
    }
    let clicked = clear.clicked();
    if clicked {
        field.request_focus();
    }
    (field, clicked)
}

/// The outline of a row or a list that cargo hovers: the light accent when
/// it takes the drop, the danger colour when it refuses it.
pub fn drop_outline(ui: &egui::Ui, p: &Palette, rect: egui::Rect, allowed: bool) {
    let color = if allowed { p.violet_light } else { p.danger };
    ui.painter().rect_stroke(
        rect,
        ui.visuals().window_corner_radius,
        egui::Stroke::new(1.0, color),
        egui::StrokeKind::Inside,
    );
}

/// The footer line of a tree window: small text, a message colour.
pub fn status_text(ui: &mut egui::Ui, text: &str, color: egui::Color32) -> egui::Response {
    ui.add(egui::Label::new(egui::RichText::new(text).size(11.0).color(color)).truncate())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &egui::Context, text: &mut String, events: Vec<egui::Event>) -> egui::Response {
        let p = crate::theme::Theme::default().palette();
        let mut field = None;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 240.0))),
                events,
                ..Default::default()
            },
            |ui| {
                field = Some(search_field(ui, &p, text, "Filter", 240.0, !text.is_empty(), "Clear").0);
                let _ = ui.button("Next");
            },
        );
        // No renderer consumes the font atlas in this headless test.
        output.textures_delta.clear();
        field.expect("the field is drawn every frame")
    }

    #[test]
    fn tab_skips_the_filter_clear_action() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut text = String::from("query");
        let mut field = frame(&ctx, &mut text, vec![]);
        for _ in 0..3 {
            field = frame(&ctx, &mut text, vec![]);
        }
        let clear = field.id.with("clear");
        assert!(ctx.read_response(clear).is_some(), "a filled field has a clear action");
        ctx.memory_mut(|m| m.request_focus(field.id));
        frame(&ctx, &mut text, vec![]);
        assert_eq!(ctx.memory(|m| m.focused()), Some(field.id), "the field holds the focus before Tab");
        let tab = egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&ctx, &mut text, vec![tab]);
        for _ in 0..2 {
            frame(&ctx, &mut text, vec![]);
        }
        let focused = ctx.memory(|m| m.focused());
        assert_ne!(focused, Some(clear), "Tab must not stop on the cross");
        assert_ne!(focused, Some(field.id), "Tab leaves the field");
    }
}
