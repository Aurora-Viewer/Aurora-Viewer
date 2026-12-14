// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/lltoolbarview.cpp, newview/lltoolbarview.h
//     Copyright (C) 2011, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! A fourth toolbar in the top row, sharing the existing button renderer,
//! menus, microphone, overflow scrolling and drag/drop machinery.

use super::{BarAction, ButtonLook, MicButton, Row, islands, natural_width, sizing, toolbar_row};
use crate::theme::Palette;
use crate::ui::{
    Panels,
    icons::Icons,
    skin::Layout,
    toolbar::{Bar, ToolbarSettings, ToolbarUi},
};
use egui::{Id, Rect, Vec2};

pub fn button(command: &str, icon: &str) -> crate::ui::skin::ToolButton {
    crate::ui::skin::ToolButton {
        command: command.into(),
        icon: icon.into(),
        tooltip: String::new(),
    }
}

pub fn width(ui: &egui::Ui, settings: &ToolbarSettings, button: &crate::ui::skin::ToolButton) -> f32 {
    natural_width(
        ui.ctx(),
        button,
        settings.top_style.resolve(Bar::Top, true).mode,
        islands::SLOT,
        islands::ICON,
        38.0,
    )
}

/// Whether the top row of a narrow window turns compact (#2737): the bug
/// report, the balance and all but the first system readout give way.
fn compact_row(ctx: &egui::Context) -> bool {
    crate::ui::bar_scale::screen(ctx).width() < 800.0
}

/// Whether the full row of `buttons` fits in `room` with the bar's own sizing
/// rules: the composed row turns compact only while it does not (#4001). The
/// fixed 800-point switch let the full row overflow and pushed the bell off the
/// right edge until the width the row needed.
fn full_row_fits(ctx: &egui::Context, buttons: &[crate::ui::skin::ToolButton], style: crate::ui::toolbar::Style, room: f32) -> bool {
    let labelled = style.mode != crate::ui::toolbar::ButtonMode::IconsOnly;
    let natural: Vec<f32> = buttons
        .iter()
        .map(|button| natural_width(ctx, button, style.mode, islands::SLOT, islands::ICON, 38.0))
        .collect();
    let widths = sizing::toolbar(ctx, buttons, &natural, style.sizing, labelled, room, islands::GAP, islands::SLOT);
    let total = widths.iter().sum::<f32>() + islands::GAP * buttons.len().saturating_sub(1) as f32;
    total <= room + 0.5
}

/// The top row without the buttons a compact row hides. The chrome blocks
/// whose compact width is zero go too (`chrome::set_top_compact`), and the
/// separators left at an end or beside another one with them.
fn compact_buttons(ctx: &egui::Context, buttons: &[crate::ui::skin::ToolButton]) -> Vec<crate::ui::skin::ToolButton> {
    let is_gap = |command: &str| crate::ui::toolbar::structure::is_separator(command);
    let mut out: Vec<_> = buttons.iter().filter(|button| button.command != "report_bug").cloned().collect();
    out.retain(|button| super::chrome::width(ctx, &button.command).is_none_or(|width| width > 0.0));
    while out.first().is_some_and(|button| is_gap(&button.command)) {
        out.remove(0);
    }
    while out.last().is_some_and(|button| is_gap(&button.command)) {
        out.pop();
    }
    let mut gap = false;
    out.retain(|button| {
        if is_gap(&button.command) {
            if gap {
                return false;
            }
            gap = true;
        } else {
            gap = false;
        }
        true
    });
    out
}

/// The saved rects of `shown` (the row as drawn), `NOTHING` for a button the
/// compact row left out, for the bar's drop targets.
fn drop_rects(
    display: &crate::ui::toolbar::structure::Display,
    shown: &[crate::ui::skin::ToolButton],
    rects: &[egui::Rect],
) -> Vec<egui::Rect> {
    let mut full = vec![egui::Rect::NOTHING; display.original().len()];
    for (button, rect) in shown.iter().zip(rects) {
        if let Some(index) = display.original().iter().position(|saved| saved.command == button.command) {
            full[index] = *rect;
        }
    }
    full
}

