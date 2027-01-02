// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llinventorybridge.cpp, newview/llinventorybridge.h
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Shared hierarchy for floaters: navigation, inset surfaces and summaries.

use super::*;
use egui::AtomExt;

/// The padding around a row's label in the user tree and object contents.
pub(crate) const INVENTORY_LABEL_PADDING: egui::Vec2 = egui::vec2(2.0, 1.0);

/// The user tree and object contents share row density and interaction styling.
pub(crate) fn inventory_spacing(ui: &mut egui::Ui) {
    ui.spacing_mut().item_spacing.y = 1.0;
    ui.spacing_mut().button_padding = INVENTORY_LABEL_PADDING;
    ui.spacing_mut().interact_size.y = 20.0;
}

pub(crate) fn inventory_item_label(
    ui: &mut egui::Ui,
    label: egui::text::LayoutJob,
    selected: bool,
    sense: Sense,
    bold: bool,
) -> egui::Response {
    inventory_item_label_tagged(ui, label, selected, sense, bold, &[])
}

/// `inventory_item_label` with row tags (`paint_row_tag`), such as "Worn"
/// (active) or "Link", each in the room `reserve_row_tag` left in `label`
/// before its character `at`.
///
/// `bold` says the label's first section is a bold name (`embolden`): when
/// the interface font has no semi-bold face, that name is painted a second
/// time, `faux_bold_offset` to the right.
pub(crate) fn inventory_item_label_tagged(
    ui: &mut egui::Ui,
    label: egui::text::LayoutJob,
    selected: bool,
    sense: Sense,
    bold: bool,
    tags: &[(&Palette, &str, usize, bool)],
) -> egui::Response {
    inventory_spacing(ui);
    let bold_name = bold
        .then(|| faux_bold_offset(ui))
        .flatten()
        .and_then(|offset| Some((offset, faux_bold_name(ui, &label)?)));
    let text_id = egui::IdSalt::new("label");
    let galley = (!tags.is_empty()).then(|| ui.fonts_mut(|fonts| fonts.layout_job(label.clone())));
    let tags: Vec<_> = galley
        .iter()
        .flat_map(|galley| {
            tags.iter().map(|&(p, text, at, active)| {
                let x = galley.pos_from_cursor(egui::text::CCursor::new(at)).min.x;
                (p, text, x - row_tag_width(ui, text), active)
            })
        })
        .collect();
    ui.add_sized([ui.available_width(), 20.0], |ui: &mut egui::Ui| {
        let response = egui::Button::selectable(selected, "")
            .left_text(egui::Atom::from(label).atom_id(text_id))
            .wrap_mode(egui::TextWrapMode::Extend)
            .sense(sense)
            .atom_ui(ui);
        // LLItemBridge::getLabelStyle: only the worn name is bold; `label`
        // has it in semi-bold, and `bold_name` is its faux bold second pass
        // when the font has no semi-bold face
        if let Some(((offset, name), rect)) = bold_name.zip(response.rect(text_id)) {
            let color = ui.visuals().text_color();
            ui.painter().galley(rect.min + offset, name, color);
        }
        if let Some(rect) = response.rect(text_id) {
            for (p, text, x, active) in tags {
                paint_row_tag(ui, p, text, active, rect.left() + x, rect.center().y);
            }
        }
        response.response
    })
}

/// The faux bold second pass of `label`'s bold name: its first section, laid
/// out with that section's own format, so that both passes have the same
/// glyphs and advances and only the offset tells them apart (#3624: a copy
/// laid out in the regular face drifted away from the semi-bold name).
fn faux_bold_name(ui: &egui::Ui, label: &egui::text::LayoutJob) -> Option<std::sync::Arc<egui::Galley>> {
    let section = label.sections.first()?;
    let text = label.text.get(section.byte_range.start.0..section.byte_range.end.0)?.to_owned();
    let mut job = egui::text::LayoutJob::single_section(text, section.format.clone());
    job.wrap = label.wrap.clone();
    job.halign = label.halign;
    job.justify = label.justify;
    job.round_output_to_gui = label.round_output_to_gui;
    Some(ui.fonts_mut(|fonts| fonts.layout_job(job)))
}

/// The Tabler caret of something that unfolds: down when open.
pub fn disclosure_caret(open: bool) -> &'static str {
    if open { "caret-down-filled" } else { "caret-right-filled" }
}

/// The Tabler caret of a sorted column: up or down, as the list's arrow
/// pointed.
pub fn sort_caret(up: bool) -> &'static str {
    if up { "caret-up-filled" } else { "caret-down-filled" }
}

/// The width a caret of `paint_glyph` takes after a text of `size`.
pub fn caret_room(size: f32) -> f32 {
    3.0 + size
}

/// A Tabler icon painted `size` wide, centered on `center`.
pub fn paint_glyph(painter: &egui::Painter, name: &str, center: egui::Pos2, size: f32, color: Color32) {
    if let Some(icon) = crate::ui::icons::global(name) {
        let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
        painter.image(icon.id(), egui::Rect::from_center_size(center, Vec2::splat(size)), uv, color);
    }
}

/// The mark of an experimental option: a small amber warning triangle in
/// `rect`, which explains itself on hover ("work in progress"). Used beside
/// the label of a setting that may still change or cost more than expected.
pub fn experimental_mark(ui: &egui::Ui, p: &Palette, rect: egui::Rect, id: egui::Id) -> egui::Response {
    paint_glyph(
        ui.painter(),
        "alert-triangle-filled",
        rect.center(),
        rect.width().min(rect.height()),
        p.amber,
    );
    ui.interact(rect, id, Sense::hover())
        .on_hover_text(aurora_i18n::tr!("ui-experimental-tip"))
}

pub fn glyph(ui: &mut egui::Ui, name: &str, color: Color32, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    if let Some(icon) = crate::ui::icons::global(name) {
        ui.painter().image(
            icon.id(),
            rect,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            color,
        );
    }
}

pub fn navigation(ui: &mut egui::Ui, p: &Palette, icon: &str, label: &str, selected: bool) -> egui::Response {
    navigation_beside(ui, p, icon, label, selected, 0.0)
}

/// A `navigation` entry whose label is cut `room` before its right end,
/// where the caller paints a count: at a large text size the label would
/// run under it.
pub fn navigation_beside(ui: &mut egui::Ui, p: &Palette, icon: &str, label: &str, selected: bool, room: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::click());
    if selected || response.hovered() {
        ui.painter().rect_filled(
            rect,
            ui.visuals().widgets.inactive.corner_radius,
            if selected { p.violet.gamma_multiply(0.24) } else { p.raised },
        );
    }
    if selected {
        ui.painter().vline(
            rect.left() + 1.0,
            rect.top() + 6.0..=rect.bottom() - 6.0,
            Stroke::new(2.0, p.violet),
        );
    }
    if let Some(icon) = crate::ui::icons::global(icon) {
        ui.painter().image(
            icon.id(),
            egui::Rect::from_center_size(rect.left_center() + egui::vec2(17.0, 0.0), Vec2::splat(17.0)),
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            if selected { p.violet_pale } else { p.muted },
        );
    }
    let galley = egui::WidgetText::from(label).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        (rect.width() - 42.0 - room).max(1.0),
        egui::FontId::proportional(12.0),
    );
    super::paint_row_text(
        ui.painter(),
        galley,
        rect.left() + 34.0,
        rect.center().y,
        if selected { p.ink } else { p.muted },
    );
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, label));
    response.on_hover_text(label)
}

