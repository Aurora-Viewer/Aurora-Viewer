// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/lldraghandle.cpp, llui/lldraghandle.h, newview/llinspectavatar.cpp,
//   newview/llinspectavatar.h, llui/llmenugl.cpp, llui/llmenugl.h,
//   newview/llnearbyvoicemoderation.cpp, newview/llnearbyvoicemoderation.h,
//   llui/llresizebar.cpp, llui/llresizebar.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by PanteraPolnocy (FS:PP, translucent menus)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The one look shared by every right-click menu of the interface, after
//! Firestorm's LLContextMenu / LLMenuItemGL (indra/llui/llmenugl.cpp,
//! originally LGPL 2.1): flat rows, label on the left, a ▸ for sub-menus,
//! thin separators, unavailable entries greyed out rather than hidden.
//! Aurora adds a Tabler icon at the start of every row, and draws check
//! marks at the right end (the left column holds the icon).
//!
//! Menus are egui popups (`Popup` / `SubMenu`): a menu closes when an
//! enabled entry is clicked, on Escape, or on a click outside; clicking a
//! greyed entry or a separator keeps it open, as in Firestorm.
//!
//! A menu wrapped in [`searchable`] (the wolf menu) starts with a search
//! field: while it holds a query, every row checks itself against it, and
//! the sub-menus list their matching entries in place, under their path;
//! the arrow keys select among them and Enter clicks the selected one.
//!
//! A menu taller than its window scrolls, as Firestorm's scrollable menus
//! do (LLMenuGL::scrollItems, indra/llui/llmenugl.cpp): an arrow row at its
//! top and at its bottom, and the wheel ([`fitted`]).

mod command;
pub use super::toolbar::commands::identified;
pub use command::command;

use super::widgets::dyn_once;
use crate::theme::Palette;
use aurora_i18n::UiUpper;
use egui::{Color32, FontId, Id, LayerId, Popup, PopupAnchor, PopupCloseBehavior, PopupKind, Sense, Stroke, Ui, Vec2};

/// Row height and paddings (LLMenuItemGL: 20 px rows with a check column;
/// a bit taller here for the icons).
const ROW_H: f32 = 22.0;
const PAD: f32 = 8.0;
const ICON: f32 = 15.0;
const RIGHT: f32 = 22.0;
const MIN_W: f32 = 180.0;
/// Room of the check mark after the keys of a [`check_keys`] entry.
const CHECK_ROOM: f32 = RIGHT + 4.0;
/// Where the text of a row starts: a line under an entry (its value) lines
/// up with it.
pub const TEXT_INDENT: f32 = PAD + ICON + PAD;

/// Tooltip of the entries Firestorm has but Aurora does not do yet.
pub fn not_yet() -> &'static str {
    aurora_i18n::tr!("common-not-available-in-aurora-yet")
}

/// What the right end of a row shows.
#[derive(Clone, Copy, PartialEq)]
enum End<'a> {
    None,
    Caret,
    Down,
    Check(bool),
    /// The keys of the entry's shortcut, or a detail of the entry (where a
    /// landmark leads), muted at the right end.
    Keys(&'a str),
    /// A check entry with the keys of its shortcut before the check mark.
    CheckKeys(bool, &'a str),
    /// A small label in the brand teal (a suggestion).
    Tag(&'a str),
}

/// Rows of the menu opened with [`popup_at`], for the hover sounds of the
/// world menu: (menu layer, rows drawn, hovered row).
#[derive(Clone, Copy)]
struct RowTrack {
    layer: LayerId,
    rows: usize,
    hovered: Option<usize>,
}

fn rows_id() -> Id {
    Id::unique("aurora_menu_rows")
}

/// The layers this module's menus drew on, in this pass of the window and
/// the one before: whatever opened the menu (an egui `Popup` kept in
/// memory, [`popup_at`]'s bool, a submenu), a press on it is a press in a
/// menu ([`is_menu_layer`]).
#[derive(Clone, Default)]
struct MenuLayers {
    pass: u64,
    now: Vec<LayerId>,
    last: Vec<LayerId>,
}

fn menu_layers_id(ctx: &egui::Context) -> Id {
    Id::unique(("aurora_menu_layers", ctx.viewport_id()))
}

/// A menu drew on its layer. Only its popup's body notes it, never a row:
/// a hover card or a suggestion list built from menu rows (the top bar's
/// graphics card, `bars/graphics.rs`) is not a menu.
fn note_menu_layer(ui: &Ui) {
    let layer = ui.layer_id();
    if layer.order != egui::Order::Foreground {
        return;
    }
    let ctx = ui.ctx();
    let (id, pass) = (menu_layers_id(ctx), ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT));
    ctx.data_mut(|d| {
        let m = d.get_temp_mut_or_default::<MenuLayers>(id);
        if m.pass != pass {
            m.last = if m.pass + 1 == pass {
                std::mem::take(&mut m.now)
            } else {
                Vec::new()
            };
            m.now.clear();
            m.pass = pass;
        }
        if !m.now.contains(&layer) {
            m.now.push(layer);
        }
    });
}

/// `layer` is a menu's, drawn in this pass or the last (where
/// `Context::layer_id_at` finds it): a picker under it stays open
/// (`chat::popout::pressed_away`).
pub(crate) fn is_menu_layer(ctx: &egui::Context, layer: LayerId) -> bool {
    let (id, pass) = (menu_layers_id(ctx), ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT));
    ctx.data(|d| d.get_temp::<MenuLayers>(id))
        .is_some_and(|m| match pass.checked_sub(m.pass) {
            Some(0) => m.now.contains(&layer) || m.last.contains(&layer),
            Some(1) => m.now.contains(&layer),
            _ => false,
        })
}

/// `body`, as the content of a menu's popup, noting its layer first.
fn noted<R>(p: &Palette, body: impl FnOnce(&mut Ui) -> R) -> impl FnOnce(&mut Ui) -> R {
    let p = *p;
    move |ui| {
        note_menu_layer(ui);
        fitted(ui, &p, body)
    }
}

/// What the menu's frame takes of its window on each axis: its margin and
/// its border, on both sides ([`style`]).
const FRAME_ROOM: f32 = 2.0 * (4.0 + 1.0);

/// The room a menu has in the window it is drawn in. egui draws a menu in
/// its window's own pass: it cannot go past the window's edge, as a menu of
/// the system would. In the points the menu lays out in
/// (`bar_scale::screen`): a menu of the bars, laid out in theirs, is scaled
/// by their ratio afterwards (`bar_scale::finish`), and a menu as tall as
/// the window in the windows' points would run past its bottom edge.
fn window_room(ctx: &egui::Context) -> Vec2 {
    let room = crate::ui::bar_scale::screen(ctx).size() - Vec2::splat(FRAME_ROOM);
    room.max(Vec2::new(MIN_FIT_W, ROW_H))
}

/// Tag of the `Ui` of a menu's entries in its scroll area ([`fitted`]).
const SCROLLS_TAG: &str = "aurora_menu_scrolls";

/// The width a row of `ui` has in its window ([`window_room`]), less the
/// strip of the theme's scroll bar in a menu that has one ([`fitted`]: a
/// menu taller than the window, any menu of a window outside the viewer's).
/// A menu of the viewer's window that fits keeps the whole width.
fn row_window_room(ui: &Ui) -> f32 {
    let room = window_room(ui.ctx()).x;
    if ui.stack().iter().any(|level| level.tags().contains(SCROLLS_TAG)) {
        (room - super::widgets::reserved_scroll_style().allocated_width()).max(MIN_FIT_W)
    } else {
        room
    }
}

/// Tag of a menu opened from a widget ([`placed`]): its [`Side`].
const SIDE_TAG: &str = "aurora_menu_side";

/// The side of its widget a menu opens on, and the height it has there
/// ([`side_room`]).
#[derive(Clone, Copy)]
struct Side {
    align: egui::RectAlign,
    room: f32,
}

/// Where the side of a menu filtered by a search is kept, with the frame.
fn searched_side_id(popup: Id) -> Id {
    popup.with("aurora_menu_searched_side")
}

/// The side the menu `popup` was on a frame ago, if a search filtered it.
fn searched_side(ctx: &egui::Context, popup: Id) -> Option<egui::RectAlign> {
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ctx.data(|d| d.get_temp::<(u64, egui::RectAlign)>(searched_side_id(popup)))
        .filter(|(last, _)| last + 1 >= frame)
        .map(|(_, align)| align)
}

/// Above or below its widget, not beside it.
fn above_or_below(align: egui::RectAlign) -> bool {
    align.parent().y() != align.child().y()
}

/// The places beside its widget of a menu asked for there (`asked`: the side
/// bars, the vertical blocks), in order; `None` for one asked for above or
/// below, or `width` wide on the screen with no room for it on that side.
fn beside(asked: egui::RectAlign, anchor: egui::Rect, width: f32, gap: f32, screen: egui::Rect) -> Option<&'static [egui::RectAlign; 3]> {
    use egui::RectAlign as At;
    const RIGHT: [At; 3] = [At::RIGHT, At::RIGHT_END, At::RIGHT_START];
    const LEFT: [At; 3] = [At::LEFT, At::LEFT_END, At::LEFT_START];
    match asked {
        At::RIGHT => (anchor.right() + gap + width <= screen.right()).then_some(&RIGHT),
        At::LEFT => (anchor.left() - gap - width >= screen.left()).then_some(&LEFT),
        _ => None,
    }
}

/// [`beside`] for a menu a search filtered: on the side it was on a frame ago
/// (`kept`) as long as it has room there, rather than cross its button when
/// the width of the results lets it back to the side asked for; then on that
/// one, then on the other.
fn searched_beside(
    asked: egui::RectAlign,
    kept: Option<egui::RectAlign>,
    anchor: egui::Rect,
    width: f32,
    gap: f32,
    screen: egui::Rect,
) -> Option<&'static [egui::RectAlign; 3]> {
    if above_or_below(asked) {
        return None;
    }
    let kept = kept.filter(|align| !above_or_below(*align)).map(|align| match align.parent().x() {
        egui::Align::Max => egui::RectAlign::RIGHT,
        _ => egui::RectAlign::LEFT,
    });
    [kept, Some(asked), Some(asked.flipped_x())]
        .into_iter()
        .flatten()
        .find_map(|at| beside(at, anchor, width, gap, screen))
}

/// The height a menu has on the screen at `align` of its widget `anchor`,
/// for a list that scrolls in it. Read from the widget, which stands still,
/// never from the menu's own place: egui places a menu from its size of the
/// last frame, so that a menu opened upwards, its list as tall as the room
/// under its top, climbed a little each frame until egui moved it to another
/// side, and started again (#6968). A menu this tall fits at `align`: egui,
/// which takes the first place it fits at (`find_best_align`), never leaves
/// it for a later one.
fn side_room(anchor: egui::Rect, align: egui::RectAlign, gap: f32, screen: egui::Rect) -> f32 {
    let from = align.anchor(&anchor, gap).y;
    match align.child().y() {
        egui::Align::Min => screen.bottom() - from,
        egui::Align::Max => from - screen.top(),
        egui::Align::Center => 2.0 * (screen.bottom() - from).min(from - screen.top()),
    }
}

/// The side of the menu `ui` is in ([`SIDE_TAG`]).
fn menu_side(ui: &Ui) -> Option<Side> {
    ui.stack()
        .iter()
        .find_map(|level| level.tags().get_downcast::<Side>(SIDE_TAG).copied())
}

/// The height left in the menu for a list from `ui`'s cursor on, and the
/// menu's bottom edge ([`side_room`]).
fn list_room(ui: &Ui) -> f32 {
    let room = menu_side(ui).map_or_else(|| ui.ctx().content_rect().height(), |side| side.room);
    // (what stands above the list in the menu, wherever the menu is)
    let above = ui.cursor().top() - ui.max_rect().top();
    (room - FRAME_ROOM - above - 2.0).max(3.0 * ROW_H)
}

/// Least width a row is cut to: its icon, a few letters and its right end.
const MIN_FIT_W: f32 = 96.0;

/// Tag of the `Ui` of a menu of a set width ([`fixed_width`]).
const FIXED_WIDTH_TAG: &str = "aurora_menu_fixed_width";

/// `body` in a menu `width` wide, whatever its rows say: a menu laid out
/// around cards of that width (the place menu, `bars/place.rs`: About Land,
/// the SLURL and the destination field) is not widened by a row longer than
/// it, a recent place's name or a landmark's. The row keeps to the menu and
/// its label is cut ([`row_room`]); the frame was wider than its cards, an
/// empty band at their right.
pub fn fixed_width<R>(ui: &mut Ui, width: f32, body: impl FnOnce(&mut Ui) -> R) -> R {
    let info = egui::UiStackInfo::default().with_tag(FIXED_WIDTH_TAG);
    ui.scope_builder(egui::UiBuilder::new().ui_stack_info(info), |ui| {
        ui.set_width(width);
        body(ui)
    })
    .inner
}

/// The room a row has: its window's ([`row_window_room`]), and in a menu of
/// a set width ([`fixed_width`]) what its `Ui` has left, whose width is the
/// menu's there (elsewhere it is the menu's last size, which a longer row
/// is free to widen).
fn row_room(ui: &Ui) -> f32 {
    let window = row_window_room(ui);
    if ui.stack().iter().any(|level| level.tags().contains(FIXED_WIDTH_TAG)) {
        ui.available_width().clamp(MIN_FIT_W, window)
    } else {
        window
    }
}

/// Height of the arrow rows of a menu taller than its window.
const ARROW_H: f32 = 16.0;

/// How fast a menu scrolls while the pointer rests on one of its arrows, in
/// rows per second. Firestorm scrolls one item per repeat of its held arrow
/// button (LLMenuScrollItem); Aurora scrolls on hover, smoothly.
const ARROW_ROWS_PER_S: f32 = 12.0;

/// What a menu taller than its window keeps between frames.
#[derive(Clone, Copy, Debug, Default)]
struct Overflow {
    /// Where the arrows scrolled the entries to, applied at the next frame.
    offset: Option<f32>,
}

/// `body` kept inside its window. A menu taller than the window it is drawn
/// in (the World menu of the wolf menu in a short viewer window, a long list
/// of folders, any menu of a window outside the viewer's, which the user
/// resizes down to 220 × 120) scrolls, as Firestorm's scrollable menus do
/// (LLMenuGL::scrollItems, indra/llui/llmenugl.cpp): an arrow row at its top
/// and at its bottom scrolls it while the pointer rests on it (Firestorm's
/// LLMenuScrollItem scrolls while its arrow is held down), the wheel scrolls
/// it (LLMenuGL::handleScrollWheel), and an arrow with nothing left to
/// reveal on its side is greyed. A row wider than a window outside the
/// viewer's cuts its label ([`row_presented`]).
///
/// A menu that fits is drawn as it is, without the scroll area, in the
/// viewer's own window; a window outside the viewer's keeps its scroll area
/// at every size, as before. Whether a menu overflows is known from the
/// last frame: egui draws a new menu once, unseen, to measure it.
fn fitted<R>(ui: &mut Ui, p: &Palette, body: impl FnOnce(&mut Ui) -> R) -> R {
    let ctx = ui.ctx().clone();
    let room = window_room(&ctx).y;
    let key = ui.make_persistent_id("menu_fit");
    let last = ctx.data(|d| d.get_temp::<Overflow>(key));
    let root = ctx.viewport_id() == egui::ViewportId::ROOT;
    if root && last.is_none() {
        let top = ui.cursor().top();
        let inner = body(ui);
        if ui.min_rect().bottom() - top > room + 0.5 {
            ctx.data_mut(|d| d.insert_temp(key, Overflow::default()));
            ctx.request_repaint();
        }
        return inner;
    }
    let arrows = last.is_some();
    let height = if arrows { (room - 2.0 * ARROW_H).max(ROW_H) } else { room };
    let mut area = crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt("menu_fit")
        .max_height(height);
    if let Some(offset) = last.and_then(|last| last.offset) {
        area = area.vertical_scroll_offset(offset);
    }
    if arrows {
        ui.add_space(ARROW_H);
    }
    let out = area.show(ui, |ui| {
        let info = egui::UiStackInfo::default().with_tag(SCROLLS_TAG);
        ui.scope_builder(egui::UiBuilder::new().ui_stack_info(info), body).inner
    });
    if out.content_size.y <= room + 0.5 {
        // (before the lower arrow's row: a menu that fits again has none)
        ctx.data_mut(|d| d.remove::<Overflow>(key));
        if arrows {
            ctx.request_repaint();
        }
        return out.inner;
    }
    if arrows {
        ui.add_space(ARROW_H);
    }
    let mut next = Overflow::default();
    if arrows {
        let max = (out.content_size.y - out.inner_rect.height()).max(0.0);
        let offset = out.state.clamped_offset().y;
        let x = ui.min_rect().x_range();
        let up = egui::Rect::from_x_y_ranges(x, out.inner_rect.top() - ARROW_H..=out.inner_rect.top());
        let down = egui::Rect::from_x_y_ranges(x, out.inner_rect.bottom()..=out.inner_rect.bottom() + ARROW_H);
        // the scroll bar beside the entries, its buttons included
        let bar = egui::Rect::from_x_y_ranges(out.inner_rect.right()..=x.max, out.inner_rect.y_range());
        let dt = ctx.input(|i| i.stable_dt);
        // (a click on an arrow does nothing: it reaches no entry under it,
        // and a menu that closes on any click stays open for it, as for one
        // on the scroll bar)
        note_scroll_parts(ui, [up, down, bar]);
        for (rect, dir, icon) in [(up, -1.0, "chevron-up"), (down, 1.0, "chevron-down")] {
            let can = if dir < 0.0 { offset > 0.5 } else { offset < max - 0.5 };
            let resp = ui.interact(rect, key.with(icon), Sense::click());
            if can && resp.hovered() {
                next.offset = Some(arrow_scroll(offset, max, dir, dt));
                ctx.request_repaint();
            }
            arrow_row(ui, p, rect, icon, can, resp.hovered());
        }
    } else {
        ctx.request_repaint();
    }
    ctx.data_mut(|d| d.insert_temp(key, next));
    out.inner
}

