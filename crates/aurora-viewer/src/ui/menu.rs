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

mod command;
pub(crate) mod long_list;
pub use super::toolbar::commands::identified;
pub use command::command;

use super::command_search::{
    self,
    rank::{Fit, Query, Text, Tier},
};
use super::options::cx::fold;
use super::widgets::dyn_once;
use crate::theme::Palette;
use aurora_i18n::UiUpper;
use egui::{Color32, FontId, Id, LayerId, Popup, PopupAnchor, PopupCloseBehavior, PopupKind, Sense, Stroke, Ui, Vec2};

/// Row height and paddings (LLMenuItemGL: 20 px rows with a check column;
/// a bit taller here for the icons).
const ROW_H: f32 = 22.0;
pub(crate) const PAD: f32 = 8.0;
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
    /// Room for a switch of its own (`item_switch`).
    Switch,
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

/// The layers and rows this module's menus drew on, in this pass of the
/// window and the one before: whatever opened the menu (an egui `Popup` kept
/// in memory, [`popup_at`]'s bool, a submenu), a press on it is a press in a
/// menu ([`is_menu_layer`]), and arrow or Tab navigation switches to keyboard
/// highlighting until the pointer moves (`LLMenuGL::setKeyboardMode`,
/// indra/llui/llmenugl.cpp).
#[derive(Clone, Default)]
struct MenuLayers {
    pass: u64,
    now: Vec<LayerId>,
    last: Vec<LayerId>,
    rows_now: Vec<(Id, LayerId)>,
    rows_last: Vec<(Id, LayerId)>,
    parents_now: Vec<(LayerId, LayerId)>,
    parents_last: Vec<(LayerId, LayerId)>,
    submenus_now: Vec<Id>,
    submenus_last: Vec<Id>,
    focusable_now: Vec<(LayerId, Id, Option<char>)>,
    keyboard: bool,
}

fn menu_layers_id(ctx: &egui::Context) -> Id {
    Id::unique(("aurora_menu_layers", ctx.viewport_id()))
}

fn with_menu_layers<R>(ctx: &egui::Context, f: impl FnOnce(&MenuLayers) -> R) -> Option<R> {
    let key = egui::util::id_type_map::RawKey::new::<MenuLayers>(menu_layers_id(ctx));
    ctx.data(|d| d.get_temp_raw(key)?.downcast_ref::<MenuLayers>().map(f))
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
    let (pointer_active, key_nav) = ctx.input(|i| {
        let pointer = i.pointer.delta() != Vec2::ZERO || i.pointer.any_pressed();
        let keys = i.events.iter().any(|e| {
            matches!(
                e,
                egui::Event::Key {
                    key: egui::Key::ArrowUp
                        | egui::Key::ArrowDown
                        | egui::Key::ArrowLeft
                        | egui::Key::ArrowRight
                        | egui::Key::Home
                        | egui::Key::End
                        | egui::Key::Tab,
                    pressed: true,
                    ..
                }
            )
        });
        (pointer, keys)
    });
    let mut drop_row_focus = None;
    let focused = ctx.memory(|m| m.focused());
    let next_id = menu_keyboard_next_id(ctx);
    let force_keyboard = ctx.data_mut(|d| d.remove_temp::<bool>(next_id)).unwrap_or(false);
    ctx.data_mut(|d| {
        let m = d.get_temp_mut_or_default::<MenuLayers>(id);
        if m.pass != pass {
            let consecutive = m.pass + 1 == pass;
            m.last = if consecutive { std::mem::take(&mut m.now) } else { Vec::new() };
            m.rows_last = if consecutive { std::mem::take(&mut m.rows_now) } else { Vec::new() };
            m.parents_last = if consecutive {
                std::mem::take(&mut m.parents_now)
            } else {
                Vec::new()
            };
            m.submenus_last = if consecutive {
                std::mem::take(&mut m.submenus_now)
            } else {
                Vec::new()
            };
            m.now.clear();
            m.rows_now.clear();
            m.parents_now.clear();
            m.submenus_now.clear();
            m.focusable_now.clear();
            if !consecutive {
                m.keyboard = false;
            }
            m.pass = pass;
            if force_keyboard {
                m.keyboard = true;
            } else if pointer_active {
                m.keyboard = false;
                if let Some(f) = focused.filter(|f| m.rows_last.iter().any(|(r, _)| r == f) && !m.submenus_last.contains(f)) {
                    drop_row_focus = Some(f);
                }
            } else if key_nav {
                m.keyboard = true;
            }
        } else if force_keyboard {
            m.keyboard = true;
        }
        if !m.now.contains(&layer) {
            m.now.push(layer);
        }
    });
    if let Some(row) = drop_row_focus {
        ctx.memory_mut(|m| m.surrender_focus(row));
    }
}

/// `layer` is a menu's, drawn in this pass or the last (where
/// `Context::layer_id_at` finds it): a picker under it stays open
/// (`chat::popout::pressed_away`).
pub(crate) fn is_menu_layer(ctx: &egui::Context, layer: LayerId) -> bool {
    let pass = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
    with_menu_layers(ctx, |m| match pass.checked_sub(m.pass) {
        Some(0) => m.now.contains(&layer) || m.last.contains(&layer),
        Some(1) => m.now.contains(&layer),
        _ => false,
    })
    .unwrap_or(false)
}

fn has_recent_row(ctx: &egui::Context, row: Id, pick: fn(&MenuLayers) -> (&[Id], &[Id])) -> bool {
    let pass = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
    with_menu_layers(ctx, |m| {
        let (now, last) = pick(m);
        match pass.checked_sub(m.pass) {
            Some(0) => now.contains(&row) || last.contains(&row),
            Some(1) => now.contains(&row),
            _ => false,
        }
    })
    .unwrap_or(false)
}

fn menu_row_layer(ctx: &egui::Context, row: Id) -> Option<LayerId> {
    let pass = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
    with_menu_layers(ctx, |m| {
        let find = |rows: &[(Id, LayerId)]| rows.iter().find_map(|(r, l)| (*r == row).then_some(*l));
        match pass.checked_sub(m.pass) {
            Some(0) => find(&m.rows_now).or_else(|| find(&m.rows_last)),
            Some(1) => find(&m.rows_now),
            _ => None,
        }
    })
    .flatten()
}

fn layer_in_menu_hierarchy(ctx: &egui::Context, root: LayerId, mut layer: LayerId) -> bool {
    if layer == root {
        return true;
    }
    let pass = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
    with_menu_layers(ctx, |m| {
        let parent_of = |child: LayerId| -> Option<LayerId> {
            let find = |edges: &[(LayerId, LayerId)]| edges.iter().find_map(|(c, p)| (*c == child).then_some(*p));
            match pass.checked_sub(m.pass) {
                Some(0) => find(&m.parents_now).or_else(|| find(&m.parents_last)),
                Some(1) => find(&m.parents_now),
                _ => None,
            }
        };
        for _ in 0..16 {
            let Some(parent) = parent_of(layer) else {
                return false;
            };
            if parent == root {
                return true;
            }
            layer = parent;
        }
        false
    })
    .unwrap_or(false)
}

fn is_menu_row_in_hierarchy(ctx: &egui::Context, root: LayerId, row: Id) -> bool {
    menu_row_layer(ctx, row).is_some_and(|layer| layer_in_menu_hierarchy(ctx, root, layer))
}

fn menu_owns_keyboard(ctx: &egui::Context, layer: LayerId) -> bool {
    if let Some(focused) = ctx.memory(|m| m.focused())
        && let Some(focused_layer) = menu_row_layer(ctx, focused)
    {
        return focused_layer == layer || layer_in_menu_hierarchy(ctx, focused_layer, layer);
    }
    let visible_fg: Vec<LayerId> = ctx.memory(|m| {
        m.layer_ids()
            .filter(|l| l.order == egui::Order::Foreground && m.areas().is_visible(l))
            .collect()
    });
    let topmost = visible_fg.into_iter().rev().find(|l| is_menu_layer(ctx, *l));
    topmost.is_none_or(|top| top == layer)
}

/// `row` is a menu entry drawn in this pass or the last: its focus is shown
/// by the menu's own row highlight rather than the outer Tab ring.
pub(crate) fn is_menu_row(ctx: &egui::Context, row: Id) -> bool {
    menu_row_layer(ctx, row).is_some()
}

/// `row` is an enabled submenu branch row drawn in this pass or the last:
/// ArrowRight opens its child submenu instead of switching top-bar menus.
pub(crate) fn is_submenu_row(ctx: &egui::Context, row: Id) -> bool {
    has_recent_row(ctx, row, |m| (&m.submenus_now, &m.submenus_last))
}

/// Whether the [`searchable`] menu on `popup` has an empty query right now.
pub(crate) fn search_query_empty(ctx: &egui::Context, popup: Id) -> bool {
    ctx.data(|d| d.get_temp::<SearchState>(search_state_id(popup)))
        .is_none_or(|state| query_words(&state.query).is_empty())
}

fn menu_keyboard_mode(ctx: &egui::Context) -> bool {
    let pass = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
    with_menu_layers(ctx, |m| pass.saturating_sub(m.pass) <= 1 && m.keyboard).unwrap_or(false)
}

fn set_menu_keyboard_mode(ctx: &egui::Context, keyboard: bool) {
    let id = menu_layers_id(ctx);
    ctx.data_mut(|d| d.get_temp_mut_or_default::<MenuLayers>(id).keyboard = keyboard);
}

fn menu_keyboard_next_id(ctx: &egui::Context) -> Id {
    Id::unique(("aurora_menu_keyboard_next", ctx.viewport_id()))
}

fn menu_context_pending_owner_id(ctx: &egui::Context) -> Id {
    Id::unique(("aurora_menu_context_pending_owner", ctx.viewport_id()))
}

fn menu_context_active_owner_id(ctx: &egui::Context) -> Id {
    Id::unique(("aurora_menu_context_active_owner", ctx.viewport_id()))
}

/// Keep keyboard highlight mode active on the next menu pass (used when a
/// context menu is opened via `Shift+F10` / `ContextMenu` synthetic click).
/// When `owner` is given, pressing Escape to dismiss the menu restores focus
/// to that widget if it is still enabled and visible.
pub(crate) fn enter_keyboard_mode_next_frame(ctx: &egui::Context, owner: Option<Id>) {
    let next_id = menu_keyboard_next_id(ctx);
    let pending_owner_id = menu_context_pending_owner_id(ctx);
    let through = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT) + 1;
    ctx.data_mut(|d| {
        d.insert_temp(next_id, true);
        if let Some(owner) = owner {
            d.insert_temp(pending_owner_id, Some((through, owner)));
        } else {
            d.remove_temp::<Option<(u64, Id)>>(pending_owner_id);
        }
    });
}

fn printable_text_event(i: &egui::InputState) -> Option<&str> {
    if i.modifiers.ctrl || i.modifiers.alt || i.modifiers.mac_cmd {
        return None;
    }
    i.events.iter().find_map(|e| match e {
        egui::Event::Text(t) if t != " " && !t.is_empty() && !t.chars().any(char::is_control) => Some(t.as_str()),
        _ => None,
    })
}

fn focus_menu_row(ctx: &egui::Context, target: Id) {
    set_menu_keyboard_mode(ctx, true);
    ctx.memory_mut(|m| {
        m.move_focus(egui::FocusDirection::None);
        m.request_focus(target);
    });
    ctx.request_repaint();
}

fn note_submenu_parent(ctx: &egui::Context, child: LayerId, parent: LayerId) {
    if child == parent || child.order != egui::Order::Foreground {
        return;
    }
    let id = menu_layers_id(ctx);
    ctx.data_mut(|d| {
        let m = d.get_temp_mut_or_default::<MenuLayers>(id);
        if !m.parents_now.iter().any(|(c, p)| *c == child && *p == parent) {
            m.parents_now.push((child, parent));
        }
    });
}

fn note_menu_row(ui: &Ui, row: Id, focusable: bool, is_submenu: bool, jump_char: Option<char>) {
    let layer = ui.layer_id();
    if layer.order == egui::Order::Foreground && is_menu_layer(ui.ctx(), layer) {
        let id = menu_layers_id(ui.ctx());
        ui.ctx().data_mut(|d| {
            let m = d.get_temp_mut_or_default::<MenuLayers>(id);
            if !m.rows_now.iter().any(|(r, l)| *r == row && *l == layer) {
                m.rows_now.push((row, layer));
            }
            if is_submenu && !m.submenus_now.contains(&row) {
                m.submenus_now.push(row);
            }
            if focusable && !m.focusable_now.iter().any(|(l, id, _)| *l == layer && *id == row) {
                m.focusable_now.push((layer, row, jump_char));
            }
        });
    }
}