/// A `navigation` entry whose label wraps on two lines instead of being
/// cut, with a small `count` at its right end (a share, a number of items).
pub fn navigation_wrapped(ui: &mut egui::Ui, p: &Palette, icon: &str, label: &str, count: Option<&str>, selected: bool) -> egui::Response {
    let width = ui.available_width();
    let count_g = count.map(|c| {
        ui.painter()
            .layout_no_wrap(c.to_owned(), egui::FontId::proportional(11.0), p.muted_dim)
    });
    let count_w = count_g.as_ref().map_or(0.0, |g| g.size().x + 8.0);
    let ink = if selected { p.ink } else { p.muted };
    let mut job = egui::text::LayoutJob::simple(
        label.to_owned(),
        egui::FontId::proportional(12.0),
        ink,
        (width - 42.0 - count_w).max(1.0),
    );
    job.wrap.max_rows = 2;
    let galley = ui.painter().layout_job(job);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, (galley.size().y + 16.0).max(34.0)), Sense::click());
    if selected || response.hovered() {
        ui.painter().rect_filled(
            rect,
            ui.visuals().widgets.inactive.corner_radius,
            if selected { p.violet.gamma_multiply(0.24) } else { p.raised },
        );
    }
    if selected {
        ui.painter().vline(
            rect.left() + 1.0,
            rect.top() + 6.0..=rect.bottom() - 6.0,
            Stroke::new(2.0, p.violet),
        );
    }
    if let Some(icon) = crate::ui::icons::global(icon) {
        ui.painter().image(
            icon.id(),
            egui::Rect::from_center_size(rect.left_center() + egui::vec2(17.0, 0.0), Vec2::splat(17.0)),
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            if selected { p.violet_pale } else { p.muted },
        );
    }
    super::paint_row_text(ui.painter(), galley, rect.left() + 34.0, rect.center().y, ink);
    if let Some(g) = count_g {
        let pos = super::row_text_origin(ui.painter(), &g, rect.right() - 9.0 - g.size().x, rect.center().y);
        ui.painter().galley(pos, g, p.muted_dim);
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, label));
    response
}

pub fn surface<R>(ui: &mut egui::Ui, p: &Palette, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(p.field.gamma_multiply(0.8))
        .stroke(Stroke::new(1.0, p.raised))
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(10)
        .show(ui, body)
        .inner
}

/// What a notice says: a warning (a refusal, an error), or a question the
/// user answers with the buttons of its body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    Warning,
    Question,
}

/// A notice inside a page or a panel: a surface tinted by its kind, with
/// the theme's radius and its icon at the left of `body` (the text, then
/// any buttons below it).
pub fn notice<R>(ui: &mut egui::Ui, p: &Palette, kind: NoticeKind, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let (tint, icon) = match kind {
        NoticeKind::Warning => (p.warn, "alert-triangle-filled"),
        NoticeKind::Question => (p.violet, "info-circle-filled"),
    };
    egui::Frame::new()
        .fill(tint.gamma_multiply(0.16))
        .stroke(Stroke::new(1.0, tint.gamma_multiply(0.75)))
        .corner_radius(ui.visuals().window_corner_radius)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                glyph(ui, icon, tint, 16.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    body(ui)
                })
                .inner
            })
            .inner
        })
        .inner
}

/// Shared presentation of the construction and inventory layout editors.
pub(crate) fn organization_typography(ui: &mut egui::Ui) {
    let style = ui.style_mut();
    for text in [egui::TextStyle::Body, egui::TextStyle::Button, egui::TextStyle::Monospace] {
        if let Some(font) = style.text_styles.get_mut(&text) {
            font.size = 12.0;
        }
    }
    if let Some(font) = style.text_styles.get_mut(&egui::TextStyle::Small) {
        font.size = 11.0;
    }
}

pub(crate) fn organization_section(ui: &mut egui::Ui, p: &Palette, title: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(title).size(13.0).strong().color(p.violet_light));
    ui.add_space(1.0);
}

/// Violet section heading with the unobtrusive close action at its right.
pub(crate) fn organization_header(ui: &mut egui::Ui, p: &Palette, title: &str) -> egui::Response {
    ui.horizontal(|ui| {
        organization_section(ui, p, title);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (rect, response) = ui.allocate_exact_size(Vec2::new(22.0, 24.0), Sense::click());
            if response.hovered() {
                ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.raised);
            }
            paint_glyph(
                ui.painter(),
                "x",
                rect.center(),
                14.0,
                if response.hovered() { p.ink } else { p.muted },
            );
            let title = aurora_i18n::tr!("common-close");
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
            response.on_hover_text(title)
        })
        .inner
    })
    .inner
}

pub(crate) fn organization_drag_preview(ctx: &egui::Context, p: &Palette, id: egui::Id, title: &str) {
    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    if let Some(pos) = ctx.pointer_interact_pos() {
        egui::Area::new(id)
            .order(egui::Order::Tooltip)
            .fixed_pos(pos + egui::vec2(12.0, 12.0))
            .interactable(false)
            .show(ctx, |ui| {
                // This Area is reused for different commands. Its previous
                // short label must not constrain the next label's wrapping.
                ui.set_max_width(ui.spacing().tooltip_width.min(ctx.content_rect().width()));
                overlay(ui, p, egui::Margin::same(6), |ui| {
                    ui.add(egui::Label::new(RichText::new(title).size(12.0).color(p.muted)).wrap());
                });
            });
    }
}

/// A drag grip and outline painted over the existing control geometry.
pub(crate) fn organization_source(ui: &egui::Ui, p: &Palette, rect: egui::Rect, leading: bool, hot: bool) {
    let color = if hot { p.violet_light } else { p.muted_dim };
    ui.painter().rect_stroke(
        rect.shrink(0.5),
        ui.visuals().widgets.inactive.corner_radius,
        Stroke::new(1.0, color),
        egui::StrokeKind::Inside,
    );
    let center = egui::pos2(if leading { rect.left() + 8.0 } else { rect.right() - 8.0 }, rect.center().y);
    let grip = egui::Rect::from_center_size(center, egui::vec2(15.0, 16.0));
    ui.painter()
        .rect_filled(grip, ui.visuals().widgets.inactive.corner_radius, p.raised);
    super::paint_glyph(
        ui.painter(),
        "grip-vertical",
        center,
        12.0,
        if hot { p.violet_light } else { p.muted },
    );
}

/// Every compatible destination stays visible throughout a layout drag.
pub(crate) fn organization_drop_target(ui: &egui::Ui, p: &Palette, rect: egui::Rect, label: Option<&str>, insertion: Option<bool>) {
    let color = p.violet_light;
    if insertion.is_some() {
        ui.painter()
            .rect_filled(rect, ui.visuals().widgets.inactive.corner_radius, p.violet.gamma_multiply(0.25));
    }
    ui.painter().rect_stroke(
        rect,
        ui.visuals().widgets.inactive.corner_radius,
        Stroke::new(1.0, color),
        egui::StrokeKind::Inside,
    );
    if let Some(label) = label {
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(11.0),
            color,
        );
    }
    if let Some(after) = insertion {
        ui.painter().hline(
            rect.x_range(),
            if after { rect.bottom() } else { rect.top() },
            Stroke::new(2.0, color),
        );
    }
}

/// The width of a form row's label column ([`form_row`]).
pub const FORM_LABEL_W: f32 = 112.0;
/// The width of a form row's slider, before its value box.
pub const FORM_SLIDER_W: f32 = 120.0;