/// The offset a menu scrolls to in `dt` seconds while the pointer rests on
/// its arrow towards `dir` (-1 up, 1 down), within `0..=max`.
fn arrow_scroll(offset: f32, max: f32, dir: f32, dt: f32) -> f32 {
    // (a long frame, a window dragged, does not jump to the end)
    let step = ARROW_ROWS_PER_S * ROW_H * dt.clamp(0.0, 0.1);
    (offset + dir * step).clamp(0.0, max.max(0.0))
}

/// An arrow row of a menu taller than its window ([`fitted`]): lit like an
/// entry while it scrolls, greyed when its side has nothing left.
fn arrow_row(ui: &Ui, p: &Palette, rect: egui::Rect, icon: &str, can: bool, hovered: bool) {
    let painter = ui.painter();
    if can && hovered {
        painter.rect_filled(rect, ui.visuals().window_corner_radius, p.violet.gamma_multiply(0.35));
    }
    let tint = match (can, hovered) {
        (true, true) => p.ink,
        (true, false) => p.muted,
        (false, _) => p.muted_dim,
    };
    paint_icon(
        painter,
        icon,
        egui::Rect::from_center_size(rect.center(), Vec2::splat(ICON - 3.0)),
        tint,
    );
}

/// Menu style: the popup and sub-menu frames (`Frame::menu`) are built
/// from it, so every level gets the panel color and border.
fn style(p: &Palette) -> egui::style::StyleModifier {
    let (fill, border) = (p.panel, frame_border(p));
    egui::style::StyleModifier::new(move |s| {
        egui::containers::menu::menu_style(s);
        s.spacing.item_spacing = Vec2::ZERO;
        s.spacing.menu_margin = egui::Margin::same(4);
        s.visuals.window_fill = fill;
        s.visuals.window_stroke = Stroke::new(1.0, border);
        s.visuals.menu_corner_radius = s.visuals.window_corner_radius;
    })
}

/// The border of the menus' frames: the raised neutral, or the light one of
/// high contrast (`widgets::border_stroke`).
fn frame_border(p: &Palette) -> Color32 {
    crate::ui::widgets::border_stroke(p, Stroke::new(1.0, p.raised)).color
}

/// The rectangle, corner radius and fade of a stock pop-up frame in
/// `shape`: the theme's window face (`tint`) inside its `border`. A menu
/// fading in (egui's `Area::fade_in`) has both at a part of their alpha:
/// matched by colour, that part is the fade. The panels drawn with
/// `widgets::overlay` have another border and bring their own glass.
fn stock_frame(shape: &egui::Shape, tint: Color32, border: Color32) -> Option<(egui::Rect, f32, f32)> {
    use crate::ui::surface_opacity::same_colour;
    match shape {
        egui::Shape::Rect(r) if same_colour(r.fill, tint) && same_colour(r.stroke.color, border) => {
            let full = if r.fill.a() <= tint.a() { tint.a() } else { u8::MAX };
            let fade = (f32::from(r.fill.a()) / f32::from(full)).min(1.0);
            Some((r.rect, f32::from(r.corner_radius.nw), fade))
        }
        egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| stock_frame(s, tint, border)),
        _ => None,
    }
}

/// How much of the menus' tint a menu over a window keeps: a touch glassier
/// than the others, the calm stage under it being easier to read over than
/// the world (human request, 2026-12-22).
const OVER_TINT: f32 = 0.91;

/// Takes the fill out of the face at `rect` in a pop-up's frame, its border
/// and shadow left.
fn clear_face(shape: &mut egui::Shape, rect: egui::Rect) {
    match shape {
        egui::Shape::Rect(r) if r.rect == rect && r.stroke.color != Color32::TRANSPARENT => r.fill = Color32::TRANSPARENT,
        egui::Shape::Vec(shapes) => shapes.iter_mut().for_each(|s| clear_face(s, rect)),
        _ => {}
    }
}

/// The windows' glass under every pop-up of the frame: menus and their
/// sub-menus, right-click menus, the lists of the combo boxes. Each one is
/// alone in its layer and egui paints its frame first there; the blur of the
/// world and the windows' tint go over that face, inside its border. Called
/// in world, once the interface of the frame is built: one place for all the
/// menus instead of one call per menu. An opaque skin (panel_alpha = 255)
/// keeps its plain menus.
pub fn glaze(ctx: &egui::Context, p: &Palette) {
    let p = &p.window();
    let distinct = ctx
        .data(|d| d.get_temp::<(u64, Vec<LayerId>)>(Id::unique("distinct_menu_surfaces")))
        .filter(|(frame, _)| *frame == ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT))
        .map(|(_, layers)| layers)
        .unwrap_or_default();
    let over = over_windows(ctx);
    // FSMenuBackgroundAlpha (LLMenuGL::draw), `ui::surface_opacity`
    let opacity = crate::ui::surface_opacity::menus();
    if p.panel_alpha == 255 && distinct.is_empty() && opacity >= 1.0 {
        return;
    }
    let tint = Color32::from_rgba_unmultiplied(p.panel.r(), p.panel.g(), p.panel.b(), p.panel_alpha);
    let layers: Vec<LayerId> = ctx
        .memory(|m| m.areas().visible_layer_ids())
        .into_iter()
        .filter(|layer| layer.order == egui::Order::Foreground)
        .collect();
    let (blur, tint_alpha) = crate::ui::surface_opacity::glass(p.panel_alpha, opacity);
    let faded_tint = Color32::from_rgba_unmultiplied(p.panel.r(), p.panel.g(), p.panel.b(), tint_alpha);
    for layer in &layers {
        crate::ui::surface_opacity::fade_after(ctx, *layer, egui::layers::ShapeIdx(0), p, opacity);
    }
    ctx.graphics_mut(|graphics| {
        for layer in layers {
            let Some(list) = graphics.get_mut(layer) else {
                continue;
            };
            if list.is_empty() {
                continue;
            }
            list.mutate_shape(egui::layers::ShapeIdx(0), |first| {
                if let Some((rect, radius, fade)) = stock_frame(&first.shape, tint, frame_border(p)) {
                    let mut frame = std::mem::replace(&mut first.shape, egui::Shape::Noop);
                    if opacity < 1.0 {
                        crate::ui::surface_opacity::fade_shape(&mut frame, &[p.panel, p.bar], opacity);
                    }
                    // (its blur takes what is drawn under it: not the menu's
                    // own face, which the tint lays again over the glass)
                    if p.panel_alpha < 255 && over.contains(&layer) {
                        clear_face(&mut frame, rect);
                    }
                    let mut shapes = vec![frame];
                    if p.panel_alpha < 255 {
                        // (a menu over a surface of its colour stays dense)
                        let tint = if distinct.contains(&layer) {
                            Color32::from_rgba_unmultiplied(
                                p.bar.r(),
                                p.bar.g(),
                                p.bar.b(),
                                crate::ui::surface_opacity::glass(p.panel_alpha.max(245), opacity).1,
                            )
                        } else {
                            faded_tint
                        };
                        let tint = if over.contains(&layer) {
                            tint.gamma_multiply(OVER_TINT)
                        } else {
                            tint
                        };
                        // inside the border, its corners concentric with
                        // the border's; the border again over it: the blur's
                        // edge left bright pixels at each corner (human
                        // report, 2026-12-14, the import window's Add files
                        // menu)
                        let (inner, radius) = (rect.shrink(1.0), (radius - 1.0).max(0.0));
                        let (tint, blur) = (tint.gamma_multiply(fade), blur.unwrap_or(0.0) * fade);
                        shapes.push(if over.contains(&layer) {
                            let face = p.panel.to_opaque().gamma_multiply(fade * opacity);
                            aurora_render::glass_panel_over(inner, radius, tint, blur, face)
                        } else {
                            aurora_render::glass_panel_faded(inner, radius, tint, blur)
                        });
                    }
                    let edge = if distinct.contains(&layer) {
                        p.muted_dim
                    } else if p.panel_alpha < 255 {
                        frame_border(p)
                    } else {
                        Color32::TRANSPARENT
                    };
                    if edge != Color32::TRANSPARENT {
                        shapes.push(egui::Shape::rect_stroke(
                            rect,
                            radius,
                            Stroke::new(1.0, edge.gamma_multiply(fade)),
                            egui::StrokeKind::Inside,
                        ));
                    }
                    first.shape = egui::Shape::Vec(shapes);
                }
            });
        }
    });
}

/// A denser menu face and clearer edge when its parent uses the same panel face.
/// Registration keeps all surface painting in the shared menu glass pass.
pub fn distinct_surface(ui: &Ui) {
    let frame = ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ui.ctx().data_mut(|d| {
        let surfaces = d.get_temp_mut_or_default::<(u64, Vec<LayerId>)>(Id::unique("distinct_menu_surfaces"));
        if surfaces.0 != frame {
            *surfaces = (frame, Vec::new());
        }
        if !surfaces.1.contains(&ui.layer_id()) {
            surfaces.1.push(ui.layer_id());
        }
    });
}

/// The glass of this menu blurs the window under it, not the world alone: for
/// a menu over an opaque part of a window (the import preview's stage), where
/// the world showed as if through a hole. Called in the menu's own `Ui`.
pub fn over_window(ui: &Ui) {
    let frame = ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ui.ctx().data_mut(|d| {
        let surfaces = d.get_temp_mut_or_default::<(u64, Vec<LayerId>)>(Id::unique("menus_over_windows"));
        if surfaces.0 != frame {
            *surfaces = (frame, Vec::new());
        }
        if !surfaces.1.contains(&ui.layer_id()) {
            surfaces.1.push(ui.layer_id());
        }
    });
}

/// The menus of this frame drawn over a window's opaque part (`over_window`).
pub(crate) fn over_windows(ctx: &egui::Context) -> Vec<LayerId> {
    ctx.data(|d| d.get_temp::<(u64, Vec<LayerId>)>(Id::unique("menus_over_windows")))
        .filter(|(frame, _)| *frame == ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT))
        .map(|(_, layers)| layers)
        .unwrap_or_default()
}

/// Right-click menu of a widget (replaces `Response::context_menu`).
/// Returns whether the menu is open.
pub fn context_menu(resp: &egui::Response, p: &Palette, body: impl FnOnce(&mut Ui)) -> bool {
    let p = &p.window();
    if !resp.enabled() {
        return false;
    }
    context_menu_popup(Popup::context_menu(resp), p, resp.secondary_clicked(), &mut dyn_once(body))
}

/// [`context_menu`] of a widget that also opens a [`dropdown`] on a left
/// click: the right-click menu needs an id of its own (egui keys both on
/// the widget's).
pub fn context_menu_of_button(resp: &egui::Response, p: &Palette, body: impl FnOnce(&mut Ui)) -> bool {
    let p = &p.window();
    if !resp.enabled() {
        return false;
    }
    context_menu_popup(
        Popup::context_menu(resp).id(resp.id.with("context_menu")),
        p,
        resp.secondary_clicked(),
        &mut dyn_once(body),
    )
}

/// [`context_menu_of_button`] that `also` opens at the pointer: a right
/// click on the buttons laid over `resp`, which take it (the system island's
/// audio controls).
pub fn context_menu_also(resp: &egui::Response, p: &Palette, also: bool, body: impl FnOnce(&mut Ui)) -> bool {
    let p = &p.window();
    if !resp.enabled() {
        return false;
    }
    let mut popup = Popup::context_menu(resp).id(resp.id.with("context_menu"));
    if also {
        popup = popup.open_memory(egui::SetOpenCommand::Bool(true));
    }
    context_menu_popup(popup, p, also || resp.secondary_clicked(), &mut dyn_once(body))
}

/// A context menu owned by a containing view instead of a transient row.
/// Its caller opens `id` in popup memory and retains the original position.
pub fn context_menu_at(ui: &Ui, id: Id, pos: egui::Pos2, p: &Palette, body: impl FnOnce(&mut Ui)) -> bool {
    let p = &p.window();
    // egui places a position on the screen: through `ui`'s scale (`bar_scale`)
    let pos = crate::ui::bar_scale::layer_rect_on_screen(ui.ctx(), ui.layer_id(), egui::Rect::from_pos(pos)).min;
    context_menu_popup(
        Popup::new(id, ui.ctx().clone(), pos, ui.layer_id())
            .kind(PopupKind::Menu)
            .layout(egui::Layout::top_down_justified(egui::Align::Min))
            .open_memory(None),
        p,
        false,
        &mut dyn_once(body),
    )
}

/// Moving or resizing any window dismisses menus at once, as the Legacy Viewer's
/// LLMenuHolderGL::handleMouseDown does before LLDragHandle/LLResizeBar take
/// capture (indra/llui/llmenugl.cpp, lldraghandle.cpp, llresizebar.cpp), and so
/// does a command that closes them (`hide_menus`). Check before painting,
/// including menus drawn before the window being moved or resized and menus
/// with external state.
pub(crate) fn dismiss_on_window_change(ctx: &egui::Context) -> bool {
    let hidden = ctx
        .data(|d| d.get_temp::<u64>(hidden_through_id()))
        .is_some_and(|frame| ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT) <= frame);
    if !hidden && !super::widgets::window_dragging(ctx) {
        return false;
    }
    Popup::close_all(ctx);
    true
}

/// egui temp data: the last frame menus are dismissed in.
fn hidden_through_id() -> Id {
    Id::unique("menus_hidden_through")
}

/// Close every open menu, including externally owned ones, until the end of
/// the frame `through` (all its layout passes).
fn hide_menus_through(ctx: &egui::Context, through: u64) {
    ctx.data_mut(|d| d.insert_temp(hidden_through_id(), through));
    Popup::close_all(ctx);
}

/// The last frame `hide_menus` or a window change dismisses menus in.
#[cfg(test)]
pub(crate) fn hidden_through(ctx: &egui::Context) -> Option<u64> {
    ctx.data(|d| d.get_temp::<u64>(hidden_through_id()))
}

/// Native move/resize events arrive between egui frames. Keep dismissal through
/// the next frame and all its layout passes, including externally owned menus.
pub(crate) fn window_geometry_changed(ctx: &egui::Context) {
    hide_menus_through(ctx, ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT) + 1);
}

/// Close every open menu, the world's pie and list menus included, for the
/// rest of this frame: the Second Life viewer's and Firestorm's
/// LLMenuHolderGL::hideMenus (indra/llui/llmenugl.cpp), called by a command
/// run while a menu is open. Call it before the menus are drawn this frame; a
/// menu opened in a later frame stays open.
pub(crate) fn hide_menus(ctx: &egui::Context) {
    hide_menus_through(ctx, ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT));
}

/// The right-click menus' popup, one copy for all of them: their bodies come
/// as `dyn` (`widgets::dyn_body`).
fn context_menu_popup(popup: Popup<'_>, p: &Palette, requested: bool, body: &mut dyn FnMut(&mut Ui)) -> bool {
    let p = &p.window();
    if dismiss_on_window_change(popup.ctx()) {
        return false;
    }
    let ctx = popup.ctx().clone();
    if super::toolbar::native_context::dismiss_repeated_click(&ctx) {
        return false;
    }
    let id = popup.get_id();
    let was_open = Popup::is_id_open(&ctx, id);
    let close = PopupCloseBehavior::CloseOnClickOutside;
    // below-right of the pointer like the world menu, pushed back into the
    // window by the area's constraint instead of flipping above it
    let shown = popup
        .align(egui::RectAlign::BOTTOM_START)
        .align_alternatives(&[])
        .close_behavior(close)
        .style(style(p))
        .show(noted(p, |ui| {
            body(ui);
            super::toolbar::native_context::append(ui, p);
        }))
        .is_some();
    if shown {
        super::toolbar::native_context::context_shown(&ctx, id, was_open, requested);
    }
    shown
}

/// Menu opened by a click on the widget `resp` (a "more actions" button, a
/// status light), with the rows and the frame of the right-click menus at
/// every level. `close` is egui's rule for the clicks inside it: a stock
/// `menu_button` closes on any of them, `CloseOnClickOutside` leaves the menu
/// open until an entry closes it. Returns whether the menu is open.
pub fn dropdown(resp: &egui::Response, p: &Palette, close: PopupCloseBehavior, body: impl FnOnce(&mut Ui)) -> bool {
    let p = &p.window();
    dropdown_placed(resp, p, close, None, body)
}