/// Native top-row controls keep their anchors while sharing button appearance.
pub fn native(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    settings: &ToolbarSettings,
    button: &crate::ui::skin::ToolButton,
    rect: Rect,
    id: Id,
) -> egui::Response {
    native_styled(ui, p, icons, button, rect, id, settings.top_style.resolve(Bar::Top, true).mode)
}

pub fn native_styled(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    button: &crate::ui::skin::ToolButton,
    rect: Rect,
    id: Id,
    mode: crate::ui::toolbar::ButtonMode,
) -> egui::Response {
    let response = ui.interact(rect, id, egui::Sense::click_and_drag());
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    islands::slot_face(ui, p, rect, response.hovered() || open, false);
    let appearance = crate::ui::toolbar::appearance::get(ui.ctx(), &button.command);
    let look = ButtonLook {
        size: rect.size(),
        icon: islands::ICON,
        dock: true,
        mode: appearance
            .mode
            .or(crate::ui::toolbar::blocks::saved_style(ui.ctx(), &button.command).mode)
            .unwrap_or(mode),
        left: false,
        opens: egui::RectAlign::BOTTOM_START,
        editing: false,
    };
    let label = crate::ui::toolbar::label(button);
    let (icon, text) = super::content(ui, rect, look, label);
    if let Some(rect) = icon {
        super::paint_icon(
            ui,
            icons,
            appearance.icon.as_deref().unwrap_or(&button.icon),
            rect,
            islands::ICON,
            p.ink,
        );
    }
    if let Some((left, room)) = text {
        crate::ui::widgets::paint_elided(
            ui,
            label,
            egui::pos2(left, rect.center().y),
            room,
            egui::FontId::proportional(super::sizing::LABEL_FONT),
            p.ink,
        );
    }
    response.on_hover_text(label)
}

fn rect_id() -> Id {
    Id::unique("custom_top_toolbar_rect")
}

pub fn reserve(ui: &egui::Ui, settings: &ToolbarSettings, mut span: Rect, minimum_place: f32) -> Rect {
    let style = settings.top_style.resolve(Bar::Top, true);
    let dragging = ToolbarUi::dragging(ui.ctx()) && !settings.locked;
    let natural: Vec<_> = settings
        .top
        .iter()
        .map(|button| natural_width(ui.ctx(), button, style.mode, islands::SLOT, islands::ICON, 38.0))
        .collect();
    let room = (span.width()
        - if settings.address_visible.unwrap_or(true) {
            minimum_place + islands::MARGIN
        } else {
            0.0
        })
    .max(36.0);
    let widths = sizing::toolbar(
        ui.ctx(),
        &settings.top,
        &natural,
        style.sizing,
        style.mode != crate::ui::toolbar::ButtonMode::IconsOnly,
        room - islands::PAD * 2.0,
        islands::GAP,
        islands::SLOT,
    );
    let width = if settings.top.is_empty() && !dragging && !ToolbarUi::editing(ui.ctx()) {
        0.0
    } else if dragging
        || ToolbarUi::editing(ui.ctx())
        || style.sizing == crate::ui::toolbar::Sizing::Fill
        || sizing::has_alignment(ui.ctx(), &settings.top)
    {
        // LLToolBarView::draw exposes the whole destination during a drag.
        // The compact island alone leaves no room to append another button.
        room
    } else {
        (widths.iter().sum::<f32>() + islands::GAP * settings.top.len().saturating_sub(1) as f32 + islands::PAD * 2.0)
            .max(36.0)
            .min(room)
    };
    let rect = Rect::from_min_size(span.min, Vec2::new(width, span.height()));
    ui.ctx().data_mut(|data| data.insert_temp(rect_id(), rect));
    if width > 0.0 {
        span.min.x += width + islands::MARGIN;
    }
    span
}