/// A label and its controls on one row, the label column [`FORM_LABEL_W`]
/// wide (wider for a long label). When the row is too narrow for a slider
/// and its value box at the active text size, the controls go under the
/// label: the Director's form, shared by the tool windows built like it.
pub fn form_row<R>(ui: &mut egui::Ui, p: &Palette, label: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let mut out = None;
    form_row_dyn(ui, p, label, &mut super::dyn_body(add, &mut out));
    out.expect("form_row_dyn draws the controls on every path")
}

/// `form_row` for every row: one copy, not one per control
/// (`widgets::dyn_body`).
fn form_row_dyn(ui: &mut egui::Ui, p: &Palette, label: &str, add: &mut dyn FnMut(&mut egui::Ui)) {
    let font = super::control_font(ui, 12.5);
    let label_width = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), p.ink)
        .size()
        .x
        .max(FORM_LABEL_W);
    // Leave a slider and its editable value room at the active text size.
    // Shorter fields use the same breakpoint, keeping the form consistent.
    let value_width = ui
        .painter()
        .layout_no_wrap("000.0".to_owned(), egui::TextStyle::Button.resolve(ui.style()), p.ink)
        .size()
        .x
        + ui.spacing().button_padding.x * 2.0;
    let field_width = FORM_SLIDER_W + ui.spacing().item_spacing.x + value_width;
    let label = egui::Label::new(RichText::new(label).font(font).color(p.ink)).wrap();
    if label_width + ui.spacing().item_spacing.x + field_width > ui.available_width() {
        ui.vertical(|ui| {
            ui.add(label);
            ui.horizontal_wrapped(add);
        });
    } else {
        ui.horizontal_top(|ui| {
            ui.add_sized(Vec2::new(label_width, 0.0), label);
            add(ui);
        });
    }
}

pub fn section_header(ui: &mut egui::Ui, p: &Palette, icon: &str, title: &str) {
    ui.horizontal(|ui| {
        glyph(ui, icon, p.violet_light, 17.0);
        ui.label(RichText::new(title).font(super::control_font(ui, 13.0)).strong().color(p.ink));
    });
    ui.add_space(4.0);
}

/// What [`collapsing`] returns: its header row, and the value of the body
/// while the section shows it.
pub struct Collapsing<R> {
    pub header: egui::Response,
    pub body: Option<R>,
}

/// Collapsible section with the header of the interface: a full-width row
/// with a Tabler caret and the section's title, lit like a toolbar pill under
/// the pointer, without a line. The open state and the fold animation are
/// egui's (`CollapsingState`), under the id a stock `CollapsingHeader` gave
/// to the same `id_salt`: what the user left open stays open.
pub fn collapsing<R>(
    ui: &mut egui::Ui,
    p: &Palette,
    id_salt: impl egui::AsIdSalt,
    title: impl Into<egui::WidgetText>,
    default_open: bool,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> Collapsing<R> {
    collapsing_forced(ui, p, id_salt, title, default_open, None, body)
}

/// [`collapsing`] whose state can be imposed for this frame: `Some(true)`
/// opens the section (to reveal something in it), `None` leaves it to the
/// user.
pub fn collapsing_forced<R>(
    ui: &mut egui::Ui,
    p: &Palette,
    id_salt: impl egui::AsIdSalt,
    title: impl Into<egui::WidgetText>,
    default_open: bool,
    open: Option<bool>,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> Collapsing<R> {
    let mut out = None;
    let header = section_dyn(
        ui,
        p,
        egui::IdSalt::new(id_salt),
        title.into(),
        default_open,
        open,
        &mut super::dyn_body(body, &mut out),
    );
    Collapsing { header, body: out }
}

/// `collapsing_forced` for every section: one copy, not one per body
/// (`widgets::dyn_body`). Its header row.
fn section_dyn(
    ui: &mut egui::Ui,
    p: &Palette,
    id_salt: egui::IdSalt,
    title: egui::WidgetText,
    default_open: bool,
    open: Option<bool>,
    body: &mut dyn FnMut(&mut egui::Ui),
) -> egui::Response {
    // One unit with the body under the header, like the stock header: a
    // section can sit in a grid, and its id is the one egui gave it there.
    ui.vertical(|ui| section(ui, p, id_salt, title, default_open, open, body)).inner
}

/// A collapsible section header whose open state is owned by the caller
/// (for lists such as Aurora Places History that store folded sections
/// externally and optionally display a trailing count).
pub fn collapsing_header(
    ui: &mut egui::Ui,
    p: &Palette,
    id: egui::Id,
    title: impl Into<egui::WidgetText>,
    trailing: Option<&str>,
    open: bool,
    interactive: bool,
) -> egui::Response {
    collapsing_header_with(ui, p, id, title.into(), trailing, interactive, |_, _| open)
}

fn collapsing_header_with(
    ui: &mut egui::Ui,
    p: &Palette,
    id: egui::Id,
    title: egui::WidgetText,
    trailing: Option<&str>,
    interactive: bool,
    resolve_open: impl FnOnce(&mut egui::Ui, &mut egui::Response) -> bool,
) -> egui::Response {
    const CARET: f32 = 12.0;
    // a plain title takes the style of the section titles; a caller's own
    // rich text or galley (an outfit's name with its suffix) is kept
    let title = match title {
        egui::WidgetText::Text(text) => RichText::new(text).font(super::control_font(ui, 12.5)).strong().color(p.ink).into(),
        styled => styled,
    };
    let trailing_galley = trailing.filter(|t| !t.is_empty()).map(|t| {
        egui::WidgetText::from(RichText::new(t).font(super::control_font(ui, 11.0)).color(p.muted_dim)).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            f32::INFINITY,
            egui::TextStyle::Button,
        )
    });
    let indent = ui.spacing().indent;
    let width = ui.available_width();
    let reserve_right = trailing_galley.as_ref().map_or(4.0, |g| g.size().x + 14.0);
    let galley = title.into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        (width - indent - reserve_right).max(0.0),
        egui::TextStyle::Button,
    );
    let text_h = trailing_galley
        .as_ref()
        .map_or(galley.size().y, |g| galley.size().y.max(g.size().y));
    let height = ui.spacing().interact_size.y.max(text_h + 4.0);
    let (_, rect) = ui.allocate_space(Vec2::new(width, height));
    let mut header = ui.interact(rect, id, Sense::click());
    let open = resolve_open(ui, &mut header);
    header.widget_info(|| egui::WidgetInfo::labeled(egui::Role::DisclosureTriangle, ui.is_enabled() && interactive, galley.text()));
    if ui.is_rect_visible(rect) {
        let hot = interactive && (header.hovered() || header.has_focus());
        if hot {
            ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.raised);
        }
        let caret = if open { "caret-down-filled" } else { "caret-right-filled" };
        if let Some(icon) = crate::ui::icons::global(caret) {
            ui.painter().image(
                icon.id(),
                egui::Rect::from_center_size(egui::pos2(rect.left() + indent / 2.0, rect.center().y), Vec2::splat(CARET)),
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                if hot { p.ink } else { p.muted },
            );
        }
        let text = super::row_text_origin(ui.painter(), &galley, rect.left() + indent, rect.center().y);
        ui.painter().galley(text, galley, p.ink);
        if let Some(trailing) = trailing_galley {
            let pos = super::row_text_origin(ui.painter(), &trailing, rect.right() - 10.0 - trailing.size().x, rect.center().y);
            ui.painter().galley(pos, trailing, p.muted_dim);
        }
    }
    header
}