/// [`dropdown`] at a given side of the widget and distance from it: the
/// menus of the bars' islands open 10 points under their island, those at
/// its right end aligned on its right (`RectAlign::BOTTOM_END`).
pub fn dropdown_placed(
    resp: &egui::Response,
    p: &Palette,
    close: PopupCloseBehavior,
    place: Option<(egui::RectAlign, f32)>,
    body: impl FnOnce(&mut Ui),
) -> bool {
    let p = &p.window();
    if !resp.enabled() {
        return false;
    }
    if dismiss_on_window_change(&resp.ctx) {
        return false;
    }
    // a click on a voice row's slider or mute button leaves the menu open
    let close = if close == PopupCloseBehavior::CloseOnClick && clicks_kept_row(&resp.ctx, Popup::default_response_id(resp)) {
        PopupCloseBehavior::CloseOnClickOutside
    } else {
        close
    };
    placed(Popup::menu(resp), p, close, place, &mut dyn_once(body))
}

/// [`dropdown_placed`] opened by its caller instead of by a click on
/// `resp` (a button held down, a right click): `open` opens it this frame.
/// It stays open until a click outside or an entry closes it. Returns
/// whether the menu is open.
pub fn dropdown_held(
    resp: &egui::Response,
    p: &Palette,
    open: bool,
    place: Option<(egui::RectAlign, f32)>,
    body: impl FnOnce(&mut Ui),
) -> bool {
    let p = &p.window();
    if dismiss_on_window_change(&resp.ctx) {
        return false;
    }
    let popup = Popup::menu(resp).open_memory(open.then_some(egui::SetOpenCommand::Bool(true)));
    placed(popup, p, PopupCloseBehavior::CloseOnClickOutside, place, &mut dyn_once(body))
}

fn placed(
    popup: Popup<'_>,
    p: &Palette,
    close: PopupCloseBehavior,
    place: Option<(egui::RectAlign, f32)>,
    body: &mut dyn FnMut(&mut Ui),
) -> bool {
    let p = &p.window();
    use egui::containers::menu::MenuConfig;
    // the tag hands the same style and rule to the sub-menus
    let config = MenuConfig::new().close_behavior(close).style(style(p));
    let mut popup = popup;
    // (`Popup::menu`'s own without a place)
    let (asked, gap) = place.unwrap_or((egui::RectAlign::BOTTOM_START, 0.0));
    popup = popup.align(asked).gap(gap);
    let ctx = popup.ctx().clone();
    let screen = ctx.content_rect();
    // a menu of the bars is laid out in the screen's points, then scaled by
    // their ratio from its widget (`bar_scale`); one made smaller still has
    // to fit before it is, or egui would move it to another side
    let ratio = if crate::ui::bar_scale::inside(&ctx) {
        crate::ui::bar_scale::ratio(&ctx).max(1.0)
    } else {
        1.0
    };
    let mut side = Side {
        align: asked,
        room: screen.height() / ratio,
    };
    if let Some(anchor) = popup.get_anchor_rect() {
        let width = popup.get_expected_size().map_or(0.0, |size| size.x * ratio);
        let searched = searched_side(&ctx, popup.get_id());
        if let Some(kept) = searched.filter(|align| above_or_below(*align)) {
            // it keeps its side as its results come and go, rather than cross
            // its button to the side asked for once they fit there
            popup = popup.align(kept);
            side.align = popup.get_best_align();
            side.room = side_room(anchor, side.align, gap, screen) / ratio;
        } else if searched.is_some()
            && let Some([first, others @ ..]) = searched_beside(asked, searched, anchor, width, gap, screen)
        {
            // beside its button it takes the window's whole height, the same
            // at each of these places, and egui moves it back on the screen
            popup = popup.align(*first).align_alternatives(others);
            side.align = popup.get_best_align();
        } else {
            // results too wide for both sides of the button go below or
            // above it, where there is more room: egui, which measures them
            // before the bars' scale, would leave them at a side, over it
            // (`searched_beside` found neither wide enough)
            if searched.is_some() && !above_or_below(asked) {
                let room = |align| side_room(anchor, align, gap, screen);
                let (below, above) = (egui::RectAlign::BOTTOM_START, egui::RectAlign::TOP_START);
                popup = popup
                    .align(if room(above) > room(below) { above } else { below })
                    .align_alternatives(&[]);
            }
            side.align = popup.get_best_align();
            side.room = side_room(anchor, side.align, gap, screen) / ratio;
        }
    }
    let info = egui::UiStackInfo::new(egui::UiKind::Menu)
        .with_tag_value(MenuConfig::MENU_CONFIG_TAG, config)
        .with_tag_value(SIDE_TAG, side);
    popup
        .close_behavior(close)
        .style(style(p))
        .info(info)
        .show(noted(p, &mut *body))
        .is_some()
}

/// `button` opening a [`dropdown`] that closes on any click, like a stock
/// `menu_button`.
pub fn button(ui: &mut Ui, p: &Palette, button: egui::Button<'_>, body: impl FnOnce(&mut Ui)) -> egui::Response {
    let p = &p.window();
    let resp = ui.add(button);
    dropdown(&resp, p, PopupCloseBehavior::CloseOnClick, body);
    resp
}

/// Menu opened at a screen position, not attached to a widget (the world
/// right click). `open` is cleared when it closes. Returns the hovered row
/// (top level only) for the slice sounds.
pub fn popup_at(ctx: &egui::Context, id: Id, pos: egui::Pos2, open: &mut bool, p: &Palette, body: impl FnOnce(&mut Ui)) -> Option<usize> {
    let p = &p.window();
    popup_at_dyn(ctx, id, pos, open, p, &mut dyn_once(body))
}

/// `popup_at`, one copy for every body (`widgets::dyn_body`).
fn popup_at_dyn(
    ctx: &egui::Context,
    id: Id,
    pos: egui::Pos2,
    open: &mut bool,
    p: &Palette,
    body: &mut dyn FnMut(&mut Ui),
) -> Option<usize> {
    if dismiss_on_window_change(ctx) {
        *open = false;
        return None;
    }
    let layer = LayerId::new(egui::Order::Foreground, id);
    ctx.data_mut(|d| {
        d.insert_temp(
            rows_id(),
            RowTrack {
                layer,
                rows: 0,
                hovered: None,
            },
        )
    });
    // top-left corner at the pointer, moved back into the window when it
    // does not fit (LLMenuGL::showPopup), with last frame's size; on the
    // screen, from the bars' own points (`bar_scale`)
    let mut pos = crate::ui::bar_scale::to_screen_pos(ctx, pos);
    if let Some(r) = ctx.read_response(id) {
        let screen = ctx.content_rect();
        pos.x = pos.x.min(screen.right() - r.rect.width()).max(screen.left());
        pos.y = pos.y.min(screen.bottom() - r.rect.height()).max(screen.top());
    }
    Popup::new(id, ctx.clone(), PopupAnchor::Position(pos), LayerId::background())
        .kind(PopupKind::Menu)
        .align(egui::RectAlign::BOTTOM_START)
        .align_alternatives(&[])
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .style(style(p))
        .open_bool(open)
        .show(noted(p, &mut *body));
    let hovered = ctx.data(|d| d.get_temp::<RowTrack>(rows_id())).and_then(|t| t.hovered);
    ctx.data_mut(|d| d.remove::<RowTrack>(rows_id()));
    hovered
}

/// What the left of a row shows.
#[derive(Clone, Copy)]
enum Lead<'a> {
    /// A Tabler icon, by name.
    Icon(&'a str),
    /// A presence mark, whose shape remains readable without its colour.
    Status(super::presence::Shape, Color32),
    /// A picture in its own colours (an emoji), or a character when it has
    /// none.
    Picture(Option<&'a egui::TextureHandle>, &'a str),
}

/// A row of a list of suggestions shown under the keyboard (the emoji of a
/// `:code` being typed): its `picture`, the `label`, a muted `detail` at the
/// right end, lit like a hovered entry while `selected` (the arrows' choice).
/// It does not close anything: the list belongs to its field.
pub fn picture_row(
    ui: &mut Ui,
    p: &Palette,
    picture: Option<&egui::TextureHandle>,
    fallback: &str,
    label: &str,
    detail: &str,
    selected: bool,
) -> egui::Response {
    let p = &p.window();
    row_lead(ui, p, Lead::Picture(picture, fallback), label, true, End::Keys(detail), selected)
}

/// A row of a list holding the place we are in (the arrows' teleport
/// list): its `detail` muted at the right end; the `current` row is lit
/// like a hovered entry and takes no click.
pub fn current_row(ui: &mut Ui, p: &Palette, icon: &str, label: &str, detail: &str, current: bool) -> egui::Response {
    let p = &p.window();
    let sense = if current { Sense::hover() } else { Sense::click() };
    row_lead_sensed(ui, p, Lead::Icon(icon), label, true, End::Keys(detail), current, sense)
}

/// [`picture_row`] with a Tabler icon: a resident to mention, a gesture.
pub fn suggestion_row(ui: &mut Ui, p: &Palette, icon: &str, label: &str, detail: &str, selected: bool) -> egui::Response {
    let p = &p.window();
    row_lead(ui, p, Lead::Icon(icon), label, true, End::Keys(detail), selected)
}

/// One row: icon, label, right end. Hover highlight like a menu item.
fn row(ui: &mut Ui, p: &Palette, icon: &str, label: &str, enabled: bool, end: End, open: bool) -> egui::Response {
    row_lead(ui, p, Lead::Icon(icon), label, enabled, end, open)
}

fn row_lead(ui: &mut Ui, p: &Palette, lead: Lead, label: &str, enabled: bool, end: End, open: bool) -> egui::Response {
    row_lead_sensed(
        ui,
        p,
        lead,
        label,
        enabled,
        end,
        open,
        if enabled { Sense::click() } else { Sense::hover() },
    )
}

#[allow(clippy::too_many_arguments)]
fn row_lead_sensed(ui: &mut Ui, p: &Palette, lead: Lead, label: &str, enabled: bool, end: End, open: bool, sense: Sense) -> egui::Response {
    row_presented(ui, p, lead, label, label, enabled, end, open, sense)
}

#[allow(clippy::too_many_arguments)]
fn row_presented(
    ui: &mut Ui,
    p: &Palette,
    lead: Lead,
    label: &str,
    display: &str,
    enabled: bool,
    end: End,
    open: bool,
    sense: Sense,
) -> egui::Response {
    if super::toolbar::commands::scanning() {
        let icon = match lead {
            Lead::Icon(icon) => icon,
            _ => "circle-filled",
        };
        let checked = match end {
            End::Check(value) | End::CheckKeys(value, _) => Some(value),
            _ => None,
        };
        let keys = match end {
            End::Keys(keys) | End::CheckKeys(_, keys) => keys,
            _ => "",
        };
        return super::toolbar::commands::row(ui, icon, label, enabled, end == End::Caret, checked, keys);
    }
    if !filter_row(ui, p, label) {
        return hidden(ui);
    }
    let keyed = if enabled && sense.senses_click() { keyboard_row() } else { None };
    let font = FontId::proportional(12.5);
    let ink = if enabled { p.ink } else { p.muted_dim };
    let galley = ui.painter().layout_no_wrap(display.to_owned(), font.clone(), ink);
    let keys = match end {
        End::Keys(keys) | End::CheckKeys(_, keys) => {
            let color = if enabled { p.muted } else { p.muted_dim };
            Some(ui.painter().layout_no_wrap(keys.to_owned(), FontId::proportional(11.5), color))
        }
        End::Tag(tag) => Some(ui.painter().layout_no_wrap(tag.to_owned(), FontId::proportional(10.5), p.teal)),
        _ => None,
    };
    let tag_room = match end {
        End::Tag(_) => TAG_PAD * 2.0,
        End::CheckKeys(..) => CHECK_ROOM,
        _ => 0.0,
    };
    let right = keys.as_ref().map_or(RIGHT, |k| k.size().x + PAD * 2.0 + tag_room);
    let beside = PAD + ICON + PAD + right + PAD;
    // wider than its window (a window outside the viewer's, made narrow,
    // `fitted`) or than its menu of a set width (`fixed_width`): the row
    // keeps to it and its label is cut
    let room = row_room(ui);
    let galley = if beside + galley.size().x > room {
        let label = egui::RichText::new(display).font(font).color(ink);
        super::widgets::elided_galley(ui, label, (room - beside).max(0.0))
    } else {
        galley
    };
    let natural = (beside + galley.size().x).max(MIN_W.min(room));
    // natural width while egui measures the menu, then the menu's width
    let w = if ui.is_sizing_pass() {
        natural
    } else {
        ui.available_width().max(natural)
    };
    let text_height = galley.size().y.max(keys.as_ref().map_or(0.0, |keys| keys.size().y));
    // a whole number of points: a font with a tall line (OpenDyslexic)
    // makes the row taller than ROW_H, and a fractional height left its
    // letters 0.6 px off its middle at 1.25
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(w, ROW_H.max((text_height + 6.0).ceil())), sense);
    // a cut label shows whole on hover, as the other cut texts do
    // (`widgets::elided_label`)
    if galley.elided {
        resp = resp.on_hover_text(display);
    }
    // a filtered row lights up when the arrow keys or the pointer select it,
    // so that only one row is lit; Enter clicks the row it was lit on, never
    // also the one the pointer reaches in the same frame
    let hot = match keyed {
        Some(k) => {
            let selected = k.selected || (resp.hovered() && ui.input(|i| i.pointer.delta() != Vec2::ZERO) && point_row(k.index));
            if selected && k.scroll {
                resp.scroll_to_me(None);
            }
            if k.selected && k.activate {
                resp.flags.insert(egui::response::Flags::FAKE_PRIMARY_CLICKED);
            }
            selected || open
        }
        None => enabled && (resp.hovered() || open),
    };
    track(ui, hot && resp.hovered());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let painter = ui.painter();
    let mut face = p.panel;
    if hot {
        let wash = p.violet.gamma_multiply(0.35);
        painter.rect_filled(rect, ui.visuals().window_corner_radius, wash);
        face = face.blend(wash);
    }
    let tint = if !enabled {
        p.muted_dim
    } else if hot {
        p.ink
    } else {
        p.violet_light
    };
    let icon_rect = egui::Rect::from_center_size(rect.left_center() + Vec2::new(PAD + ICON * 0.5, 0.0), Vec2::splat(ICON));
    match lead {
        Lead::Icon(icon) => paint_icon(painter, icon, icon_rect, tint),
        Lead::Status(shape, color) => {
            // Cuts must be opaque, including over the hover wash (#744).
            super::presence::paint_mark(painter, icon_rect.center(), ICON * 0.38, shape, color, face);
        }
        Lead::Picture(Some(t), _) => {
            let size = t.size_vec2();
            let fit = egui::Rect::from_center_size(icon_rect.center(), size * (ICON / size.max_elem()));
            painter.image(
                t.id(),
                fit,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                super::widgets::PICTURE_TINT,
            );
        }
        Lead::Picture(None, text) => {
            painter.text(
                icon_rect.center(),
                egui::Align2::CENTER_CENTER,
                text,
                FontId::proportional(13.0),
                ink,
            );
        }
    }
    super::widgets::paint_row_text(painter, galley, rect.left() + PAD + ICON + PAD, rect.center().y, ink);
    let end_rect = egui::Rect::from_center_size(rect.right_center() - Vec2::new(PAD + 6.0, 0.0), Vec2::splat(12.0));
    match end {
        End::None | End::Check(false) => {}
        End::Caret => paint_icon(painter, "caret-right-filled", end_rect, if enabled { p.muted } else { p.muted_dim }),
        End::Down => paint_icon(painter, "caret-down-filled", end_rect, if enabled { p.muted } else { p.muted_dim }),
        End::Check(true) => paint_icon(painter, "check", end_rect, if enabled { p.violet_light } else { p.muted_dim }),
        End::Keys(_) => {
            if let Some(keys) = keys {
                let pos = super::widgets::row_text_origin(painter, &keys, rect.right() - PAD - keys.size().x, rect.center().y);
                painter.galley(pos, keys, p.muted);
            }
        }
        End::CheckKeys(checked, _) => {
            if checked {
                paint_icon(painter, "check", end_rect, if enabled { p.violet_light } else { p.muted_dim });
            }
            if let Some(keys) = keys {
                let right = rect.right() - CHECK_ROOM - keys.size().x;
                let pos = super::widgets::row_text_origin(painter, &keys, right, rect.center().y);
                painter.galley(pos, keys, if enabled { p.muted } else { p.muted_dim });
            }
        }
        End::Tag(_) => {
            if let Some(tag) = keys {
                let height = 16.0_f32.max(tag.size().y + 2.0);
                let pill = egui::Rect::from_min_size(
                    egui::pos2(rect.right() - PAD - tag.size().x - TAG_PAD * 2.0, rect.center().y - height / 2.0),
                    Vec2::new(tag.size().x + TAG_PAD * 2.0, height),
                );
                painter.rect_filled(pill, ui.visuals().window_corner_radius, p.teal.gamma_multiply(0.12));
                super::widgets::paint_ink_centered(painter, tag, pill.center(), p.teal);
            }
        }
    }
    resp
}

/// A menu row whose response belongs to a layout editor. Inactive commands
/// stay grey but can still be rearranged; the caller guards command execution.
#[allow(clippy::too_many_arguments)]
pub(crate) fn editable_row(
    ui: &mut Ui,
    p: &Palette,
    icon: &str,
    label: &str,
    enabled: bool,
    checked: Option<bool>,
    down: Option<bool>,
    editable: bool,
) -> egui::Response {
    let p = &p.window();
    let end = match down {
        Some(true) => End::Down,
        Some(false) => End::Caret,
        None => checked.map_or(End::None, End::Check),
    };
    let sense = if editable {
        Sense::click_and_drag()
    } else if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    // a sub-menu heading stays lit while its sub-menu is open, as in
    // [`submenu`]
    let open = matches!(end, End::Caret) && sub_menu_open(ui);
    row_lead_sensed(ui, p, Lead::Icon(icon), label, enabled, end, open, sense)
}