#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    _layout: &Layout,
    toolbar: &mut ToolbarUi,
    settings: &ToolbarSettings,
    panels: &mut Panels,
    mic: &mut MicButton,
    base: &Row,
    classic: bool,
) -> BarAction {
    if settings.composed {
        return composed(ui, p, icons, toolbar, settings, panels, mic, base, classic);
    }
    let dragging = ToolbarUi::dragging(ui.ctx()) && !settings.locked;
    if settings.top.is_empty() && !dragging && !ToolbarUi::editing(ui.ctx()) {
        return BarAction::None;
    }
    let style = settings.top_style.resolve(Bar::Top, !classic);
    let display = crate::ui::toolbar::structure::Display::for_bar(ui.ctx(), Bar::Top, &settings.top, base.editing);
    let buttons = display.buttons();
    let row = Row {
        bar: Bar::Top,
        style,
        ..*base
    };
    let mut action = BarAction::None;
    let mut body = |ui: &mut egui::Ui| {
        let zone = ui.max_rect();
        crate::ui::toolbar::edit_mode::region(ui, p, Bar::Top, zone, buttons.is_empty());
        let target = ui.interact(zone, Id::unique("top_toolbar_background"), egui::Sense::click());
        toolbar.context(&target, p, Bar::Top, style, None, settings.locked);
        // a narrow row keeps the wolf, the place and the first readout, and
        // hides the bug report and the balance (#2737)
        let compact = !classic && !base.editing && !dragging && compact_row(ui.ctx());
        super::chrome::set_top_compact(ui.ctx(), compact);
        let shown = if compact {
            compact_buttons(ui.ctx(), buttons)
        } else {
            buttons.to_vec()
        };
        let rects = crate::ui::scroll_area::ScrollArea::horizontal()
            .id_salt("top_toolbar_scroll")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = islands::GAP;
                    let mut natural: Vec<_> = shown
                        .iter()
                        .map(|button| natural_width(ui.ctx(), button, style.mode, islands::SLOT, islands::ICON, 38.0))
                        .collect();
                    // the place's name whole before stretch spaces share the
                    // rest (#5338); a bar without one is left as it was
                    sizing::grow_navigation(ui.ctx(), &shown, &mut natural, zone.width(), islands::GAP);
                    let mut widths = sizing::toolbar(
                        ui.ctx(),
                        &shown,
                        &natural,
                        style.sizing,
                        style.mode != crate::ui::toolbar::ButtonMode::IconsOnly,
                        zone.width(),
                        islands::GAP,
                        islands::SLOT,
                    );
                    let aligned = sizing::alignment(ui.ctx(), &shown, &mut widths, zone.width(), islands::GAP, style);
                    let total = widths.iter().sum::<f32>() + islands::GAP * shown.len().saturating_sub(1) as f32;
                    // Expanding the destination must not move existing compact
                    // buttons away from the pointer that began the drag.
                    let aligned_width = if !classic && dragging && style.sizing != crate::ui::toolbar::Sizing::Fill {
                        total.min(zone.width())
                    } else {
                        zone.width()
                    };
                    ui.add_space(aligned.unwrap_or_else(|| sizing::place(style.align, 0.0, aligned_width, total)));
                    let look = |button: &crate::ui::skin::ToolButton| {
                        let index = shown.iter().position(|candidate| candidate.command == button.command).unwrap_or(0);
                        ButtonLook {
                            size: Vec2::new(widths.get(index).copied().unwrap_or(islands::SLOT), islands::SLOT),
                            icon: islands::ICON,
                            dock: true,
                            mode: style.mode,
                            left: false,
                            opens: egui::RectAlign::BOTTOM_START,
                            editing: row.editing,
                        }
                    };
                    let rects = toolbar_row(ui, p, icons, &shown, look, toolbar, panels, mic, &row, &mut action);
                    if dragging {
                        let left = rects.last().map_or(zone.left(), |rect| rect.right() + islands::MARGIN);
                        crate::ui::widgets::paint_elided(
                            ui,
                            aurora_i18n::tr!("toolbar-drop-here"),
                            egui::pos2(left, zone.center().y),
                            (zone.right() - left).max(0.0),
                            egui::FontId::proportional(super::sizing::LABEL_FONT),
                            p.muted,
                        );
                    }
                    rects
                })
                .inner
            })
            .inner;
        super::chrome::set_top_compact(ui.ctx(), false);
        // Handle the destination outside the scroller: its content clip must
        // not exclude blank space or the island's padding from a menu drop.
        let drop_zone = if classic { zone } else { zone.expand(islands::PAD) };
        let drop = ui.interact(drop_zone, Id::unique("top_toolbar_drop"), egui::Sense::hover());
        let full = drop_rects(&display, &shown, &rects);
        toolbar.drop_bar(&drop, Bar::Top, display.original(), &full, settings.locked);
    };
    if classic {
        let shown = egui::Panel::top("custom_top_toolbar")
            .frame(if base.editing {
                super::bar_frame(p).fill(p.bar.gamma_multiply(0.0))
            } else {
                super::bar_frame(p)
            })
            .exact_size(36.0)
            .show(ui, |ui| {
                let painter = ui.painter().clone();
                let slot = painter.add(egui::Shape::Noop);
                body(ui);
                if !base.editing {
                    crate::ui::widgets::finish_bar_glass(&painter, slot, ui.max_rect(), p);
                }
            });
        let _ = shown;
    } else {
        let ctx = ui.ctx().clone();
        if let Some(rect) = ctx.data(|data| data.get_temp::<Rect>(rect_id())) {
            islands::area_surface(
                &ctx,
                p,
                "custom_top_toolbar",
                rect,
                !base.editing && !sizing::has_alignment(&ctx, buttons),
                |ui| {
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(islands::PAD)));
                    body(&mut child);
                },
            );
        }
    }
    action
}