fn section(
    ui: &mut egui::Ui,
    p: &Palette,
    id_salt: egui::IdSalt,
    title: egui::WidgetText,
    default_open: bool,
    open: Option<bool>,
    body: &mut dyn FnMut(&mut egui::Ui),
) -> egui::Response {
    let id = ui.make_persistent_id(id_salt);
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, default_open);
    let header = collapsing_header_with(ui, p, id, title, None, true, |ui, header| {
        if let Some(open) = open {
            if open != state.is_open() {
                state.toggle(ui);
                header.mark_changed();
            }
            if super::search_cleared(ui) {
                ui.ctx().animate_bool_with_time(id, open, 0.0);
            }
        } else if header.clicked() {
            state.toggle(ui);
            header.mark_changed();
        }
        state.is_open()
    });
    state.show_body_indented(&header, ui, body);
    header
}

pub fn stat(ui: &mut egui::Ui, p: &Palette, label: &str, value: &str) {
    ui.vertical(|ui| {
        ui.label(RichText::new(label).size(11.0).color(p.muted));
        ui.add(egui::Label::new(RichText::new(value).size(15.0).strong().color(p.ink)).truncate())
            .on_hover_text(value);
    });
}

/// Title icon of a window, from its id: the icon its function has in the
/// toolbar and the menus. A window opened by another one (a picker, a tool of
/// the script editor) is named after its owner: its own function comes first.
pub(super) fn window_icon(id: &str) -> &'static str {
    // both poser windows, the compact one included
    if id == "poser" || id == "poser-compact" {
        return "wand";
    }
    if id.starts_with("poser-") {
        return "adjustments-filled";
    }
    if id.contains("avatar_picker") || id.starts_with("inventory_share") {
        return "users-group";
    }
    if id.contains("color_picker") {
        return "palette-filled";
    }
    if id.starts_with("notecard") {
        return "file-text-filled";
    }
    if id.starts_with("inventory") {
        return "folder-filled";
    }
    if id.starts_with("profile") {
        return "user-filled";
    }
    if id.starts_with("bug_report") {
        return "bug-filled";
    }
    if id.starts_with("texture_library") || id.starts_with("resource_preview_") {
        return "stack-2-filled";
    }
    if id.contains("texture") || id.contains("thumbnail") || id == "link_preview_image" {
        return "photo-filled";
    }
    // the tools of a script editor carry its egui id and their own suffix
    if id == super::super::area_search::WINDOW {
        return "radar-2";
    }
    if id.ends_with("_search") {
        return "search-filled";
    }
    if id.ends_with("_help") {
        return "help-circle-filled";
    }
    if id.ends_with("_library") {
        return "library-filled";
    }
    if id.contains("script") || id.ends_with("_goto") || id.ends_with("_revert") || id.ends_with("_file_conflict") {
        return "code";
    }
    // before the places: "marketplace" holds "place"
    if id == super::super::marketplace::WINDOW {
        return "building-store";
    }
    if id == super::super::marketplace_listings::WINDOW || id == "marketplace_validation" {
        return "tag-filled";
    }
    if id == super::super::region::WINDOW {
        return "building-castle";
    }
    if id == super::super::owned_land::WINDOW {
        return "map";
    }
    if id.contains("place") || id.contains("land") {
        return "map-pin-filled";
    }
    if id.starts_with("ao") {
        return "man-filled";
    }
    if id.starts_with("build_tools") {
        return "box";
    }
    // One window per contents item: task_item_props_<object>_<item>.
    if id.starts_with("task_item_props") {
        return "file-info-filled";
    }
    // One window per group: group_profile-<group>, group_invite-<group>.
    if id.starts_with("group_profile-") {
        return "users-group";
    }
    if id.starts_with("group_invite-") {
        return "user-plus";
    }
    if id == super::super::animation_explorer::WINDOW {
        return "run";
    }
    match id {
        "appearance" | "appearance_item_profile" => "shirt-filled",
        "conversations" | "contacts" => "messages-filled",
        "chat_history" => "history",
        // the toolbar's conversation_log command
        "conversation_log" => "file-text-filled",
        "people" | "group_picker" | "group_profile" | "contact_set_config" => "users-group",
        "group_invite_choice" => "user-plus",
        "group_titles" => "tags-filled",
        "region_tracker" => "location-filled",
        "wearable_favorites" => "hanger-2-filled",
        "search" => "search-filled",
        "options" => "settings-filled",
        "worldmap" | "minimap" => "map",
        "beacons" => "radar-filled",
        "inspect" => "scan-eye",
        "environment_selector" | "personal_lighting" => "sun-filled",
        "perf" | "performance" => "gauge-filled",
        "photo" | "photo_classic" => "camera-filled",
        // the button of the Avatar Studio's bar
        "studio_lights" => "bulb-filled",
        "controls" | "camera_controls" | "camera_controls_small" => "video-filled",
        "director" => "movie",
        "second_camera" => "device-cctv-filled",
        "movement_controls" => "walk",
        "camera_position" => "adjustments-horizontal-filled",
        "display_name" => "id-filled",
        "object_purchase" => "shopping-cart-filled",
        "object_payment" | "buy_currency" | "pay" | "pay_classic" => "coin-filled",
        "money_tracker" | "money_tracker_legacy" => "receipt-filled",
        "object_contents" => "package",
        "object_weights" => "box",
        "build_options" => "adjustments-filled",
        "media_settings" => "device-tv-filled",
        "bulk_perms" => "lock-filled",
        "region_restarting" => "alert-triangle-filled",
        "asset_imports_v3" | "asset_imports_v4" | "asset_imports_v5" | "asset_imports_v6" | "import_launcher" => "file-upload-filled",
        "import_textures" => "photo-filled",
        "import_sounds" => "file-music-filled",
        "import_animations" => "run",
        "import_materials" => "droplet-filled",
        "import_meshes" => "cube-3d-sphere",
        // LiveMesh: its toolbar button's icon, never the Blender mark (that
        // one is for a Blender connection)
        "blender_live" => "cube-3d-sphere",
        "import_local" => "eye-filled",
        "import_settings" => "settings-filled",
        "toolbar_editor" => "layout-bottombar-filled",
        "particle_editor" => "sparkles-filled",
        _ => "layout-grid-filled",
    }
}

/// Reserve a drawing slot before the content, then resolve its exact bounds
/// after layout. The opaque skin remains available with panel_alpha = 255.
pub(crate) fn finish_glass(painter: &egui::Painter, slot: egui::layers::ShapeIdx, rect: egui::Rect, p: &Palette, radius: f32) {
    finish_glass_faded(painter, slot, rect, p, radius, 1.0);
}

/// `finish_glass` of a see-through window (`ui::surface_opacity`).
pub(crate) fn finish_glass_faded(
    painter: &egui::Painter,
    slot: egui::layers::ShapeIdx,
    rect: egui::Rect,
    p: &Palette,
    radius: f32,
    opacity: f32,
) {
    if p.panel_alpha < 255 {
        painter.set(slot, faded_glass(rect.shrink(1.0), radius, p.panel, p.panel_alpha, opacity));
    }
}

/// The blur and the tint of `color` at `opacity` of a surface's own alpha.
fn faded_glass(rect: egui::Rect, radius: f32, color: Color32, alpha: u8, opacity: f32) -> egui::Shape {
    let (blur, alpha) = crate::ui::surface_opacity::glass(alpha, opacity);
    let tint = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha);
    match blur {
        Some(blur) => aurora_render::glass_panel_faded(rect, radius, tint, blur),
        None => egui::Shape::rect_filled(rect, radius, tint),
    }
}