/// First-letter type-jump in plain (non-`searchable`) context menus: typing
/// a printable letter cycles keyboard focus across enabled rows starting with
/// that folded character.
fn handle_type_jump(ui: &Ui) {
    let ctx = ui.ctx();
    let layer = ui.layer_id();
    if ui.is_sizing_pass()
        || !egui::containers::menu::MenuState::is_deepest_open_sub_menu(ctx, layer.id)
        || ctx.text_edit_focused()
        || !menu_owns_keyboard(ctx, layer)
    {
        return;
    }
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    let searchable_here = ctx.data(|d| {
        d.get_temp::<SearchState>(search_state_id(layer.id))
            .is_some_and(|s| s.frame == frame)
    });
    if searchable_here {
        return;
    }
    let Some(ch) = ctx.input(|i| printable_text_event(i).and_then(|t| fold(t).chars().next())) else {
        return;
    };
    let matches: Vec<Id> = with_menu_layers(ctx, |m| {
        m.focusable_now
            .iter()
            .filter_map(|(l, row, c)| (*l == layer && *c == Some(ch)).then_some(*row))
            .collect()
    })
    .unwrap_or_default();
    if matches.is_empty() {
        return;
    }
    let focused = ui.memory(|m| m.focused());
    let target = match focused.and_then(|f| matches.iter().position(|r| *r == f)) {
        Some(i) => matches[(i + 1) % matches.len()],
        None => matches[0],
    };
    focus_menu_row(ctx, target);
}

/// Release keyboard focus held by a non-menu background widget when a root
/// menu opens, so `MenuState::handle_keyboard` can enter the menu on the
/// first arrow key without a background field consuming it.
fn claim_keyboard_on_open(ctx: &egui::Context, menu_layer: LayerId, anchor: Option<Id>) {
    let Some(focused) = ctx.memory(|m| m.focused()).filter(|id| Some(*id) != anchor) else {
        return;
    };
    let on_menu = ctx
        .viewport(|v| {
            v.this_pass
                .widgets
                .get(focused)
                .or_else(|| v.prev_pass.widgets.get(focused))
                .map(|w| w.layer_id)
        })
        .is_some_and(|layer| layer_in_menu_hierarchy(ctx, menu_layer, layer));
    if !on_menu {
        ctx.memory_mut(|m| m.surrender_focus(focused));
    }
}

/// `Home` / `End` navigation in the deepest open menu layer: jumps to the
/// first or last enabled row while leaving `Home` / `End` editing untouched
/// inside a focused search field.
fn handle_home_end(ui: &Ui) {
    let ctx = ui.ctx();
    let layer = ui.layer_id();
    if ui.is_sizing_pass()
        || !egui::containers::menu::MenuState::is_deepest_open_sub_menu(ctx, layer.id)
        || ctx.text_edit_focused()
        || !menu_owns_keyboard(ctx, layer)
    {
        return;
    }
    let home = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Home));
    let end = !home && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::End));
    if !home && !end {
        return;
    }
    let target = with_menu_layers(ctx, |m| {
        let mut rows = m.focusable_now.iter().filter_map(|(l, row, _)| (*l == layer).then_some(*row));
        if home { rows.next() } else { rows.next_back() }
    })
    .flatten();
    if let Some(target) = target {
        focus_menu_row(ctx, target);
    }
}

/// `body`, as the content of a menu's popup, noting its layer first.
fn noted<R>(body: impl FnOnce(&mut Ui) -> R) -> impl FnOnce(&mut Ui) -> R {
    move |ui| {
        note_menu_layer(ui);
        let out = fitted(ui, body);
        handle_home_end(ui);
        handle_type_jump(ui);
        out
    }
}

/// `body`, as the content of a submenu's popup, noting its parent layer so
/// hierarchy checks distinguish descendant submenus from sibling popups.
fn noted_child<R>(parent: LayerId, body: impl FnOnce(&mut Ui) -> R) -> impl FnOnce(&mut Ui) -> R {
    move |ui| {
        note_menu_layer(ui);
        note_submenu_parent(ui.ctx(), ui.layer_id(), parent);
        let out = fitted(ui, body);
        handle_home_end(ui);
        handle_type_jump(ui);
        out
    }
}

/// What the menu's frame takes of its window on each axis: its margin and
/// its border, on both sides ([`style`]).
const FRAME_ROOM: f32 = 2.0 * (4.0 + 1.0);