#[allow(clippy::too_many_arguments)]
fn composed(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    toolbar: &mut ToolbarUi,
    settings: &ToolbarSettings,
    panels: &mut Panels,
    mic: &mut MicButton,
    base: &Row,
    classic: bool,
) -> BarAction {
    let style = settings.top_style.resolve(Bar::Top, !classic);
    let row = Row {
        bar: Bar::Top,
        style,
        ..*base
    };
    let display = crate::ui::toolbar::structure::Display::for_bar(ui.ctx(), Bar::Top, &settings.top, row.editing);
    let buttons = display.buttons();
    let mut action = BarAction::None;
    let split = buttons
        .iter()
        .any(|button| crate::ui::toolbar::structure::is_separator(&button.command))
        || sizing::has_alignment(ui.ctx(), buttons);
    // The chat block's island alone hangs under the bar's row for the recent
    // emojis' row and for a paragraph, as it rises over the dock's
    // (`dock::bottom`): the bar and its other islands keep their height (the
    // human's report, 2026-11-27: the whole line grew). A bar in one piece
    // has no island of the chat's to lower, and is as high as its chat
    // block; so is the Legacy Viewer's.
    if !classic && split && !row.editing && !row.floating && buttons.iter().any(|button| button.command == "bar_chat") {
        super::chrome::lift_chat(ui.ctx());
    }
    let height = buttons
        .iter()
        .filter(|button| crate::ui::toolbar::structure::is_block(&button.command))
        .map(|button| super::chrome::height(ui.ctx(), &button.command))
        .fold(islands::HEIGHT, f32::max);
    let mut body = |ui: &mut egui::Ui, rect: Rect| {
        crate::ui::toolbar::edit_mode::region(ui, p, Bar::Top, rect, buttons.is_empty());
        let target = ui.interact(rect, Id::unique("top_toolbar_background"), egui::Sense::click());
        toolbar.context(&target, p, Bar::Top, style, None, settings.locked);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(Vec2::new(islands::PAD, 0.0))));
        child.set_clip_rect(rect);
        // a narrow row keeps the wolf, the place and the first readout, and
        // hides the bug report and the balance (#2737). Both styles' composed
        // rows turn compact as soon as the full row would not fit (#4001).
        // (the compact flag must be off for the full widths to be read)
        super::chrome::set_top_compact(ui.ctx(), false);
        let compact = !row.editing
            && !ToolbarUi::dragging(ui.ctx())
            && !ToolbarUi::editing(ui.ctx())
            && !full_row_fits(ui.ctx(), buttons, style, rect.width() - islands::PAD * 2.0);
        super::chrome::set_top_compact(ui.ctx(), compact);
        let shown = if compact {
            compact_buttons(ui.ctx(), buttons)
        } else {
            buttons.to_vec()
        };
        let rects = crate::ui::scroll_area::ScrollArea::horizontal()
            .id_salt("composed_top_toolbar_scroll")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .auto_shrink([false, false])
            .show(&mut child, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = islands::GAP;
                    let mut natural: Vec<_> = shown
                        .iter()
                        .map(|button| natural_width(ui.ctx(), button, style.mode, islands::SLOT, islands::ICON, 38.0))
                        .collect();
                    // the place's name whole before stretch spaces share the
                    // rest (#5338); a bar without one is left as it was
                    sizing::grow_navigation(ui.ctx(), &shown, &mut natural, rect.width() - islands::PAD * 2.0, islands::GAP);
                    let mut widths = sizing::toolbar(
                        ui.ctx(),
                        &shown,
                        &natural,
                        style.sizing,
                        style.mode != crate::ui::toolbar::ButtonMode::IconsOnly,
                        rect.width() - islands::PAD * 2.0,
                        islands::GAP,
                        islands::SLOT,
                    );
                    let total = widths.iter().sum::<f32>() + islands::GAP * shown.len().saturating_sub(1) as f32;
                    let aligned = sizing::alignment(
                        ui.ctx(),
                        &shown,
                        &mut widths,
                        rect.width() - islands::PAD * 2.0,
                        islands::GAP,
                        style,
                    );
                    if aligned.is_none()
                        && let Some(index) = shown.iter().position(|button| button.command == "bar_navigation")
                        && widths[index] > 0.0
                    {
                        widths[index] += (rect.width() - islands::PAD * 2.0 - total).max(0.0);
                    }
                    let total = widths.iter().sum::<f32>() + islands::GAP * shown.len().saturating_sub(1) as f32;
                    ui.add_space(aligned.unwrap_or_else(|| sizing::place(style.align, 0.0, rect.width() - islands::PAD * 2.0, total)));
                    let look = |button: &crate::ui::skin::ToolButton| {
                        let index = shown.iter().position(|candidate| candidate.command == button.command).unwrap_or(0);
                        ButtonLook {
                            size: Vec2::new(widths.get(index).copied().unwrap_or(islands::SLOT), islands::SLOT),
                            icon: islands::ICON,
                            dock: !classic,
                            mode: style.mode,
                            left: false,
                            opens: egui::RectAlign::BOTTOM_START,
                            editing: row.editing,
                        }
                    };
                    toolbar_row(ui, p, icons, &shown, look, toolbar, panels, mic, &row, &mut action)
                })
                .inner
            })
            .inner;
        super::chrome::set_top_compact(ui.ctx(), false);
        let full = drop_rects(&display, &shown, &rects);
        let drop = ui.interact(rect, Id::unique("top_toolbar_drop"), egui::Sense::hover());
        toolbar.drop_bar(&drop, Bar::Top, display.original(), &full, settings.locked);
    };
    if classic {
        egui::Panel::top("composed_top_toolbar")
            .frame(
                (if row.editing {
                    super::bar_frame(p).fill(p.bar.gamma_multiply(0.0))
                } else {
                    super::bar_frame(p)
                })
                .inner_margin(egui::Margin::ZERO),
            )
            .exact_size(height)
            .show(ui, |ui| {
                body(ui, ui.max_rect());
            });
    } else {
        let screen = crate::ui::bar_scale::screen(ui.ctx());
        let rect = Rect::from_min_size(
            screen.min + Vec2::splat(islands::MARGIN),
            Vec2::new(screen.width() - islands::MARGIN * 2.0, height),
        );
        let ctx = ui.ctx().clone();
        ctx.data_mut(|data| data.insert_temp(rect_id(), rect));
        islands::area_surface(&ctx, p, "composed_top_toolbar", rect, !split && !row.editing, |ui| body(ui, rect));
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::bars::{BellState, MicButton, chrome, islands, tool_button_id};
    use crate::ui::icons::Icons;

    /// The notification bell stays fully on screen at every width from the
    /// least window to a wide one, for the default composed toolbar in both
    /// styles (#4001). Before the adaptive compact switch the full row was
    /// drawn from 800 up, pushing the bell off the right edge until the width
    /// the full row needed.
    #[test]
    fn the_notification_bell_is_never_hidden_at_any_width() {
        for classic in [false, true] {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let p = crate::theme::Theme::default().palette();
            let icons = Icons::default();
            let skin = Layout::default();
            let mut panels = Panels::from_settings(&crate::settings::Settings::default());
            let mut toolbar = ToolbarUi::default();
            let mut notif = crate::ui::notifications::NotifUi::default();
            let bell = BellState::default();
            let favorites = crate::ui::bars::favorites::View::default();
            // two unread conversations with the top-right thumbnails reserve
            // their block in the row
            let mut st = islands::tests::status(true, true);
            st.conversation_thumbnails = 2;
            let mut settings = ToolbarSettings::default();
            settings.compose_top();
            let row = Row {
                unread: 0,
                latest_unread: None,
                flash: 0.0,
                flying: false,
                seated: false,
                mouselook: false,
                ao_active: false,
                locked: false,
                favorites: &favorites,
                bar: Bar::Top,
                style: settings.top_style.resolve(Bar::Top, !classic),
                editing: false,
                floating: false,
            };
            const HEIGHT: f32 = 700.0;
            let mut widths: Vec<u32> = (480..=1200).collect();
            widths.extend((1208..=1920).step_by(8));
            for width in widths {
                notif.bell = None;
                let input = || egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width as f32, HEIGHT))),
                    ..Default::default()
                };
                for _ in 0..3 {
                    let mut out = ctx.run_ui(input(), |ui| {
                        toolbar.prepare(ui.ctx(), &settings);
                        chrome::prepare(ui, &p, &st, &settings, false);
                        show(
                            ui,
                            &p,
                            &icons,
                            &skin,
                            &mut toolbar,
                            &settings,
                            &mut panels,
                            &mut MicButton::default(),
                            &row,
                            classic,
                        );
                        chrome::show(
                            ui,
                            &p,
                            &icons,
                            &mut panels,
                            &st,
                            &mut Default::default(),
                            &mut Default::default(),
                            Default::default(),
                            &mut notif,
                            bell,
                            &mut toolbar,
                            &settings,
                        );
                    });
                    out.textures_delta.clear();
                }
                let width = width as f32;
                let screen = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, HEIGHT));
                let bell_rect = notif
                    .bell
                    .unwrap_or_else(|| panic!("classic {classic} width {width}: no bell drawn"));
                assert!(
                    bell_rect.left() >= screen.left() - 0.5
                        && bell_rect.right() <= screen.right() + 0.5
                        && bell_rect.top() >= screen.top() - 0.5
                        && bell_rect.bottom() <= screen.bottom() + 0.5,
                    "classic {classic} width {width}: bell {bell_rect:?} outside the window {screen:?}"
                );
                let response = ctx
                    .read_response(tool_button_id("bar_notifications"))
                    .unwrap_or_else(|| panic!("classic {classic} width {width}: no bell block drawn"));
                assert!(
                    response.interact_rect.contains_rect(bell_rect),
                    "classic {classic} width {width}: bell {bell_rect:?} clipped to {:?}",
                    response.interact_rect
                );
            }
        }
    }
}