/// Glass of the top and bottom bars: the windows' blur under the `bar` color.
pub(crate) fn finish_bar_glass(painter: &egui::Painter, slot: egui::layers::ShapeIdx, rect: egui::Rect, p: &Palette) {
    let opacity = crate::ui::surface_opacity::bars();
    crate::ui::surface_opacity::fade_after(painter.ctx(), painter.layer_id(), slot, p, opacity);
    if p.panel_alpha < 255 {
        painter
            .with_clip_rect(rect)
            .set(slot, faded_glass(rect, 0.0, p.bar, p.panel_alpha, opacity));
    }
}

/// Surface of a glass island of the Aurora bars (`ui/bars/islands.rs`):
/// the windows' shadow, the blur they share under the `bar` colour, a
/// hairline border, the windows' corners. The islands are a shade lighter
/// than the full-width bars (80 % of the colour where the bars and windows
/// have 90 %), as in the mockup the human validated. An opaque skin
/// (panel_alpha = 255) gets a plain face.
pub(crate) fn island_shape(ctx: &egui::Context, p: &Palette, rect: egui::Rect) -> egui::Shape {
    let visuals = &ctx.global_style().visuals;
    let radius = visuals.window_corner_radius;
    let opacity = crate::ui::surface_opacity::bars();
    let shadow = egui::Shadow {
        color: visuals.window_shadow.color.gamma_multiply(opacity),
        ..visuals.window_shadow
    }
    .as_shape(rect, radius);
    let border = island_border(p);
    let face = if p.panel_alpha < 255 {
        faded_glass(rect.shrink(1.0), f32::from(radius.nw), p.bar, island_alpha(p), opacity)
    } else {
        egui::Shape::rect_filled(rect, radius, p.bar.gamma_multiply(opacity))
    };
    egui::Shape::Vec(vec![
        shadow.into(),
        face,
        egui::Shape::rect_stroke(rect, radius, border, egui::StrokeKind::Inside),
    ])
}

/// The islands' tint against the bars' (0.80 / 0.90).
const ISLAND_TINT: f32 = 0.8 / 0.9;

/// The alpha of an island's tint (an opaque skin keeps its own).
pub(crate) fn island_alpha(p: &Palette) -> u8 {
    if p.panel_alpha < 255 {
        (f32::from(p.panel_alpha) * ISLAND_TINT).round() as u8
    } else {
        p.panel_alpha
    }
}

/// An island's hairline border.
pub(crate) fn island_border(p: &Palette) -> Stroke {
    super::border_stroke(p, Stroke::new(1.0, p.ink.gamma_multiply(0.07)))
}

/// Content-sized island sharing the top bars' glass and vertical inset,
/// with room for the first and last labels at its sides.
pub(crate) fn island<R>(ui: &mut egui::Ui, p: &Palette, body: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    let slot = ui.painter().add(egui::Shape::Noop);
    let response = egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(10, super::super::bars::islands::PAD as i8))
        .show(ui, body);
    ui.painter().set(slot, island_shape(ui.ctx(), p, response.response.rect));
    response
}

/// Frame of a panel drawn outside a window (toasts, drop-down panels, the
/// login cards): the windows' tint, border, corners and shadow.
pub(crate) fn overlay_frame(ctx: &egui::Context, p: &Palette) -> egui::Frame {
    let visuals = &ctx.global_style().visuals;
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(
            p.panel.r(),
            p.panel.g(),
            p.panel.b(),
            p.panel_alpha,
        ))
        .stroke(super::border_stroke(p, Stroke::new(1.0, p.muted_dim.gamma_multiply(0.6))))
        .corner_radius(visuals.window_corner_radius)
        .shadow(visuals.window_shadow)
}

/// A laid-out world label, using the overlay's border, shadow and corners.
/// A lighter tint exposes the scene blur; shading keeps text legible against
/// bright skies, as on avatar name plates. Opaque skins keep their surface.
pub(crate) fn paint_world_label(painter: &egui::Painter, p: &Palette, rect: egui::Rect) {
    let mut frame = overlay_frame(painter.ctx(), p);
    let glass = p.panel_alpha < 255;
    if glass {
        frame.fill = Color32::from_rgba_unmultiplied(p.panel.r(), p.panel.g(), p.panel.b(), (f32::from(p.panel_alpha) * 0.65) as u8);
    }
    painter.add(frame.paint(rect));
    if glass {
        let radius = f32::from(frame.corner_radius.nw);
        let inner = rect.shrink(1.0);
        painter.add(aurora_render::glass_region(inner, radius, 1.0, 0.65));
        painter.rect_filled(inner, frame.corner_radius, frame.fill);
    }
}

/// `overlay_frame` over the windows' blur of the world behind it.
pub(crate) fn overlay<R>(
    ui: &mut egui::Ui,
    p: &Palette,
    margin: egui::Margin,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let mut out = None;
    let response = overlay_dyn(ui, p, margin, &mut super::dyn_body(body, &mut out));
    egui::InnerResponse::new(out.expect("overlay_dyn draws its body"), response)
}

/// `overlay` for every panel: one copy, not one per body
/// (`widgets::dyn_body`). The panel's response.
fn overlay_dyn(ui: &mut egui::Ui, p: &Palette, margin: egui::Margin, body: &mut dyn FnMut(&mut egui::Ui)) -> egui::Response {
    let mut glass_slot = None;
    let response = overlay_frame(ui.ctx(), p).inner_margin(margin).show(ui, |ui| {
        glass_slot = Some((ui.painter().clone(), ui.painter().add(egui::Shape::Noop)));
        body(ui);
    });
    if let Some((painter, slot)) = glass_slot {
        let radius = f32::from(ui.ctx().global_style().visuals.window_corner_radius.nw);
        finish_glass(&painter, slot, response.response.rect, p, radius);
    }
    response.response
}

/// What a modal's glass shows under its tint, besides the world: the glass
/// samples a blur of the world alone, taken before the interface is drawn,
/// so a dialog over a full-window picture (the photo reel's quick view) would
/// show the world where the picture is. The shade over the world, and the
/// picture, in a small texture so that it reads as blurred, on its place.
#[derive(Clone, Copy)]
pub struct ModalGround {
    pub shade: Color32,
    pub picture: Option<(egui::TextureId, egui::Rect)>,
}

impl ModalGround {
    fn id() -> egui::Id {
        egui::Id::unique("modal_ground")
    }

    /// For the modals of this frame, drawn after this call.
    pub fn set(self, ctx: &egui::Context) {
        let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
        ctx.data_mut(|d| d.insert_temp(Self::id(), (frame, self)));
    }

    fn current(ctx: &egui::Context) -> Option<Self> {
        let (frame, ground) = ctx.data(|d| d.get_temp::<(u64, Self)>(Self::id()))?;
        (frame == ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT)).then_some(ground)
    }

    /// The shapes for a modal on `rect`: the part of the picture under it.
    fn shapes(&self, rect: egui::Rect, radius: f32) -> Vec<egui::Shape> {
        let mut shapes = vec![egui::Shape::rect_filled(rect, radius, self.shade)];
        if let Some((texture, picture)) = self.picture {
            let part = rect.intersect(picture);
            if part.is_positive() {
                let at = |p: egui::Pos2| ((p - picture.min) / picture.size()).to_pos2();
                let uv = egui::Rect::from_min_max(at(part.min), at(part.max));
                shapes.push(
                    egui::epaint::RectShape::filled(part, radius, super::PICTURE_TINT)
                        .with_texture(texture, uv)
                        .into(),
                );
            }
        }
        shapes
    }
}