/// A catalogue menu row: always its icon and its label, so it needs no
/// tooltip repeating the label, and the keys of its shortcut (an empty
/// `keys` shows none).
#[allow(clippy::too_many_arguments)]
pub(crate) fn command_row(
    ui: &mut Ui,
    p: &Palette,
    icon: &str,
    label: &str,
    enabled: bool,
    checked: Option<bool>,
    editable: bool,
    keys: &str,
) -> egui::Response {
    let p = &p.window();
    let sense = if editable {
        Sense::click_and_drag()
    } else if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let end = match checked {
        Some(on) if keys.is_empty() => End::Check(on),
        Some(on) => End::CheckKeys(on, keys),
        None if keys.is_empty() => End::None,
        None => End::Keys(keys),
    };
    row_presented(ui, p, Lead::Icon(icon), label, label, enabled, end, false, sense)
}

/// [`editable_row`] with the keys of the entry's shortcut at its right end
/// (an empty `keys` shows none).
#[allow(clippy::too_many_arguments)]
pub(crate) fn editable_row_keys(
    ui: &mut Ui,
    p: &Palette,
    icon: &str,
    label: &str,
    enabled: bool,
    checked: Option<bool>,
    down: Option<bool>,
    editable: bool,
    keys: &str,
) -> egui::Response {
    let p = &p.window();
    if keys.is_empty() || down.is_some() {
        return editable_row(ui, p, icon, label, enabled, checked, down, editable);
    }
    let end = checked.map_or(End::Keys(keys), |on| End::CheckKeys(on, keys));
    let sense = if editable {
        Sense::click_and_drag()
    } else if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    row_lead_sensed(ui, p, Lead::Icon(icon), label, enabled, end, false, sense)
}

/// One absolute cell of an editable menu toolbar, including its empty cells.
pub(crate) fn icon_cell(ui: &mut Ui, p: &Palette, icon: &str, label: &str, enabled: bool, editable: bool, size: Vec2) -> egui::Response {
    let p = &p.window();
    let sense = if editable {
        Sense::click_and_drag()
    } else if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    if editable {
        ui.painter().rect_stroke(
            rect.shrink(1.0),
            ui.visuals().widgets.inactive.corner_radius,
            Stroke::new(1.0, p.raised),
            egui::StrokeKind::Inside,
        );
    }
    if resp.hovered() && (editable || enabled) {
        ui.painter()
            .rect_filled(rect, ui.visuals().window_corner_radius, p.violet.gamma_multiply(0.35));
    }
    if !icon.is_empty() {
        paint_icon(
            ui.painter(),
            icon,
            egui::Rect::from_center_size(rect.center(), Vec2::splat(ICON)),
            if enabled { p.violet_light } else { p.muted_dim },
        );
    }
    if label.is_empty() { resp } else { resp.on_hover_text(label) }
}

/// Preserve the parent when a child editor handles its own dismissal.
pub(crate) fn keep_parent_open_this_pass(ui: &Ui) {
    let id = ui.layer_id().id.with("menu_child_close_guard");
    egui::containers::menu::MenuState::from_ui(ui, |state, _| state.open_item = Some(id));
    egui::containers::menu::MenuState::mark_shown(ui.ctx(), id);
}

/// Child choice panel using the same surface and popup hierarchy as menus.
pub(crate) fn choice_panel(ui: &Ui, p: &Palette, id: Id, pos: egui::Pos2, open: &mut bool, body: impl FnOnce(&mut Ui)) {
    let p = &p.window();
    // Register the child in egui's menu hierarchy so a click in its name
    // field does not dismiss the menu being edited underneath it.
    egui::containers::menu::MenuState::from_ui(ui, |state, _| state.open_item = Some(id));
    let pos = crate::ui::bar_scale::layer_rect_on_screen(ui.ctx(), ui.layer_id(), egui::Rect::from_pos(pos)).min;
    Popup::new(id, ui.ctx().clone(), PopupAnchor::Position(pos), ui.layer_id())
        .kind(PopupKind::Menu)
        .align(egui::RectAlign::BOTTOM_START)
        .align_alternatives(&[])
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .style(style(p))
        .open_bool(open)
        .show(noted(p, body));
}

/// A menu's editing companion, kept beside its owner until it is locked again.
pub(crate) fn settings_panel(ui: &Ui, p: &Palette, id: Id, body: impl FnOnce(&mut Ui)) {
    let p = &p.window();
    ui.ctx().data_mut(|d| d.insert_temp(ui.layer_id().id.with("editing_companion"), id));
    let deepest = egui::containers::menu::MenuState::is_deepest_open_sub_menu(ui.ctx(), ui.layer_id().id);
    egui::containers::menu::MenuState::from_ui(ui, |state, _| {
        if deepest {
            state.open_item = Some(id);
        }
    });
    let anchor = crate::ui::bar_scale::layer_rect_on_screen(ui.ctx(), ui.layer_id(), ui.min_rect().expand(4.0));
    let work = ui.ctx().content_rect();
    let left = anchor.left() - work.left() - 8.0;
    let right = work.right() - anchor.right() - 8.0;
    let width = left.max(right).clamp(160.0, 340.0).min(work.width());
    let (align, other) = if right >= left {
        (egui::RectAlign::RIGHT_END, egui::RectAlign::LEFT_END)
    } else {
        (egui::RectAlign::LEFT_END, egui::RectAlign::RIGHT_END)
    };
    Popup::new(id, ui.ctx().clone(), PopupAnchor::ParentRect(anchor), ui.layer_id())
        .kind(PopupKind::Menu)
        .align(align)
        .align_alternatives(&[other])
        .gap(8.0)
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .close_behavior(PopupCloseBehavior::IgnoreClicks)
        .style(style(p))
        .frame(egui::Frame::NONE)
        .open(true)
        .show(noted(p, |ui| {
            let spacing = ui.ctx().global_style().spacing.item_spacing;
            ui.spacing_mut().item_spacing = spacing;
            super::widgets::overlay(ui, p, egui::Margin::same(12), |ui| {
                ui.set_width((width - 24.0).max(1.0));
                super::widgets::organization_typography(ui);
                body(ui);
            });
        }));
}

/// Editing can cross between the menu, its submenus and the settings shelf.
/// The owner handles clicks outside that complete region in editing mode.
pub(crate) fn editable_submenu(
    ui: &mut Ui,
    p: &Palette,
    response: &egui::Response,
    editing: bool,
    click_only: bool,
    persistent: bool,
    body: impl FnOnce(&mut Ui),
) {
    let p = &p.window();
    if click_only {
        if response.clicked() {
            response.request_focus();
        }
        let id = egui::containers::menu::SubMenu::id_from_widget_id(response.id);
        let open = egui::containers::menu::MenuState::from_ui(ui, |state, _| state.open_item == Some(id));
        if open && response.clicked_by(egui::PointerButton::Primary) {
            egui::containers::menu::MenuState::from_ui(ui, |state, _| state.open_item = None);
            return;
        }
    }
    let mut submenu = egui::containers::menu::SubMenu::new();
    if editing {
        // The companion only guards the parent's outside clicks. It must not
        // count as an already open submenu, which would suppress hover opening.
        let companion = ui.ctx().data(|d| d.get_temp::<Id>(ui.layer_id().id.with("editing_companion")));
        egui::containers::menu::MenuState::from_ui(ui, |state, _| {
            if state.open_item == companion {
                state.open_item = None;
            }
        });
        submenu = submenu.config(
            egui::containers::menu::MenuConfig::new()
                .close_behavior(PopupCloseBehavior::IgnoreClicks)
                .style(style(p)),
        );
    } else if persistent {
        // Scene checkable choices stay open until an action explicitly closes
        // them. Preserve the hierarchy's normal outside-click dismissal.
        submenu = submenu.config(
            egui::containers::menu::MenuConfig::new()
                .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                .style(style(p)),
        );
    }
    let hover_guard = response.id.with("click_only_hover_guard");
    if click_only {
        // A temporary sibling suppresses native hover opening, while the
        // submenu still handles pointer activation, focus and arrow keys.
        egui::containers::menu::MenuState::mark_shown(ui.ctx(), hover_guard);
        egui::containers::menu::MenuState::from_ui(ui, |state, _| {
            if state.open_item.is_none() {
                state.open_item = Some(hover_guard);
            }
        });
    }
    show_submenu(ui, p, response, submenu, &mut dyn_once(body));
    if click_only {
        egui::containers::menu::MenuState::from_ui(ui, |state, _| {
            if state.open_item == Some(hover_guard) {
                state.open_item = None;
            }
        });
    }
}

/// Horizontal room inside a tag.
const TAG_PAD: f32 = 6.0;

/// Entry with a detail at its right end (where a landmark leads); true when
/// clicked (the menu closes).
pub fn item_detail(ui: &mut Ui, p: &Palette, icon: &str, label: &str, detail: &str) -> bool {
    let p = &p.window();
    let clicked = row(ui, p, icon, label, true, End::Keys(detail), false).clicked();
    if clicked && !super::toolbar::commands::scanning() {
        ui.close();
    }
    clicked
}

/// Entry with a small teal tag at its right end (a suggestion); true when
/// clicked (the menu closes).
pub fn item_tag(ui: &mut Ui, p: &Palette, icon: &str, label: &str, tag: &str) -> bool {
    let p = &p.window();
    let clicked = row(ui, p, icon, label, true, End::Tag(tag), false).clicked();
    if clicked && !super::toolbar::commands::scanning() {
        ui.close();
    }
    clicked
}

/// The title of a group of entries: small capitals, muted.
pub fn section(ui: &mut Ui, p: &Palette, title: &str) {
    let p = &p.window();
    if super::toolbar::commands::scanning() {
        return;
    }
    if filtering() {
        return;
    }
    let galley = ui
        .painter()
        .layout_no_wrap(title.ui_upper(), FontId::new(10.5, super::fonts::semibold(ui.ctx())), p.muted_dim);
    let w = if ui.is_sizing_pass() {
        (galley.size().x + PAD * 2.0).max(MIN_W).min(row_window_room(ui))
    } else {
        ui.available_width()
    };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 18.0_f32.max(galley.size().y + 2.0)), Sense::hover());
    ui.painter().galley(
        egui::pos2(rect.left() + PAD - 1.0, rect.bottom() - galley.size().y - 1.0),
        galley,
        p.muted_dim,
    );
}

fn paint_icon(painter: &egui::Painter, icon: &str, rect: egui::Rect, tint: Color32) {
    match super::icons::global(icon) {
        Some(t) => {
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            painter.image(t.id(), rect, uv, tint);
        }
        // no icon theme: a small dot keeps the column aligned
        None => {
            painter.circle_filled(rect.center(), 2.0, tint);
        }
    }
}

/// Count the top-level rows of the [`popup_at`] menu (hover sounds).
fn track(ui: &Ui, hovered: bool) {
    let layer = ui.layer_id();
    ui.ctx().data_mut(|d| {
        if let Some(mut t) = d.get_temp::<RowTrack>(rows_id())
            && t.layer == layer
        {
            if hovered {
                t.hovered = Some(t.rows);
            }
            t.rows += 1;
            d.insert_temp(rows_id(), t);
        }
    });
}

/// Enabled entry; true when clicked (the menu closes).
pub fn item(ui: &mut Ui, p: &Palette, icon: &str, label: &str) -> bool {
    let p = &p.window();
    item_if(ui, p, icon, label, true)
}

/// A toolbar catalogue command with a right-click action to add or remove
/// its toolbar button. `menu::command(…, key).toolbar_command(id)` gives the
/// same row a stable menu identity for interface customization.
pub fn toolbar_command(ui: &mut Ui, p: &Palette, id: &'static str) -> bool {
    let p = &p.window();
    catalogue_row(ui, p, id, None, true, End::None, "")
}

pub fn toolbar_command_keys(ui: &mut Ui, p: &Palette, id: &'static str, keys: &str) -> bool {
    let p = &p.window();
    catalogue_row(ui, p, id, None, true, End::Keys(keys), "")
}

/// A catalogue command with its shortcut in the keys column, greyed out
/// when `enabled` is false, under the menu's own `label`: the Build menu's
/// modes do not repeat the "Build - " their buttons and the catalogue carry.
pub fn toolbar_command_keys_if(ui: &mut Ui, p: &Palette, id: &'static str, label: &str, enabled: bool, keys: &str) -> bool {
    let p = &p.window();
    catalogue_row(ui, p, id, Some(label), enabled, End::Keys(keys), "")
}

pub fn toolbar_command_check(ui: &mut Ui, p: &Palette, id: &'static str, checked: bool) -> bool {
    let p = &p.window();
    catalogue_row(ui, p, id, None, true, End::Check(checked), "")
}

pub fn toolbar_command_tip(ui: &mut Ui, p: &Palette, id: &'static str, enabled: bool, tip: &str) -> bool {
    let p = &p.window();
    catalogue_row(ui, p, id, None, enabled, End::None, tip)
}

fn catalogue_row(ui: &mut Ui, p: &Palette, id: &'static str, label: Option<&str>, enabled: bool, end: End<'_>, tip: &str) -> bool {
    let Some(command) = super::toolbar::command(id) else { return false };
    // Unavailable actions can still be added to a toolbar for later use.
    let response = row_lead_sensed(
        ui,
        p,
        Lead::Icon(command.icon),
        label.unwrap_or(command.label()),
        enabled,
        end,
        false,
        Sense::click(),
    );
    let clicked = enabled && response.clicked();
    if !tip.is_empty() {
        response.on_hover_text(tip);
    }
    if clicked && !super::toolbar::commands::scanning() {
        ui.close();
    }
    clicked
}

/// Entry greyed out when `enabled` is false (Firestorm's on_enable).
pub fn item_if(ui: &mut Ui, p: &Palette, icon: &str, label: &str, enabled: bool) -> bool {
    let p = &p.window();
    let clicked = row(ui, p, icon, label, enabled, End::None, false).clicked();
    if clicked && !super::toolbar::commands::scanning() {
        ui.close();
    }
    clicked && enabled
}

/// Entry with the keys of its shortcut at the right end; true when clicked
/// (the menu closes).
pub fn item_keys(ui: &mut Ui, p: &Palette, icon: &str, label: &str, keys: &str) -> bool {
    let p = &p.window();
    let clicked = row(ui, p, icon, label, true, End::Keys(keys), false).clicked();
    if clicked && !super::toolbar::commands::scanning() {
        ui.close();
    }
    clicked
}

/// Entry with a tooltip (an empty `tip` shows none), greyed out when
/// `enabled` is false; true when clicked (the menu closes).
pub fn item_tip(ui: &mut Ui, p: &Palette, icon: &str, label: &str, enabled: bool, tip: &str) -> bool {
    let p = &p.window();
    let resp = row(ui, p, icon, label, enabled, End::None, false);
    let clicked = resp.clicked();
    if !tip.is_empty() {
        resp.on_hover_text(tip);
    }
    if clicked && !super::toolbar::commands::scanning() {
        ui.close();
    }
    clicked && enabled
}

/// Firestorm entry Aurora does not do yet: greyed, with a tooltip.
pub fn todo(ui: &mut Ui, p: &Palette, icon: &str, label: &str) {
    let p = &p.window();
    row(ui, p, icon, label, false, End::None, false).on_hover_text(not_yet());
}

/// Check entry (menu_item_check); true when clicked (the menu closes).
pub fn check(ui: &mut Ui, p: &Palette, icon: &str, label: &str, checked: bool, enabled: bool) -> bool {
    let p = &p.window();
    let clicked = row(ui, p, icon, label, enabled, End::Check(checked), false).clicked();
    if clicked && !super::toolbar::commands::scanning() {
        ui.close();
    }
    clicked && enabled
}

/// Check entry with the keys of its shortcut (an empty `keys` shows none);
/// true when clicked (the menu closes).
pub fn check_keys(ui: &mut Ui, p: &Palette, icon: &str, label: &str, checked: bool, enabled: bool, keys: &str) -> bool {
    let p = &p.window();
    let clicked = row(ui, p, icon, label, enabled, End::CheckKeys(checked, keys), false).clicked();
    if clicked && !super::toolbar::commands::scanning() {
        ui.close();
    }
    clicked && enabled
}

/// Check entry that closes the menu only when it turns on, and leaves it
/// open, redrawn with the new state, when it turns off ("Lock interface":
/// unlocking shows the rows the lock hid, human request, 2026-11-29).
pub fn check_closes_on(ui: &mut Ui, p: &Palette, icon: &str, label: &str, checked: bool) -> bool {
    let p = &p.window();
    let response = row(ui, p, icon, label, true, End::Check(checked), false);
    if checked {
        // a menu that closes on any click stays open for this row
        keep_open_on(ui, response.rect);
    }
    let clicked = response.clicked();
    if clicked && !checked && !super::toolbar::commands::scanning() {
        ui.close();
    }
    clicked
}

/// Check entry that leaves the menu open (several options in a row, like
/// the blocked properties of a block list entry).
pub fn toggle(ui: &mut Ui, p: &Palette, icon: &str, label: &str, on: &mut bool) -> bool {
    let p = &p.window();
    toggle_keys(ui, p, icon, label, on, "")
}