/// The room a menu has in the window it is drawn in. egui draws a menu in
/// its window's own pass: it cannot go past the window's edge, as a menu of
/// the system would.
fn window_room(ctx: &egui::Context) -> Vec2 {
    let mut room = ctx.content_rect().size() - Vec2::splat(FRAME_ROOM);
    if ctx.viewport_id() != egui::ViewportId::ROOT {
        // (the strip of the theme's scroll bar, which `fitted` shows when
        // the menu is taller than the window)
        room.x -= super::widgets::reserved_scroll_style().allocated_width();
    }
    room.max(Vec2::new(MIN_FIT_W, ROW_H))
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
/// menu's bottom edge ([`side_room`]). A menu at a place of its own
/// (`popup_at`: the Command Search palette, its top fixed under the top of
/// the screen) has the room under that top: as tall as the screen, its list
/// would push it up to the top for a broad query and back down for a narrow
/// one.
fn list_room(ui: &Ui) -> f32 {
    let room = menu_side(ui).map_or_else(|| ui.ctx().content_rect().bottom() - ui.max_rect().top(), |side| side.room);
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

/// `ui` is in a menu of a set width ([`fixed_width`]).
fn has_fixed_width(ui: &Ui) -> bool {
    ui.stack().iter().any(|level| level.tags().contains(FIXED_WIDTH_TAG))
}

/// The room a row has: its window's ([`window_room`]), and in a menu of a
/// set width ([`fixed_width`]) what its `Ui` has left, whose width is the
/// menu's there (elsewhere it is the menu's last size, which a longer row
/// is free to widen).
fn row_room(ui: &Ui) -> f32 {
    let window = window_room(ui.ctx()).x;
    if has_fixed_width(ui) {
        ui.available_width().clamp(MIN_FIT_W, window)
    } else {
        window
    }
}

/// `body` kept inside its window, in a window outside the viewer's
/// (outside.rs): the user resizes one down to its window's least size (220 ×
/// 120 by default, `Floater::min_size`), smaller than many menus, whose
/// entries past the edge could not be reached (five spelling suggestions
/// over Cut, Copy, Paste, Delete and Select All are 300 points tall). The
/// entries scroll in the window's height, and a row wider than the window
/// cuts its label ([`row_presented`]). The viewer's own window never goes
/// under 800 × 560 (app/gpu_recovery.rs): its menus are left as they are.
/// Not in the Legacy Viewer, whose floaters stay inside its window.
fn fitted<R>(ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> R {
    if ui.ctx().viewport_id() == egui::ViewportId::ROOT {
        return body(ui);
    }
    crate::ui::scroll_area::ScrollArea::vertical()
        .max_height(window_room(ui.ctx()).y)
        .show(ui, body)
        .inner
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
    let menus = crate::ui::surface_opacity::menus();
    // Command Search may have an opacity of its own (Appearance › Skin)
    let palette = crate::ui::surface_opacity::command_search().map(|o| (crate::ui::command_search::layer(), o));
    let opacity_of = |layer: LayerId| palette.filter(|(l, _)| *l == layer).map_or(menus, |(_, o)| o);
    if p.panel_alpha == 255 && distinct.is_empty() && menus >= 1.0 && palette.is_none_or(|(_, o)| o >= 1.0) {
        return;
    }
    let tint = Color32::from_rgba_unmultiplied(p.panel.r(), p.panel.g(), p.panel.b(), p.panel_alpha);
    let layers: Vec<LayerId> = ctx
        .memory(|m| m.areas().visible_layer_ids())
        .into_iter()
        .filter(|layer| layer.order == egui::Order::Foreground)
        .collect();
    for layer in &layers {
        crate::ui::surface_opacity::fade_after(ctx, *layer, egui::layers::ShapeIdx(0), p, opacity_of(*layer));
    }
    ctx.graphics_mut(|graphics| {
        for layer in layers {
            let Some(list) = graphics.get_mut(layer) else {
                continue;
            };
            if list.is_empty() {
                continue;
            }
            let opacity = opacity_of(layer);
            let (blur, tint_alpha) = crate::ui::surface_opacity::glass(p.panel_alpha, opacity);
            let faded_tint = Color32::from_rgba_unmultiplied(p.panel.r(), p.panel.g(), p.panel.b(), tint_alpha);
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

/// Close every open menu, including caller-owned `popup_at` menus, through
/// the next frame (used when `F10` arrives between frames).
pub(crate) fn dismiss_menus_next_frame(ctx: &egui::Context) {
    hide_menus_through(ctx, ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT) + 1);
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
    let first_draw = !was_open || !is_menu_layer(&ctx, LayerId::new(egui::Order::Foreground, id));
    let escape_pressed = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let pending_owner_id = menu_context_pending_owner_id(&ctx);
    let active_owner_id = menu_context_active_owner_id(&ctx);
    let close = PopupCloseBehavior::CloseOnClickOutside;
    // below-right of the pointer like the world menu, pushed back into the
    // window by the area's constraint instead of flipping above it
    let shown = popup
        .align(egui::RectAlign::BOTTOM_START)
        .align_alternatives(&[])
        .close_behavior(close)
        .style(style(p))
        .show(noted(|ui| {
            if first_draw {
                claim_keyboard_on_open(ui.ctx(), ui.layer_id(), None);
            }
            body(ui);
            super::toolbar::native_context::append(ui, p);
        }))
        .is_some();
    let is_open_after = Popup::is_id_open(&ctx, id);
    let now = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    if first_draw && shown {
        let pending = ctx.data_mut(|d| d.remove_temp::<Option<(u64, Id)>>(pending_owner_id)).flatten();
        if let Some((through, owner)) = pending
            && now <= through
        {
            ctx.data_mut(|d| d.insert_temp(active_owner_id, Some((id, owner))));
        }
    } else if was_open && !is_open_after {
        let active = ctx.data(|d| d.get_temp::<Option<(Id, Id)>>(active_owner_id)).flatten();
        if let Some((popup_id, owner)) = active
            && popup_id == id
        {
            ctx.data_mut(|d| d.remove_temp::<Option<(Id, Id)>>(active_owner_id));
            let owner_alive = ctx.viewport(|v| {
                v.this_pass
                    .widgets
                    .get(owner)
                    .or_else(|| v.prev_pass.widgets.get(owner))
                    .is_some_and(|w| w.enabled && w.visible)
            });
            if escape_pressed && !row_chosen(&ctx) && ctx.memory(|m| m.focused()).is_none() && owner_alive {
                ctx.memory_mut(|m| m.request_focus(owner));
                super::keyboard_focus::show_for_viewport(&ctx);
                ctx.request_repaint();
            }
        }
    }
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
    placed(Popup::menu(resp), Some(resp.id), p, close, place, &mut dyn_once(body))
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
    placed(
        popup,
        Some(resp.id),
        p,
        PopupCloseBehavior::CloseOnClickOutside,
        place,
        &mut dyn_once(body),
    )
}

fn placed(
    popup: Popup<'_>,
    anchor_id: Option<Id>,
    p: &Palette,
    close: PopupCloseBehavior,
    place: Option<(egui::RectAlign, f32)>,
    body: &mut dyn FnMut(&mut Ui),
) -> bool {
    let p = &p.window();
    use egui::containers::menu::MenuConfig;
    let was_open = Popup::is_id_open(popup.ctx(), popup.get_id());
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
        .show(noted(|ui| {
            if !was_open {
                claim_keyboard_on_open(ui.ctx(), ui.layer_id(), anchor_id);
            }
            body(ui);
        }))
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
    popup_at_dyn(ctx, id, None, pos, open, p, &mut dyn_once(body))
}

/// [`popup_at`] whose owner `anchor` keeps keyboard focus while the pointer
/// drives the menu (so a right-clicked `TextEdit` keeps its blue selection
/// highlight until an arrow or Tab key enters the menu).
pub(crate) fn popup_at_for(
    ctx: &egui::Context,
    id: Id,
    anchor: Id,
    pos: egui::Pos2,
    open: &mut bool,
    p: &Palette,
    body: impl FnOnce(&mut Ui),
) -> Option<usize> {
    let p = &p.window();
    popup_at_dyn(ctx, id, Some(anchor), pos, open, p, &mut dyn_once(body))
}

/// `popup_at`, one copy for every body (`widgets::dyn_body`).
fn popup_at_dyn(
    ctx: &egui::Context,
    id: Id,
    anchor: Option<Id>,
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
    let was_open = is_menu_layer(ctx, layer);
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
        .show(noted(|ui| {
            if !was_open && id != super::command_search::popup_id() {
                claim_keyboard_on_open(ui.ctx(), ui.layer_id(), anchor);
            }
            body(ui);
        }));
    // egui lists a popup open by a flag of its own nowhere (`Popup::is_any_open`)
    // in the viewer's own window only: a window outside has no palette
    if *open && id != super::command_search::popup_id() && ctx.viewport_id() == egui::ViewportId::ROOT {
        let now = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
        ctx.data_mut(|d| d.insert_temp(menu_open_id(), now));
    }
    let hovered = ctx.data(|d| d.get_temp::<RowTrack>(rows_id())).and_then(|t| t.hovered);
    ctx.data_mut(|d| d.remove::<RowTrack>(rows_id()));
    hovered
}

/// egui temp data: the last frame a menu row was clicked in.
fn row_chosen_id() -> Id {
    Id::unique("aurora_menu_row_chosen")
}

/// Notes that a menu's row, or one drawn elsewhere that stands for it, was
/// clicked in this frame.
pub(crate) fn note_row_chosen(ctx: &egui::Context) {
    let now = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ctx.data_mut(|d| d.insert_temp(row_chosen_id(), now));
}

/// A menu row, in a menu or one of its sub-menus, was clicked in this frame.
pub(crate) fn row_chosen(ctx: &egui::Context) -> bool {
    let now = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ctx.data(|d| d.get_temp::<u64>(row_chosen_id())) == Some(now)
}

/// egui temp data: the last frame a menu of `popup_at` was drawn open in.
fn menu_open_id() -> Id {
    Id::unique("aurora_menu_open")
}

/// A menu of `popup_at` (a right-click menu, the text field's, the mic
/// panel; not Command Search) was open in the last frame drawn: keys reach
/// the viewer before the frame that draws it.
pub(crate) fn menu_open_recently(ctx: &egui::Context) -> bool {
    let now = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ctx.data(|d| d.get_temp::<u64>(menu_open_id())).is_some_and(|at| at + 1 >= now)
}

/// A menu, of either kind (egui lists its own, `menu_open_recently` those of
/// `popup_at`), or a dialog is open.
pub(crate) fn menu_or_dialog_open(ctx: &egui::Context) -> bool {
    Popup::is_any_open(ctx) || menu_open_recently(ctx) || ctx.memory(|m| m.top_modal_layer()).is_some()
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

/// An entry whose picture is drawn by `paint` in the icon's place (a
/// material's ball), with a check at the right end while `checked`.
pub fn painted_row(ui: &mut Ui, p: &Palette, label: &str, checked: bool, paint: &dyn Fn(&Ui, egui::Rect)) -> egui::Response {
    let p = &p.window();
    let resp = row_lead(ui, p, Lead::Picture(None, ""), label, true, End::Check(checked), false);
    // (a row the search leaves out has no size)
    if resp.rect.height() >= ICON && ui.is_rect_visible(resp.rect) {
        let center = resp.rect.left_center() + Vec2::new(PAD + ICON * 0.5, 0.0);
        paint(ui, egui::Rect::from_center_size(center, Vec2::splat(ICON + 4.0)));
    }
    resp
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
    let Some(Kept { keyed, top }) = filter_row(ui, p, label, enabled && sense.senses_click()) else {
        return hidden(ui);
    };
    let Some(place) = top else {
        return drawn_row(ui, p, lead, display, enabled, end, open, sense, keyed);
    };
    let mut above = ui.new_child(egui::UiBuilder::new().id_salt("aurora_menu_best").max_rect(place));
    let resp = drawn_row(&mut above, p, lead, display, enabled, end, open, sense, keyed);
    ui.expand_to_include_rect(above.min_rect());
    resp
}

/// The height of a row, whose label fits its font.
pub(crate) fn row_height(ui: &Ui) -> f32 {
    let line = |size: f32| ui.fonts_mut(|f| f.row_height(&FontId::proportional(size)));
    ROW_H.max((line(12.5).max(line(11.5)) + 6.0).ceil())
}

/// A row the search keeps, `keyed` when the arrows can select it.
#[allow(clippy::too_many_arguments)]
fn drawn_row(
    ui: &mut Ui,
    p: &Palette,
    lead: Lead,
    display: &str,
    enabled: bool,
    end: End,
    open: bool,
    sense: Sense,
    keyed: Option<KeyRow>,
) -> egui::Response {
    // Disabled entries keep hover, right-click customization and drag, without
    // becoming keyboard stops (LLMenuGL::highlightNextItem skips disabled items).
    let sense = if enabled { sense } else { sense - Sense::FOCUSABLE };
    let font = FontId::proportional(12.5);
    // thousands of places in the palette's list: a row out of view takes its
    // height and nothing is laid out for it (the lit one is, to scroll to it)
    if culls() && !ui.is_sizing_pass() && matches!(end, End::None | End::Keys(_)) && !keyed.as_ref().is_some_and(|k| k.selected) {
        let height = ROW_H.max((ui.fonts_mut(|f| f.row_height(&font)) + 6.0).ceil());
        let size = Vec2::new(ui.available_width(), height);
        if !ui.is_rect_visible(egui::Rect::from_min_size(ui.cursor().min, size)) {
            let (_, resp) = ui.allocate_exact_size(size, sense);
            // Enter or Space on it, with the keyboard brought there by Tab
            if resp.clicked() {
                let now = ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT);
                ui.ctx().data_mut(|d| d.insert_temp(row_chosen_id(), now));
            }
            track(ui, false);
            return resp;
        }
    }
    #[cfg(test)]
    long_list::count(|work| work.drawn += 1);
    let ink = if enabled { p.ink } else { p.muted_dim };
    let galley = ui.painter().layout_no_wrap(display.to_owned(), font.clone(), ink);
    let mut detail_cut = "";
    let keys = match end {
        End::Keys(keys) | End::CheckKeys(_, keys) => {
            let color = if enabled { p.muted } else { p.muted_dim };
            let whole = ui.painter().layout_no_wrap(keys.to_owned(), FontId::proportional(11.5), color);
            // a long detail (the folders of a landmark) leaves the label
            // half of a menu of a set width
            let room = row_room(ui) - TEXT_INDENT - PAD * 3.0;
            let most = (room - galley.size().x).max(room / 2.0);
            if whole.size().x > most && has_fixed_width(ui) {
                detail_cut = keys;
                let text = egui::RichText::new(keys).font(FontId::proportional(11.5)).color(color);
                Some(super::widgets::elided_galley(ui, text, most))
            } else {
                Some(whole)
            }
        }
        End::Tag(tag) => Some(ui.painter().layout_no_wrap(tag.to_owned(), FontId::proportional(10.5), p.teal)),
        _ => None,
    };
    let tag_room = match end {
        End::Tag(_) => TAG_PAD * 2.0,
        End::CheckKeys(..) => CHECK_ROOM,
        _ => 0.0,
    };
    let right = match end {
        End::Switch => SWITCH_ROOM,
        _ => keys.as_ref().map_or(RIGHT, |k| k.size().x + PAD * 2.0 + tag_room),
    };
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
    if keyed.is_none() {
        let row_enabled = enabled && resp.enabled();
        let focusable = row_enabled && sense.is_focusable();
        let jump_char = if focusable { folded(display).chars().next() } else { None };
        note_menu_row(ui, resp.id, focusable, row_enabled && end == End::Caret, jump_char);
    }
    // a cut label shows whole on hover, as the other cut texts do
    // (`widgets::elided_label`)
    if !detail_cut.is_empty() {
        resp = resp.on_hover_text(format!("{display}\n{detail_cut}"));
    } else if galley.elided {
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
        None => {
            if enabled && resp.gained_focus() && !ui.clip_rect().contains_rect(resp.rect) {
                resp.scroll_to_me(None);
            }
            let lit = if menu_keyboard_mode(ui.ctx()) {
                resp.has_focus()
            } else {
                resp.hovered()
            };
            enabled && (lit || open)
        }
    };
    // noted before the visibility return: Enter also runs a row scrolled out
    // of view
    if resp.clicked() {
        note_row_chosen(ui.ctx());
    }
    track(ui, hot && resp.hovered());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let painter = ui.painter();
    let mut face = p.panel;
    if hot {
        let wash = p.violet.gamma_multiply(0.35);
        painter.rect_filled(rect, ui.visuals().window_corner_radius, wash);
        if p.high_contrast {
            painter.rect_stroke(
                rect,
                ui.visuals().window_corner_radius,
                Stroke::new(1.0, p.ink),
                egui::StrokeKind::Inside,
            );
        }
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
        End::None | End::Check(false) | End::Switch => {}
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
        .show(noted(body));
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
        .show(noted(|ui| {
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
    show_submenu(ui, response, submenu, &mut dyn_once(body));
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

/// A row's switch (`item_switch`) and the space on both its sides.
const SWITCH_ROOM: f32 = super::widgets::SWITCH_SIZE.x + PAD * 2.0;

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
        (galley.size().x + PAD * 2.0).max(MIN_W).min(window_room(ui.ctx()).x)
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

/// Entry with a switch of its own at the right end (the photo mode's dock:
/// press a button, or show it): true when its name is clicked, which closes
/// the menu; its switch flips `on` and leaves it open. Not `enabled`, the name
/// is greyed, with `tip` saying why, and the switch still works. Neither keeps
/// the keyboard: Enter stays the shutter's.
pub(crate) fn item_switch(ui: &mut Ui, p: &Palette, icon: &str, label: &str, enabled: bool, tip: &str, on: &mut bool) -> bool {
    use super::widgets::{SWITCH_SIZE, switch_face};
    let p = &p.window();
    let mut name = row(ui, p, icon, label, enabled, End::Switch, false);
    let place = egui::Rect::from_center_size(name.rect.right_center() - Vec2::new(PAD + SWITCH_SIZE.x * 0.5, 0.0), SWITCH_SIZE);
    // (over the row, whose own click ends where it starts)
    let zone = egui::Rect::from_min_max(egui::pos2(place.left() - PAD, name.rect.top()), name.rect.max);
    let switch = ui
        .interact(zone, name.id.with("switch"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if switch.clicked() {
        *on = !*on;
        switch.surrender_focus();
    }
    let t = ui.ctx().animate_bool_responsive(switch.id, *on);
    switch_face(ui, p, place, 14.0, t, *on, true);
    if !tip.is_empty() {
        name = name.on_hover_text(tip);
    }
    let clicked = name.clicked() && enabled;
    if clicked {
        name.surrender_focus();
        ui.close();
    }
    clicked
}

/// The width of a menu whose rows are `item_switch` of these `labels`: each
/// whole.
pub(crate) fn switch_width<'a>(ctx: &egui::Context, labels: impl Iterator<Item = &'a str>) -> f32 {
    let font = FontId::proportional(12.5);
    let widest = labels
        .map(|label| {
            ctx.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), font.clone(), Color32::WHITE).size().x) // theme-guard: content — only measured
        })
        .fold(0.0, f32::max);
    (PAD * 3.0 + ICON + widest + SWITCH_ROOM).ceil().max(MIN_W)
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
        search_path(label, || body(ui));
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
        show_submenu(ui, &resp, egui::containers::menu::SubMenu::new(), body);
    }
    resp
}

/// `SubMenu::show`, right in a layer egui scales too (the menus of the bars
/// at their own scale, `bar_scale`). egui 0.37 compares the pointer, on the
/// screen, with the rects of the row, of its menu and of the sub-menu in
/// their layers' own points: a scaled menu opened the sub-menu of another
/// row than the one under the pointer (#6015).
/// The body is noted as a menu's here (`noted`), and comes as `dyn`: one
/// copy of the sub-menu for all of them (`widgets::dyn_body`).
fn show_submenu(ui: &Ui, row: &egui::Response, submenu: egui::containers::menu::SubMenu, body: &mut dyn FnMut(&mut Ui)) {
    use egui::containers::menu::{MenuState, SubMenu};
    let ctx = ui.ctx();
    let parent = ui.layer_id();
    let Some(to_screen) = ctx.layer_transform_to_global(row.layer_id) else {
        submenu.show(ui, row, noted_child(parent, &mut *body));
        return;
    };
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
    // egui reads the hover from `rect`, and places the sub-menu from
    // `interact_rect`, which it maps to the screen itself
    let mut on_screen = row.clone();
    on_screen.rect = to_screen.mul_rect(row.rect);
    let shown = submenu.show(ui, &on_screen, noted_child(parent, &mut *body));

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
/// The typeable percentage of `percent_slider`.
const PERCENT_FIELD_W: f32 = 46.0;
const VOICE_BUTTON: f32 = 20.0;

/// A setting from 0 to 1 as a menu row: its icon, a slider and its
/// percentage, which a click opens for typing, `tip` on hover. Using it
/// leaves the menu open. Greyed out and left as it is unless `enabled`
/// (nothing for it to change). Whether it changed.
pub fn percent_slider(ui: &mut Ui, p: &Palette, icon: &str, tip: &str, value: &mut f32, enabled: bool) -> bool {
    let natural = MIN_W + 40.0;
    let w = if ui.is_sizing_pass() {
        natural
    } else {
        // (never wider than the menu's room: its field stays in view)
        ui.available_width().max(natural).min(row_room(ui))
    };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, VOICE_ROW_H), Sense::hover());
    keep_open_on(ui, rect);
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let icon_rect = egui::Rect::from_center_size(rect.left_center() + Vec2::new(PAD + ICON * 0.5, 0.0), Vec2::splat(ICON));
    paint_icon(ui.painter(), icon, icon_rect, if enabled { p.violet_light } else { p.muted_dim });
    let percent = egui::Rect::from_min_max(
        egui::pos2(rect.right() - PAD - PERCENT_FIELD_W, rect.top()),
        egui::pos2(rect.right() - PAD, rect.bottom()),
    );
    let slider = egui::Rect::from_min_max(
        egui::pos2(rect.left() + PAD + ICON + PAD, rect.top()),
        egui::pos2(percent.left() - PAD, rect.bottom()),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("percent_slider", icon))
            .max_rect(slider)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.spacing_mut().slider_width = slider.width();
    let mut v = value.clamp(0.0, 1.0);
    let mut changed = child
        .add_enabled(enabled, egui::Slider::new(&mut v, 0.0..=1.0).show_value(false).trailing_fill(true))
        .on_hover_text(tip)
        .on_disabled_hover_text(tip)
        .changed();
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("percent_field", icon))
            .max_rect(percent)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    let mut whole = (v * 100.0).round();
    if child
        .add_enabled(
            enabled,
            egui::DragValue::new(&mut whole)
                .range(0.0..=100.0)
                .speed(1.0)
                .max_decimals(0)
                .suffix(" %"),
        )
        .on_hover_text(tip)
        .on_disabled_hover_text(tip)
        .changed()
    {
        v = whole / 100.0;
        changed = true;
    }
    let changed = changed && enabled;
    if changed {
        *value = v;
    }
    changed
}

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

/// A click this frame lands on a row the menu `popup` drew last frame with
/// `keep_open_on` (a voice row, a typed value): a menu that closes on any
/// click stays open for it.
pub(crate) fn clicks_kept_row(ctx: &egui::Context, popup: Id) -> bool {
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
    divider_line(ui, p);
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

fn heading_height(ui: &Ui) -> f32 {
    let font = FontId::new(10.5, super::fonts::semibold(ui.ctx()));
    21.0_f32.max(ui.fonts_mut(|f| f.row_height(&font)) + 4.0)
}

fn heading_line(ui: &mut Ui, p: &Palette, text: &str) {
    let font = FontId::new(10.5, super::fonts::semibold(ui.ctx()));
    let mut galley = ui.painter().layout_no_wrap(text.ui_upper(), font.clone(), p.muted_dim);
    // the folders of a landmark, longer than the menu
    let room = row_room(ui);
    let cut = PAD + galley.size().x + PAD > room;
    if cut {
        let whole = egui::RichText::new(text.ui_upper()).font(font).color(p.muted_dim);
        galley = super::widgets::elided_galley(ui, whole, room - PAD * 2.0);
    }
    let natural = (PAD + galley.size().x + PAD).max(MIN_W).min(room);
    let w = if ui.is_sizing_pass() {
        natural
    } else {
        ui.available_width().max(natural)
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, heading_height(ui)), Sense::hover());
    if cut {
        resp.on_hover_text(text);
    }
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
/// arrows moved it this frame. The selected row is found by what it is (its
/// path, label and asset, `keys`) rather than by its place, so that a list that
/// changes under an unchanged query (a landmark or a preset arriving) never
/// lets Enter run another row than the one lit.
struct Filter {
    words: Vec<String>,
    path: Vec<String>,
    /// The other names of the commands being drawn ([`keyed`]) and how many
    /// sub-menus each is in, the row's own last.
    keywords: Vec<(usize, Vec<String>)>,
    /// Words one letter off and letters in order find entries too: nothing
    /// was found as typed.
    typos: bool,
    /// The query changed on this frame: what it finds if nothing is found as
    /// typed is looked for already, for the next one.
    new: bool,
    /// The query as Quick Find reads it.
    query: Query,
    /// The row drawn above the others, and its place there until it is drawn.
    top: Option<(RowKey, egui::Rect)>,
    /// That place, once it is drawn too.
    top_place: Option<egui::Rect>,
    /// The best row found as typed, and the best guess.
    best: [Option<Best>; 2],
    /// A row was found as typed, and one by a guess.
    any: [bool; 2],
    /// The entries found as typed.
    as_typed: usize,
    shown: Option<Vec<String>>,
    headed: std::collections::HashSet<Vec<String>>,
    matches: usize,
    selectable: usize,
    selected: Selected,
    /// Where the selected row was on the last frame.
    place: usize,
    /// The rows drawn so far, by what they are; of a [`long_list`], those
    /// this search may select.
    keys: std::collections::HashMap<usize, RowKey>,
    /// How many rows drawn so far had each path, label and identity.
    repeats: std::collections::HashMap<RowKey, usize>,
    /// The row found for `selected` this frame.
    found: Option<usize>,
    pointed: Option<usize>,
    prefer_exact: bool,
    exact: Option<usize>,
    /// The row lit where no name is exact: the first that is no switch of
    /// Rendering types.
    first: Option<usize>,
    activate: bool,
    scroll: bool,
}

/// What a selectable row is: its sub-menus, its label, what it stands for
/// when its label may be shared (a landmark's or a preset's asset,
/// `long_list`), and how many rows before it had the same ones.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct RowKey {
    path: Vec<String>,
    label: String,
    asset: Option<uuid::Uuid>,
    repeat: usize,
}

/// How well a query finds a row, the best the smallest.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Closeness {
    /// It comes after every other row ([`comes_last`]).
    last: bool,
    /// Found by its letters in order: after what a letter off finds.
    letters: bool,
    /// Not found the way Quick Find finds, or by a letter off in another
    /// name than its own.
    aside: bool,
    fit: Option<Fit>,
}

/// The closest row to the query so far; the menus' own order decides
/// between equal ones.
struct Best {
    row: RowKey,
    closeness: Closeness,
    /// Its other names and those of its sub-menus.
    keywords: Vec<String>,
    /// It stands first already: the menus have no other found row before it.
    first: bool,
}

/// The row drawn above the others, from frame to frame.
#[derive(Clone)]
struct Top {
    row: RowKey,
    keywords: Vec<String>,
}

/// The selected row: by its place after the query or the arrows changed
/// it, else by what it is.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Selected {
    At(usize),
    Row(RowKey),
}

/// A filtered row that the arrow keys can select.
#[derive(Clone, Copy)]
struct KeyRow {
    index: usize,
    selected: bool,
    activate: bool,
    scroll: bool,
}

/// Whether the rows drawn are the palette's filtered list, the one that can
/// hold thousands.
fn culls() -> bool {
    FILTER.with_borrow(|f| f.as_ref().is_some_and(|f| f.prefer_exact))
}

impl Filter {
    /// What the next row `label` that can be selected is.
    fn row_key(&mut self, label: &str) -> RowKey {
        let mut key = RowKey {
            path: self.path.clone(),
            label: label.to_owned(),
            asset: None,
            repeat: 0,
        };
        let seen = self.repeats.entry(key.clone()).or_insert(0);
        key.repeat = *seen;
        *seen += 1;
        key
    }

    /// The row `key` for the arrow keys; `on_top`: it is drawn above the
    /// others, and is the first of them.
    fn keyboard_row(&mut self, key: RowKey, on_top: bool) -> KeyRow {
        let f = self;
        let index = if on_top { 0 } else { f.selectable };
        f.selectable += usize::from(!on_top);
        // where Enter takes the best name, a switch of Rendering types is
        // never it: "avatars" would hide every avatar
        if f.prefer_exact {
            let hides = aurora_i18n::tr!("render-types-menu");
            if !f.path.iter().any(|part| part == hides) {
                f.first.get_or_insert(index);
                if f.exact.is_none() && names(&f.words, &key.label) {
                    f.exact = Some(index);
                }
            }
        }
        let selected = f.found.is_none()
            && match &f.selected {
                Selected::At(at) => index == *at,
                Selected::Row(row) => key == *row,
            };
        if selected {
            f.found = Some(index);
            #[cfg(test)]
            LIT.with_borrow_mut(|lit| *lit = Some(key.label.clone()));
        }
        f.keys.insert(index, key);
        KeyRow {
            index,
            selected,
            activate: f.activate,
            scroll: f.scroll,
        }
    }
}

/// The pointer moved onto the row `index`: it becomes the selected one.
fn point_row(index: usize) -> bool {
    FILTER.with_borrow_mut(|f| f.as_mut().map(|f| f.pointed = Some(index)));
    true
}

/// The place of the selection while no row is lit: the arrows then start at
/// the first row or at the last.
const NONE_LIT: usize = usize::MAX;

/// The selection after the arrow keys, over `count` rows, wrapping around
/// at both ends.
fn step_selection(selected: usize, count: usize, down: bool, up: bool) -> usize {
    if count == 0 {
        return 0;
    }
    if selected == NONE_LIT {
        return if up && !down { count - 1 } else { 0 };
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
    /// What the selected row was on the last frame.
    selected_row: Option<RowKey>,
    /// The best row, where the menus have another one before it.
    top: Option<Top>,
    /// Selectable rows drawn on the last frame.
    count: usize,
    /// Entries found as typed on the last frame: none, and the query
    /// unchanged, the next frame forgives a letter off.
    as_typed: usize,
    /// The search field, whose focus the keys need.
    field: Option<Id>,
    /// Enter came with the key that changed the query: it clicks the row
    /// that query selects, on the next frame.
    enter_pending: bool,
    /// The query changed: the row it selects is scrolled into view on the
    /// next frame (the exact match may be far down the list).
    reveal: bool,
}

thread_local! {
    static FILTER: std::cell::RefCell<Option<Filter>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// The rows the last filtered frame listed, greyed ones too, by path and
    /// label.
    static LISTED: std::cell::RefCell<Vec<(Vec<String>, String)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The row the last filtered frame lit on this thread.
    static LIT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// The row the last filtered frame lit on this thread.
#[cfg(test)]
pub(crate) fn lit() -> Option<String> {
    LIT.with_borrow(Clone::clone)
}

/// The rows the last filtered frame listed on this thread, by path and label.
#[cfg(test)]
pub(crate) fn listed() -> Vec<(Vec<String>, String)> {
    LISTED.with_borrow(Clone::clone)
}

/// A [`searchable`] menu is being filtered: its rows not matching, its
/// separators and its titles are not drawn.
pub(crate) fn filtering() -> bool {
    FILTER.with_borrow(Option::is_some)
}

pub(crate) fn search_path(label: &str, body: impl FnOnce()) {
    let pushed = !label.is_empty() && filtering();
    if pushed {
        FILTER.with_borrow_mut(|f| f.as_mut().map(|f| f.path.push(label.to_owned())));
    }
    body();
    if pushed {
        FILTER.with_borrow_mut(|f| f.as_mut().map(|f| f.path.pop()));
    }
}

/// The words of a query, folded as the Preferences search folds them: lower
/// case and without accents, so "preferences" finds "Préférences".
fn query_words(query: &str) -> Vec<String> {
    fold(query).split_whitespace().map(str::to_owned).collect()
}

/// The words of the query are the whole name `label`: "Appearance…" is named
/// "appearance".
fn names(words: &[String], label: &str) -> bool {
    query_words(label.trim_end_matches('…')) == words
}

/// How a query finds an entry.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Found {
    No,
    /// Every word as typed.
    Exact,
    /// A word only one letter off (typed, missing, extra or two swapped).
    Typo,
}

/// Every word of the query is in the entry's label, in the name of one of
/// the sub-menus it is in ("home" finds Go Home and Set Home to Here, "world
/// map" the Map of World) or in the other names of the entry or of those
/// sub-menus (`keywords`, folded: "parcel borders" finds Property
/// lines). With `typos`, a word may be one letter off
/// ([`super::search_words::near`]).
fn entry_matches(words: &[String], path: &[String], label: &str, keywords: &[String], typos: bool) -> Found {
    let label = folded(label);
    let path: Vec<std::rc::Rc<str>> = path.iter().map(|s| folded(s)).collect();
    let texts = || {
        std::iter::once(&*label)
            .chain(path.iter().map(|s| &**s))
            .chain(keywords.iter().map(String::as_str))
    };
    let mut found = Found::Exact;
    for w in words {
        if texts().any(|t| t.contains(w.as_str())) {
            continue;
        }
        if typos && texts().any(|t| super::search_words::near(w, t)) {
            found = Found::Typo;
            continue;
        }
        return Found::No;
    }
    found
}

/// `fold`, kept from frame to frame: a search folds the name and the
/// sub-menus of the menus' own rows on each frame.
fn folded(text: &str) -> std::rc::Rc<str> {
    thread_local! {
        static KEPT: std::cell::RefCell<std::collections::HashMap<String, std::rc::Rc<str>>> = Default::default();
    }
    KEPT.with_borrow_mut(|kept| {
        if let Some(found) = kept.get(text) {
            return found.clone();
        }
        // labels that change (counts, times) must not pile up
        if kept.len() >= 20_000 {
            kept.clear();
        }
        let found: std::rc::Rc<str> = fold(text).into();
        kept.insert(text.to_owned(), found.clone());
        found
    })
}

/// Draws the row or sub-menu of the menu command `key`: while a search
/// filters, its other names (`menu-keywords-<key>`,
/// [`super::search_words::keywords`]) find it, and those of a sub-menu
/// find its entries, as its name does.
pub(crate) fn keyed<R>(key: &str, body: impl FnOnce() -> R) -> R {
    if !filtering() {
        return body();
    }
    let names: Vec<String> = super::search_words::keywords("menu-keywords", key)
        .iter()
        .map(|name| fold(name))
        .collect();
    FILTER.with_borrow_mut(|f| f.as_mut().map(|f| f.keywords.push((f.path.len(), names))));
    let result = body();
    FILTER.with_borrow_mut(|f| f.as_mut().map(|f| f.keywords.pop()));
    result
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
fn above(path: &[String], shown: &mut Option<Vec<String>>, headed: &mut std::collections::HashSet<Vec<String>>) -> Above {
    if shown.as_deref() == Some(path) {
        return Above::Nothing;
    }
    let first = shown.replace(path.to_vec()).is_none();
    if path.is_empty() {
        return if first { Above::Nothing } else { Above::Divider };
    }
    // a set: a broad search over many saved-place folders heads hundreds
    if headed.contains(path) {
        return Above::Divider;
    }
    headed.insert(path.to_vec());
    Above::Heading(path.join(" › "))
}

/// Rows that come after whatever else is found: Log out until its whole name
/// is typed, and the switches of Rendering types, which take the ground or
/// every avatar away (as in Quick Find, `Entry::leaves` and `Entry::hides`).
fn comes_last(path: &[String], label: &str, fit: Option<Fit>) -> bool {
    let whole = fit.is_some_and(|fit| fit.tier == Tier::Equals);
    let hides = aurora_i18n::tr!("render-types-menu");
    path.iter().any(|menu| menu == hides) || label == aurora_i18n::tr!("ui-bars-log-out") && !whole
}

impl Filter {
    /// Whether the row `label` is listed, and how close it is to the query.
    fn finds(&self, label: &str, keywords: &[String]) -> Option<(bool, Closeness)> {
        let guesses = !self.prefer_exact && (self.typos || self.new);
        let found = entry_matches(&self.words, &self.path, label, keywords, guesses);
        if found == Found::No && !guesses {
            return None;
        }
        let depth = self.path.len();
        let (around, own): (Vec<_>, Vec<_>) = self.keywords.iter().partition(|(at, _)| *at < depth);
        let names = |of: Vec<&(usize, Vec<String>)>| -> Vec<String> { of.into_iter().flat_map(|(_, names)| names.clone()).collect() };
        let place: Vec<_> = self.path.iter().map(|menu| folded(menu)).collect();
        let text = Text::folded(
            &folded(label.trim()),
            &folded(command_search::called(label)),
            &place.join("\n"),
            &names(own),
            &names(around),
        );
        let (letters, aside, fit) = match found {
            Found::Exact => {
                let fit = self.query.fit(&text);
                (false, fit.is_none(), fit)
            }
            Found::Typo => {
                let own = entry_matches(&self.words, &[], label, &[], true) != Found::No;
                (false, !own, None)
            }
            Found::No => (true, false, Some(self.query.letters_fit(&text)?)),
        };
        let last = comes_last(&self.path, label, fit);
        // ("lgou" and Enter does not leave)
        if letters && last {
            return None;
        }
        let closeness = Closeness { last, letters, aside, fit };
        Some((found == Found::Exact, closeness))
    }

    /// The row `row`, found so, may be the best one; none: it is greyed.
    fn compare(&mut self, row: Option<&RowKey>, as_typed: bool, closeness: Closeness, keywords: Vec<String>) {
        let guess = usize::from(!as_typed);
        let first = !std::mem::replace(&mut self.any[guess], true);
        let best = &mut self.best[guess];
        let Some(row) = row.filter(|_| best.as_ref().is_none_or(|best| closeness < best.closeness)) else {
            return;
        };
        *best = Some(Best {
            row: row.clone(),
            closeness,
            keywords,
            first,
        });
    }

    /// The best row: what is found as typed comes before any guess.
    fn take_best(&mut self) -> Option<Best> {
        self.best[usize::from(self.as_typed == 0)].take()
    }
}

/// A row that is drawn: what the arrow keys need to know of it, and its place
/// above the others where it has one.
struct Kept {
    keyed: Option<KeyRow>,
    top: Option<egui::Rect>,
}

/// Whether the row `label` is drawn, `able`: it can be selected; while
/// filtering, the heading of its path is drawn before the first entry found
/// under it.
fn filter_row(ui: &mut Ui, p: &Palette, label: &str, able: bool) -> Option<Kept> {
    let (lead, kept) = FILTER.with_borrow_mut(|f| {
        let Some(f) = f.as_mut() else {
            return Some((Above::Nothing, Kept { keyed: None, top: None }));
        };
        let keywords: Vec<String> = f.keywords.iter().flat_map(|(_, names)| names).cloned().collect();
        let (as_typed, closeness) = f.finds(label, &keywords)?;
        let row = able.then(|| f.row_key(label));
        if !f.prefer_exact {
            f.compare(row.as_ref(), as_typed, closeness, keywords);
        }
        if !as_typed && !f.typos {
            return None;
        }
        f.as_typed += usize::from(as_typed);
        f.matches += 1;
        #[cfg(test)]
        LISTED.with_borrow_mut(|listed| listed.push((f.path.clone(), label.to_owned())));
        let top = f.top.take_if(|(top, _)| row.as_ref() == Some(top)).map(|(_, place)| place);
        let lead = if top.is_some() {
            Above::Nothing
        } else {
            above(&f.path, &mut f.shown, &mut f.headed)
        };
        let keyed = row.map(|row| f.keyboard_row(row, top.is_some()));
        Some((lead, Kept { keyed, top }))
    })?;
    match lead {
        Above::Nothing => {}
        Above::Heading(path) => heading_line(ui, p, &path),
        Above::Divider => divider_line(ui, p),
    }
    Some(kept)
}

fn divider_line(ui: &mut Ui, p: &Palette) {
    let w = if ui.is_sizing_pass() { MIN_W } else { ui.available_width() };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 7.0), Sense::hover());
    ui.painter()
        .hline(rect.x_range().shrink(4.0), rect.center().y, super::widgets::divider_stroke(p));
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
/// open. While it filters, the entry closest to the query comes first, by the
/// same rules as in Quick Find (`command_search::rank`), and is selected; the
/// others follow in the menus' own order. What is not found as typed is looked
/// for a letter off, and by a few letters in order ("wmap"). The up and
/// down arrows move the selection (wrapping around) and Enter clicks it.
/// Aurora's own: the Legacy Viewer's menus have no search.
pub fn searchable(ui: &mut Ui, p: &Palette, body: impl FnOnce(&mut Ui)) {
    searchable_with_prompt(ui, p, aurora_i18n::tr!("common-search"), false, body);
}

/// The search of the menu on the layer `popup` starts over at its next
/// frame: for a popup closed and opened again between two frames, which the
/// frame count alone takes for one that stayed open.
pub(crate) fn restart_search(ctx: &egui::Context, popup: Id) {
    ctx.data_mut(|d| d.remove::<SearchState>(search_state_id(popup)));
}

fn search_state_id(popup: Id) -> Id {
    popup.with("aurora_menu_search")
}

pub(crate) fn searchable_with_prompt(ui: &mut Ui, p: &Palette, prompt: &str, prefer_exact: bool, body: impl FnOnce(&mut Ui)) {
    let p = &p.window();
    let id = search_state_id(ui.layer_id().id);
    let frame = ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT);
    let mut state = ui.data(|d| d.get_temp::<SearchState>(id)).unwrap_or_default();
    let opened = state.field.is_none() || state.frame + 1 < frame;
    if opened {
        state = SearchState::default();
    }
    // taken before the field sees them, and only while it has the keyboard
    // (Tab onto its clear button leaves Enter to that button): a one-line
    // field has no use for the arrows, and Enter, even on an empty query or
    // with nothing found, would only drop its focus; when unfiltered rows show
    // below an empty field, the arrows step into them instead
    let focused = state.field.is_some_and(|f| ui.memory(|m| m.has_focus(f)));
    let filtering_before = !query_words(&state.query).is_empty();
    let unfiltered_shown = !filtering_before;
    let typed_from_row = !focused
        && unfiltered_shown
        && state.field.is_some()
        && ui
            .memory(|m| m.focused())
            .is_some_and(|id| is_menu_row_in_hierarchy(ui.ctx(), ui.layer_id(), id))
        && ui.input(|i| printable_text_event(i).is_some());
    if typed_from_row && let Some(field_id) = state.field {
        egui::containers::menu::MenuState::from_id(ui.ctx(), ui.layer_id().id, |s| s.open_item = None);
        ui.memory_mut(|m| m.request_focus(field_id));
    }
    let (down, up, enter, step_unfiltered) = if !focused && !typed_from_row {
        (false, false, false, (false, false))
    } else if typed_from_row {
        let enter = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        (false, false, enter, (false, false))
    } else {
        ui.input_mut(|i| {
            let allow_arrows = filtering_before || unfiltered_shown;
            let raw_down = allow_arrows && i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown);
            let raw_up = allow_arrows && i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp);
            let enter = i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
            if filtering_before {
                (raw_down, raw_up, enter, (false, false))
            } else {
                (false, false, enter, (raw_down, raw_up))
            }
        })
    };
    let before = state.query.clone();
    let w = if ui.is_sizing_pass() { MIN_W } else { ui.available_width() };
    let field = ui.horizontal(|ui| super::widgets::clearable_search_box(ui, p, &mut state.query, prompt, w));
    if opened {
        field.inner.request_focus();
    } else if typed_from_row && let Some(mut text) = egui::TextEdit::load_state(ui.ctx(), field.inner.id) {
        let end = egui::text::CCursor::new(state.query.chars().count());
        text.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
        text.store(ui.ctx(), field.inner.id);
    }
    state.field = Some(field.inner.id);
    let query_changed = state.query != before;
    let selected = if query_changed {
        // where an exact match wins, which row that is shows only once all
        // are drawn: none is lit on this frame, not the first one instead
        Selected::At(if prefer_exact { NONE_LIT } else { 0 })
    } else if down || up {
        Selected::At(step_selection(state.selected, state.count, down, up))
    } else {
        state.selected_row.clone().map_or(Selected::At(state.selected), Selected::Row)
    };
    // Enter typed with the query's last key clicks what that query selects,
    // once its rows are known (on the next frame)
    // (an Enter with the keys that changed the query waits for its rows,
    // even when the query before had none)
    let activate = ((enter && state.count > 0) || state.enter_pending) && !query_changed;
    if activate && state.enter_pending {
        super::widgets::note_keyboard_trigger(ui.ctx());
    }
    let scroll = down || up || state.reveal;
    state.enter_pending = enter && query_changed;
    state.reveal = query_changed;
    if state.enter_pending || state.reveal {
        ui.ctx().request_repaint();
    }
    if query_words(&state.query).is_empty() {
        // the unfiltered menu lists no rows of the search: an Enter on the
        // next frame finds none to click
        state.count = 0;
    }
    state.frame = frame;
    keep_open_on(ui, field.response.rect);
    ui.ctx().data_mut(|d| d.insert_temp(id, state.clone()));
    ui.add_space(4.0);
    let words = query_words(&state.query);
    if words.is_empty() {
        let layer = ui.layer_id();
        let before_rows = with_menu_layers(ui.ctx(), |m| m.focusable_now.iter().filter(|(l, _, _)| *l == layer).count()).unwrap_or(0);
        body(ui);
        let rows: Vec<Id> = with_menu_layers(ui.ctx(), |m| {
            m.focusable_now
                .iter()
                .filter_map(|(l, row, _)| (*l == layer).then_some(*row))
                .skip(before_rows)
                .collect()
        })
        .unwrap_or_default();
        if !ui.is_sizing_pass() && !rows.is_empty() {
            let (step_down, step_up) = step_unfiltered;
            if step_down || step_up {
                if let Some(target) = if step_down { rows.first() } else { rows.last() }.copied() {
                    focus_menu_row(ui.ctx(), target);
                }
            } else if egui::containers::menu::MenuState::is_deepest_open_sub_menu(ui.ctx(), layer.id) {
                let cur = ui.memory(|m| m.focused());
                let (pressed_up, pressed_down) = ui.input(|i| {
                    if i.modifiers.is_none() {
                        (i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::ArrowDown))
                    } else {
                        (false, false)
                    }
                });
                let back_to_search = (cur == rows.first().copied() && pressed_up) || (cur == rows.last().copied() && pressed_down);
                if back_to_search {
                    ui.memory_mut(|m| {
                        m.move_focus(egui::FocusDirection::None);
                        m.request_focus(field.inner.id);
                    });
                    ui.ctx().request_repaint();
                }
            }
        }
        return;
    }
    #[cfg(test)]
    LISTED.with_borrow_mut(Vec::clear);
    #[cfg(test)]
    LIT.set(None);
    // while the query is typed, the row on top stays there as long as it fits
    state.top = state
        .top
        .take()
        .filter(|top| !query_changed || entry_matches(&words, &top.row.path, &top.row.label, &top.keywords, false) != Found::No);
    // forgiving a letter off only once nothing is found as typed keeps a
    // near word from adding entries to those the query finds; never where
    // Enter takes the best name (Quick Find): a guess is no best name
    let typos = !prefer_exact && !query_changed && state.as_typed == 0;
    FILTER.set(Some(Filter {
        words,
        path: Vec::new(),
        keywords: Vec::new(),
        typos,
        new: query_changed,
        query: Query::new(&state.query),
        top: None,
        top_place: None,
        best: [None, None],
        any: [false; 2],
        as_typed: 0,
        shown: None,
        headed: std::collections::HashSet::new(),
        matches: 0,
        selectable: 0,
        selected,
        place: state.selected,
        keys: Default::default(),
        repeats: Default::default(),
        found: None,
        pointed: None,
        prefer_exact,
        exact: None,
        first: None,
        activate,
        scroll,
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
        .show(ui, |ui| {
            if let Some(top) = &state.top {
                best_place(ui, p, &top.row);
            }
            body(ui);
        });
    let filter = FILTER.take();
    let found = filter.as_ref().is_some_and(|f| f.matches > 0);
    if let Some(mut f) = filter {
        state.count = f.selectable;
        let best = f.take_best();
        // a lit destination (its asset) that is gone lights nothing:
        // the arrows start again from its place, and Enter clicks nothing
        // (not a place of the same name, nor the one that moved up) until
        // the arrows, the pointer or a new query light one; another row
        // that is gone (a label that changed) leaves its place lit
        let lost = f.pointed.is_none() && f.found.is_none() && matches!(&f.selected, Selected::Row(row) if row.asset.is_some());
        state.selected =
            f.pointed
                .or(f.exact.filter(|_| query_changed))
                .or(f.found)
                .unwrap_or(if query_changed || state.selected == NONE_LIT {
                    // only switches of Rendering types: none is lit until the
                    // arrows or the pointer light one, or another row comes
                    f.first.unwrap_or(if prefer_exact && f.selectable > 0 { NONE_LIT } else { 0 })
                } else {
                    state.selected.min(f.selectable.saturating_sub(1))
                });
        if !lost {
            state.selected_row = f.keys.get(&state.selected).cloned();
        }
        if query_changed && let Some(best) = &best {
            state.selected = 0;
            state.selected_row = Some(best.row.clone());
            // (a guess is drawn on the next frame, and Enter there runs it)
            state.count = state.count.max(1);
        }
        state.top = best.filter(|best| !best.first).map(|best| Top {
            row: best.row,
            keywords: best.keywords,
        });
        state.as_typed = f.as_typed;
        ui.ctx().data_mut(|d| d.insert_temp(id, state.clone()));
    }
    if !found && !typos && !prefer_exact {
        // the next frame looks again, a letter off forgiven
        ui.ctx().request_repaint();
    } else if !found {
        let text = aurora_i18n::tr!("ui-bars-menu-no-match", query = state.query.trim().to_string());
        info(ui, p, "search-filled", &text);
    }
}

/// Whether the row drawn at `rect` is the closest one, above the others and
/// not where its menu has it.
pub(crate) fn out_of_place(rect: egui::Rect) -> bool {
    FILTER.with_borrow(|f| {
        let place = f.as_ref().and_then(|f| f.top_place);
        place.is_some_and(|place| place.contains(rect.center()))
    })
}

/// Keeps a place above the other rows for `row`, the best one, under its
/// path; it is drawn there when its menu comes to it.
fn best_place(ui: &mut Ui, p: &Palette, row: &RowKey) {
    if !row.path.is_empty() {
        heading_line(ui, p, &row.path.join(" › "));
    }
    let width = if ui.is_sizing_pass() { MIN_W } else { ui.available_width() };
    let (place, _) = ui.allocate_exact_size(Vec2::new(width, row_height(ui)), Sense::hover());
    FILTER.with_borrow_mut(|f| {
        if let Some(f) = f.as_mut() {
            f.top = Some((row.clone(), place));
            f.top_place = Some(place);
            f.shown = Some(row.path.clone());
            f.selectable = 1;
        }
    });
}

/// `AURORA_DEMO_MENU_SEARCH=<query>` or `AURORA_DEMO_MENU_KEYS=<keys>`: the
/// wolf menu, wherever its button is (`AURORA_DEMO_TOOLBAR=aurora-menu-bottom`
/// puts it in the bottom bar), clicked at frames 540–541, pointer parked off
/// the menu at 550, and `query` typed at 560 (or comma-separated `up`, `down`,
/// `left`, `right`, `enter`, `esc`, `tab`, `text:<query>` steps sent every 4
/// frames from 560); capture frame 620.
pub fn search_demo_events(ctx: &egui::Context, frame: u64) -> Vec<egui::Event> {
    static QUERY: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    static KEYS: std::sync::OnceLock<Option<Vec<String>>> = std::sync::OnceLock::new();
    let query = QUERY.get_or_init(|| std::env::var("AURORA_DEMO_MENU_SEARCH").ok());
    let keys = KEYS.get_or_init(|| {
        std::env::var("AURORA_DEMO_MENU_KEYS").ok().map(|raw| {
            raw.split(',')
                .map(|part| part.trim().to_owned())
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
        })
    });
    if query.is_none() && keys.is_none() {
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
        560 if query.is_some() => vec![egui::Event::Text(query.clone().unwrap_or_default())],
        f if f >= 560 && (f - 560) % 4 <= 1 => {
            let pressed = (f - 560) % 4 == 0;
            let Some(steps) = keys.as_ref() else {
                return Vec::new();
            };
            let Some(step) = steps.get(((f - 560) / 4) as usize) else {
                return Vec::new();
            };
            if let Some(text) = step.strip_prefix("text:") {
                return if pressed {
                    vec![egui::Event::Text(text.to_owned())]
                } else {
                    Vec::new()
                };
            }
            let key = match step.to_ascii_lowercase().as_str() {
                "down" => egui::Key::ArrowDown,
                "up" => egui::Key::ArrowUp,
                "right" => egui::Key::ArrowRight,
                "left" => egui::Key::ArrowLeft,
                "enter" => egui::Key::Enter,
                "esc" | "escape" => egui::Key::Escape,
                "tab" => egui::Key::Tab,
                _ => return Vec::new(),
            };
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod best_tests;

#[cfg(test)]
mod long_list_tests;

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
        assert!(matches(&words("home"), &me, "Go Home"));
        assert!(matches(&words("HOME"), &[], "Set Home to Here"));
        assert!(!matches(&words("home"), &me, "Sit on ground"));
    }

    /// As typed, without other names.
    fn matches(words: &[String], path: &[String], label: &str) -> bool {
        entry_matches(words, path, label, &[], false) == Found::Exact
    }

    #[test]
    fn search_needs_every_word_in_the_label_or_the_path() {
        let world = ["World".to_owned()];
        assert!(matches(&words("world map"), &world, "Map"));
        assert!(!matches(&words("world map"), &world, "Search"));
        assert!(matches(&words("  mini   map "), &world, "Mini-map"));
        assert!(!matches(&words("teleport home"), &[], "Go Home"));
    }

    #[test]
    fn search_finds_an_entry_by_its_other_names() {
        let path = ["World".to_owned(), "Show more".to_owned()];
        let other = vec!["parcel borders".to_owned(), "land lines".to_owned()];
        let find = |q: &str| entry_matches(&words(q), &path, "Property lines", &other, false);
        assert_eq!(find("parcel borders"), Found::Exact);
        assert_eq!(find("PARCEL"), Found::Exact);
        // the words mix the label, the path and the other names
        assert_eq!(find("world parcel"), Found::Exact);
        assert_eq!(find("property land"), Found::Exact);
        assert_eq!(find("parcel owners"), Found::No);
    }

    #[test]
    fn search_forgives_a_letter_off_only_when_asked() {
        let path = ["World".to_owned()];
        let other = vec!["parcel borders".to_owned()];
        let find = |q: &str, typos| entry_matches(&words(q), &path, "Property lines", &other, typos);
        for q in ["proprty", "porperty", "propperty", "prozerty", "parcle borders", "envir propety"] {
            assert_eq!(find(q, false), Found::No, "{q}");
        }
        assert_eq!(find("proprty", true), Found::Typo);
        assert_eq!(find("porperty lines", true), Found::Typo);
        assert_eq!(find("propperty", true), Found::Typo);
        assert_eq!(find("prozerty", true), Found::Typo);
        assert_eq!(find("parcle borders", true), Found::Typo);
        // a word being typed: one letter off the start of a longer one
        assert_eq!(find("proerp", true), Found::No);
        assert_eq!(find("propr", true), Found::Typo);
        // as typed stays exact, with typos forgiven or not
        assert_eq!(find("property", true), Found::Exact);
        // two letters off, or a short word, is not forgiven
        assert_eq!(find("prpeorty", true), Found::No);
        assert_eq!(find("lnes", true), Found::No);
        assert_eq!(find("envir propety", true), Found::No);
    }

    /// The search folds accents and case on both sides, as the Preferences
    /// search does: a French label is found typed without its accents, and
    /// the other way round.
    #[test]
    fn search_ignores_accents() {
        assert!(matches(&words("preferences"), &[], "Préférences"));
        assert!(matches(&words("PRÉFÉRENCES"), &[], "Preferences"));
        assert!(matches(&words("reperes"), &["Monde".to_owned()], "Repères"));
        assert!(matches(&words("parametres"), &["Paramètres".to_owned()], "Graphiques"));
        assert!(matches(&words("l'eau"), &[], "Marcher sur l’eau"));
        assert!(!matches(&words("preferences"), &[], "Profil"));
        // the same letters decomposed, typed or in a label; another script's
        // marks are its letters
        assert!(matches(&words("pre\u{301}fe\u{301}rences"), &[], "Préférences"));
        assert!(matches(&words("preferences"), &[], "Pre\u{301}fe\u{301}rences"));
        assert!(!matches(&words("и\u{306}"), &[], "и"));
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
    fn a_menu_open_by_its_flag_is_seen_until_a_frame_after_it_closes() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let frame = |open: bool| {
            let mut open = open;
            let _ = crate::ui::login::test_output(ctx.run_ui(Default::default(), |ui| {
                let _ = popup_at(ui.ctx(), Id::unique("menu"), egui::pos2(10.0, 10.0), &mut open, &p, |ui| {
                    ui.label("row");
                });
            }));
        };
        assert!(!menu_open_recently(&ctx));
        frame(true);
        assert!(menu_open_recently(&ctx));
        assert!(menu_open_recently(&ctx), "until the next frame is drawn");
        // closed by a click in that frame: shut for the next key
        frame(false);
        assert!(!menu_open_recently(&ctx));
    }

    #[test]
    fn a_clicked_row_is_noted_for_its_frame() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let mut pos = egui::Pos2::ZERO;
        let mut noted = Vec::new();
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for step in 0..4 {
            let events = match step {
                1 => vec![egui::Event::PointerMoved(pos), button(pos, true)],
                2 => vec![button(pos, false)],
                _ => vec![],
            };
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let _ = crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                pos = row(ui, &p, "", "row", true, End::None, false).rect.center();
                noted.push(row_chosen(ui.ctx()));
            }));
        }
        assert_eq!(noted, [false, false, true, false]);
    }

    #[test]
    fn a_row_run_by_enter_out_of_view_is_noted() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let key = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let mut noted = Vec::new();
        let frames = [vec![], vec![egui::Event::Text("row".into())], vec![], vec![key]];
        for events in frames {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let _ = crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                searchable_with_prompt(ui, &p, "", false, |ui| {
                    ui.set_clip_rect(egui::Rect::NOTHING);
                    let clicked = row(ui, &p, "", "row", true, End::None, false).clicked();
                    noted.push((clicked, row_chosen(ui.ctx())));
                });
            }));
        }
        assert_eq!(noted.last(), Some(&(true, true)));
    }

    #[test]
    fn an_exact_name_never_runs_a_rendering_types_switch() {
        let p = crate::theme::Theme::default().palette();
        let run = |query: &str| {
            let ctx = egui::Context::default();
            let key = egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            let mut ran = Vec::new();
            for events in [vec![], vec![egui::Event::Text(query.to_owned())], vec![], vec![key]] {
                let input = egui::RawInput {
                    events,
                    ..Default::default()
                };
                let _ = crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                    searchable_with_prompt(ui, &p, "", true, |ui| {
                        search_path(aurora_i18n::tr!("render-types-menu"), || {
                            for name in ["Avatars", "Sky"] {
                                if row(ui, &p, "", name, true, End::None, false).clicked() {
                                    ran.push("switch");
                                }
                            }
                        });
                        for name in ["Appearance", "Avatars", "Sky presets"] {
                            if row(ui, &p, "", name, true, End::None, false).clicked() {
                                ran.push(name);
                            }
                        }
                    });
                }));
            }
            ran
        };
        assert_eq!(run("avatars"), ["Avatars"]);
        // no exact name: the first row that switches nothing off
        assert_eq!(run("sky"), ["Sky presets"]);
    }

    /// The menu's search forgives a letter off on its second look; Command
    /// Search, where Enter runs the best name, never guesses.
    #[test]
    fn a_letter_off_is_forgiven_in_a_menu_but_not_in_command_search() {
        let p = crate::theme::Theme::default().palette();
        let ran = |query: &str, command_search: bool| {
            let ctx = egui::Context::default();
            let key = egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            let mut ran = false;
            for events in [vec![], vec![egui::Event::Text(query.to_owned())], vec![], vec![], vec![key]] {
                let input = egui::RawInput {
                    events,
                    ..Default::default()
                };
                let _ = crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                    searchable_with_prompt(ui, &p, "", command_search, |ui| {
                        ran |= row(ui, &p, "", "Property lines", true, End::None, false).clicked();
                    });
                }));
            }
            ran
        };
        assert!(ran("property", false) && ran("property", true));
        assert!(ran("proprty", false));
        assert!(!ran("proprty", true));
    }

    /// Only switches found: none is lit until the arrows light one, and
    /// Enter turns nothing off.
    #[test]
    fn enter_never_runs_a_rendering_types_switch_the_arrows_did_not_light() {
        let p = crate::theme::Theme::default().palette();
        // `late`: a place of that name is read once the switches are listed
        let run = |keys: &[egui::Key], late: bool| {
            let ctx = egui::Context::default();
            let mut ran = Vec::new();
            let mut frames = vec![vec![], vec![egui::Event::Text("types".into())], vec![], vec![], vec![]];
            for key in keys {
                let key = |pressed| egui::Event::Key {
                    key: *key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                };
                frames.push(vec![key(true), key(false)]);
            }
            for (n, events) in frames.into_iter().enumerate() {
                let input = egui::RawInput {
                    events,
                    ..Default::default()
                };
                let _ = crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                    searchable_with_prompt(ui, &p, "", true, |ui| {
                        search_path(aurora_i18n::tr!("render-types-menu"), || {
                            for name in ["types: Terrain", "types: Sky", "types: Water"] {
                                if row(ui, &p, "", name, true, End::None, false).clicked() {
                                    ran.push(name);
                                }
                            }
                        });
                        if late && n >= 3 && row(ui, &p, "", "types of roses", true, End::None, false).clicked() {
                            ran.push("types of roses");
                        }
                    });
                }));
            }
            ran
        };
        use egui::Key::{ArrowDown, ArrowUp, Enter};
        assert!(run(&[Enter], false).is_empty());
        assert_eq!(run(&[ArrowDown, Enter], false), ["types: Terrain"]);
        assert_eq!(run(&[ArrowUp, Enter], false), ["types: Water"]);
        assert_eq!(run(&[Enter], true), ["types of roses"]);
    }

    #[test]
    fn a_long_palette_list_still_runs_and_scrolls_to_a_far_row() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let mut ran = Vec::new();
        let mut frames = vec![vec![], vec![egui::Event::Text("place".into())], vec![]];
        // up from the first row wraps to the last, far out of view
        frames.extend([vec![key(egui::Key::ArrowUp)], vec![], vec![key(egui::Key::Enter)]]);
        for events in frames {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                ..Default::default()
            };
            let _ = crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                searchable_with_prompt(ui, &p, "", true, |ui| {
                    for n in 0..300 {
                        if row(ui, &p, "", &format!("place {n}"), true, End::None, false).clicked() {
                            ran.push(n);
                        }
                    }
                });
            }));
        }
        assert_eq!(ran, [299]);
    }

    #[test]
    fn search_heads_each_path_once() {
        let path = |s: &str| -> Vec<String> { s.split('/').filter(|w| !w.is_empty()).map(String::from).collect() };
        let (mut shown, mut headed) = (None, std::collections::HashSet::new());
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
        let (mut shown, mut headed) = (None, std::collections::HashSet::new());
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
    /// window is cut. In the viewer's own window, which is never that
    /// small, the menu keeps its height.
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
        // in the viewer's own window: the whole menu, past the window's edge
        let inside = Id::unique("small_window_menu_inside");
        let mut shown = (egui::Rect::NOTHING, Vec::new());
        for _ in 0..4 {
            shown = frame(false, inside);
        }
        assert!(shown.0.height() > window.height() + 100.0, "inside: {:?}", shown.0);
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

    /// The see-through slider greyed out (the minimap's objects off) keeps
    /// its value when clicked; enabled, the same click sets it. Either way
    /// the click keeps the menu open.
    #[test]
    fn a_greyed_out_percent_slider_keeps_its_value() {
        let p = crate::theme::Theme::default().palette();
        let clicked = |enabled: bool| {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let mut value = 0.2;
            let mut row = egui::Rect::NOTHING;
            let mut kept = false;
            for frame in 0..4 {
                // near the slider's right end: past the icon, short of the field
                let at = egui::pos2(row.right() - PAD - PERCENT_FIELD_W - PAD - 6.0, row.center().y);
                let events = match frame {
                    1 => vec![egui::Event::PointerMoved(at)],
                    2 => vec![egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: Default::default(),
                    }],
                    3 => vec![egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: Default::default(),
                    }],
                    _ => Vec::new(),
                };
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0))),
                    events,
                    ..Default::default()
                };
                let out = ctx.run_ui(input, |ui| {
                    ui.set_width(300.0);
                    let top = ui.cursor().min;
                    kept |= clicks_kept_row(ui.ctx(), ui.layer_id().id);
                    percent_slider(ui, &p, "contrast-filled", "See-through", &mut value, enabled);
                    row = egui::Rect::from_min_size(top, egui::vec2(300.0, VOICE_ROW_H));
                });
                crate::ui::login::test_output(out);
            }
            assert!(kept, "a click on the row keeps the menu open");
            value
        };
        assert!(clicked(true) > 0.6, "enabled, the click sets it: {}", clicked(true));
        assert_eq!(clicked(false), 0.2, "greyed out, it stays");
    }

    fn key_press(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn filled_rects(shapes: &[egui::epaint::ClippedShape], fill: Color32) -> Vec<egui::Rect> {
        fn collect(shape: &egui::Shape, fill: Color32, out: &mut Vec<egui::Rect>) {
            match shape {
                egui::Shape::Rect(r) if r.fill == fill => out.push(r.rect),
                egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, fill, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for clipped in shapes {
            collect(&clipped.shape, fill, &mut out);
        }
        out
    }

    #[test]
    fn unfiltered_menu_and_submenu_navigate_with_arrows_and_skip_disabled_rows() {
        use std::cell::Cell;
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            ctx.style_mut_of(theme, |s| s.animation_time = 0.0);
        }
        let p = crate::theme::Theme::default().palette();
        let wash = p.window().violet.gamma_multiply(0.35);
        let bg_field = Id::unique("bg_text_field");
        let popup_id = Id::unique("unfiltered_kbd_popup");
        let mut bg_text = String::from("keep");
        let mut open = false;
        let activated: Cell<Option<&'static str>> = Cell::new(None);
        let first_rect = Cell::new(egui::Rect::NOTHING);
        let branch_rect = Cell::new(egui::Rect::NOTHING);
        let last_rect = Cell::new(egui::Rect::NOTHING);

        let mut step = |open: &mut bool, events: Vec<egui::Event>| -> Vec<egui::Rect> {
            activated.set(None);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                ..Default::default()
            };
            let out = ctx.run_ui(input, |ui| {
                ui.add(egui::TextEdit::singleline(&mut bg_text).id(bg_field));
                popup_at(ui.ctx(), popup_id, egui::pos2(80.0, 80.0), open, &p, |ui| {
                    item_if(ui, &p, "ban", "Disabled top", false);
                    first_rect.set(row(ui, &p.window(), "bolt", "First", true, End::None, false).rect);
                    item_if(ui, &p, "ban", "Disabled middle", false);
                    branch_rect.set(
                        command_submenu(ui, &p, "folder", "Branch", true, |ui| {
                            item_if(ui, &p, "ban", "Disabled child", false);
                            if item(ui, &p, "check", "Child one") {
                                activated.set(Some("child_one"));
                            }
                            if item(ui, &p, "check", "Child two") {
                                activated.set(Some("child_two"));
                            }
                        })
                        .rect,
                    );
                    let last = row(ui, &p.window(), "star", "Last", true, End::None, false);
                    last_rect.set(last.rect);
                    if last.clicked() {
                        activated.set(Some("last"));
                        ui.close();
                    }
                });
            });
            let washes = filled_rects(&out.shapes, wash);
            let _ = crate::ui::login::test_output(out);
            washes
        };

        // Background text field holds focus before the menu opens.
        step(&mut open, Vec::new());
        ctx.memory_mut(|m| m.request_focus(bg_field));
        step(&mut open, Vec::new());
        assert_eq!(ctx.memory(|m| m.focused()), Some(bg_field));

        // Opening the popup releases background field focus so arrows reach the menu.
        open = true;
        step(&mut open, Vec::new());
        assert_ne!(ctx.memory(|m| m.focused()), Some(bg_field));
        assert!(menu_or_dialog_open(&ctx));

        // Park the pointer over "Last", then press ArrowDown: keyboard mode skips
        // "Disabled top", focuses "First", and suppresses the stale hover highlight on "Last".
        step(&mut open, vec![egui::Event::PointerMoved(last_rect.get().center())]);
        step(&mut open, vec![key_press(egui::Key::ArrowDown)]);
        let washes = step(&mut open, Vec::new());
        assert!(
            washes.iter().any(|r| r.contains(first_rect.get().center())),
            "First row gets violet focus wash: {washes:?} vs {:?}",
            first_rect.get()
        );
        assert!(
            !washes.iter().any(|r| r.contains(last_rect.get().center())),
            "Keyboard mode suppresses simultaneous hover highlight on Last: {washes:?}"
        );

        // Moving the pointer switches back to pointer mode and drops row focus.
        let washes = step(
            &mut open,
            vec![egui::Event::PointerMoved(last_rect.get().center() + egui::vec2(2.0, 0.0))],
        );
        assert!(
            washes.iter().any(|r| r.contains(last_rect.get().center())),
            "Pointer motion restores hover highlight on Last"
        );
        assert!(ctx.memory(|m| m.focused()).is_none(), "Pointer motion drops menu row focus");

        // ArrowDown enters "First", second ArrowDown skips "Disabled middle" onto "Branch".
        step(&mut open, vec![key_press(egui::Key::ArrowDown)]);
        step(&mut open, vec![key_press(egui::Key::ArrowDown)]);
        let washes = step(&mut open, Vec::new());
        assert!(
            washes.iter().any(|r| r.contains(branch_rect.get().center())),
            "Second ArrowDown skips Disabled middle and focuses Branch"
        );

        // ArrowRight opens Branch submenu and focuses "Child one" (skipping "Disabled child").
        step(&mut open, vec![key_press(egui::Key::ArrowRight)]);
        let washes = step(&mut open, Vec::new());
        assert!(
            washes.len() >= 2,
            "Parent Branch row stays lit while Child one is focused in submenu: {washes:?}"
        );

        // ArrowLeft closes Branch submenu and returns focus to Branch.
        step(&mut open, vec![key_press(egui::Key::ArrowLeft)]);
        let washes = step(&mut open, Vec::new());
        assert_eq!(washes.len(), 1, "Submenu closed, only Branch remains lit");
        assert!(washes[0].contains(branch_rect.get().center()));

        // Reopen Branch, move down to "Child two", and press Enter to activate and close.
        step(&mut open, vec![key_press(egui::Key::ArrowRight)]);
        step(&mut open, Vec::new());
        step(&mut open, vec![key_press(egui::Key::ArrowDown)]);
        step(&mut open, vec![key_press(egui::Key::Enter)]);
        assert_eq!(activated.get(), Some("child_two"));
        assert!(!open, "Activating a submenu item closes the popup_at menu");
        assert_eq!(bg_text, "keep", "No menu navigation keys leaked into background field");
    }

    #[test]
    fn searchable_menu_loops_between_search_and_unfiltered_rows_and_types_back() {
        use std::cell::Cell;
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            ctx.style_mut_of(theme, |s| s.animation_time = 0.0);
        }
        let p = crate::theme::Theme::default().palette();
        let mut open = true;
        let chosen: Cell<Option<&'static str>> = Cell::new(None);
        let alpha_id = Cell::new(Id::NULL);
        let beta_id = Cell::new(Id::NULL);
        let gamma_id = Cell::new(Id::NULL);

        let frame = |open: &mut bool, events: Vec<egui::Event>| {
            chosen.set(None);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                ..Default::default()
            };
            let out = ctx.run_ui(input, |ui| {
                let anchor = ui.button("Anchor");
                dropdown_held(&anchor, &p, *open, None, |ui| {
                    searchable_with_prompt(ui, &p, "Search", false, |ui| {
                        let a = row(ui, &p.window(), "star", "Row alpha", true, End::None, false);
                        alpha_id.set(a.id);
                        if a.clicked() {
                            chosen.set(Some("alpha"));
                        }
                        let b = command_submenu(ui, &p, "folder", "Row beta", true, |ui| {
                            if item(ui, &p, "check", "Beta leaf") {
                                chosen.set(Some("beta_leaf"));
                            }
                        });
                        beta_id.set(b.id);
                        let g = row(ui, &p.window(), "bolt", "Row gamma", true, End::None, false);
                        gamma_id.set(g.id);
                        if g.clicked() {
                            chosen.set(Some("gamma"));
                        }
                    });
                });
            });
            let _ = crate::ui::login::test_output(out);
        };

        // Frame 0-1: menu opens and focuses the search TextEdit.
        frame(&mut open, Vec::new());
        frame(&mut open, Vec::new());
        let search_id = ctx.memory(|m| m.focused()).expect("search field focused on open");
        assert_ne!(search_id, alpha_id.get());

        // ArrowDown from empty search enters Row alpha (skipping the clear button).
        frame(&mut open, vec![key_press(egui::Key::ArrowDown)]);
        frame(&mut open, Vec::new());
        assert_eq!(ctx.memory(|m| m.focused()), Some(alpha_id.get()));

        // Space on a focused unfiltered row activates it without typing a space into search.
        frame(&mut open, vec![key_press(egui::Key::Space), egui::Event::Text(" ".into())]);
        assert_eq!(chosen.get(), Some("alpha"));
        assert_eq!(ctx.memory(|m| m.focused()), Some(alpha_id.get()));

        // ArrowUp from Row alpha returns directly to search (skipping the clear button).
        frame(&mut open, vec![key_press(egui::Key::ArrowUp)]);
        frame(&mut open, Vec::new());
        assert_eq!(ctx.memory(|m| m.focused()), Some(search_id));

        // ArrowUp from empty search wraps to Row gamma; ArrowDown from Row gamma returns to search.
        frame(&mut open, vec![key_press(egui::Key::ArrowUp)]);
        frame(&mut open, Vec::new());
        assert_eq!(ctx.memory(|m| m.focused()), Some(gamma_id.get()));
        frame(&mut open, vec![key_press(egui::Key::ArrowDown)]);
        frame(&mut open, Vec::new());
        assert_eq!(ctx.memory(|m| m.focused()), Some(search_id));

        // Navigate into Row beta's open submenu, then type two consecutive text events:
        // search regains focus, closes the submenu, appends without select-all overwrite, and filters.
        frame(&mut open, vec![key_press(egui::Key::ArrowDown)]);
        frame(&mut open, Vec::new());
        frame(&mut open, vec![key_press(egui::Key::ArrowDown)]);
        frame(&mut open, Vec::new());
        assert_eq!(ctx.memory(|m| m.focused()), Some(beta_id.get()));
        frame(&mut open, vec![key_press(egui::Key::ArrowRight)]);
        frame(&mut open, Vec::new());
        assert_ne!(ctx.memory(|m| m.focused()), Some(beta_id.get()), "focus moved into submenu");

        frame(&mut open, vec![egui::Event::Text("gam".into())]);
        assert_eq!(ctx.memory(|m| m.focused()), Some(search_id));
        frame(&mut open, vec![egui::Event::Text("ma".into())]);
        frame(&mut open, vec![key_press(egui::Key::Enter)]);
        assert_eq!(
            chosen.get(),
            Some("gamma"),
            "typed 'gam' + 'ma' filtered to Row gamma without overwrite"
        );
    }

    #[test]
    fn plain_context_menu_jumps_and_cycles_by_first_letter() {
        use std::cell::Cell;
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            ctx.style_mut_of(theme, |s| s.animation_time = 0.0);
        }
        let p = crate::theme::Theme::default().palette();
        let popup_id = Id::unique("type_jump_popup");
        let mut open = true;
        let alpha_id = Cell::new(Id::NULL);
        let beta_id = Cell::new(Id::NULL);
        let bravo_id = Cell::new(Id::NULL);
        let eclair_id = Cell::new(Id::NULL);
        let activated = Cell::new(None::<&'static str>);

        let mut frame = |events: Vec<egui::Event>| {
            activated.set(None);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                ..Default::default()
            };
            let out = ctx.run_ui(input, |ui| {
                popup_at(ui.ctx(), popup_id, egui::pos2(80.0, 80.0), &mut open, &p, |ui| {
                    let a = row(ui, &p.window(), "star", "Alpha", true, End::None, false);
                    alpha_id.set(a.id);
                    if a.clicked() {
                        activated.set(Some("alpha"));
                    }
                    let b1 = row(ui, &p.window(), "bolt", "Beta", true, End::None, false);
                    beta_id.set(b1.id);
                    if b1.clicked() {
                        activated.set(Some("beta"));
                    }
                    let b2 = row(ui, &p.window(), "bolt", "Bravo", true, End::None, false);
                    bravo_id.set(b2.id);
                    if b2.clicked() {
                        activated.set(Some("bravo"));
                    }
                    item_if(ui, &p, "ban", "Disabled beta", false);
                    let e = row(ui, &p.window(), "star", "Éclair", true, End::None, false);
                    eclair_id.set(e.id);
                    if e.clicked() {
                        activated.set(Some("eclair"));
                    }
                });
            });
            let _ = crate::ui::login::test_output(out);
        };

        frame(Vec::new());
        frame(Vec::new());

        // Typing 'b' focuses Beta; typing 'b' again cycles to Bravo (skipping Disabled beta);
        // typing 'b' once more wraps back to Beta.
        frame(vec![egui::Event::Text("b".into())]);
        assert_eq!(ctx.memory(|m| m.focused()), Some(beta_id.get()));
        frame(vec![egui::Event::Text("b".into())]);
        assert_eq!(ctx.memory(|m| m.focused()), Some(bravo_id.get()));
        frame(vec![egui::Event::Text("b".into())]);
        assert_eq!(ctx.memory(|m| m.focused()), Some(beta_id.get()));

        // Typing 'e' matches folded accented "Éclair".
        frame(vec![egui::Event::Text("e".into())]);
        assert_eq!(ctx.memory(|m| m.focused()), Some(eclair_id.get()));

        // Space activates the focused row instead of triggering a jump.
        frame(vec![key_press(egui::Key::Space), egui::Event::Text(" ".into())]);
        assert_eq!(activated.get(), Some("eclair"));
        assert_ne!(alpha_id.get(), Id::NULL);
    }

    #[test]
    fn home_and_end_jump_to_first_and_last_enabled_menu_row() {
        use std::cell::Cell;
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let p = crate::theme::Theme::default().palette();
        let popup_id = Id::unique("menu_home_end_test");
        let mut open = true;
        let first_id = Cell::new(Id::NULL);
        let middle_id = Cell::new(Id::NULL);
        let last_id = Cell::new(Id::NULL);

        let mut frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                ..Default::default()
            };
            let out = ctx.run_ui(input, |ui| {
                popup_at(ui.ctx(), popup_id, egui::pos2(80.0, 80.0), &mut open, &p, |ui| {
                    item_if(ui, &p, "ban", "Disabled top", false);
                    first_id.set(row(ui, &p.window(), "star", "First", true, End::None, false).id);
                    middle_id.set(row(ui, &p.window(), "bolt", "Middle", true, End::None, false).id);
                    last_id.set(row(ui, &p.window(), "star", "Last", true, End::None, false).id);
                    item_if(ui, &p, "ban", "Disabled bottom", false);
                });
            });
            let _ = crate::ui::login::test_output(out);
        };

        frame(Vec::new());
        frame(Vec::new());

        frame(vec![key_press(egui::Key::End)]);
        assert_eq!(ctx.memory(|m| m.focused()), Some(last_id.get()));

        frame(vec![key_press(egui::Key::Home)]);
        assert_eq!(ctx.memory(|m| m.focused()), Some(first_id.get()));

        frame(vec![key_press(egui::Key::ArrowDown)]);
        frame(Vec::new());
        assert_eq!(ctx.memory(|m| m.focused()), Some(middle_id.get()));
    }

    #[test]
    fn sibling_popup_keeps_home_end_and_type_jump_from_underlying_searchable_menu() {
        use std::cell::Cell;
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let p = crate::theme::Theme::default().palette();
        let wolf_open = true;
        let mut sibling_open = false;
        let wolf_layer_id = Cell::new(Id::NULL);
        let wolf_first_id = Cell::new(Id::NULL);
        let wolf_branch_id = Cell::new(Id::NULL);
        let sibling_alpha = Cell::new(Id::NULL);
        let sibling_bravo = Cell::new(Id::NULL);
        let sibling_charlie = Cell::new(Id::NULL);
        let sibling_popup_id = Id::unique("toolbar_menu_row_context_test");

        let frame = |sibling_open: &mut bool, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                ..Default::default()
            };
            let out = ctx.run_ui(input, |ui| {
                let anchor = ui.button("Wolf");
                dropdown_held(&anchor, &p, wolf_open, None, |ui| {
                    wolf_layer_id.set(ui.layer_id().id);
                    searchable_with_prompt(ui, &p, "Search", false, |ui| {
                        wolf_first_id.set(row(ui, &p.window(), "star", "Wolf first", true, End::None, false).id);
                        let b = command_submenu(ui, &p, "folder", "Wolf branch", true, |ui| {
                            let _ = item(ui, &p, "check", "Wolf child");
                        });
                        wolf_branch_id.set(b.id);
                        let _ = row(ui, &p.window(), "bolt", "Wolf last", true, End::None, false);
                    });
                });
                popup_at(ui.ctx(), sibling_popup_id, egui::pos2(260.0, 80.0), sibling_open, &p, |ui| {
                    sibling_alpha.set(row(ui, &p.window(), "star", "Alpha", true, End::None, false).id);
                    sibling_bravo.set(row(ui, &p.window(), "bolt", "Bravo", true, End::None, false).id);
                    sibling_charlie.set(row(ui, &p.window(), "star", "Charlie", true, End::None, false).id);
                });
            });
            let _ = crate::ui::login::test_output(out);
        };

        let wolf_query = || {
            ctx.data(|d| {
                d.get_temp::<SearchState>(search_state_id(wolf_layer_id.get()))
                    .map(|s| s.query)
                    .unwrap_or_default()
            })
        };

        frame(&mut sibling_open, Vec::new());
        frame(&mut sibling_open, Vec::new());
        let search_id = ctx.memory(|m| m.focused()).expect("wolf search focused on open");

        // Focus a Wolf command row, then open the overlapping sibling popup without
        // manually focusing any row inside it: sibling must release Wolf's focus.
        frame(&mut sibling_open, vec![key_press(egui::Key::ArrowDown)]);
        frame(&mut sibling_open, Vec::new());
        assert_eq!(ctx.memory(|m| m.focused()), Some(wolf_first_id.get()));

        sibling_open = true;
        frame(&mut sibling_open, Vec::new());
        assert_eq!(
            ctx.memory(|m| m.focused()),
            None,
            "opening sibling popup must release focus from unrelated Wolf row"
        );

        // Home, End, and type-jump all stay in the sibling popup without redirecting to Wolf.
        frame(&mut sibling_open, vec![key_press(egui::Key::Home)]);
        assert_eq!(ctx.memory(|m| m.focused()), Some(sibling_alpha.get()));
        frame(&mut sibling_open, vec![key_press(egui::Key::End)]);
        assert_eq!(ctx.memory(|m| m.focused()), Some(sibling_charlie.get()));

        // Typing 'b' type-jumps in the sibling popup without redirecting to Wolf search.
        frame(&mut sibling_open, vec![egui::Event::Text("b".into())]);
        assert_eq!(ctx.memory(|m| m.focused()), Some(sibling_bravo.get()));
        assert_eq!(wolf_query(), "");

        // Close the sibling popup, enter Wolf's own submenu, and verify typing still redirects to Wolf search.
        sibling_open = false;
        ctx.memory_mut(|m| m.request_focus(search_id));
        frame(&mut sibling_open, Vec::new());
        frame(&mut sibling_open, vec![key_press(egui::Key::ArrowDown)]);
        frame(&mut sibling_open, Vec::new());
        frame(&mut sibling_open, vec![key_press(egui::Key::ArrowDown)]);
        frame(&mut sibling_open, Vec::new());
        assert_eq!(ctx.memory(|m| m.focused()), Some(wolf_branch_id.get()));
        frame(&mut sibling_open, vec![key_press(egui::Key::ArrowRight)]);
        frame(&mut sibling_open, Vec::new());
        assert_ne!(ctx.memory(|m| m.focused()), Some(wolf_branch_id.get()));
        assert_ne!(ctx.memory(|m| m.focused()), Some(search_id));

        frame(&mut sibling_open, vec![egui::Event::Text("q".into())]);
        assert_eq!(ctx.memory(|m| m.focused()), Some(search_id));
        assert_eq!(wolf_query(), "q");
    }

    #[test]
    fn searchable_menu_text_and_enter_from_row_in_same_frame_activates_match() {
        use std::cell::Cell;
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            ctx.style_mut_of(theme, |s| s.animation_time = 0.0);
        }
        let p = crate::theme::Theme::default().palette();
        let open = true;
        let chosen: Cell<Option<&'static str>> = Cell::new(None);
        let alpha_id = Cell::new(Id::NULL);

        let frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                ..Default::default()
            };
            let out = ctx.run_ui(input, |ui| {
                let anchor = ui.button("Anchor");
                dropdown_held(&anchor, &p, open, None, |ui| {
                    searchable_with_prompt(ui, &p, "Search", false, |ui| {
                        let a = row(ui, &p.window(), "star", "Row alpha", true, End::None, false);
                        alpha_id.set(a.id);
                        if a.clicked() {
                            chosen.set(Some("alpha"));
                        }
                        let g = row(ui, &p.window(), "bolt", "Row gamma", true, End::None, false);
                        if g.clicked() {
                            chosen.set(Some("gamma"));
                        }
                    });
                });
            });
            let _ = crate::ui::login::test_output(out);
        };

        frame(Vec::new());
        frame(Vec::new());
        // Step down onto Row alpha so typing redirects to search.
        frame(vec![key_press(egui::Key::ArrowDown)]);
        frame(Vec::new());
        assert_eq!(ctx.memory(|m| m.focused()), Some(alpha_id.get()));

        // Text and Enter in the same frame from a focused row must queue enter_pending
        // and activate Row gamma on the next frame instead of dropping focus.
        frame(vec![egui::Event::Text("gamma".into()), key_press(egui::Key::Enter)]);
        frame(Vec::new());
        assert_eq!(chosen.get(), Some("gamma"));
    }
}