/// Modal dialogs use the same surface and spacing as regular windows. Enter
/// clicks their main button and their first text field takes the focus
/// (`modal_keys`).
/// The egui modal, the login glass, whether it can be dragged, and whether it
/// opens by itself.
pub struct Modal(egui::Modal, Option<(Palette, f32)>, bool, bool);

impl Modal {
    pub fn new(id: egui::Id) -> Self {
        Self(egui::Modal::new(id), None, false, false)
    }
    /// For a modal that blurs what is behind it (`aurora_render::blurred_backdrop`)
    /// instead of dimming it.
    pub fn transparent_backdrop(self) -> Self {
        Self(self.0.backdrop_color(Color32::TRANSPARENT), self.1, self.2, self.3)
    }

    /// Login glass includes the sky and account cards, drawn below the modal.
    pub fn login_surface(mut self, p: &Palette) -> Self {
        self.1 = Some((*p, super::super::aurora_bg::LOGIN_TINT));
        if p.panel_alpha < 255 {
            self.0 = self.0.backdrop_color(Color32::TRANSPARENT);
        }
        self
    }

    /// A modal that can be dragged by its free space (its margins, title and
    /// labels; its own controls keep their drags), kept on the screen. It
    /// opens centred, then where it was last dropped (human request,
    /// 2026-12-03, for the import image preview). egui's modal senses drags
    /// over its whole frame, so its area cannot be `movable`: the drag moves
    /// the anchor's offset instead.
    pub fn movable(self) -> Self {
        Self(self.0, self.1, true, self.3)
    }

    /// A dialog that opens by itself, perhaps while the user types: it takes
    /// no answer from the keyboard for its first half second (`modal_keys`).
    pub fn unasked(mut self) -> Self {
        self.3 = true;
        self
    }

    /// A denser tint for editors with many fields, keeping the skin's glass.
    pub fn stronger_tint(mut self) -> Self {
        if let Some((_, tint)) = &mut self.1 {
            *tint = 0.78;
        }
        self
    }

    /// Asked from a window outside the viewer's (the focus there when it
    /// opened), it is drawn over that window, in a pass of its own on
    /// that window's events (`outside::modal_window`); otherwise where it
    /// is asked. The prompts over the whole viewer (the login screen's,
    /// and those over a blurred viewer: quit, update, media pack) stay in
    /// the viewer's window, whose pass holds their backdrop and keys.
    pub fn show<T>(self, ctx: &egui::Context, body: impl FnOnce(&mut egui::Ui) -> T) -> egui::ModalResponse<T> {
        let mut out = None;
        let shown = self.show_dyn(ctx, &mut super::dyn_body(body, &mut out));
        egui::ModalResponse {
            response: shown.response,
            backdrop_response: shown.backdrop_response,
            // (egui's `Modal::show` draws its content at every pass)
            inner: out.expect("a modal draws its body"),
            is_top_modal: shown.is_top_modal,
            any_popup_open: shown.any_popup_open,
        }
    }

    /// `show` for every dialog: one copy, not one per body
    /// (`widgets::dyn_body`).
    fn show_dyn(self, ctx: &egui::Context, body: &mut dyn FnMut(&mut egui::Ui)) -> egui::ModalResponse<()> {
        let of_viewer = self.1.is_some() || self.0.backdrop_color == Color32::TRANSPARENT;
        let window = if of_viewer {
            None
        } else {
            crate::outside::modal_window(ctx, self.0.area.layer().id)
        };
        let Some(window) = window else {
            return self.show_here(ctx, body);
        };
        let viewport = crate::outside::overlay(ctx, window);
        let mut once = Some(self);
        let shown = ctx.show_viewport_immediate(viewport, egui::ViewportBuilder::default(), |ui, _| {
            once.take().map(|modal| modal.show_here(ui.ctx(), &mut *body))
        });
        shown.expect("an immediate viewport runs its pass once")
    }