/// `toggle` with a tooltip.
pub fn toggle_tip(ui: &mut Ui, p: &Palette, icon: &str, label: &str, on: &mut bool, tip: &str) -> bool {
    let p = &p.window();
    toggle_row(ui, p, icon, label, on, "").on_hover_text(tip).clicked()
}

/// `toggle` with the keys of its shortcut (an empty `keys` shows none).
pub fn toggle_keys(ui: &mut Ui, p: &Palette, icon: &str, label: &str, on: &mut bool, keys: &str) -> bool {
    let p = &p.window();
    toggle_row(ui, p, icon, label, on, keys).clicked()
}

/// The row of `toggle_keys` and `toggle_tip`: flips `on` when clicked.
fn toggle_row(ui: &mut Ui, p: &Palette, icon: &str, label: &str, on: &mut bool, keys: &str) -> egui::Response {
    let end = if keys.is_empty() {
        End::Check(*on)
    } else {
        End::CheckKeys(*on, keys)
    };
    let resp = row(ui, p, icon, label, true, end, false);
    if resp.clicked() {
        *on = !*on;
    }
    resp
}

/// Entry that leaves the menu open (a step before the menu's own action,
/// like ticking several rows at once); true when clicked and enabled.
pub fn item_stays(ui: &mut Ui, p: &Palette, icon: &str, label: &str, enabled: bool) -> bool {
    let p = &p.window();
    row(ui, p, icon, label, enabled, End::None, false).clicked() && enabled
}

/// [`toggle`] that can be greyed out (a choice past its limit).
pub fn toggle_if(ui: &mut Ui, p: &Palette, icon: &str, label: &str, on: &mut bool, enabled: bool) -> bool {
    let p = &p.window();
    let clicked = row(ui, p, icon, label, enabled, End::Check(*on), false).clicked() && enabled;
    if clicked {
        *on = !*on;
    }
    clicked
}

/// Entry opening a sub-menu on hover (▸). A disabled sub-menu does not open.
pub fn submenu(ui: &mut Ui, p: &Palette, icon: &str, label: &str, enabled: bool, body: impl FnOnce(&mut Ui)) {
    let p = &p.window();
    submenu_heading(ui, p, icon, label, enabled, body);
}

/// [`submenu`] that returns its own row, for a heading that is also an
/// action when clicked (the import menu).
pub fn submenu_heading(ui: &mut Ui, p: &Palette, icon: &str, label: &str, enabled: bool, body: impl FnOnce(&mut Ui)) -> egui::Response {
    let p = &p.window();
    command_submenu(ui, p, icon, label, enabled, body)
}

pub(crate) fn command_submenu(
    ui: &mut Ui,
    p: &Palette,
    icon: &str,
    label: &str,
    enabled: bool,
    body: impl FnOnce(&mut Ui),
) -> egui::Response {
    let p = &p.window();
    command_submenu_dyn(ui, p, icon, label, enabled, &mut dyn_once(body))
}

/// `command_submenu`, one copy for every body (`widgets::dyn_body`).
fn command_submenu_dyn(ui: &mut Ui, p: &Palette, icon: &str, label: &str, enabled: bool, body: &mut dyn FnMut(&mut Ui)) -> egui::Response {
    if super::toolbar::commands::scanning() {
        let response = super::toolbar::commands::row(ui, icon, label, enabled, true, None, "");
        super::toolbar::commands::descend(ui, enabled, &mut *body);
        return response;
    }
    // a search lists the entries of an available sub-menu in place
    if enabled && filtering() {
        FILTER.with_borrow_mut(|f| f.as_mut().map(|f| f.path.push(label.to_owned())));
        body(ui);
        FILTER.with_borrow_mut(|f| f.as_mut().map(|f| f.path.pop()));
        return hidden(ui);
    }
    let open = enabled && sub_menu_open(ui);
    let resp = row_presented(
        ui,
        p,
        Lead::Icon(icon),
        label,
        label,
        enabled,
        End::Caret,
        open,
        Sense::click_and_drag(),
    );
    if enabled {
        show_submenu(ui, p, &resp, egui::containers::menu::SubMenu::new(), body);
    }
    resp
}

/// `SubMenu::show`, right in a layer egui scales too (the menus of the bars
/// at their own scale, `bar_scale`). egui 0.37 compares the pointer, on the
/// screen, with the rects of the row, of its menu and of the sub-menu in
/// their layers' own points: a scaled menu opened the sub-menu of another
/// row than the one under the pointer (#6015).
/// egui also reads the hover from the whole row, the part cut by the menu's
/// scroll area included ([`fitted`]): the pointer resting on an arrow opened
/// the sub-menu of the heading scrolled under it. Only what shows counts.
/// The body is noted as a menu's here (`noted`), and comes as `dyn`: one
/// copy of the sub-menu for all of them (`widgets::dyn_body`).
fn show_submenu(ui: &Ui, p: &Palette, row: &egui::Response, submenu: egui::containers::menu::SubMenu, body: &mut dyn FnMut(&mut Ui)) {
    use egui::containers::menu::{MenuState, SubMenu};
    let ctx = ui.ctx();
    // egui reads the hover from `rect`, and places the sub-menu from
    // `interact_rect` (the row inside its clip), which it maps to the
    // screen itself
    let mut on_screen = row.clone();
    on_screen.rect = row.interact_rect;
    let Some(to_screen) = ctx.layer_transform_to_global(row.layer_id) else {
        submenu.show(ui, &on_screen, noted(p, &mut *body));
        return;
    };
    on_screen.rect = to_screen.mul_rect(on_screen.rect);
    let id = SubMenu::id_from_widget_id(row.id);
    let is_open = || MenuState::from_ui(ui, |state, _| state.open_item == Some(id));
    let was_open = is_open();
    // what sets egui's private `MenuState::ignore_hover`, read before egui
    // handles it: Enter, Space or the right arrow on the focused row, or the
    // focus that comes to it (Tab too, which egui leaves out: harmless, the
    // next move of the pointer counts again)
    let by_keyboard = row.gained_focus()
        || (row.has_focus()
            && ((row.clicked() && !row.clicked_by(egui::PointerButton::Primary)) || ctx.input(|i| i.key_pressed(egui::Key::ArrowRight))));
    let shown = submenu.show(ui, &on_screen, noted(p, &mut *body));

    // An open sub-menu closes as the pointer comes to another row of its
    // menu, unless it is on its way to the sub-menu: decided again here,
    // from what is on the screen. Only once the pointer moved since the
    // sub-menu opened or was last entered with the keyboard, so that a
    // resting pointer leaves that one alone, as in egui.
    let moved_id = id.with("pointer_moved");
    let moving = ctx.input(|i| i.pointer.delta() != Vec2::ZERO);
    let moved = was_open && !by_keyboard && (moving || ctx.data(|d| d.get_temp::<bool>(moved_id)).unwrap_or(false));
    ctx.data_mut(|d| d.insert_temp(moved_id, moved));
    let (Some(shown), Some(pos)) = (shown, ctx.pointer_hover_pos()) else {
        return;
    };
    if !moved || ctx.input(|i| i.pointer.any_click()) || ui.will_parent_close() || shown.response.should_close() {
        return;
    }
    let sub = crate::ui::bar_scale::layer_rect_on_screen(ctx, shown.response.layer_id, shown.response.rect);
    let towards = ctx.input(|i| i.pointer.is_moving_towards_rect(&sub));
    let menu = MenuState::from_ui(ui, |_, stack| stack.unique_id);
    let in_menu = ctx.layer_id_at(pos) == Some(row.layer_id)
        && ctx
            .read_response(menu)
            .is_some_and(|menu| to_screen.mul_rect(menu.rect).contains(pos));
    let other_row = in_menu && !on_screen.rect.contains(pos) && !shown.response.contains_pointer();
    if !other_row {
        return;
    }
    let open = is_open();
    if open && !towards {
        MenuState::from_ui(ui, |state, _| state.open_item = None);
        ctx.request_repaint();
    } else if !open && towards && moving {
        // egui closed it on its way to a part of the sub-menu its own
        // points do not reach
        MenuState::from_ui(ui, |state, _| state.open_item = Some(id));
    }
    if towards {
        ctx.request_repaint();
    }
}

/// Whether the sub-menu of the row about to be allocated in `ui` is open:
/// its row stays lit while it is, so the path taken through the menus shows
/// (LLMenuItemBranchGL::draw, indra/llui/llmenugl.cpp, highlights a branch
/// while its branch menu is visible). egui keeps that state in the menu's
/// `MenuState::open_item`, not in the popup memory that `Popup::is_id_open`
/// reads, which never saw a sub-menu open.
fn sub_menu_open(ui: &Ui) -> bool {
    let id = egui::containers::menu::SubMenu::id_from_widget_id(ui.next_auto_id());
    egui::containers::menu::MenuState::from_ui(ui, |state, _| state.open_item == Some(id))
}

/// Entry whose icon is a color dot (the mini-map marks); true when clicked.
pub fn swatch(ui: &mut Ui, p: &Palette, color: Color32, label: &str) -> bool {
    let p = &p.window();
    let resp = row(ui, p, "", label, true, End::None, false);
    dot(ui, p, &resp, color);
    if resp.clicked() && !super::toolbar::commands::scanning() {
        ui.close();
    }
    resp.clicked()
}

/// Presence entry with a check mark, leaving the menu open; true when clicked.
pub fn status_toggle(ui: &mut Ui, p: &Palette, shape: super::presence::Shape, color: Color32, label: &str, on: bool) -> bool {
    let p = &p.window();
    row_lead(ui, p, Lead::Status(shape, color), label, true, End::Check(on), false).clicked()
}

/// The color dot of a swatch row, in the icon column.
fn dot(ui: &Ui, p: &Palette, row: &egui::Response, color: Color32) {
    let c = row.rect.left_center() + Vec2::new(PAD + ICON * 0.5, 0.0);
    ui.painter().circle_filled(c, ICON * 0.38, color);
    ui.painter().circle_stroke(c, ICON * 0.38, Stroke::new(1.0, p.raised));
}

/// What a resident's voice row shows: the avatar inspector's volume_slider
/// and mute_btn (LLInspectAvatar::updateVolumeSlider, inspect_avatar.xml).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceVolume {
    /// 0..1, 0.5 heard as they send it (LLSpeakerVolumeStorage).
    pub volume: f32,
    /// Their voice is blocked (LLMute::flagVoiceChat): the slider shows 0,
    /// greyed, as the inspector does.
    pub muted: bool,
    /// The mute button works: not a Linden (the inspector greys it).
    pub can_mute: bool,
    /// Whether a moderator muted them in nearby voice, when we moderate it
    /// (LLNearbyVoiceModeration::isNearbyChatModerator): the "for
    /// everyone" entries under the row.
    pub moderated: Option<bool>,
}

/// A change made on a [`voice_volume`] row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VoiceEdit {
    Volume(f32),
    ToggleMute,
}

/// The percentage next to the slider: 0.5 (as sent) is 100 %, its top end
/// 200 %, like the volume menu of a call's participants.
pub fn volume_percent(volume: f32) -> i32 {
    (volume.clamp(0.0, 1.0) * 200.0).round() as i32
}

const VOICE_ROW_H: f32 = 28.0;
const VOICE_PERCENT_W: f32 = 38.0;
const VOICE_BUTTON: f32 = 20.0;

/// A resident's voice as the first row of their menu: the speaker in the
/// icon column, the volume slider, its percentage and the voice mute button
/// at the right end. Dragging or clicking it leaves the menu open; the
/// change is returned at once (applied live by the app).
pub fn voice_volume(ui: &mut Ui, p: &Palette, v: VoiceVolume) -> Option<VoiceEdit> {
    let p = &p.window();
    let natural = MIN_W + 40.0;
    let w = if ui.is_sizing_pass() {
        natural
    } else {
        ui.available_width().max(natural)
    };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, VOICE_ROW_H), Sense::hover());
    keep_open_on(ui, rect);
    if !ui.is_rect_visible(rect) {
        return None;
    }
    let shown = if v.muted { 0.0 } else { v.volume };
    let icon_rect = egui::Rect::from_center_size(rect.left_center() + Vec2::new(PAD + ICON * 0.5, 0.0), Vec2::splat(ICON));
    let tint = if v.muted { p.muted_dim } else { p.violet_light };
    paint_icon(ui.painter(), super::audio::speaker_icon(shown, v.muted), icon_rect, tint);
    // the mute button where the other rows draw their check mark
    let button = egui::Rect::from_center_size(rect.right_center() - Vec2::new(PAD + 6.0, 0.0), Vec2::splat(VOICE_BUTTON));
    let percent_right = button.left() - 6.0;
    let slider = egui::Rect::from_min_max(
        egui::pos2(rect.left() + PAD + ICON + PAD, rect.top()),
        egui::pos2(percent_right - VOICE_PERCENT_W, rect.bottom()),
    );
    let mut edit = None;
    let mut value = shown;
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("voice_volume_slider")
            .max_rect(slider)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.spacing_mut().slider_width = slider.width();
    let r = super::widgets::volume_slider(&mut child, &mut value, super::widgets::VolumeScale::Voice, !v.muted, |s| {
        s.show_value(false).trailing_fill(true)
    })
    .on_hover_text(aurora_i18n::tr!("ui-call-voice-volume"));
    if r.changed() && !v.muted {
        edit = Some(VoiceEdit::Volume(value));
    }
    ui.painter().text(
        egui::pos2(percent_right, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        format!("{} %", volume_percent(value)),
        FontId::proportional(11.5),
        if v.muted { p.muted_dim } else { p.muted },
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("voice_volume_mute")
            .max_rect(button)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let clicked = if v.can_mute {
        let tip = if v.muted {
            aurora_i18n::tr!("ui-call-unmute-voice")
        } else {
            aurora_i18n::tr!("ui-call-mute-voice")
        };
        super::widgets::icon_toggle(&mut child, p, "microphone-off", tip, v.muted)
    } else {
        super::widgets::icon_button(
            &mut child,
            p,
            "microphone-off",
            aurora_i18n::tr!("ui-call-mute-voice-linden"),
            false,
        )
    };
    if clicked {
        edit = Some(VoiceEdit::ToggleMute);
    }
    edit
}

/// A menu that closes on any click stays open for a click on `rect`, drawn
/// this frame: a value typed in the menu (the radar's radius, #5792).
/// Several rows of a menu can ask it (the radius and the age alert's
/// threshold): each is kept, the first frame's list is replaced.
pub fn keep_open_on(ui: &Ui, rect: egui::Rect) {
    let key = keep_open_id(ui.layer_id());
    let frame = ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ui.ctx().data_mut(|d| {
        let kept = d.get_temp_mut_or_default::<(u64, Vec<egui::Rect>)>(key);
        if kept.0 != frame {
            *kept = (frame, Vec::new());
        }
        kept.1.push(rect);
    });
}

/// egui temp data: where the rows of the menu in `layer` that keep it open
/// (`keep_open_on`) were drawn, and in which frame.
fn keep_open_id(layer: LayerId) -> Id {
    Id::unique("aurora_menu_keep_open").with(layer.id)
}

/// What a menu taller than its window scrolls with ([`fitted`]): its arrow
/// rows and its scroll bar, with the window and the layer they are drawn in,
/// in that layer's points.
type ScrollParts = Vec<(egui::ViewportId, LayerId, egui::Rect)>;

/// egui temp data: the [`ScrollParts`] of the menus on the screen, and the
/// frame they were drawn in.
fn scroll_parts_id() -> Id {
    Id::unique("aurora_menu_scroll_parts")
}

/// Notes where the arrow rows and the scroll bar of the menu in `ui` are,
/// for [`clicks_kept_row`]: one list for every menu, sub-menus included,
/// whose clicks a menu that closes on any click would otherwise take. In the
/// layer's own points: a menu of the bars gets its place on the screen once
/// it is drawn (`bar_scale::finish`), after this.
fn note_scroll_parts(ui: &Ui, rects: [egui::Rect; 3]) {
    let ctx = ui.ctx();
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    let viewport = ctx.viewport_id();
    ctx.data_mut(|d| {
        let noted = d.get_temp_mut_or_default::<(u64, ScrollParts)>(scroll_parts_id());
        if noted.0 != frame {
            *noted = (frame, Vec::new());
        }
        noted.1.extend(rects.map(|rect| (viewport, ui.layer_id(), rect)));
    });
}

/// A click this frame lands on a row the menu `popup` drew last frame with
/// `keep_open_on` (a voice row, a typed value), or on an arrow row or the
/// scroll bar of a menu taller than its window: a menu that closes on any
/// click stays open for it.
pub(crate) fn clicks_kept_row(ctx: &egui::Context, popup: Id) -> bool {
    let now = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    let Some(pos) = ctx.input(|i| i.pointer.interact_pos().filter(|_| i.pointer.any_click())) else {
        return false;
    };
    // (each window has its own points: a menu that scrolls in another one is
    // not under this pointer)
    let here = ctx.viewport_id();
    let scrolls = ctx
        .data(|d| d.get_temp::<(u64, ScrollParts)>(scroll_parts_id()))
        .filter(|(frame, _)| frame + 1 >= now)
        .is_some_and(|(_, parts)| {
            parts.iter().any(|(viewport, layer, rect)| {
                *viewport == here && crate::ui::bar_scale::layer_rect_on_screen(ctx, *layer, *rect).contains(pos)
            })
        });
    scrolls || clicks_own_row(ctx, popup)
}

/// A click this frame lands on a row the menu `popup` drew last frame with
/// `keep_open_on`.
fn clicks_own_row(ctx: &egui::Context, popup: Id) -> bool {
    let layer = LayerId::new(egui::Order::Foreground, popup);
    let Some((frame, rects)) = ctx.data(|d| d.get_temp::<(u64, Vec<egui::Rect>)>(keep_open_id(layer))) else {
        return false;
    };
    frame + 1 >= ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT)
        && ctx.input(|i| i.pointer.any_click() && i.pointer.interact_pos().is_some_and(|pos| rects.iter().any(|r| r.contains(pos))))
}

/// Thin line between groups of entries.
pub fn separator(ui: &mut Ui, p: &Palette) {
    let p = &p.window();
    if super::toolbar::commands::scanning() {
        super::toolbar::commands::information("", "", true);
        return;
    }
    if filtering() {
        return;
    }
    let w = if ui.is_sizing_pass() { MIN_W } else { ui.available_width() };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 7.0), Sense::hover());
    ui.painter()
        .hline(rect.x_range().shrink(4.0), rect.center().y, super::widgets::divider_stroke(p));
}

/// Muted line that is not an action (an avatar's complexity…).
pub fn info(ui: &mut Ui, p: &Palette, icon: &str, text: &str) {
    let p = &p.window();
    if super::toolbar::commands::scanning() {
        super::toolbar::commands::information(icon, text, false);
        return;
    }
    info_line(
        ui,
        icon,
        text,
        FontId::proportional(11.5),
        ICON - 2.0,
        ROW_H - 2.0,
        p.muted,
        p.muted,
    );
}

/// A line that is not an action, at a row's size, its icon and its text in
/// their own colours (a parcel's right, red when forbidden). Returns its
/// response, for a tooltip.
pub fn info_colored(ui: &mut Ui, icon: &str, text: &str, icon_color: Color32, color: Color32) -> egui::Response {
    info_line(ui, icon, text, FontId::proportional(12.5), ICON, ROW_H, icon_color, color)
}

#[allow(clippy::too_many_arguments)]
fn info_line(
    ui: &mut Ui,
    icon: &str,
    text: &str,
    font: FontId,
    icon_size: f32,
    h: f32,
    icon_color: Color32,
    color: Color32,
) -> egui::Response {
    if filtering() {
        return hidden(ui);
    }
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font.clone(), color);
    // (cut in a window or a menu narrower than the line, as a row's label:
    // `fitted`, `fixed_width`)
    let (beside, room) = (PAD + ICON + PAD + PAD, row_room(ui));
    let galley = if beside + galley.size().x > room {
        let label = egui::RichText::new(text).font(font).color(color);
        super::widgets::elided_galley(ui, label, (room - beside).max(0.0))
    } else {
        galley
    };
    let natural = (beside + galley.size().x).max(MIN_W.min(room));
    let w = if ui.is_sizing_pass() {
        natural
    } else {
        ui.available_width().max(natural)
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h.max(galley.size().y + 6.0)), Sense::hover());
    let icon_rect = egui::Rect::from_center_size(rect.left_center() + Vec2::new(PAD + ICON * 0.5, 0.0), Vec2::splat(icon_size));
    paint_icon(ui.painter(), icon, icon_rect, icon_color);
    super::widgets::paint_row_text(ui.painter(), galley, rect.left() + PAD + ICON + PAD, rect.center().y, color);
    resp
}

/// The title of a group of rows, in small capitals (the parcel's rights,
/// the recent places of the place menu).
pub fn heading(ui: &mut Ui, p: &Palette, text: &str) {
    let p = &p.window();
    if !filtering() {
        heading_line(ui, p, text);
    }
}

fn heading_line(ui: &mut Ui, p: &Palette, text: &str) {
    let font = FontId::new(10.5, super::fonts::semibold(ui.ctx()));
    let galley = ui.painter().layout_no_wrap(text.ui_upper(), font, p.muted_dim);
    let natural = (PAD + galley.size().x + PAD).max(MIN_W).min(row_room(ui));
    let w = if ui.is_sizing_pass() {
        natural
    } else {
        ui.available_width().max(natural)
    };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 21.0_f32.max(galley.size().y + 4.0)), Sense::hover());
    ui.painter().galley(
        egui::pos2(rect.left() + PAD, rect.bottom() - 3.0 - galley.size().y),
        galley,
        p.muted_dim,
    );
}

/// The query of the [`searchable`] menu being drawn, and where its rows
/// stand: the sub-menus they are in, the path whose entries were drawn
/// last, the paths whose heading was drawn, the entries shown; then the
/// keyboard selection: the rows that can be selected so far, the selected
/// one, the one the pointer moved onto, and whether Enter clicks it or the
/// arrows moved it this frame.
struct Filter {
    words: Vec<String>,
    path: Vec<String>,
    shown: Option<Vec<String>>,
    headed: Vec<Vec<String>>,
    matches: usize,
    selectable: usize,
    selected: usize,
    pointed: Option<usize>,
    activate: bool,
    scroll: bool,
}

/// A filtered row that the arrow keys can select.
#[derive(Clone, Copy)]
struct KeyRow {
    index: usize,
    selected: bool,
    activate: bool,
    scroll: bool,
}

/// The next selectable row of the filtered menu, `None` when not filtering.
fn keyboard_row() -> Option<KeyRow> {
    FILTER.with_borrow_mut(|f| {
        let f = f.as_mut()?;
        let index = f.selectable;
        f.selectable += 1;
        Some(KeyRow {
            index,
            selected: index == f.selected,
            activate: f.activate,
            scroll: f.scroll,
        })
    })
}

/// The pointer moved onto the row `index`: it becomes the selected one.
fn point_row(index: usize) -> bool {
    FILTER.with_borrow_mut(|f| f.as_mut().map(|f| f.pointed = Some(index)));
    true
}

/// The selection after the arrow keys, over `count` rows, wrapping around
/// at both ends.
fn step_selection(selected: usize, count: usize, down: bool, up: bool) -> usize {
    if count == 0 {
        return 0;
    }
    let selected = selected.min(count - 1);
    match (down, up) {
        (true, false) => (selected + 1) % count,
        (false, true) => (selected + count - 1) % count,
        _ => selected,
    }
}

/// What a [`searchable`] menu keeps between frames.
#[derive(Clone, Default)]
struct SearchState {
    query: String,
    frame: u64,
    selected: usize,
    /// Selectable rows drawn on the last frame.
    count: usize,
    /// The search field, whose focus the keys need.
    field: Option<Id>,
}

thread_local! {
    static FILTER: std::cell::RefCell<Option<Filter>> = const { std::cell::RefCell::new(None) };
}

/// A [`searchable`] menu is being filtered: its rows not matching, its
/// separators and its titles are not drawn.
fn filtering() -> bool {
    FILTER.with_borrow(Option::is_some)
}

/// The words of a query, lower case.
fn query_words(query: &str) -> Vec<String> {
    query.split_whitespace().map(str::to_lowercase).collect()
}

/// Every word of the query is in the entry's label or in the name of one of
/// the sub-menus it is in ("home" finds Go Home and Set Home to Here, "world
/// map" the Map of World).
fn entry_matches(words: &[String], path: &[String], label: &str) -> bool {
    let label = label.to_lowercase();
    let path: Vec<String> = path.iter().map(|s| s.to_lowercase()).collect();
    words
        .iter()
        .all(|w| label.contains(w.as_str()) || path.iter().any(|s| s.contains(w.as_str())))
}

/// What goes above an entry found by a search.
#[derive(Debug, PartialEq)]
enum Above {
    /// Under the entries drawn just before it.
    Nothing,
    /// The first entry of its path: the path as a heading.
    Heading(String),
    /// Back in a path already headed (Me after Me › Avatar health), or at
    /// the top level after a sub-menu: a divider, the heading is not
    /// repeated.
    Divider,
}

/// The lead of an entry of `path`, the previous one having been drawn
/// under `shown` (`None`: the first entry), and the paths already headed.
fn above(path: &[String], shown: &mut Option<Vec<String>>, headed: &mut Vec<Vec<String>>) -> Above {
    if shown.as_deref() == Some(path) {
        return Above::Nothing;
    }
    let first = shown.replace(path.to_vec()).is_none();
    if path.is_empty() {
        return if first { Above::Nothing } else { Above::Divider };
    }
    if headed.iter().any(|h| h == path) {
        return Above::Divider;
    }
    headed.push(path.to_vec());
    Above::Heading(path.join(" › "))
}

/// Whether the row `label` is drawn; while filtering, the heading of its
/// path is drawn before the first entry found under it.
fn filter_row(ui: &mut Ui, p: &Palette, label: &str) -> bool {
    let lead = FILTER.with_borrow_mut(|f| {
        let Some(f) = f.as_mut() else {
            return Some(Above::Nothing);
        };
        if !entry_matches(&f.words, &f.path, label) {
            return None;
        }
        f.matches += 1;
        Some(above(&f.path, &mut f.shown, &mut f.headed))
    });
    match lead {
        None => false,
        Some(Above::Nothing) => true,
        Some(Above::Heading(path)) => {
            heading_line(ui, p, &path);
            true
        }
        Some(Above::Divider) => {
            let w = if ui.is_sizing_pass() { MIN_W } else { ui.available_width() };
            let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 7.0), Sense::hover());
            ui.painter()
                .hline(rect.x_range().shrink(4.0), rect.center().y, super::widgets::divider_stroke(p));
            true
        }
    }
}

/// The response of a row a search hides: it takes no room and is never
/// clicked.
fn hidden(ui: &mut Ui) -> egui::Response {
    ui.allocate_exact_size(Vec2::ZERO, Sense::hover()).1
}

/// A menu with a search field at its top (the wolf menu): typing filters its
/// entries, those of the sub-menus listed in place under their path ("Me ›
/// Avatar health"); a long list scrolls under the field. The field takes the keyboard when the menu opens and starts
/// empty each time; a click in it leaves a menu that closes on any click
/// open. While it filters, the first entry found is selected, the up and
/// down arrows move the selection (wrapping around) and Enter clicks it.
/// Aurora's own: the Legacy Viewer's menus have no search.
pub fn searchable(ui: &mut Ui, p: &Palette, body: impl FnOnce(&mut Ui)) {
    let p = &p.window();
    let id = ui.layer_id().id.with("aurora_menu_search");
    let frame = ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT);
    let mut state = ui.data(|d| d.get_temp::<SearchState>(id)).unwrap_or_default();
    let opened = state.frame + 1 < frame;
    if opened {
        state = SearchState::default();
    }
    // taken before the field sees them, and only while it has the keyboard
    // (Tab onto its clear button leaves Enter to that button): a one-line
    // field has no use for the arrows, and Enter, even with nothing found,
    // would only drop its focus
    let focused = state.field.is_some_and(|f| ui.memory(|m| m.has_focus(f)));
    let (down, up, enter) = if !focused || query_words(&state.query).is_empty() {
        (false, false, false)
    } else {
        ui.input_mut(|i| {
            let down = i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown);
            let up = i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp);
            let enter = i.consume_key(egui::Modifiers::NONE, egui::Key::Enter) && state.count > 0;
            (down, up, enter)
        })
    };
    let before = state.query.clone();
    let w = if ui.is_sizing_pass() { MIN_W } else { ui.available_width() };
    // (an id of its own: the automatic one changes as the menu goes in and
    // out of its scroll area (`fitted`), and the field dropped the keyboard)
    let field_id = id.with("field");
    let field = ui.horizontal(|ui| {
        super::widgets::clearable_search_box_with_id(ui, p, &mut state.query, aurora_i18n::tr!("common-search"), w, field_id)
    });
    if opened {
        field.inner.request_focus();
    }
    state.field = Some(field.inner.id);
    state.selected = if state.query == before {
        step_selection(state.selected, state.count, down, up)
    } else {
        0
    };
    state.frame = frame;
    keep_open_on(ui, field.response.rect);
    ui.ctx().data_mut(|d| d.insert_temp(id, state.clone()));
    ui.add_space(4.0);
    let words = query_words(&state.query);
    if words.is_empty() {
        body(ui);
        return;
    }
    FILTER.set(Some(Filter {
        words,
        path: Vec::new(),
        shown: None,
        headed: Vec::new(),
        matches: 0,
        selectable: 0,
        selected: state.selected,
        pointed: None,
        activate: enter,
        scroll: down || up,
    }));
    // a broad query lists more entries than the window holds: they scroll
    // and the field stays in place (the popup, sized on the last frame,
    // would otherwise hold them to the height of the unfiltered menu)
    let room = list_room(ui);
    if let Some(side) = menu_side(ui) {
        ui.ctx()
            .data_mut(|d| d.insert_temp(searched_side_id(ui.layer_id().id), (frame, side.align)));
    }
    crate::ui::scroll_area::ScrollArea::vertical()
        .max_height(room)
        .min_scrolled_height(room)
        .show(ui, body);
    let filter = FILTER.take();
    let found = filter.as_ref().is_some_and(|f| f.matches > 0);
    if let Some(f) = filter {
        state.count = f.selectable;
        state.selected = f.pointed.unwrap_or(state.selected);
        ui.ctx().data_mut(|d| d.insert_temp(id, state.clone()));
    }
    if !found {
        let text = aurora_i18n::tr!("ui-bars-menu-no-match", query = state.query.trim().to_string());
        info(ui, p, "search-filled", &text);
    }
}