    fn show_here(self, ctx: &egui::Context, body: &mut dyn FnMut(&mut egui::Ui)) -> egui::ModalResponse<()> {
        let layer = self.0.area.layer();
        let (offset_id, rect_id) = (layer.id.with("modal_offset"), layer.id.with("modal_rect"));
        let mut modal = self.0;
        let movable = self.2;
        if movable {
            let offset = ctx.data(|d| d.get_temp::<Vec2>(offset_id)).unwrap_or_default();
            modal = modal.area(egui::Modal::default_area(layer.id).anchor(egui::Align2::CENTER_CENTER, offset));
        }
        // Theme supplies skin colors and radii; per-modal frames remain local.
        let mut frame = egui::Frame::popup(&ctx.global_style())
            .inner_margin(18)
            .corner_radius(ctx.global_style().visuals.window_corner_radius);
        if let Some((p, tint)) = self.1.filter(|(p, _)| p.panel_alpha < 255) {
            // The world sampler cannot include egui cards. The existing modal
            // backdrop blurs lower UI layers on the GPU before drawing this frame.
            aurora_render::blurred_backdrop(ctx, layer);
            frame.fill = Color32::from_rgba_unmultiplied(p.panel.r(), p.panel.g(), p.panel.b(), (f32::from(p.panel_alpha) * tint) as u8);
        }
        let mut glass_slot = None;
        let keys = super::modal_keys::begin(ctx, layer, self.3);
        let response = modal.frame(frame).show(ctx, |ui| {
            // made before the contents: their own widgets keep their drags
            if movable && let Some(rect) = ctx.data(|d| d.get_temp::<egui::Rect>(rect_id)) {
                let drag = ui.interact(rect, layer.id.with("modal_drag"), egui::Sense::drag());
                let start_id = layer.id.with("modal_drag_start");
                if drag.drag_started() {
                    let offset = ctx.data(|d| d.get_temp::<Vec2>(offset_id)).unwrap_or_default();
                    ctx.data_mut(|d| d.insert_temp(start_id, offset));
                }
                if drag.dragged() {
                    // from where it was grabbed, by the whole drag: stopped at
                    // an edge, it comes back under the cursor only when the
                    // cursor does. Read before the data lock: the delta takes
                    // the context's.
                    let room = ((ctx.content_rect().size() - rect.size()) / 2.0).max(Vec2::ZERO);
                    let moved = drag.total_drag_delta().unwrap_or_default();
                    ctx.data_mut(|d| {
                        let start = d.get_temp::<Vec2>(start_id).unwrap_or_default();
                        d.insert_temp(offset_id, (start + moved).clamp(-room, room));
                    });
                    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                    // a modal never leaves the viewer: the cursor stays in
                    // its window, as for a window dragged by its title
                    // (app/window_drag_cursor.rs)
                    super::super::layout::window_dragged(ctx);
                }
            }
            glass_slot = Some((ui.painter().clone(), ui.painter().add(egui::Shape::Noop)));
            body(ui);
        });
        super::modal_keys::end(ctx, keys);
        if movable {
            ctx.data_mut(|d| d.insert_temp(rect_id, response.response.rect));
        }
        if let Some((painter, slot)) = glass_slot {
            let style = ctx.global_style();
            if self.1.is_none() && style.visuals.window_fill.a() < 255 {
                let rect = response.response.rect.shrink(1.0);
                let radius = f32::from(style.visuals.window_corner_radius.nw);
                let mut shapes = vec![aurora_render::glass_region(rect, radius, 1.0, 1.0)];
                if let Some(ground) = ModalGround::current(ctx) {
                    shapes.extend(ground.shapes(rect, radius));
                }
                shapes.push(egui::Shape::rect_filled(rect, radius, style.visuals.window_fill));
                painter.set(slot, egui::Shape::Vec(shapes));
            }
        }
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #3624: a worn row's faux bold second pass is the name exactly as the
    /// label lays it out (same format, same advances), one offset to the
    /// right, whatever the display scale.
    #[test]
    fn a_worn_row_faux_bold_pass_matches_the_bold_name() {
        fn collect<'a>(shape: &'a egui::Shape, name: &str, out: &mut Vec<&'a egui::epaint::TextShape>) {
            match shape {
                egui::Shape::Text(text) if text.galley.text().starts_with(name) => out.push(text),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, name, out)),
                _ => {}
            }
        }
        let name = "Jane Doe's worn jacket (Legacy fitted) v2.6";
        for ppp in [0.75, 0.9, 1.0, 1.25, 1.5, 2.0] {
            let ctx = egui::Context::default();
            ctx.set_pixels_per_point(ppp);
            crate::theme::Theme::default().apply(&ctx, ppp);
            assert!(!crate::ui::fonts::has_semibold(&ctx), "fresh context uses faux bold at {ppp}");
            let p = crate::theme::Theme::default().palette();
            let mut offset = Vec2::ZERO;
            let mut output = egui::FullOutput::default();
            for _ in 0..2 {
                output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(800.0, 400.0))),
                        ..Default::default()
                    },
                    |ui| {
                        offset = faux_bold_offset(ui).expect("faux bold");
                        // built as inventory::item_row builds a worn item's label
                        let mut label = name_with_suffix(name, "", egui::FontId::proportional(13.0), p.ink);
                        embolden(ui, &mut label.sections[0].format);
                        let at = reserve_row_tag(ui, &mut label, "Worn", &p);
                        label.append(" C M T", 0.0, egui::TextFormat::simple(egui::FontId::proportional(12.0), p.muted));
                        inventory_item_label_tagged(ui, label, false, Sense::click(), true, &[(&p, "Worn", at, true)]);
                    },
                );
                // Headless tests do not submit texture uploads to a renderer.
                output.textures_delta.clear();
            }
            let mut texts = Vec::new();
            for shape in &output.shapes {
                collect(&shape.shape, name, &mut texts);
            }
            assert_eq!(texts.len(), 2, "the label and its faux bold pass at {ppp}");
            let (label, bold) = if texts[0].galley.text() == name {
                (texts[1], texts[0])
            } else {
                (texts[0], texts[1])
            };
            assert_eq!(bold.galley.text(), name, "the second pass is the name only at {ppp}");
            assert_ne!(label.galley.text(), name, "the label keeps its tag room and rights at {ppp}");
            assert_eq!(
                bold.galley.job.sections[0].format, label.galley.job.sections[0].format,
                "both passes use the bold name's format at {ppp}"
            );
            // every character starts at the same advance (the label's next
            // section opens with the tag's room, past the name's end)
            for i in 0..name.chars().count() {
                let a = label.galley.pos_from_cursor(egui::text::CCursor::new(i)).min.x;
                let b = bold.galley.pos_from_cursor(egui::text::CCursor::new(i)).min.x;
                assert!((a - b).abs() < 0.001, "character {i} at the same advance at {ppp}: {a} vs {b}");
            }
            assert!(
                ((bold.pos.x - label.pos.x) - offset.x).abs() < 0.001,
                "one faux bold offset apart at {ppp}"
            );
            assert!((bold.pos.y - label.pos.y).abs() < 0.001, "same baseline at {ppp}");
        }
    }

    /// #5102: a worn link's two tags (Link, then Worn, as `rows::row_tags`
    /// orders them) are painted in their own reserved room, left to right
    /// after the name, without overlapping each other or the name.
    #[test]
    fn two_row_tags_paint_in_order_after_the_name() {
        fn collect(shape: &egui::Shape, out: &mut Vec<(String, f32)>) {
            match shape {
                egui::Shape::Text(text) => out.push((text.galley.text().to_owned(), text.pos.x)),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, out)),
                _ => {}
            }
        }
        let name = "Jane Doe's linked jacket";
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let p = crate::theme::Theme::default().palette();
        let mut widths = (0.0, 0.0);
        let mut output = egui::FullOutput::default();
        for _ in 0..2 {
            output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(800.0, 400.0))),
                    ..Default::default()
                },
                |ui| {
                    let mut label = name_with_suffix(name, "", egui::FontId::proportional(13.0), p.ink);
                    let link = reserve_row_tag(ui, &mut label, "Link", &p);
                    let worn = reserve_row_tag(ui, &mut label, "Worn", &p);
                    label.append(" C M T", 0.0, egui::TextFormat::simple(egui::FontId::proportional(12.0), p.muted));
                    widths = (row_tag_width(ui, "Link"), row_tag_width(ui, "Worn"));
                    inventory_item_label_tagged(
                        ui,
                        label,
                        false,
                        Sense::click(),
                        false,
                        &[(&p, "Link", link, false), (&p, "Worn", worn, true)],
                    );
                },
            );
            // Headless tests do not submit texture uploads to a renderer.
            output.textures_delta.clear();
        }
        let mut texts = Vec::new();
        for shape in &output.shapes {
            collect(&shape.shape, &mut texts);
        }
        let x = |text: &str| {
            texts
                .iter()
                .find(|(t, _)| t == text)
                .map(|&(_, x)| x)
                .unwrap_or_else(|| panic!("{text} painted: {texts:?}"))
        };
        let label = texts.iter().find(|(t, _)| t.starts_with(name)).expect("label painted");
        let name_end = label.1
            + ctx.fonts_mut(|fonts| {
                fonts
                    .layout_no_wrap(name.to_owned(), egui::FontId::proportional(13.0), p.ink)
                    .size()
                    .x
            });
        let (link, worn) = (x("Link"), x("Worn"));
        assert!(link > name_end, "the Link tag after the name: {link} vs {name_end}");
        assert!(
            link + widths.0 <= worn,
            "the Worn tag after the whole Link tag: {link} + {} vs {worn}",
            widths.0
        );
        assert!(widths.1 > 0.0);
    }

    #[test]
    fn every_contents_item_properties_window_keeps_its_icon() {
        let object = uuid::Uuid::from_u128(0xa1);
        let item = uuid::Uuid::from_u128(0xb2);
        assert_eq!(window_icon(&format!("task_item_props_{object}_{item}")), "file-info-filled");
        assert_eq!(window_icon("task_item_props"), "file-info-filled");
        assert_eq!(
            window_icon("blender_live"),
            "cube-3d-sphere",
            "LiveMesh keeps its toolbar icon, never the Blender mark"
        );
    }

    #[test]
    fn every_group_window_keeps_the_group_icon() {
        let group = uuid::Uuid::from_u128(0xc3);
        assert_eq!(window_icon(&format!("group_profile-{group}")), "users-group");
        assert_eq!(window_icon("group_profile"), "users-group");
        assert_eq!(window_icon(&format!("group_invite-{group}")), "user-plus");
    }

    #[test]
    fn a_modal_ground_shows_the_part_of_the_picture_under_it() {
        let picture = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), Vec2::splat(200.0));
        let ground = ModalGround {
            shade: Color32::BLACK,
            picture: Some((egui::TextureId::Managed(1), picture)),
        };
        // half over the picture: its left half, in the texture's coordinates
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 150.0), Vec2::new(200.0, 100.0));
        let shapes = ground.shapes(rect, 0.0);
        let egui::Shape::Rect(part) = &shapes[1] else {
            panic!("the picture's part");
        };
        assert_eq!(
            part.rect,
            egui::Rect::from_min_max(egui::pos2(100.0, 150.0), egui::pos2(200.0, 250.0))
        );
        let egui::epaint::Brush { uv, .. } = **part.brush.as_ref().expect("textured");
        assert_eq!(uv, egui::Rect::from_min_max(egui::pos2(0.0, 0.25), egui::pos2(0.5, 0.75)));
        // beside the picture: the shade alone
        let beside = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::splat(50.0));
        assert_eq!(ground.shapes(beside, 0.0).len(), 1);
        // only for the frame it was set in
        let ctx = egui::Context::default();
        let _ = crate::ui::login::test_output(ctx.run_ui(egui::RawInput::default(), |ui| {
            ground.set(ui.ctx());
            assert!(ModalGround::current(ui.ctx()).is_some());
        }));
        let _ = crate::ui::login::test_output(ctx.run_ui(egui::RawInput::default(), |ui| {
            assert!(ModalGround::current(ui.ctx()).is_none());
        }));
    }

    #[test]
    fn organization_drag_preview_grows_after_short_labels_and_stays_on_screen() {
        fn text<'a>(shape: &'a egui::Shape, title: &str) -> Option<&'a egui::epaint::TextShape> {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == title => Some(text),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| text(shape, title)),
                _ => None,
            }
        }
        for x in [40.0, 390.0] {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let p = theme.palette();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(400.0, 300.0));
            for title in [
                "x",
                "Attacher au HUD",
                "Copier l’UUID de l’objet",
                "x",
                "Créer un dossier avec la sélection",
            ] {
                let mut output = None;
                for _ in 0..6 {
                    output = Some(crate::ui::login::test_output(ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(screen),
                            events: vec![egui::Event::PointerMoved(egui::pos2(x, 100.0))],
                            ..Default::default()
                        },
                        |_ui| organization_drag_preview(&ctx, &p, egui::Id::unique("changing_drag_title"), title),
                    )));
                }
                let output = output.unwrap();
                let drawn = output.shapes.iter().find_map(|shape| text(&shape.shape, title)).unwrap();
                assert_eq!(drawn.galley.rows.len(), 1, "short previous labels must not squeeze {title:?}");
                let natural = ctx.fonts_mut(|fonts| fonts.layout_no_wrap(title.into(), egui::FontId::proportional(12.0), p.muted));
                assert!((drawn.galley.size().x - natural.size().x).abs() < 1.0);
                let rect = egui::Rect::from_min_size(drawn.pos, drawn.galley.size());
                assert!(screen.expand(1.0).contains_rect(rect), "preview text left the viewport: {rect:?}");
            }
        }
    }

    #[test]
    fn login_glass_blurs_lower_layers_before_the_translucent_frame_and_skips_opaque_skins() {
        fn has_fill(shape: &egui::Shape, color: Color32) -> bool {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().any(|shape| has_fill(shape, color)),
                egui::Shape::Rect(rect) => rect.fill == color && rect.rect.width() > 300.0 && rect.stroke.width > 0.0,
                _ => false,
            }
        }
        for alpha in [230, 255] {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme {
                panel_alpha: alpha,
                ..Default::default()
            };
            theme.apply(&ctx, 1.0);
            let p = theme.palette();
            let mut output = None;
            for frame in 0..8 {
                output = Some(crate::ui::login::test_output(ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 720.0))),
                        time: Some(frame as f64 / 30.0),
                        ..Default::default()
                    },
                    |_ui| {
                        Modal::new(egui::Id::unique("synthetic_login_glass"))
                            .login_surface(&p)
                            .show(&ctx, |ui| {
                                ui.set_width(340.0);
                                ui.label("Synthetic dialog");
                            });
                    },
                )));
            }
            let output = output.unwrap();
            let markers = output
                .shapes
                .iter()
                .enumerate()
                .filter_map(|(index, source)| {
                    matches!(&source.shape, egui::Shape::Callback(callback) if callback.rect == ctx.content_rect()).then_some(index)
                })
                .collect::<Vec<_>>();
            assert_eq!(markers.len(), usize::from(alpha < 255));
            let tint_alpha = if alpha < 255 {
                (f32::from(alpha) * super::super::super::aurora_bg::LOGIN_TINT) as u8
            } else {
                255
            };
            let tint = Color32::from_rgba_unmultiplied(p.panel.r(), p.panel.g(), p.panel.b(), tint_alpha);
            let frame = output
                .shapes
                .iter()
                .position(|source| has_fill(&source.shape, tint))
                .expect("themed modal frame");
            if let Some(marker) = markers.first() {
                assert!(*marker < frame, "the modal frame must stay above the blur boundary");
            }
        }
    }

    fn frame(ctx: &egui::Context, events: Vec<egui::Event>, mut body: impl FnMut(&mut egui::Ui)) {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(400.0, 300.0))),
                events,
                ..Default::default()
            },
            |ui| body(ui),
        );
        output.textures_delta.clear();
    }

    #[test]
    fn collapsing_keeps_the_id_and_the_state_of_the_stock_header() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        // a stock header opened by the user under a salt, and one under its title
        let (mut salted, mut titled) = (None, None);
        frame(&ctx, vec![], |ui| {
            let stock = egui::CollapsingHeader::new("Title")
                .id_salt(("section", 7))
                .open(Some(true))
                .show(ui, |_| {});
            salted = Some(stock.header_response.id);
            let stock = egui::CollapsingHeader::new("Other title").show(ui, |_| {});
            titled = Some(stock.header_response.id);
        });
        // the shared widget finds both: same ids, and the open state left there
        let mut bodies = 0;
        frame(&ctx, vec![], |ui| {
            let section = collapsing(ui, &p, ("section", 7), "Title", false, |_| bodies += 1);
            assert_eq!(Some(section.header.id), salted);
            let section = collapsing(ui, &p, "Other title", "Other title", false, |_| bodies += 10);
            assert_eq!(Some(section.header.id), titled);
        });
        assert_eq!(bodies, 1, "open as the stock header left it; the other one closed by default");
    }

    #[test]
    fn collapsing_folds_on_a_click_of_its_header_and_can_be_forced_open() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let mut header = egui::Rect::NOTHING;
        let mut shown = false;
        let mut forced = None;
        let draw = |events: Vec<egui::Event>, forced: Option<bool>, header: &mut egui::Rect, shown: &mut bool| {
            frame(&ctx, events, |ui| {
                let section = collapsing_forced(ui, &p, "fold", "Section", true, forced, |ui| {
                    ui.label("body");
                });
                *header = section.header.rect;
                *shown = section.body.is_some();
            });
        };
        draw(vec![], forced, &mut header, &mut shown);
        assert!(shown, "open by default");
        assert!(header.width() > 300.0, "the header is a full-width row");
        let pos = header.center();
        for pressed in [true, false] {
            let click = egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            draw(vec![egui::Event::PointerMoved(pos), click], forced, &mut header, &mut shown);
        }
        // the fold animation ends within a few frames of test time
        for _ in 0..40 {
            draw(vec![], forced, &mut header, &mut shown);
        }
        assert!(!shown, "a click on the header folds the section");
        forced = Some(true);
        draw(vec![], forced, &mut header, &mut shown);
        assert!(shown, "forcing it open reveals the body");
    }
}