/// `AURORA_DEMO_MENU_SEARCH=<query>`: the wolf menu, wherever its button is
/// (`AURORA_DEMO_TOOLBAR=aurora-menu-bottom` puts it in the bottom bar),
/// clicked at frames 540–541 and `query` typed in its search field at 560;
/// capture frame 620.
pub fn search_demo_events(ctx: &egui::Context, frame: u64) -> Vec<egui::Event> {
    static QUERY: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let Some(query) = QUERY.get_or_init(|| std::env::var("AURORA_DEMO_MENU_SEARCH").ok()) else {
        return Vec::new();
    };
    if !matches!(frame, 540 | 541 | 550 | 560) {
        return Vec::new();
    }
    let wolf = [
        Id::unique("bars_island_menu"),
        Id::unique("classic_main_menu"),
        super::bars::tool_button_id("aurora_menu"),
    ]
    .into_iter()
    .find_map(|id| ctx.read_response(id))
    .map_or(egui::pos2(30.0, 30.0), |button| {
        crate::ui::bar_scale::layer_rect_on_screen(ctx, button.layer_id, button.rect).center()
    });
    let click = |pressed| egui::Event::PointerButton {
        pos: wolf,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    match frame {
        540 => vec![egui::Event::PointerMoved(wolf), click(true)],
        541 => vec![click(false)],
        // off the menu, so that no row is hovered
        550 => vec![egui::Event::PointerMoved(egui::pos2(600.0, 400.0))],
        560 => vec![egui::Event::Text(query.clone())],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod search_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::widgets::{Floater, elide_tests::Frames};

    /// A menu fading in had its frame at a part of its colours: not found,
    /// it was drawn without its glass and at the skin's full opacity.
    #[test]
    fn a_menu_frame_fading_in_is_found_with_its_fade() {
        let p = crate::theme::Theme::default().palette();
        let tint = Color32::from_rgba_unmultiplied(p.panel.r(), p.panel.g(), p.panel.b(), p.panel_alpha);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(40.0));
        let frame = |fade: f32| {
            egui::Shape::Rect(egui::epaint::RectShape::new(
                rect,
                4.0,
                tint.gamma_multiply(fade),
                Stroke::new(1.0, frame_border(&p).gamma_multiply(fade)),
                egui::StrokeKind::Inside,
            ))
        };
        for fade in [1.0, 0.5, 0.2] {
            let (found, _, seen) = stock_frame(&frame(fade), tint, frame_border(&p)).expect("a stock frame");
            assert_eq!(found, rect);
            assert!((seen - fade).abs() < 0.02, "{fade}: {seen}");
        }
        let other = egui::Shape::rect_filled(rect, 4.0, p.violet);
        assert!(stock_frame(&other, tint, frame_border(&p)).is_none());
    }

    /// The glass of a menu over a window blurs what is drawn before it: the
    /// menu's own face there hid the window from it, and the menu was flat.
    #[test]
    fn a_menu_over_a_window_has_no_face_under_its_glass() {
        let faces = |over: bool| {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let p = theme.palette();
            assert!(p.panel_alpha < 255, "a skin with glass");
            let id = Id::unique("menu");
            let mut under = 0;
            for frame in 0..4 {
                crate::ui::login::test_output(ctx.run_ui(Default::default(), |ui| {
                    let mut open = true;
                    popup_at(ui.ctx(), id, egui::pos2(40.0, 40.0), &mut open, &p, |ui| {
                        if over {
                            over_window(ui);
                        }
                        item(ui, &p, "", "Walking");
                    });
                    glaze(ui.ctx(), &p);
                    // (measured unseen first)
                    if frame < 3 {
                        return;
                    }
                    under = ui.ctx().graphics(|graphics| {
                        let list = graphics.get(LayerId::new(egui::Order::Foreground, id)).expect("the menu");
                        let egui::Shape::Vec(shapes) = &list.all_entries().next().expect("its frame").shape else {
                            panic!("glazed")
                        };
                        // (its shadow is blurred; the menu may still fade in)
                        fn filled(shape: &egui::Shape) -> usize {
                            match shape {
                                egui::Shape::Rect(r) => usize::from(r.fill.a() > 0 && r.blur_width == 0.0),
                                egui::Shape::Vec(shapes) => shapes.iter().map(filled).sum(),
                                _ => 0,
                            }
                        }
                        assert!(shapes.len() >= 3, "the frame, its glass and its border");
                        filled(&shapes[0])
                    });
                }));
            }
            under
        };
        assert_eq!(faces(false), 1, "over the world, the frame keeps its face");
        assert_eq!(faces(true), 0);
    }

    fn words(q: &str) -> Vec<String> {
        query_words(q)
    }

    #[test]
    fn search_finds_every_entry_with_the_word() {
        let me = ["Me".to_owned()];
        assert!(entry_matches(&words("home"), &me, "Go Home"));
        assert!(entry_matches(&words("HOME"), &[], "Set Home to Here"));
        assert!(!entry_matches(&words("home"), &me, "Sit on ground"));
    }

    #[test]
    fn search_needs_every_word_in_the_label_or_the_path() {
        let world = ["World".to_owned()];
        assert!(entry_matches(&words("world map"), &world, "Map"));
        assert!(!entry_matches(&words("world map"), &world, "Search"));
        assert!(entry_matches(&words("  mini   map "), &world, "Mini-map"));
        assert!(!entry_matches(&words("teleport home"), &[], "Go Home"));
    }

    #[test]
    fn search_arrows_wrap_around_the_entries_found() {
        assert_eq!(step_selection(0, 3, true, false), 1);
        assert_eq!(step_selection(2, 3, true, false), 0);
        assert_eq!(step_selection(0, 3, false, true), 2);
        assert_eq!(step_selection(1, 3, false, false), 1);
        // fewer entries since the last frame: back onto the last one
        assert_eq!(step_selection(5, 3, false, false), 2);
        assert_eq!(step_selection(4, 0, true, false), 0);
    }

    #[test]
    fn search_query_splits_on_whitespace() {
        assert!(words("   ").is_empty());
        assert_eq!(words("Go  HOME"), ["go", "home"]);
    }

    #[test]
    fn search_heads_each_path_once() {
        let path = |s: &str| -> Vec<String> { s.split('/').filter(|w| !w.is_empty()).map(String::from).collect() };
        let (mut shown, mut headed) = (None, Vec::new());
        let mut next = |s: &str| above(&path(s), &mut shown, &mut headed);
        // Me, Me › Health, back in Me, then the top level
        assert_eq!(next("Me"), Above::Heading("Me".into()));
        assert_eq!(next("Me"), Above::Nothing);
        assert_eq!(next("Me/Health"), Above::Heading("Me › Health".into()));
        assert_eq!(next("Me"), Above::Divider);
        assert_eq!(next("Me"), Above::Nothing);
        assert_eq!(next(""), Above::Divider);
        assert_eq!(next("World"), Above::Heading("World".into()));
        // a top-level entry found first has nothing above it
        let (mut shown, mut headed) = (None, Vec::new());
        assert_eq!(above(&[], &mut shown, &mut headed), Above::Nothing);
    }

    /// The row that opened a sub-menu stays lit while the pointer is inside
    /// that sub-menu, as LLMenuItemBranchGL::draw does: the path taken
    /// through the menus shows (feedback board, post 648).
    #[test]
    fn a_sub_menu_heading_stays_lit_while_its_sub_menu_is_open() {
        let p = crate::theme::Theme::default().palette();
        let wash = p.violet.gamma_multiply(0.35);
        let mut frames = Frames::new();
        let mut open = true;
        // (heading lit, the heading's row, the sub-menu's entry if shown)
        let mut frame = |frames: &mut Frames, events: Vec<egui::Event>| {
            let mut heading = egui::Rect::NOTHING;
            let mut child = None;
            let shapes = frames.shapes(events, |ui| {
                popup_at(ui.ctx(), Id::unique("path_menu"), egui::pos2(100.0, 100.0), &mut open, &p, |ui| {
                    item(ui, &p, "copy", "Before");
                    heading = submenu_heading(ui, &p, "copy", "Pathfinding", true, |ui| {
                        item(ui, &p, "copy", "Region Objects");
                        child = Some(ui.min_rect());
                    })
                    .rect;
                    item(ui, &p, "copy", "After");
                });
            });
            let lit = shapes
                .iter()
                .any(|s| matches!(s, egui::Shape::Rect(r) if r.rect == heading && r.fill == wash));
            (lit, heading, child)
        };
        for _ in 0..4 {
            frame(&mut frames, vec![]);
        }
        let (lit, heading, shown) = frame(&mut frames, vec![]);
        assert!(!lit && shown.is_none(), "nothing lit before the pointer comes");

        frame(&mut frames, vec![egui::Event::PointerMoved(heading.center())]);
        let mut shown = None;
        for _ in 0..4 {
            shown = frame(&mut frames, vec![]).2;
        }
        let sub = shown.expect("hovering the heading opens its sub-menu");

        // across the heading, into the sub-menu's entry
        frame(
            &mut frames,
            vec![egui::Event::PointerMoved(heading.right_center() - egui::vec2(4.0, 0.0))],
        );
        frame(
            &mut frames,
            vec![egui::Event::PointerMoved(sub.left_top() + egui::vec2(20.0, 10.0))],
        );
        for _ in 0..4 {
            let (lit, _, shown) = frame(&mut frames, vec![]);
            assert!(shown.is_some(), "the sub-menu stays open under the pointer");
            assert!(lit, "the heading stays lit while its sub-menu is open");
        }
    }

    struct Menus {
        frames: Frames,
        kind: u8,
        resize_first: bool,
        bare: bool,
        target: egui::Rect,
        open: bool,
        shown: bool,
        world: Option<crate::ui::context::ContextMenu>,
    }

    impl Menus {
        fn frame(&mut self, events: Vec<egui::Event>) -> egui::Rect {
            let p = crate::theme::Theme::default().palette();
            let Self {
                frames,
                kind,
                resize_first,
                bare,
                target,
                open,
                shown,
                world,
            } = self;
            frames.run(events, |ui| {
                let resize = |ctx: &egui::Context| {
                    if *bare {
                        crate::ui::widgets::bare_window(
                            ctx,
                            &p,
                            "resize_other",
                            "Other window",
                            egui::Frame::window(&ctx.global_style()),
                            egui::Rect::from_min_size(egui::pos2(600.0, 200.0), egui::vec2(400.0, 300.0)),
                            egui::vec2(220.0, 120.0),
                            false,
                            false,
                            |_| {},
                        );
                    } else {
                        Floater::new("resize_other", "Other window", egui::pos2(600.0, 200.0), egui::vec2(400.0, 300.0))
                            .silent()
                            .show(ctx, &p, &mut true, |_| {});
                    }
                };
                if *resize_first {
                    resize(ui.ctx());
                }
                *shown = false;
                Floater::new("menu_owner", "Menu owner", egui::pos2(30.0, 100.0), egui::vec2(300.0, 260.0))
                    .silent()
                    .show(ui.ctx(), &p, &mut true, |ui| {
                        let response = ui.button("Right click here");
                        *target = response.rect;
                        if *kind == 0 {
                            context_menu(&response, &p, |ui| {
                                *shown = true;
                                item(ui, &p, "copy", "Menu action");
                            });
                            return;
                        }
                        if response.secondary_clicked() {
                            *open = true;
                            if *kind == 1 {
                                Popup::open_id(ui.ctx(), Id::unique("anchored_menu"));
                            }
                            *world = Some(crate::ui::context::ContextMenu {
                                pos: target.center(),
                                point: glam::Vec3::ZERO,
                                target: crate::ui::context::Target::Ground,
                                pie_path: Vec::new(),
                                pie_input_frame: None,
                            });
                        }
                        match *kind {
                            1 => {
                                context_menu_at(ui, Id::unique("anchored_menu"), target.center(), &p, |ui| {
                                    *shown = true;
                                    item(ui, &p, "copy", "Menu action");
                                });
                            }
                            2 => {
                                popup_at(ui.ctx(), Id::unique("bool_menu"), target.center(), open, &p, |ui| {
                                    *shown = true;
                                    item(ui, &p, "copy", "Menu action");
                                });
                            }
                            _ => {
                                crate::ui::context::show(
                                    ui.ctx(),
                                    &p,
                                    world,
                                    &Default::default(),
                                    *kind == 4,
                                    &mut Default::default(),
                                    &mut Default::default(),
                                );
                                *shown = world.is_some();
                            }
                        }
                    });
                if !*resize_first {
                    resize(ui.ctx());
                }
            });
            self.frames
                .ctx
                .memory(|m| m.area_rect(Id::unique("resize_other")).expect("other window"))
        }
    }

    /// Menus close while a different window is resized, regardless of drawing
    /// order (#589). The pie's modal surface prevents grabbing other windows;
    /// native resizing below exercises its dismissal without bypassing capture.
    #[test]
    fn resizing_any_window_dismisses_context_menus() {
        dragging_any_window_dismisses_context_menus(false);
    }

    #[test]
    fn moving_any_window_dismisses_context_menus() {
        dragging_any_window_dismisses_context_menus(true);
    }

    fn dragging_any_window_dismisses_context_menus(moving: bool) {
        for kind in 0..4 {
            for resize_first in [false, true] {
                for bare in [false, true] {
                    let mut h = Menus {
                        frames: Frames::new(),
                        kind,
                        resize_first,
                        bare,
                        target: egui::Rect::NOTHING,
                        open: false,
                        shown: false,
                        world: None,
                    };
                    for _ in 0..8 {
                        h.frame(vec![]);
                    }
                    let at = h.target.center();
                    let button = |pos, button, pressed| egui::Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers: Default::default(),
                    };
                    h.frame(vec![egui::Event::PointerMoved(at)]);
                    h.frame(vec![button(at, egui::PointerButton::Secondary, true)]);
                    let before = h.frame(vec![button(at, egui::PointerButton::Secondary, false)]);
                    h.frame(vec![]);
                    assert!(h.shown, "kind={kind}, first={resize_first}, bare={bare}: menu opened");
                    let grab = if !moving {
                        before.right_bottom() - egui::vec2(6.0, 6.0)
                    } else if bare {
                        before.center()
                    } else {
                        h.frames
                            .ctx
                            .read_response(Id::unique("resize_other").with("title_double_click"))
                            .expect("other window title")
                            .rect
                            .center()
                    };
                    h.frame(vec![egui::Event::PointerMoved(grab)]);
                    assert!(h.shown, "hovering a window grip keeps the menu open");
                    h.frame(vec![button(grab, egui::PointerButton::Primary, true)]);
                    if moving {
                        let jittered = h.frame(vec![egui::Event::PointerMoved(grab + egui::vec2(2.0, 1.0))]);
                        assert_eq!(jittered, before, "click jitter does not move the window");
                        assert!(h.shown, "click jitter keeps the menu open");
                    }
                    let resized = h.frame(vec![egui::Event::PointerMoved(grab + egui::vec2(40.0, 30.0))]);
                    assert!(
                        if moving {
                            resized.min.distance(before.min) > 10.0
                        } else {
                            (resized.size() - before.size()).length() > 10.0
                        },
                        "kind={kind}, first={resize_first}, bare={bare}, moving={moving}: the real window changed: {before:?} -> {resized:?}"
                    );
                    if moving {
                        assert_eq!(resized.size(), before.size(), "moving preserves the window's size");
                    }
                    assert!(h.frames.ctx.input(|i| i.pointer.primary_down()));
                    assert!(
                        !h.shown,
                        "kind={kind}, first={resize_first}, bare={bare}, moving={moving}: menu dismissed before release"
                    );
                    assert!(!Popup::is_any_open(&h.frames.ctx), "popup memory is cleared too");
                }
            }
        }
    }

    #[test]
    fn native_window_changes_dismiss_menus_without_blocking_reopening() {
        for kind in 0..5 {
            let mut h = Menus {
                frames: Frames::new(),
                kind,
                resize_first: false,
                bare: false,
                target: egui::Rect::NOTHING,
                open: false,
                shown: false,
                world: None,
            };
            for _ in 0..8 {
                h.frame(vec![]);
            }
            for resized in [false, true] {
                let at = h.target.center();
                h.frame(vec![egui::Event::PointerMoved(at)]);
                for pressed in [true, false] {
                    h.frame(vec![egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Secondary,
                        pressed,
                        modifiers: Default::default(),
                    }]);
                }
                h.frame(vec![]);
                assert!(h.shown, "kind={kind}, resized={resized}: menu opens");
                if !resized {
                    // The winit adapter forwards this event between egui frames.
                    window_geometry_changed(&h.frames.ctx);
                    for _ in 0..4 {
                        h.frame(vec![]);
                        assert!(!h.shown, "kind={kind}: native resize dismisses the menu");
                        assert!(!Popup::is_any_open(&h.frames.ctx));
                    }
                }
            }
        }
    }

    /// A menu taller and wider than its window outside the viewer's
    /// (outside.rs: a window resized down to 220 x 120) keeps to it: its
    /// entries scroll, down to the last one, and a label wider than the
    /// window is cut. A menu taller than the viewer's own window (the World
    /// menu in a short window) keeps to it too, and its down arrow brings
    /// the last entries in while the pointer rests on it.
    #[test]
    fn a_menu_in_a_small_window_outside_keeps_to_it() {
        use std::cell::RefCell;
        use std::rc::Rc;
        let ctx = egui::Context::default();
        // (the theme's scroll bars take a strip beside the entries)
        crate::theme::Theme::default().apply(&ctx, 1.0);
        ctx.set_embed_viewports(false);
        let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(220.0, 120.0));
        let events: Rc<RefCell<Vec<egui::Event>>> = Rc::default();
        let kept: Rc<RefCell<Vec<egui::epaint::ClippedShape>>> = Rc::default();
        let (for_events, for_shapes) = (events.clone(), kept.clone());
        // (no native window in a test: the pass of the window outside is
        // run by hand, as outside.rs does)
        egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| {
            let egui::ImmediateViewport {
                ids, mut viewport_ui_cb, ..
            } = viewport;
            let info = egui::ViewportInfo {
                parent: Some(ids.parent),
                ..Default::default()
            };
            let input = egui::RawInput {
                viewport_id: ids.this,
                viewports: std::iter::once((ids.this, info)).collect(),
                screen_rect: Some(window),
                events: std::mem::take(&mut *for_events.borrow_mut()),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| viewport_ui_cb(ui));
            out.textures_delta.clear();
            *for_shapes.borrow_mut() = out.shapes;
        });
        let p = crate::theme::Theme::default().palette();
        let long = "An entry whose label is much longer than its window is wide";
        // a frame of the viewer; the menu's place and the texts painted in
        // the window the menu is in
        let frame = |outside: bool, id: Id| -> (egui::Rect, Vec<(String, bool, egui::Pos2)>) {
            let menu: Rc<RefCell<Option<egui::Rect>>> = Rc::default();
            let draw = |ui: &mut Ui| {
                let mut open = true;
                popup_at(ui.ctx(), id, egui::pos2(10.0, 10.0), &mut open, &p, |ui| {
                    item(ui, &p, "copy", long);
                    for k in 0..12 {
                        item(ui, &p, "copy", &format!("Entry {k}"));
                    }
                });
                *menu.borrow_mut() = ui.ctx().read_response(id).map(|r| r.rect);
            };
            let input = egui::RawInput {
                screen_rect: Some(window),
                events: if outside {
                    Vec::new()
                } else {
                    std::mem::take(&mut *events.borrow_mut())
                },
                ..Default::default()
            };
            let mut root = ctx.run_ui(input, |ui| {
                if outside {
                    let id = egui::ViewportId::from_hash_of("small window outside");
                    ui.ctx()
                        .show_viewport_immediate(id, egui::ViewportBuilder::default(), |ui, _| draw(ui));
                } else {
                    draw(ui);
                }
            });
            root.textures_delta.clear();
            let shapes = if outside {
                std::mem::take(&mut *kept.borrow_mut())
            } else {
                root.shapes
            };
            fn texts(shape: &egui::Shape, out: &mut Vec<(String, bool, egui::Pos2)>) {
                match shape {
                    egui::Shape::Text(t) => out.push((t.galley.job.text.clone(), t.galley.elided, t.pos)),
                    egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
                    _ => {}
                }
            }
            let mut painted = Vec::new();
            for s in &shapes {
                texts(&s.shape, &mut painted);
            }
            (menu.borrow().unwrap_or(egui::Rect::NOTHING), painted)
        };
        // in the viewer's own window: inside the window too, with its arrows
        let inside = Id::unique("small_window_menu_inside");
        let mut shown = (egui::Rect::NOTHING, Vec::new());
        for _ in 0..30 {
            shown = frame(false, inside);
        }
        let (menu, painted) = &shown;
        assert!(window.expand(0.5).contains_rect(*menu), "inside: {menu:?}");
        assert!(painted.iter().any(|(t, ..)| t == "Entry 0"), "{painted:?}");
        assert!(!painted.iter().any(|(t, ..)| t == "Entry 11"), "{painted:?}");
        // the pointer resting on the down arrow, at the bottom of the menu
        let arrow = egui::pos2(menu.center().x, menu.bottom() - 4.0 - ARROW_H / 2.0);
        *events.borrow_mut() = vec![egui::Event::PointerMoved(arrow)];
        for _ in 0..240 {
            shown = frame(false, inside);
        }
        let (menu, painted) = &shown;
        assert!(window.expand(0.5).contains_rect(*menu), "scrolled inside: {menu:?}");
        let last = painted.iter().find(|(t, ..)| t == "Entry 11").map(|(_, _, at)| *at);
        assert!(
            last.is_some_and(|at| window.contains(at)),
            "the down arrow reaches the last entries: {painted:?}"
        );
        assert!(
            !painted.iter().any(|(t, ..)| t == "Entry 0"),
            "the first entries went up: {painted:?}"
        );
        *events.borrow_mut() = Vec::new();
        // in a window outside: inside the window
        let outside = Id::unique("small_window_menu_outside");
        // (the scroll bar's strip slides in over a few frames, and the menu
        // is placed with last frame's width: read once it has settled)
        for _ in 0..30 {
            shown = frame(true, outside);
        }
        let (menu, painted) = &shown;
        assert!(
            window.expand(0.5).contains_rect(*menu),
            "the menu {menu:?} in its window {window:?}"
        );
        assert!(
            painted
                .iter()
                .any(|(t, cut, _)| long.starts_with(t.trim_end_matches('…')) && t.len() > 4 && *cut),
            "the long label is cut: {painted:?}"
        );
        assert!(painted.iter().any(|(t, ..)| t == "Entry 0"), "{painted:?}");
        assert!(
            !painted.iter().any(|(t, ..)| t == "Entry 11"),
            "the last entries are under the edge: {painted:?}"
        );
        // the wheel brings the last entries into the window
        *events.borrow_mut() = vec![
            egui::Event::PointerMoved(menu.center()),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -400.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: Default::default(),
            },
        ];
        for _ in 0..30 {
            shown = frame(true, outside);
        }
        let (menu, painted) = &shown;
        assert!(window.expand(0.5).contains_rect(*menu), "scrolled: {menu:?}");
        let last = painted.iter().find(|(t, ..)| t == "Entry 11").map(|(_, _, at)| *at);
        assert!(
            last.is_some_and(|at| window.contains(at)),
            "the wheel reaches the last entries: {painted:?}"
        );
    }

    /// The arrows scroll at a steady pace, within the menu's entries, and a
    /// long frame does not jump to the end.
    #[test]
    fn the_arrows_scroll_within_the_entries() {
        let step = ARROW_ROWS_PER_S * ROW_H / 60.0;
        assert!((arrow_scroll(100.0, 500.0, 1.0, 1.0 / 60.0) - (100.0 + step)).abs() < 1e-3);
        assert!((arrow_scroll(100.0, 500.0, -1.0, 1.0 / 60.0) - (100.0 - step)).abs() < 1e-3);
        assert_eq!(arrow_scroll(499.0, 500.0, 1.0, 1.0 / 60.0), 500.0);
        assert_eq!(arrow_scroll(1.0, 500.0, -1.0, 1.0 / 60.0), 0.0);
        assert!(arrow_scroll(0.0, 5000.0, 1.0, 3.0) <= ARROW_ROWS_PER_S * ROW_H * 0.1 + 1e-3);
        assert_eq!(arrow_scroll(0.0, -10.0, 1.0, 1.0 / 60.0), 0.0);
    }

    /// A menu of a set width keeps it ([`fixed_width`]): an entry, a line
    /// and a suggestion longer than the menu are cut, where they widen a
    /// `Ui` whose width was only set (the place menu's frame stood wider
    /// than its cards under a recent place with a long name).
    #[test]
    fn a_row_longer_than_a_menu_of_a_set_width_is_cut() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let p = crate::theme::Theme::default().palette();
        let long = "A recent place whose name is much longer than the menu of a set width is wide";
        let width = |fixed: bool| {
            let mut width = 0.0;
            for _ in 0..2 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0))),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    let rows = |ui: &mut Ui| {
                        heading(ui, &p, "Recent");
                        item_keys(ui, &p, "history", long, "A region");
                        info_colored(ui, "history", long, p.muted, p.ink);
                        crate::ui::scroll_area::ScrollArea::vertical()
                            .id_salt(("set_width_rows", fixed))
                            .auto_shrink([false, true])
                            .show(ui, |ui| suggestion_row(ui, &p, "history", long, "", false));
                    };
                    width = ui
                        .scope(|ui| {
                            if fixed {
                                fixed_width(ui, 300.0, rows);
                            } else {
                                ui.set_width(300.0);
                                rows(ui);
                            }
                        })
                        .response
                        .rect
                        .width();
                });
                out.textures_delta.clear();
            }
            width
        };
        assert!(width(false) > 320.0, "a set width alone is widened: {}", width(false));
        assert!((width(true) - 300.0).abs() < 0.5, "the menu keeps its width: {}", width(true));
    }

    /// A menu of the bars, laid out in their points and scaled by their
    /// ratio afterwards (`bar_scale::finish`), has the window's height in
    /// their points: twice the bars' scale, half the room, so that the menu
    /// scaled up still ends at the window's bottom edge.
    #[test]
    fn a_menu_of_the_bars_has_the_window_in_their_points() {
        let ctx = egui::Context::default();
        crate::ui::bar_scale::set_ratio(&ctx, 2.0);
        let mut rooms = (Vec2::ZERO, Vec2::ZERO);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let ctx = ui.ctx().clone();
            rooms = (window_room(&ctx), crate::ui::bar_scale::scope(&ctx, || window_room(&ctx)));
        });
        out.textures_delta.clear();
        let (windows, bars) = rooms;
        assert!((windows.y - (700.0 - FRAME_ROOM)).abs() < 0.5, "the windows' points: {windows:?}");
        assert!((bars.y - (350.0 - FRAME_ROOM)).abs() < 0.5, "the bars' points: {bars:?}");
        assert!((bars.x - (500.0 - FRAME_ROOM)).abs() < 0.5, "the bars' points: {bars:?}");
    }

    /// A menu of the viewer's window that fits has no scroll bar: its rows
    /// keep the whole width of the window. The rows of a menu that scrolls
    /// ([`fitted`]) leave the strip of the bar.
    #[test]
    fn only_a_menu_that_scrolls_leaves_the_scroll_bar_strip() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let strip = crate::ui::widgets::reserved_scroll_style().allocated_width();
        assert!(strip > 0.0, "the theme's scroll bar takes a strip");
        let mut rooms = (0.0, 0.0);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 560.0))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let fits = row_window_room(ui);
            let info = egui::UiStackInfo::default().with_tag(SCROLLS_TAG);
            let scrolls = ui
                .scope_builder(egui::UiBuilder::new().ui_stack_info(info), |ui| row_window_room(ui))
                .inner;
            rooms = (fits, scrolls);
        });
        out.textures_delta.clear();
        assert!((rooms.0 - (800.0 - FRAME_ROOM)).abs() < 0.5, "a menu that fits: {}", rooms.0);
        assert!((rooms.0 - rooms.1 - strip).abs() < 0.5, "a menu that scrolls: {}", rooms.1);
    }

    /// The arrow rows and the scroll bar of the last menu drawn taller than
    /// its window, on the screen: up, down, bar.
    fn scroll_parts(ctx: &egui::Context) -> Vec<egui::Rect> {
        ctx.data(|d| d.get_temp::<(u64, ScrollParts)>(scroll_parts_id()))
            .map(|(_, parts)| parts)
            .unwrap_or_default()
            .into_iter()
            .map(|(_, layer, rect)| crate::ui::bar_scale::layer_rect_on_screen(ctx, layer, rect))
            .collect()
    }

    fn primary(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    /// A click on an arrow or on the scroll bar of a menu taller than its
    /// window leaves open a dropdown that closes on any click, in the
    /// dropdown and in a sub-menu of it; a click outside still closes it.
    #[test]
    fn a_click_on_what_scrolls_a_menu_keeps_a_dropdown_open() {
        for nested in [false, true] {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let p = crate::theme::Theme::default().palette();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 200.0));
            let mut seen: Option<(egui::Rect, Id)> = None;
            let mut heading = egui::Rect::NOTHING;
            let mut run = |events: Vec<egui::Event>| {
                let input = egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    let resp = ui.button("Open");
                    seen = Some((resp.rect, Popup::default_response_id(&resp)));
                    let entries = |ui: &mut Ui| {
                        for k in 0..30 {
                            item(ui, &p, "copy", &format!("Entry {k}"));
                        }
                    };
                    dropdown(&resp, &p, PopupCloseBehavior::CloseOnClick, |ui| {
                        if nested {
                            heading = submenu_heading(ui, &p, "copy", "More", true, entries).rect;
                        } else {
                            entries(ui);
                        }
                    });
                });
                out.textures_delta.clear();
                let (button, popup) = seen.expect("the button was drawn");
                (button, popup, heading)
            };
            let click = |run: &mut dyn FnMut(Vec<egui::Event>) -> (egui::Rect, Id, egui::Rect), pos: egui::Pos2| {
                run(vec![egui::Event::PointerMoved(pos), primary(pos, true)]);
                run(vec![primary(pos, false)]);
                // (away from the arrows, which scroll while the pointer rests on them)
                run(vec![egui::Event::PointerGone])
            };
            let (open_at, popup, _) = run(Vec::new());
            click(&mut run, open_at.center());
            let (.., heading) = run(Vec::new());
            if nested {
                run(vec![egui::Event::PointerMoved(heading.center())]);
            }
            // (the scroll bar's strip slides in over a few frames)
            for _ in 0..30 {
                run(Vec::new());
            }
            assert!(Popup::is_id_open(&ctx, popup), "nested={nested}: the dropdown opened");
            let parts = scroll_parts(&ctx);
            assert_eq!(
                parts.len(),
                3,
                "nested={nested}: one menu scrolls, with its arrows and its bar: {parts:?}"
            );
            let bar = parts[2];
            assert!(bar.width() > 1.0, "nested={nested}: the scroll bar shows: {bar:?}");
            let at = [
                ("up arrow", parts[0].center()),
                ("down arrow", parts[1].center()),
                ("bar's track", bar.center()),
                ("bar's top", bar.center_top() + egui::vec2(0.0, 3.0)),
                ("bar's bottom", bar.center_bottom() - egui::vec2(0.0, 3.0)),
            ];
            for (what, pos) in at {
                click(&mut run, pos);
                run(Vec::new());
                assert!(
                    Popup::is_id_open(&ctx, popup),
                    "nested={nested}: a click on the {what} closed the dropdown"
                );
                assert_eq!(
                    scroll_parts(&ctx).len(),
                    3,
                    "nested={nested}: the {what} left the menu that scrolls open"
                );
            }
            click(&mut run, egui::pos2(690.0, 190.0));
            assert!(!Popup::is_id_open(&ctx, popup), "nested={nested}: a click outside still closes it");
        }
    }

    /// The pointer resting on an arrow scrolls the menu without opening the
    /// sub-menus of the headings that go by under it; a heading that shows
    /// still opens its own. Also in a layer that is scaled (the bars').
    #[test]
    fn a_heading_scrolled_under_an_arrow_keeps_its_sub_menu_closed() {
        for scale in [1.0, 1.25] {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let p = crate::theme::Theme::default().palette();
            let id = Id::unique("headings_under_an_arrow");
            let opened = std::cell::RefCell::new(Vec::new());
            let first = std::cell::Cell::new(egui::Rect::NOTHING);
            let run = |events: Vec<egui::Event>| {
                opened.borrow_mut().clear();
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 200.0))),
                    events,
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    let mut open = true;
                    popup_at(ui.ctx(), id, egui::pos2(10.0, 0.0), &mut open, &p, |ui| {
                        for k in 0..30 {
                            let row = submenu_heading(ui, &p, "copy", &format!("Heading {k}"), true, |ui| {
                                opened.borrow_mut().push(k);
                                item(ui, &p, "copy", "Entry");
                            });
                            if k == 0 {
                                first.set(row.rect);
                            }
                        }
                    });
                    if scale != 1.0 {
                        // (as `bar_scale::finish`, once the menu is drawn)
                        let layer = LayerId::new(egui::Order::Foreground, id);
                        ui.ctx().set_transform_layer(layer, egui::emath::TSTransform::from_scaling(scale));
                    }
                });
                out.textures_delta.clear();
            };
            for _ in 0..30 {
                run(Vec::new());
            }
            let parts = scroll_parts(&ctx);
            assert_eq!(parts.len(), 3, "scale={scale}: the menu scrolls: {parts:?}");
            let before = first.get().top();
            run(vec![egui::Event::PointerMoved(parts[1].center())]);
            for frame in 0..30 {
                run(Vec::new());
                assert!(
                    opened.borrow().is_empty(),
                    "scale={scale}, frame {frame}: the arrow opened the sub-menus of {:?}",
                    opened.borrow()
                );
            }
            assert!(
                first.get().top() < before - 2.0 * ROW_H,
                "scale={scale}: headings went by under the arrow"
            );
            // (just above the arrow: a heading that shows)
            run(vec![egui::Event::PointerMoved(parts[1].center_top() - egui::vec2(0.0, 30.0))]);
            for _ in 0..3 {
                run(Vec::new());
            }
            assert_eq!(opened.borrow().len(), 1, "scale={scale}: a heading that shows opens its sub-menu");
        }
    }

    /// A menu that fits its window again has no empty row where its lower
    /// arrow was, already in the frame that finds out.
    #[test]
    fn a_menu_that_fits_again_leaves_no_row_for_its_lower_arrow() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let p = crate::theme::Theme::default().palette();
        let height = |rows: usize| {
            let mut height = 0.0;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 200.0))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let body = |ui: &mut Ui| {
                    for _ in 0..rows {
                        ui.allocate_space(Vec2::new(100.0, ROW_H));
                    }
                };
                height = ui.scope(|ui| fitted(ui, &p, body)).response.rect.height();
            });
            out.textures_delta.clear();
            height
        };
        for _ in 0..3 {
            height(30);
        }
        assert!((height(30) - (200.0 - FRAME_ROOM)).abs() < 0.5, "it scrolls: {}", height(30));
        // (the upper arrow's row is laid out before the menu is measured)
        let again = height(3);
        assert!((again - (3.0 * ROW_H + ARROW_H)).abs() < 0.5, "the frame that finds out: {again}");
        let after = height(3);
        assert!((after - 3.0 * ROW_H).abs() < 0.5, "the next one: {after}");
    }

    /// What scrolls a menu is found where the menu is on the screen: a menu
    /// of the bars gets its scale after it is drawn (`bar_scale::finish`),
    /// and a click comes a frame later.
    #[test]
    fn a_click_finds_what_scrolls_a_menu_scaled_after_it_was_drawn() {
        let rect = egui::Rect::from_min_size(egui::pos2(10.0, 100.0), egui::vec2(80.0, ARROW_H));
        for (pos, kept) in [(rect.center(), false), (egui::pos2(100.0, 216.0), true)] {
            let ctx = egui::Context::default();
            let popup = Id::unique("scaled_after_it_was_drawn");
            let mut found = None;
            for events in [
                Vec::new(),
                vec![egui::Event::PointerMoved(pos), primary(pos, true), primary(pos, false)],
            ] {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))),
                    events,
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    let ctx = ui.ctx().clone();
                    found = Some(clicks_kept_row(&ctx, popup));
                    let area = egui::Area::new(popup).order(egui::Order::Foreground).show(&ctx, |ui| {
                        note_scroll_parts(ui, [rect, egui::Rect::NOTHING, egui::Rect::NOTHING]);
                    });
                    ctx.set_transform_layer(area.response.layer_id, egui::emath::TSTransform::from_scaling(2.0));
                });
                out.textures_delta.clear();
            }
            assert_eq!(found, Some(kept), "a click at {pos:?}");
        }
    }

    /// A click in one window is not taken for a click on what scrolls a menu
    /// of another window at the same place.
    #[test]
    fn what_scrolls_a_menu_is_kept_apart_by_window() {
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0));
        egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| {
            let egui::ImmediateViewport {
                ids, mut viewport_ui_cb, ..
            } = viewport;
            let info = egui::ViewportInfo {
                parent: Some(ids.parent),
                ..Default::default()
            };
            let input = egui::RawInput {
                viewport_id: ids.this,
                viewports: std::iter::once((ids.this, info)).collect(),
                screen_rect: Some(window),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| viewport_ui_cb(ui));
            out.textures_delta.clear();
        });
        let rect = egui::Rect::from_min_size(egui::pos2(10.0, 100.0), egui::vec2(80.0, ARROW_H));
        let pos = rect.center();
        for (outside, kept) in [(false, true), (true, false)] {
            let mut found = None;
            for events in [
                Vec::new(),
                vec![egui::Event::PointerMoved(pos), primary(pos, true), primary(pos, false)],
            ] {
                let input = egui::RawInput {
                    screen_rect: Some(window),
                    events,
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    let ctx = ui.ctx().clone();
                    found = Some(clicks_kept_row(&ctx, Id::unique("another menu")));
                    let note = |ui: &mut Ui| note_scroll_parts(ui, [rect, egui::Rect::NOTHING, egui::Rect::NOTHING]);
                    if outside {
                        let id = egui::ViewportId::from_hash_of("a window with a menu that scrolls");
                        ctx.show_viewport_immediate(id, egui::ViewportBuilder::default(), |ui, _| note(ui));
                    } else {
                        note(ui);
                    }
                });
                out.textures_delta.clear();
            }
            assert_eq!(found, Some(kept), "the menu that scrolls in another window: {outside}");
        }
    }
}
