// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsnearbychatcontrol.cpp, newview/fsnearbychatcontrol.h
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//   newview/llfloaterimnearbychat.cpp, newview/llfloaterimnearbychat.h,
//   llui/lltoolbar.cpp, llui/lltoolbar.h, newview/lltoolbarview.cpp,
//   newview/lltoolbarview.h, newview/llviewerwindow.cpp,
//   newview/llviewerwindow.h
//     Copyright (C) 2010-2011, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Aurora's bottom bar: the local chat in a glass island on the left and the
//! toolbar's buttons in a centred glass dock (variant A of the bars mockup
//! the human validated), instead of Firestorm's full-width bar. The chat
//! island keeps the chat bar's behaviour (`chat::bar_input`, after
//! LLFloaterIMNearbyChat) with its width handle on its right edge; the dock
//! keeps the toolbar's commands, drags, menus and Speak panel
//! (`bars::toolbar_row`, after LLToolBar), in fixed buttons. Both sample the
//! windows' blur like the top islands (`islands::area`): no extra GPU pass.
//! Preferences › Aurora › Appearance › "Top and bottom bars" brings
//! Firestorm's bar back (`bars::bottom_bar`, unchanged).

use super::islands::{GAP, MARGIN, PAD, area, area_surface_in_order, slot_face, slot_ink};
use super::{BarAction, ButtonLook, DOCK_MIC_W, MicButton, Row, natural_width, paint_icon, sizing, toolbar_row};
use crate::theme::Palette;
use crate::ui::Panels;
use crate::ui::icons::Icons;
use crate::ui::toolbar::{Align, ButtonMode, Style};
use crate::ui::widgets::tray::{self, Entry as TrayEntry};
use egui::{Id, Pos2, Rect, RichText, Sense, Vec2};

/// Room between an island's edge and its buttons, above and below.
const V_PAD: f32 = 4.0;
/// Room between the dock's island and the tray's: separate islands, as
/// the chat island stands from the dock, and counted in the tray's fit.
const TRAY_GAP: f32 = 8.0;
/// Icons of the dock's buttons (smaller in the reduced buttons).
pub(crate) const BUTTON_ICON: f32 = 18.0;
/// The reduced buttons, when the others do not fit in the screen's width.
pub(super) const MIN_BUTTON: f32 = 24.0;
/// Room between the chat island and the dock, at the least.
const AFTER_CHAT: f32 = 12.0;
/// Narrowest chat island.
const MIN_CHAT: f32 = 200.0;
/// Room in the chat field before the text and after the emoji.
const FIELD_PAD: f32 = 9.0;
const EMOJI_ICON: f32 = 15.0;

/// The dock's buttons, smaller on a narrow screen (a floating block's too).
pub(crate) fn button_size(screen: Rect) -> f32 {
    if narrow(screen) { 32.0 } else { 34.0 }
}

/// A screen under 1408 px wide (the mockup's 1280) takes the narrower
/// chat island and buttons.
pub(super) fn narrow(screen: Rect) -> bool {
    screen.width() < 1408.0
}

/// The chat island's width when the user has not dragged it (0 saved).
pub fn default_chat_width(screen: Rect) -> f32 {
    if narrow(screen) { 300.0 } else { 380.0 }
}

/// Where the bottom islands stand on `screen`: the chat island, the dock,
/// the size of the dock's buttons (their height; square with their icon
/// alone, the Speak button `DOCK_MIC_W` wide), each button's width, and the
/// resting height of both islands, the buttons' and their margins. Paragraph
/// entry temporarily raises the chat island while the toolbar stays in place.
#[derive(Debug, Clone, PartialEq)]
pub struct Geometry {
    pub chat: Rect,
    pub dock: Rect,
    /// The conversations' thumbnails between them (#1134), none wide when
    /// there are none or no room.
    pub thumbs: Rect,
    /// The window tray's island (`tray`): the open windows that have no
    /// button of their own, after the dock, before it for a dock at the
    /// right end, or above it aligned as the dock is (centred for a dock
    /// filling the row); none wide when there are none or no room in any
    /// of the places. Its chicklets are as high as the buttons.
    pub tray: Rect,
    pub button: f32,
    pub height: f32,
    pub widths: Vec<f32>,
    /// The tray sits relative to the bottom dock (or its fallback), so the
    /// bottom edge reserves room for it; top and side anchors do not.
    pub tray_bottom: bool,
    /// The tray is a column beside a left or right bar, not a row.
    pub tray_vertical: bool,
    pub(super) tray_cell: Option<f32>,
}

impl Geometry {
    /// What the windows keep free above the bottom islands: the islands
    /// and the usual 8 px gap (`islands::work_area`).
    pub fn reserved(&self) -> f32 {
        // a tray island above the dock (a dock that fills the row) keeps
        // its own row free as well
        let above = if self.tray_bottom && self.tray.width() > 0.0 {
            (self.dock.top() - self.tray.top()).max(0.0)
        } else {
            0.0
        };
        MARGIN + self.chat.height().max(self.height + above) + MARGIN
    }
}

/// The width of a row of buttons `widths` wide; an empty dock keeps one
/// slot, where a button can be dropped.
fn row_width(widths: &[f32], button: f32) -> f32 {
    if widths.is_empty() {
        return PAD * 2.0 + button;
    }
    PAD * 2.0 + widths.iter().sum::<f32>() + GAP * (widths.len() - 1) as f32
}

/// A bar's row layout, enough to recompute the Window tray item's place from
/// its order instead of keeping a fixed screen rectangle.
#[derive(Clone, Copy)]
enum TrayRow {
    Horizontal { left: f32, top: f32, height: f32, gap: f32 },
    Vertical { left: f32, top: f32, width: f32, gap: f32 },
}

/// The Window tray placement item's bar and order in it, recorded each time
/// a bar lays out its buttons. The tray's place is recomputed from that
/// order: the bottom dock uses its own fresh layout, other bars use the row
/// layout recorded with the order.
#[derive(Clone)]
pub(crate) struct TrayAnchor {
    frame: u64,
    bar: crate::ui::toolbar::Bar,
    order: usize,
    sizes: Vec<f32>,
    row: TrayRow,
    side_slot: Option<Rect>,
    inline_slot: Option<(Rect, f32)>,
    /// The screen rect when recorded: a resize or a move to a display
    /// with another scaling changes it, and the recorded row layout is
    /// then stale (the next pass records it afresh).
    screen: Rect,
    /// The side bar holds nothing visible besides the tray item: its
    /// surface is not drawn, and the tray column takes its place flush
    /// to the screen edge instead of floating beside the empty bar.
    flush: bool,
}

impl TrayAnchor {
    pub(crate) fn bar(&self) -> crate::ui::toolbar::Bar {
        self.bar
    }

    pub(crate) fn flush(&self) -> bool {
        self.flush
    }

    pub(super) fn inline_surface(&self, screen: Rect) -> Option<TraySurface> {
        let (rect, button) = self.inline_slot?;
        screen.contains_rect(rect).then_some(TraySurface {
            rect,
            button,
            vertical: self.bar.vertical(),
            inline_gap: Some(GAP),
        })
    }

    /// The placement item's rect recomputed from its order in the bar.
    pub(crate) fn item_rect(&self) -> Rect {
        if let Some(slot) = self.side_slot {
            return slot;
        }
        let at = match self.row {
            TrayRow::Horizontal { left, gap, .. } => left + self.sizes.iter().take(self.order).sum::<f32>() + gap * self.order as f32,
            TrayRow::Vertical { top, gap, .. } => top + self.sizes.iter().take(self.order).sum::<f32>() + gap * self.order as f32,
        };
        let size = self.sizes.get(self.order).copied().unwrap_or(0.0);
        match self.row {
            TrayRow::Horizontal { top, height, .. } => Rect::from_min_size(Pos2::new(at, top), Vec2::new(size, height)),
            TrayRow::Vertical { left, width, .. } => Rect::from_min_size(Pos2::new(left, at), Vec2::new(width, size)),
        }
    }
}

pub(crate) fn record_tray_anchor(ctx: &egui::Context, bar: crate::ui::toolbar::Bar, order: usize, rects: &[Rect]) {
    let Some(first) = rects.first().copied() else {
        return;
    };
    let gap = rects.windows(2).next().map_or(0.0, |pair| {
        if bar.vertical() {
            pair[1].top() - pair[0].bottom()
        } else {
            pair[1].left() - pair[0].right()
        }
    });
    let (row, sizes) = if bar.vertical() {
        (
            TrayRow::Vertical {
                left: first.left(),
                top: first.top(),
                width: first.width(),
                gap,
            },
            rects.iter().map(|rect| rect.height()).collect(),
        )
    } else {
        (
            TrayRow::Horizontal {
                left: first.left(),
                top: first.top(),
                height: first.height(),
                gap,
            },
            rects.iter().map(|rect| rect.width()).collect(),
        )
    };
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    let screen = ctx.input(|i| i.raw.screen_rect).unwrap_or(Rect::NOTHING);
    ctx.data_mut(|d| {
        d.insert_temp(
            Id::unique("window_tray_anchor"),
            TrayAnchor {
                frame,
                bar,
                order,
                sizes,
                row,
                side_slot: None,
                inline_slot: rects
                    .get(order)
                    .copied()
                    .filter(|rect| bar == crate::ui::toolbar::Bar::Top && rect.width() >= super::islands::SLOT)
                    .map(|rect| (rect, super::islands::SLOT)),
                screen,
                flush: false,
            },
        );
    });
}

pub(crate) fn tray_anchor(ctx: &egui::Context) -> Option<TrayAnchor> {
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    let screen = ctx.input(|i| i.raw.screen_rect).unwrap_or(Rect::NOTHING);
    ctx.data(|d| d.get_temp::<TrayAnchor>(Id::unique("window_tray_anchor")))
        .filter(|anchor| anchor.frame + 2 >= frame && anchor.screen == screen)
}

/// A side bar supplies its surface separately from its item's vertical slot.
/// `flush`: the bar shows nothing else, so the tray takes the edge itself.
pub(super) fn record_side_tray_anchor(
    ctx: &egui::Context,
    bar: crate::ui::toolbar::Bar,
    order: usize,
    rects: &[Rect],
    surface: Rect,
    button: f32,
    flush: bool,
) {
    let Some(item) = rects.get(order) else { return };
    record_tray_anchor(ctx, bar, order, rects);
    ctx.data_mut(|d| {
        if let Some(mut anchor) = d.get_temp::<TrayAnchor>(Id::unique("window_tray_anchor")) {
            anchor.side_slot = Some(Rect::from_min_max(
                Pos2::new(surface.left(), item.top()),
                Pos2::new(surface.right(), item.bottom()),
            ));
            anchor.inline_slot = (item.height() >= button && item.width() > 0.0).then_some((*item, button));
            anchor.flush = flush;
            d.insert_temp(Id::unique("window_tray_anchor"), anchor);
        }
    });
}

/// A button's rect in a horizontal row from its order and the row's widths.
pub(super) fn row_order_rect(order: usize, widths: &[f32], left: f32, top: f32, height: f32, gap: f32, fallback: f32) -> Rect {
    let at = left + widths.iter().take(order).sum::<f32>() + gap * order as f32;
    Rect::from_min_size(
        Pos2::new(at, top),
        Vec2::new(widths.get(order).copied().unwrap_or(fallback), height),
    )
}

/// The tray next to the customize placement item, if it fits there; `None`
/// keeps the above-dock fallback.
pub(super) fn anchored_tray(
    bar: crate::ui::toolbar::Bar,
    anchor: Rect,
    count: usize,
    button: f32,
    height: f32,
    screen: Rect,
    occupied: &[Rect],
    flush: bool,
) -> Option<Rect> {
    use crate::ui::toolbar::Bar;
    if count == 0 || !screen.contains(anchor.center()) {
        return None;
    }
    let top = screen.top() + MARGIN;
    let left = screen.left() + MARGIN;
    let right = screen.right() - MARGIN;
    let bottom = screen.bottom() - MARGIN;
    let full = tray_width(count, button, right - left);
    let column = tray_width(count, button, bottom - top);
    let row_y = bottom - height;
    let free = |rect: Rect| screen.contains_rect(rect) && !occupied.iter().any(|blocked| blocked.intersects(rect));
    match bar {
        Bar::Bottom => {
            if full <= 0.0 {
                return None;
            }
            let after = tray_width(count, button, right - anchor.right() - TRAY_GAP);
            if after > 0.0 {
                let rect = Rect::from_min_size(Pos2::new(anchor.right() + TRAY_GAP, row_y), Vec2::new(after, height));
                if free(rect) {
                    return Some(rect);
                }
            }
            let before = tray_width(count, button, anchor.left() - TRAY_GAP - left);
            if before > 0.0 {
                let rect = Rect::from_min_size(Pos2::new(anchor.left() - TRAY_GAP - before, row_y), Vec2::new(before, height));
                if free(rect) {
                    return Some(rect);
                }
            }
            let x = (anchor.center().x - full / 2.0).clamp(left, (right - full).max(left));
            let y = anchor.top() - TRAY_GAP - height;
            (y >= screen.top()).then(|| Rect::from_min_size(Pos2::new(x, y), Vec2::new(full, height)))
        }
        Bar::Top => {
            if full <= 0.0 {
                return None;
            }
            let x = anchor.left().clamp(left, (right - full).max(left));
            let y = anchor.bottom() + TRAY_GAP;
            let rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(full, height));
            (y + height <= bottom && screen.contains_rect(rect)).then_some(rect)
        }
        // a vertical bar gets a column of chicklets beside it, its top at
        // the item's place (clamped on the screen), using the bar's surface
        // edge on the cross axis
        Bar::Left => {
            if column <= 0.0 {
                return None;
            }
            let width = PAD * 2.0 + button;
            // flush: the bar shows nothing else, the column takes the edge
            let x = if flush { left } else { anchor.right() + TRAY_GAP };
            let y = anchor.top().clamp(top, (bottom - column).max(top));
            let rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(width, column));
            (x + width <= right && free(rect)).then_some(rect)
        }
        Bar::Right => {
            if column <= 0.0 {
                return None;
            }
            let width = PAD * 2.0 + button;
            let x = if flush { right - width } else { anchor.left() - TRAY_GAP - width };
            let y = anchor.top().clamp(top, (bottom - column).max(top));
            let rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(width, column));
            (x >= left && free(rect)).then_some(rect)
        }
    }
}

/// The dock of `buttons` icons (Speak among them when `mic`), centred with
/// fixed buttons: the layout before PR 6, for the tests.
#[cfg(test)]
pub fn geometry(screen: Rect, chat_width: f32, buttons: usize, mic: bool) -> Geometry {
    geometry_styled(
        screen,
        chat_width,
        Style::default(),
        |square| (0..buttons).map(|i| if mic && i == 0 { DOCK_MIC_W } else { square }).collect(),
        |_, _, _| 0.0,
        |_, _, _| 0.0,
    )
}

/// The bottom islands' layout: the chat island on the left, `chat_width`
/// wide (its default when 0), the dock centred on the screen (or at the
/// start or end of the room after the chat island, by `style.align`) but at
/// least `AFTER_CHAT` after the chat island, its buttons as wide as
/// `natural` gives them for a button height and `style.sizing` lays them
/// out (`Fill`: the whole room). When they do not fit, they all take the
/// reduced size (`MIN_BUTTON`) and their labels are cut, and a chat island
/// that would still push the dock out shrinks. Both islands are as high as
/// the buttons and their margins. The conversations' thumbnails take
/// `thumbs(room, button, height)` after the chat island. A centred dock
/// keeps its place when `centred_gap` finds a strip with at least one face
/// in the gap (#3552); if not, the strip stays left of the dock (lone "+N"
/// kept in the bar). Blocks and stretch follow the dock's room after the strip.
#[cfg(test)]
pub fn geometry_styled(
    screen: Rect,
    chat_width: f32,
    style: Style,
    natural: impl Fn(f32) -> Vec<f32>,
    thumbs: impl Fn(f32, f32, f32) -> f32,
    // centred-gap probe only: 0 when a lone "+N" should shove instead
    centred_gap: impl Fn(f32, f32, f32) -> f32,
) -> Geometry {
    geometry_fixed(
        screen,
        chat_width,
        style,
        natural,
        |_, _| {},
        thumbs,
        centred_gap,
        &[],
        &[],
        false,
        &[],
        true,
        0,
    )
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn geometry_fixed(
    screen: Rect,
    chat_width: f32,
    style: Style,
    natural: impl Fn(f32) -> Vec<f32>,
    grow: impl Fn(&mut [f32], f32),
    thumbs: impl Fn(f32, f32, f32) -> f32,
    centred_gap: impl Fn(f32, f32, f32) -> f32,
    fixed: &[bool],
    stretch: &[bool],
    blocks: bool,
    scopes: &[sizing::BlockSizing],
    chat_space: bool,
    tray_count: usize,
) -> Geometry {
    geometry_fixed_at(
        screen,
        chat_width,
        style,
        natural,
        grow,
        thumbs,
        centred_gap,
        fixed,
        stretch,
        blocks,
        scopes,
        chat_space,
        tray_count,
        None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn geometry_fixed_at(
    screen: Rect,
    chat_width: f32,
    style: Style,
    natural: impl Fn(f32) -> Vec<f32>,
    grow: impl Fn(&mut [f32], f32),
    thumbs: impl Fn(f32, f32, f32) -> f32,
    centred_gap: impl Fn(f32, f32, f32) -> f32,
    fixed: &[bool],
    stretch: &[bool],
    blocks: bool,
    scopes: &[sizing::BlockSizing],
    chat_space: bool,
    tray_count: usize,
    tray_order: Option<usize>,
    tray_anchor: Option<TrayAnchor>,
) -> Geometry {
    let bottom = screen.bottom() - MARGIN;
    let left = screen.left() + MARGIN;
    let right = screen.right() - MARGIN;
    let labelled = if scopes.is_empty() {
        style.mode != ButtonMode::IconsOnly
    } else {
        scopes.iter().any(|scope| scope.labelled)
    };
    let least = natural(MIN_BUTTON);
    let least = if labelled {
        least
            .iter()
            .enumerate()
            .map(|(i, width)| {
                if fixed.get(i).copied().unwrap_or(false) {
                    *width
                } else {
                    MIN_BUTTON
                }
            })
            .collect()
    } else {
        least
    };
    let wanted = if chat_width > 0.0 { chat_width } else { default_chat_width(screen) };
    let max_chat = (right - left - AFTER_CHAT - row_width(&least, MIN_BUTTON)).max(MIN_CHAT);
    let chat_w = if chat_space { wanted.clamp(MIN_CHAT, max_chat) } else { 0.0 };
    let chat_right = left + chat_w;
    let start = chat_right + if chat_space { AFTER_CHAT } else { 0.0 };
    let room = right - start;
    let sizing = if style.sizing == crate::ui::toolbar::Sizing::Fill && stretch.iter().any(|flag| *flag) {
        crate::ui::toolbar::Sizing::Auto
    } else {
        style.sizing
    };
    let row = |button: f32| {
        let mut natural = natural(button);
        if tray_count > 0
            && let Some(index) = tray_order
        {
            reserve_inline_tray(&mut natural, index, tray_count, button, room - PAD * 2.0, GAP);
        }
        // (the navigation block grown before stretch spaces share the
        // rest: `sizing::grow_navigation`, #5338)
        grow(&mut natural, room - PAD * 2.0);
        if scopes.is_empty() {
            sizing::fit_fixed(&natural, fixed, sizing, labelled, room - PAD * 2.0, GAP, MIN_BUTTON)
        } else {
            sizing::fit_blocks(&natural, fixed, scopes, stretch, room - PAD * 2.0, GAP, MIN_BUTTON)
        }
    };
    let mut button = button_size(screen);
    let mut widths = row(button);
    if row_width(&widths, button) > room {
        button = MIN_BUTTON;
        widths = row(button);
    }
    let width = row_width(&widths, button);
    let height = button.max(if blocks { super::islands::HEIGHT } else { 0.0 }) + V_PAD * 2.0;
    // Screen-centred gap probe (#3552) only when the dock is really placed by
    // the centred branch: an aligned block or a stretch separator goes through
    // align_blocks / distribute instead, so capping the strip would only hide
    // faces without keeping the dock put.
    let screen_centred = style.align == Align::Center && !sizing::any_aligned(scopes) && !stretch.iter().any(|flag| *flag);
    let thumbs_w = if screen_centred {
        let centred = (left + ((right - left - width) / 2.0).round()).max(start);
        let gap = (centred - start - AFTER_CHAT).max(0.0);
        let gap_w = centred_gap(gap, button, height).max(0.0);
        if gap_w > 0.0 {
            gap_w
        } else {
            thumbs((right - start - width - AFTER_CHAT).max(0.0), button, height).max(0.0)
        }
    } else {
        thumbs((right - start - width - AFTER_CHAT).max(0.0), button, height).max(0.0)
    };
    let available = room - if thumbs_w > 0.0 { thumbs_w + AFTER_CHAT } else { 0.0 };
    crate::ui::toolbar::structure::distribute(&mut widths, stretch, available - PAD * 2.0, GAP);
    let aligned = sizing::align_blocks(&mut widths, scopes, available - PAD * 2.0, GAP, style.align);
    let width = row_width(&widths, button);
    let dock_start = if thumbs_w > 0.0 { start + thumbs_w + AFTER_CHAT } else { start };
    let x = aligned.map_or_else(
        || match style.align {
            // centred on the screen, as the mockup's dock
            Align::Center => (left + ((right - left - width) / 2.0).round()).max(dock_start),
            align => sizing::place(align, dock_start, right, width),
        },
        |lead| dock_start + lead,
    );
    let chat = Rect::from_min_max(Pos2::new(left, bottom - height), Pos2::new(chat_right, bottom));
    let dock = Rect::from_min_max(Pos2::new(x, bottom - height), Pos2::new(x + width, bottom));
    // A configured tray uses the row's own marker. The detached tray is
    // the fallback when the bar cannot reserve a reachable slot.
    let tray_after = tray_width(tray_count, button, right - dock.right() - TRAY_GAP);
    let tray_before = tray_width(tray_count, button, dock.left() - TRAY_GAP - dock_start);
    let tray_above = tray_width(tray_count, button, right - left);
    let thumbs = Rect::from_min_size(Pos2::new(start, bottom - height), Vec2::new(thumbs_w, height));
    let inline = tray_order.filter(|&index| tray_count > 0 && widths[index] > 0.0).map(|index| {
        row_order_rect(
            index,
            &widths,
            dock.left() + PAD,
            dock.top() + V_PAD,
            height - V_PAD * 2.0,
            GAP,
            button,
        )
    });
    let anchor = tray_anchor.filter(|anchor| anchor.bar() != crate::ui::toolbar::Bar::Bottom);
    let anchored = anchor.and_then(|anchor| {
        let bar = anchor.bar();
        if tray_count > 0
            && let Some(surface) = anchor.inline_surface(screen)
        {
            return Some((bar, surface.rect, Some(surface.button)));
        }
        let rect = anchored_tray(
            bar,
            anchor.item_rect(),
            tray_count,
            button,
            height,
            screen,
            &[dock, chat, thumbs],
            anchor.flush(),
        )?;
        Some((bar, rect, None))
    });
    let (tray, tray_bottom, tray_vertical, tray_cell) = if let Some(rect) = inline {
        (rect, true, false, Some(button))
    } else if let Some((bar, rect, cell)) = anchored {
        (rect, false, bar.vertical(), cell)
    } else if tray_above > 0.0 {
        let align = if style.sizing == crate::ui::toolbar::Sizing::Fill {
            Align::Center
        } else {
            style.align
        };
        let bounds = Rect::from_min_max(Pos2::new(left, screen.top()), Pos2::new(right, screen.bottom()));
        (self::tray_above(bounds, dock, button, height, tray_count, align), true, false, None)
    } else if tray_after > 0.0 {
        (
            Rect::from_min_size(Pos2::new(dock.right() + TRAY_GAP, bottom - height), Vec2::new(tray_after, height)),
            true,
            false,
            None,
        )
    } else if tray_before > 0.0 {
        (
            Rect::from_min_size(
                Pos2::new(dock.left() - TRAY_GAP - tray_before, bottom - height),
                Vec2::new(tray_before, height),
            ),
            true,
            false,
            None,
        )
    } else {
        (
            Rect::from_min_size(Pos2::new(dock.right() + TRAY_GAP, bottom - height), Vec2::new(0.0, height)),
            true,
            false,
            None,
        )
    };
    Geometry {
        chat,
        dock,
        thumbs,
        tray,
        button,
        height,
        widths,
        tray_bottom,
        tray_vertical,
        tray_cell,
    }
}

/// The ordered windows and their groups are computed once for both sizing
/// and input, so the drawn slots and drop targets use the same order.
pub(super) struct TrayWindows<'a> {
    entries: Vec<&'a TrayEntry>,
    groups: Vec<Vec<&'a TrayEntry>>,
    slot_budget: Option<usize>,
}

impl<'a> TrayWindows<'a> {
    #[cfg(test)]
    fn new(entries: Vec<&'a TrayEntry>) -> Self {
        Self::with_grouping(entries, true)
    }

    fn with_grouping(entries: Vec<&'a TrayEntry>, group: bool) -> Self {
        let groups = if group {
            tray::grouped(entries.clone())
        } else {
            entries.iter().map(|entry| vec![*entry]).collect()
        };
        Self {
            entries,
            groups,
            slot_budget: None,
        }
    }

    pub(super) fn from_snapshot(
        ctx: &egui::Context,
        snapshot: Option<&'a [TrayEntry]>,
        settings: &crate::ui::toolbar::ToolbarSettings,
        layout: &crate::ui::skin::Layout,
        agent: uuid::Uuid,
    ) -> Self {
        let entries = snapshot.map_or_else(Vec::new, |snapshot| {
            let claimed = tray::bar_commands(settings, layout);
            tray::ordered(ctx, tray::tray_candidates(ctx, snapshot, &claimed, agent))
        });
        let group = ctx.data(|d| d.get_temp::<bool>(Id::unique("group_tray_windows")).unwrap_or(true));
        let mut windows = Self::with_grouping(entries, group);
        windows.slot_budget = ctx.data(|d| d.get_temp::<usize>(Id::unique("demo_tray_slot_budget")));
        windows
    }

    pub(super) fn count(&self) -> usize {
        self.groups.len().min(self.slot_budget.unwrap_or(usize::MAX))
    }

    pub(super) fn show(&self, ui: &mut egui::Ui, p: &Palette, icons: &Icons, surface: TraySurface, editing: bool, previews: bool) -> bool {
        let painted = !editing && draw_tray(ui, p, icons, surface, self, previews);
        tray::publish_shown(ui.ctx(), &self.entries, painted, previews);
        painted
    }
}

/// The tray needs only its own bounds and button sizing from either bar.
#[derive(Clone, Copy)]
pub(super) struct TraySurface {
    pub rect: Rect,
    pub button: f32,
    pub vertical: bool,
    pub inline_gap: Option<f32>,
}

impl From<&Geometry> for TraySurface {
    fn from(geo: &Geometry) -> Self {
        Self {
            rect: geo.tray,
            button: geo.tray_cell.unwrap_or(geo.button),
            vertical: geo.tray_vertical,
            inline_gap: geo.tray_cell.map(|_| GAP),
        }
    }
}

struct TraySlots {
    inner: Rect,
    size: Vec2,
    start: f32,
    step: f32,
    vertical: bool,
    shown: usize,
    overflow: bool,
}

impl TraySlots {
    fn new(surface: TraySurface, groups: usize) -> Option<Self> {
        let inset = if surface.inline_gap.is_some() {
            Vec2::ZERO
        } else {
            Vec2::new(PAD, V_PAD)
        };
        let inner = surface.rect.shrink2(inset);
        let size = if surface.vertical {
            Vec2::new(
                inner.width(),
                if surface.inline_gap.is_some() {
                    surface.button
                } else {
                    inner.width()
                },
            )
        } else {
            Vec2::new(surface.button, inner.height())
        };
        let gap = surface.inline_gap.unwrap_or(GAP);
        let (start, extent, cell) = if surface.vertical {
            (inner.top(), inner.height(), size.y)
        } else {
            (inner.left(), inner.width(), size.x)
        };
        if groups == 0 || !inner.is_positive() || cell <= 0.0 {
            return None;
        }
        let step = cell + gap;
        let fits = slot_capacity(extent, cell, gap);
        if fits == 0 {
            return None;
        }
        let overflow = groups > fits;
        let shown = if overflow { fits - 1 } else { groups };
        Some(Self {
            inner,
            size,
            start,
            step,
            vertical: surface.vertical,
            shown,
            overflow,
        })
    }

    fn rect(&self, index: usize) -> Rect {
        let at = self.start + index as f32 * self.step;
        let pos = if self.vertical {
            Pos2::new(self.inner.left(), at)
        } else {
            Pos2::new(at, self.inner.top())
        };
        Rect::from_min_size(pos, self.size)
    }

    fn index_at(&self, point: Pos2) -> usize {
        let along = if self.vertical { point.y } else { point.x };
        let last = self.shown + usize::from(self.overflow) - 1;
        ((along - self.start) / self.step).floor().clamp(0.0, last as f32) as usize
    }
}

fn slot_capacity(extent: f32, button: f32, gap: f32) -> usize {
    ((extent + gap) / (button + gap)).floor().max(0.0) as usize
}

pub(super) fn inline_tray_extent(count: usize, button: f32, room: f32, gap: f32) -> f32 {
    let slots = slot_capacity(room, button, gap).min(count);
    slots as f32 * button + slots.saturating_sub(1) as f32 * gap
}

/// Reserve the marker before Fill or a stretch separator claims the free space.
pub(super) fn reserve_inline_tray(sizes: &mut [f32], index: usize, count: usize, button: f32, room: f32, gap: f32) {
    let occupied = sizes.iter().sum::<f32>() - sizes[index] + gap * sizes.len().saturating_sub(1) as f32;
    sizes[index] = inline_tray_extent(count, button, room - occupied, gap);
}

pub(super) fn tray_above(screen: Rect, dock: Rect, button: f32, height: f32, count: usize, align: Align) -> Rect {
    let width = tray_width(count, button, screen.width());
    let x = match align {
        Align::End => dock.right() - width,
        Align::Start => dock.left(),
        Align::Center => screen.center().x - width / 2.0,
    }
    .clamp(screen.left(), (screen.right() - width).max(screen.left()));
    Rect::from_min_size(Pos2::new(x, dock.top() - TRAY_GAP - height), Vec2::new(width, height))
}

/// A detached tray has the same outer margins as the action bar islands.
pub(super) fn tray_width(count: usize, button: f32, avail: f32) -> f32 {
    let content = inline_tray_extent(count, button, avail - PAD * 2.0, GAP);
    if content > 0.0 { content + PAD * 2.0 } else { 0.0 }
}

/// The bottom islands. Returns what the chat field sent, the dock's
/// action, the top of what the islands keep (`Geometry::reserved` above the screen's
/// bottom: the windows' work area and the chat lines stop there) and
/// whether the chat island's width was set (to save).
#[allow(clippy::too_many_arguments)]
pub fn bottom(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    layout: &crate::ui::skin::Layout,
    toolbar: &mut crate::ui::toolbar::ToolbarUi,
    toolbar_settings: &crate::ui::toolbar::ToolbarSettings,
    panels: &mut Panels,
    chat: &mut crate::ui::chat::ChatUi,
    gestures: &crate::gestures::Manager,
    emoji: Option<&mut crate::ui::emoji::Emoji>,
    row: &Row,
    chat_width: &mut f32,
    mic: &mut MicButton,
    window_tray: bool,
    window_previews: bool,
    agent: uuid::Uuid,
) -> (Option<crate::ui::chat::OutgoingChat>, BarAction, f32, bool) {
    let ctx = ui.ctx().clone();
    let screen = ui.max_rect();
    let display = crate::ui::toolbar::structure::Display::for_bar(&ctx, row.bar, toolbar_settings.buttons(layout), row.editing);
    let buttons = display.buttons();
    let tray_order = buttons
        .iter()
        .position(|button| crate::ui::toolbar::structure::is_tray(&button.command));
    let legacy_chat = !toolbar_settings.chat_composed;
    let chat_space = legacy_chat;
    let style = row.style;
    // the conversations' thumbnails as high as the chat island's button
    let thumb = |button: f32| button - 4.0;
    let fixed: Vec<_> = buttons
        .iter()
        .map(|button| crate::ui::toolbar::structure::fixed_width(&button.command))
        .collect();
    let blocks = buttons
        .iter()
        .any(|button| crate::ui::toolbar::structure::is_block(&button.command));
    // the window tray (`tray`): the open windows no bar's button toggles,
    // borrowed from the registry's last completed frame. Published after
    // the geometry, and only when a chicklet (or the overflow slot that
    // lists the rest) fits this frame: a window with no reachable
    // chicklet keeps its floating title bar (none while the toolbars are
    // edited, so their bars show then, and none with the setting off).
    let tray_snapshot = window_tray.then(|| tray::entries(&ctx));
    let windows = TrayWindows::from_snapshot(&ctx, tray_snapshot.as_deref().map(Vec::as_slice), toolbar_settings, layout, agent);
    let tray_count = if row.editing { 0 } else { windows.count() };
    // the demo's forced preview (`traypreview`) stands in for a hovered
    // chicklet in captures, so it turns the previews on as the setting would
    let previews = window_previews || super::demo::get().tray_preview;
    let mut geo = geometry_fixed_at(
        screen,
        *chat_width,
        style,
        |square| {
            buttons
                .iter()
                .map(|b| natural_width(&ctx, b, style.mode, square, BUTTON_ICON.min(square - 6.0), DOCK_MIC_W))
                .collect()
        },
        |natural, room| sizing::grow_navigation(&ctx, buttons, natural, room, GAP),
        |room, button, height| chat.thumbnails.bar_width(thumb(button), (height - thumb(button)) / 2.0, room),
        |room, button, height| chat.thumbnails.dock_gap_width(thumb(button), (height - thumb(button)) / 2.0, room),
        &fixed,
        &crate::ui::toolbar::structure::stretch(&ctx, buttons),
        blocks,
        &sizing::block_styles(&ctx, buttons, style.sizing, style.mode != ButtonMode::IconsOnly),
        chat_space,
        tray_count,
        tray_order,
        tray_anchor(&ctx).filter(|anchor| toolbar_settings.location("window_tray", layout) == Some(anchor.bar())),
    );
    let mut action = BarAction::None;
    let split = buttons
        .iter()
        .any(|button| crate::ui::toolbar::structure::is_separator(&button.command))
        || sizing::has_alignment(&ctx, buttons);
    if buttons.iter().any(|button| button.command == "bar_chat") {
        // The chat block's island alone rises for the recent emojis' row
        // and for a paragraph, as the chat island did before the field
        // became a block: the dock's other islands keep their height. A
        // dock in one piece has no island of the chat's to raise, and is
        // as high as its chat block.
        let lift = if toolbar.islands && split && !row.editing && !row.floating {
            super::chrome::lift_chat(&ctx)
        } else {
            0.0
        };
        let height = super::chrome::height(&ctx, "bar_chat") + V_PAD * 2.0;
        geo.height = geo.height.max(height);
        // a tray above the dock stays above the (taller) dock, one beside
        // it keeps its bottom edge; top and side anchors stay where they are
        let tray_above = geo.tray_bottom && geo.tray.width() > 0.0 && geo.tray.bottom() <= geo.dock.top() + 0.5;
        geo.dock.min.y = geo.dock.bottom() - geo.height;
        if geo.tray_bottom {
            if tray_above {
                // both edges move: the tray keeps the dock's height above it
                geo.tray.max.y = geo.dock.top() - TRAY_GAP;
                geo.tray.min.y = geo.tray.max.y - geo.height;
            } else if geo.tray_cell.is_some() {
                geo.tray.min.y = geo.dock.top() + V_PAD;
            } else {
                geo.tray.min.y = geo.tray.bottom() - geo.height;
            }
        }
        // (what the islands keep of the screen: `Geometry::reserved`)
        geo.chat.min.y = geo.chat.bottom() - geo.height - lift;
    }
    let mut committed = false;

    // the conversations' thumbnails between the chat island and the dock
    // (#1134), drawn after the bars (none here: at the top right)
    chat.thumbnails.reserve(geo.thumbs, thumb(geo.button), true, None);

    // Autohidden (#1009), the island shows while the chat is used, without
    // its button when any toolbar holds Conversations (#2993); out of use it
    // goes away, or keeps its button alone when none does (a saved dock
    // without Conversations keeps a way to the conversations). The geometry
    // stays: nothing moves when the field comes and goes. With the bar always
    // shown, the same rule hides the island's button so a side toolbar cannot
    // resurrect the "Nearby chat and Conversations" control.
    let shown = chat.bar_shown();
    if shown && chat_space {
        let slot = geo.button - 4.0;
        let editor = crate::ui::chat::input::height(&ctx, crate::ui::chat::bar_input_id(), slot);
        geo.chat.min.y -= editor - slot;
        if emoji.is_some() {
            geo.chat.min.y -= chat.recent_emojis.height();
        }
        // the island of its own stands over the dock's row: the side bars
        // keep their place beside it (`chrome::side_room`)
        super::chrome::raise_chat(&ctx, geo.chat.x_range(), geo.chat.height() - geo.height);
    }
    chat.bar_hovered = false;
    let docked = toolbar_settings.location("conversations", layout).is_some();
    let out = if legacy_chat && shown {
        area(&ctx, p, "chat", geo.chat, |ui| {
            let out = chat_island(
                ui,
                p,
                icons,
                panels,
                chat,
                gestures,
                emoji,
                row,
                geo.clone(),
                !docked,
                chat_width,
                &mut committed,
            );
            chat.bar_hovered = ui.rect_contains_pointer(geo.chat);
            out
        })
    } else {
        if !shown && chat_space && !docked {
            let alone = Rect::from_min_size(geo.chat.min, Vec2::new(PAD * 2.0 + geo.button - 4.0, geo.height));
            area(&ctx, p, "chat_button", alone, |ui| {
                let slot = geo.button - 4.0;
                let button = Rect::from_center_size(alone.center(), Vec2::splat(slot));
                conversations_button(ui, p, icons, panels, chat, row, button);
            });
        }
        None
    };

    // Empty toolbars only expose their drop zone during a toolbar drag
    // (LLToolBarView::draw), just like the side islands.
    if buttons.is_empty() && !crate::ui::toolbar::ToolbarUi::editing(&ctx) && (!crate::ui::toolbar::ToolbarUi::dragging(&ctx) || row.locked)
    {
        windows.show(ui, p, icons, (&geo).into(), row.editing, window_tray && previews);
        return (out, action, screen.bottom() - geo.reserved(), committed);
    }
    let contents = geo.dock;
    if crate::ui::toolbar::ToolbarUi::editing(&ctx) {
        geo.dock.min.x = if chat_space {
            geo.chat.right() + AFTER_CHAT
        } else {
            screen.left() + MARGIN
        };
        geo.dock.max.x = screen.right() - MARGIN;
    }
    let mut inline_marker = None;
    super::islands::area_surface(&ctx, p, "dock", geo.dock, !split && !row.editing, |ui| {
        crate::ui::toolbar::edit_mode::region(ui, p, row.bar, geo.dock, buttons.is_empty());
        // the dock's background: its right-click menu and the drop target
        let target = ui.interact(geo.dock, Id::unique("toolbar_background"), Sense::click());
        toolbar.context(&target, p, row.bar, style, None, row.locked);
        let inner = contents.shrink2(Vec2::new(PAD, V_PAD));
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        child.spacing_mut().item_spacing.x = GAP;
        // Speak keeps its width for its arrow, within the common height
        let look = |b: &crate::ui::skin::ToolButton| {
            let at = buttons.iter().position(|x| x.command == b.command).unwrap_or(0);
            ButtonLook {
                size: Vec2::new(geo.widths.get(at).copied().unwrap_or(geo.button), geo.height - V_PAD * 2.0),
                icon: BUTTON_ICON.min(geo.button - 6.0),
                dock: true,
                mode: style.mode,
                left: false,
                opens: egui::RectAlign::TOP,
                editing: row.editing,
            }
        };
        let rects = toolbar_row(&mut child, p, icons, buttons, look, toolbar, panels, mic, row, &mut action);
        if geo.tray_bottom
            && geo.tray_cell.is_some()
            && let Some(index) = tray_order
        {
            inline_marker = rects.get(index).copied();
        }
        if cfg!(test)
            && let Some(speak) = buttons.iter().position(|b| b.command == "speak").and_then(|i| rects.get(i))
        {
            ctx.data_mut(|d| d.insert_temp(Id::unique("dock_speak_rect"), *speak));
        }
        // a button dropped a little past either end still lands in the dock;
        // the marker spans the buttons' row less 2 px at each end, the
        // mockup's 28 px `.dropguide`
        let mut drop_rect = inner.expand2(Vec2::new(geo.button + PAD, 0.0));
        if row.editing {
            drop_rect = geo.dock;
        }
        // A wider toolbar must not cover the chat's resize handle with a
        // hover-only drop target on the dock's higher layer.
        if legacy_chat {
            drop_rect.min.x = drop_rect.min.x.max(geo.chat.right() + AFTER_CHAT);
        }
        // nor the conversations' thumbnails
        if geo.thumbs.width() > 0.0 {
            drop_rect.min.x = drop_rect.min.x.max(geo.thumbs.right());
        }
        let drop = ui.interact(drop_rect, Id::unique("dock_drop"), Sense::hover());
        let full = display.full_rects(&rects);
        toolbar.drop_bar(&drop, row.bar, display.original(), &full, row.locked);
    });
    if let Some(rect) = inline_marker {
        geo.tray = rect;
    }
    windows.show(ui, p, icons, (&geo).into(), row.editing, window_tray && previews);
    (out, action, screen.bottom() - geo.reserved(), committed)
}

const TRAY_ISLAND: &str = "window_tray";
const TRAY_ORDER: egui::Order = egui::Order::Foreground;

/// The tray outranks ordinary windows for input, but cannot own their focus.
pub(crate) fn tray_layer() -> egui::LayerId {
    super::islands::island_layer(TRAY_ISLAND, TRAY_ORDER)
}

/// The tray's island: one chicklet per orphan window (`tray`), the front
/// one's face lit, a minimized one's icon dimmed, and a dot for the
/// windows with something waiting. When the chicklets do not fit, the
/// last slot is an overflow button listing the rest.
fn draw_tray(ui: &mut egui::Ui, p: &Palette, icons: &Icons, surface: TraySurface, windows: &TrayWindows<'_>, previews: bool) -> bool {
    let Some(slots) = TraySlots::new(surface, windows.groups.len()) else {
        return false;
    };
    let entries = windows.entries.as_slice();
    let groups = windows.groups.as_slice();
    let ctx = ui.ctx().clone();
    // the frontmost floater, by the visible floater layers alone: the one
    // determination the highlight and the click share
    let front = crate::ui::widgets::tray::front_floater(&ctx);
    // the chicklet under the pointer, and the first one's rect (the demo's
    // forced preview hangs on it: no hand hovers in a capture)
    let mut hovered: Option<(String, Rect)> = None;
    let mut hovered_popup: Option<Id> = None;
    let mut first_rect: Option<Rect> = None;
    // the slots in order and which of them holds keyboard focus, for the
    // arrow keys below (focus itself is egui's, by the slots' ids)
    let mut slot_ids: Vec<Id> = Vec::new();
    let mut focused_slot: Option<usize> = None;
    // the demo's forced focus also paints its ring on the first slot: the
    // frame's other focus requests (an editor's text) would win over the
    // one below, and a capture has no hand at the keyboard either way
    let demo_first_ring = super::demo::get().tray_focus;
    // where each shown chicklet stands (the preview hold finds its anchor)
    let mut slot_rects: Vec<(String, Rect)> = Vec::new();
    // the chicklet being dragged with the pointer, and a drop to apply
    let mut dragging: Option<String> = None;
    let mut drag_done: Option<(String, Pos2)> = None;
    // whether a chicklet or the overflow slot actually painted: the dock
    // publishes suppression only on this, so a clipped tray that painted
    // nothing reachable leaves the floating title bars standing
    let mut painted = false;
    // the popups open on the side of the tray with more room: above it
    // (the familiar dock) or below a tray anchored to the top bar
    let popup_place = {
        let screen = crate::ui::bar_scale::screen(&ctx);
        if surface.vertical {
            // a column on a side bar opens towards the middle of the screen
            let align = if surface.rect.center().x > screen.center().x {
                egui::RectAlign::LEFT
            } else {
                egui::RectAlign::RIGHT
            };
            (align, 10.0)
        } else {
            let above = surface.rect.top() - screen.top() >= screen.bottom() - surface.rect.bottom();
            (
                if above {
                    egui::RectAlign::TOP
                } else {
                    egui::RectAlign::BOTTOM_START
                },
                10.0,
            )
        }
    };
    // The tray is a restore handle even when an ordinary window covers
    // its position, such as an editor over the classic tray above the bar.
    area_surface_in_order(&ctx, p, TRAY_ISLAND, surface.rect, surface.inline_gap.is_none(), TRAY_ORDER, |ui| {
        // The first sizing pass is invisible. Do not replace title bars
        // until the area can show a control for every window.
        if !ui.is_visible() || !ui.clip_rect().contains_rect(slots.inner) {
            return;
        }
        painted = true;
        let mut more_rect: Option<Rect> = None;
        // the chicklet of one window or one group of the same kind: its icon,
        // its state, its click
        let mut chicklet = |ui: &mut egui::Ui, group: &[&crate::ui::widgets::tray::Entry], rect: Rect| {
            let entry = group[0];
            let grouped = group.len() > 1;
            let sense = if grouped { Sense::click() } else { Sense::click_and_drag() };
            let resp = ui.interact(rect, Id::unique(("window_tray", &entry.id)), sense);
            slot_rects.push((entry.id.clone(), rect));
            if !grouped {
                if resp.dragged() {
                    dragging = Some(entry.id.clone());
                }
                if resp.drag_stopped() {
                    let at = resp.interact_pointer_pos().or(resp.hover_pos()).unwrap_or(rect.center());
                    drag_done = Some((entry.id.clone(), at));
                }
            }
            let first_slot = slot_ids.is_empty();
            slot_ids.push(resp.id);
            if resp.has_focus() {
                focused_slot = Some(slot_ids.len() - 1);
            }
            if first_rect.is_none() {
                first_rect = Some(rect);
            }
            if resp.hovered() {
                hovered = Some((entry.id.clone(), rect));
                hovered_popup = Some(egui::Popup::default_response_id(&resp));
            }
            let open_menu = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
            let is_front = group.iter().any(|member| front.as_deref() == Some(member.id.as_str()));
            let minimized = group.iter().all(|member| member.minimized);
            let badge = group.iter().any(|member| member.badge);
            let attention = group.iter().any(|member| member.attention);
            let hot = resp.hovered() || resp.has_focus() || open_menu;
            // filled like a dock button whose window is shown: every open
            // window, not only the frontmost, so several can stand filled
            // at once; the frontmost adds its bright glyph and accent below.
            // A minimized one rests on a faint white-grey ground instead:
            // the selection wash at a lower opacity, apart from both the
            // open windows' violet and the empty slots.
            let open = !minimized;
            if minimized {
                let ground = p.ink.gamma_multiply(if hot { 0.20 } else { 0.11 });
                ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, ground);
            } else {
                slot_face(ui, p, rect, hot, open);
            }
            let tint = if is_front {
                p.on_accent
            } else if minimized {
                if hot { p.ink } else { p.muted }
            } else {
                slot_ink(p, hot || open, true)
            };
            paint_icon(ui, icons, entry.icon(), rect, BUTTON_ICON.min(surface.button - 6.0), tint);
            if is_front {
                // the short accent along the chicklet's bottom
                let half = surface.button * 0.25;
                ui.painter().hline(
                    rect.center().x - half..=rect.center().x + half,
                    rect.bottom() - 5.0,
                    egui::Stroke::new(2.0, p.violet_light),
                );
            }
            // a group carries the count of its windows in the corner
            if grouped {
                let galley = ui
                    .painter()
                    .layout_no_wrap((group.len()).to_string(), egui::FontId::proportional(10.0), tint);
                let at = Pos2::new(rect.right() - 4.0 - galley.size().x, rect.top() + 2.0);
                ui.painter().galley(at, galley, tint);
            }
            // two different waits, two different marks: an unsaved script
            // editor's dirty badge in amber, something new arrived in violet
            if badge {
                let x = if grouped { rect.left() + 5.0 } else { rect.right() - 5.0 };
                ui.painter().circle_filled(Pos2::new(x, rect.top() + 5.0), 3.0, p.amber);
            }
            if attention {
                let x = if grouped {
                    rect.left() + if badge { 13.0 } else { 5.0 }
                } else if badge {
                    rect.right() - 13.0
                } else {
                    rect.right() - 5.0
                };
                ui.painter().circle_filled(Pos2::new(x, rect.top() + 5.0), 3.0, p.violet_light);
            }
            // the keyboard focus ring, in the palette like every face here
            if resp.has_focus() || (demo_first_ring && first_slot) {
                ui.painter().rect_stroke(
                    rect.expand(1.5),
                    ui.visuals().window_corner_radius,
                    egui::Stroke::new(1.5, p.violet_light),
                    egui::StrokeKind::Inside,
                );
            }
            let state = if minimized {
                aurora_i18n::tr!("window-tray-minimized")
            } else if is_front {
                aurora_i18n::tr!("window-tray-active")
            } else {
                aurora_i18n::tr!("window-tray-open")
            };
            let tip = if grouped {
                format!("{} — {}", aurora_i18n::tr!("window-tray-group", count = group.len() as i64), state)
            } else {
                format!("{} — {}", entry.title, state)
            };
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip.clone()));
            if resp.has_focus() {
                let tip = tip.clone();
                egui::Tooltip::for_widget(&resp).show(|ui| {
                    ui.label(tip);
                });
            }
            let resp = resp.on_hover_text(tip);
            if grouped {
                crate::ui::menu::dropdown_placed(&resp, p, egui::PopupCloseBehavior::CloseOnClickOutside, Some(popup_place), |ui| {
                    let room = crate::ui::menu::list_room(ui);
                    crate::ui::scroll_area::ScrollArea::vertical()
                        .id_salt(("window_tray_group", &entry.id))
                        .max_height(room)
                        .show(ui, |ui| {
                            for member in group {
                                tray_window_row(ui, &ctx, p, member, front.as_deref());
                            }
                        });
                });
                crate::ui::menu::context_menu_of_button(&resp, p, |ui| {
                    tray_global_menu(&ctx, ui, p, entries);
                });
            } else {
                if resp.clicked() {
                    crate::ui::widgets::tray::click(&ctx, &entry.id, entry.instance);
                }
                crate::ui::menu::context_menu(&resp, p, |ui| {
                    tray_entry_menu(&ctx, ui, p, entry, entries, front.as_deref());
                });
            }
            // middle click closes the window, as the menu's Close and the
            // preview card's cross do, with the window's own close cross;
            // a group chicklet keeps its windows: closing every editor of
            // a kind by accident is not a gesture, its list's rows close
            // one by one
            if resp.middle_clicked() && group.len() == 1 {
                for member in group {
                    if member.closable {
                        crate::ui::widgets::close_floater_of(&ctx, &member.id, member.instance);
                    }
                }
            }
        };
        for (i, group) in groups[..slots.shown].iter().enumerate() {
            chicklet(ui, group, slots.rect(i));
        }
        if slots.overflow {
            let hidden_entries: Vec<&TrayEntry> = groups[slots.shown..].iter().flatten().copied().collect();
            let hidden = hidden_entries.len();
            let rect = slots.rect(slots.shown);
            let resp = ui.interact(rect, Id::unique("window_tray_more"), Sense::click());
            more_rect = Some(rect);
            slot_ids.push(resp.id);
            if resp.has_focus() {
                focused_slot = Some(slot_ids.len() - 1);
            }
            let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
            slot_face(ui, p, rect, resp.hovered() || open, false);
            if resp.has_focus() {
                ui.painter().rect_stroke(
                    rect.expand(1.5),
                    ui.visuals().window_corner_radius,
                    egui::Stroke::new(1.5, p.violet_light),
                    egui::StrokeKind::Inside,
                );
            }
            let ink = slot_ink(p, resp.hovered() || open, true);
            let label = aurora_i18n::tr!("window-tray-more", n = hidden as i64).to_string();
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label.clone()));
            let galley = ui.painter().layout_no_wrap(label, egui::FontId::proportional(12.0), ink);
            ui.painter().galley(
                crate::ui::widgets::row_text_origin(ui.painter(), &galley, rect.center().x - galley.size().x / 2.0, rect.center().y),
                galley,
                ink,
            );
            // the overflow slot carries the waits of every window it hides
            if let Some(mark) = crate::ui::widgets::tray::overflow_mark(&hidden_entries) {
                let color = match mark {
                    crate::ui::widgets::tray::Mark::Dirty => p.amber,
                    crate::ui::widgets::tray::Mark::Attention => p.violet_light,
                };
                ui.painter()
                    .circle_filled(Pos2::new(rect.right() - 5.0, rect.top() + 5.0), 3.0, color);
            }
            crate::ui::menu::context_menu_of_button(&resp, p, |ui| {
                tray_global_menu(&ctx, ui, p, entries);
            });
            crate::ui::menu::dropdown_placed(&resp, p, egui::PopupCloseBehavior::CloseOnClickOutside, Some(popup_place), |ui| {
                // the tray's own actions at the top of the overflow list
                tray_global_menu(&ctx, ui, p, entries);
                crate::ui::menu::separator(ui, p);
                // more windows than fit: the rows scroll in the room
                // above the tray, so none is cut off while its title
                // bar is suppressed
                let room = crate::ui::menu::list_room(ui);
                crate::ui::scroll_area::ScrollArea::vertical()
                    .id_salt("window_tray_overflow")
                    .max_height(room)
                    .show(ui, |ui| {
                        for member in &hidden_entries {
                            tray_window_row(ui, &ctx, p, member, front.as_deref());
                        }
                    });
            });
        }
        // the tray's own menu on its free face: right click anywhere on
        // the island that is not a chicklet or the overflow slot
        if let Some(pos) = crate::ui::bar_scale::pointer(&ctx)
            && surface.rect.contains(pos)
            && !slot_rects.iter().any(|(_, rect)| rect.contains(pos))
            && more_rect.is_none_or(|rect| !rect.contains(pos))
            && ctx.input(|i| i.pointer.secondary_clicked())
        {
            ctx.data_mut(|d| {
                d.insert_temp(Id::unique("window_tray_menu"), TrayMenu { pos, open: true });
            });
        }
        // while a chicklet is dragged, the slot it would land in is lit
        if let Some(_id) = &dragging
            && let Some(pos) = ui
                .ctx()
                .input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()))
                .map(|pos| crate::ui::bar_scale::local_pos(ui.ctx(), pos))
        {
            let at = slots.rect(slots.index_at(pos));
            ui.painter().rect_stroke(
                at.expand(1.5),
                ui.visuals().window_corner_radius,
                egui::Stroke::new(1.5, p.violet_light),
                egui::StrokeKind::Inside,
            );
        }
    });
    // the tray's own right-click menu, at the pointer on its free face
    let tray_menu_id = Id::unique("window_tray_menu");
    let mut tray_menu = ctx.data(|d| d.get_temp::<TrayMenu>(tray_menu_id)).unwrap_or_default();
    if tray_menu.open {
        crate::ui::menu::popup_at(
            &ctx,
            Id::unique("window_tray_menu_popup"),
            tray_menu.pos,
            &mut tray_menu.open,
            p,
            |ui| {
                tray_global_menu(&ctx, ui, p, entries);
            },
        );
    }
    if tray_menu.open {
        ctx.data_mut(|d| d.insert_temp(tray_menu_id, tray_menu));
    } else {
        ctx.data_mut(|d| d.remove_temp::<TrayMenu>(tray_menu_id));
    }
    // the overflow rows' right-click menu, at the pointer: the list closed
    // itself on the row's right click, since egui keeps one popup open at a
    // time. The row's window instance is checked, so a replacement window
    // never receives the old one's menu.
    let row_menu_id = Id::unique("window_tray_row_menu");
    let mut row_menu = ctx.data(|d| d.get_temp::<RowMenu>(row_menu_id)).unwrap_or_default();
    if row_menu.open {
        let entry = entries
            .iter()
            .copied()
            .find(|entry| entry.id == row_menu.id && entry.instance == row_menu.instance);
        if let Some(entry) = entry {
            crate::ui::menu::popup_at(
                &ctx,
                Id::unique("window_tray_row_menu_popup"),
                row_menu.pos,
                &mut row_menu.open,
                p,
                |ui| {
                    tray_entry_menu(&ctx, ui, p, entry, entries, front.as_deref());
                },
            );
        } else {
            row_menu.open = false;
        }
    }
    if row_menu.open {
        ctx.data_mut(|d| d.insert_temp(row_menu_id, row_menu));
    } else {
        ctx.data_mut(|d| d.remove_temp::<RowMenu>(row_menu_id));
    }
    // a dropped chicklet takes the slot under the pointer, remembered with
    // the layout; open-time order stays the default for windows not placed
    if let Some((id, at)) = drag_done {
        let to = tray_order_slot(entries, groups, slots.index_at(at));
        crate::ui::widgets::tray::reorder(&ctx, entries, &id, to);
    }
    // the arrow keys while focus is in the tray: along the row or the
    // column between the slots (Enter and Space are the click, as egui
    // gives it to a focused slot)
    if let Some(i) = focused_slot
        && !slot_ids.is_empty()
    {
        let (back, forward) = if surface.vertical {
            ctx.input(|input| (input.key_pressed(egui::Key::ArrowUp), input.key_pressed(egui::Key::ArrowDown)))
        } else {
            ctx.input(|input| (input.key_pressed(egui::Key::ArrowLeft), input.key_pressed(egui::Key::ArrowRight)))
        };
        if back || forward {
            let j = if back {
                i.saturating_sub(1)
            } else {
                (i + 1).min(slot_ids.len() - 1)
            };
            if j != i {
                ctx.memory_mut(|memory| memory.request_focus(slot_ids[j]));
            }
        }
    }
    // the demo's forced focus (its captures have no hand at the keyboard)
    if super::demo::get().tray_focus
        && let Some(id) = slot_ids.first()
    {
        let id = *id;
        ctx.memory_mut(|memory| memory.request_focus(id));
    }
    // the hover preview, after its rest: the window's last visible frame
    // reduced, or nothing (the chicklet's tooltip stands in). Never over
    // the chicklet's own menu. The card stays while the pointer rests on
    // it, so its close cross and its click can be reached.
    if previews {
        let now = ctx.input(|i| i.time);
        let pointer = ctx.pointer_hover_pos().map(|pos| crate::ui::bar_scale::local_pos(&ctx, pos));
        let hold_id = Id::unique("window_tray_preview_hold");
        let hold = ctx.data(|d| d.get_temp::<PreviewHold>(hold_id));
        let hovered_id = hovered.as_ref().map(|(id, _)| Id::unique(("window_tray", id.as_str())));
        let hovered_aged = crate::ui::widgets::tray::hover_aged(&ctx, hovered_id);
        let on_card = hold.as_ref().zip(pointer).is_some_and(|(hold, pos)| hold.card.contains(pos));
        // moving from the chicklet onto the card crosses a small gap: keep
        // the card for a short grace while the pointer crosses it
        let keep = if hovered.is_none() && !super::demo::get().tray_preview {
            hold.as_ref().and_then(|hold| {
                let since = hold.left.unwrap_or(now);
                (on_card || now - since <= 0.25).then(|| {
                    slot_rects
                        .iter()
                        .find(|(id, _)| *id == hold.id)
                        .map(|(id, rect)| (id.clone(), *rect))
                        .unwrap_or((hold.id.clone(), hold.anchor))
                })
            })
        } else {
            None
        };
        let shown = if super::demo::get().tray_preview {
            first_rect.map(|rect| (entries[0].id.clone(), rect))
        } else if hovered_aged {
            hovered.clone()
        } else if let Some((id, rect)) = hovered.clone() {
            // back on the same chicklet from its card: no flicker
            hold.as_ref().filter(|hold| hold.id == id).map(|_| (id, rect))
        } else {
            keep
        };
        let mut shown_card = None;
        if let Some((id, anchor)) = shown.clone()
            && hovered_popup.is_none_or(|popup| !egui::Popup::is_id_open(&ctx, popup))
        {
            // a combined chicklet shows every member's preview, not one
            let members: Vec<(&crate::ui::widgets::tray::Entry, std::sync::Arc<crate::ui::widgets::tray::Cached>)> = groups
                .iter()
                .find(|group| group.iter().any(|entry| entry.id == id))
                .map_or_else(Vec::new, |group| {
                    group
                        .iter()
                        .filter_map(|entry| tray::preview(&ctx, &entry.id, entry.instance).map(|cached| (*entry, cached)))
                        .collect()
                });
            let side = preview_side(surface.vertical, anchor, crate::ui::bar_scale::screen(&ctx));
            let card = if members.len() > 1 {
                let refs: Vec<_> = members.iter().map(|(entry, cached)| (*entry, &**cached)).collect();
                tray_previews_card(ui, p, icons, &refs, anchor, side, Id::unique("window_tray_preview"))
            } else if let Some((entry, cached)) = members.first() {
                tray_preview_card(ui, p, icons, entry, anchor, cached, side, Id::unique("window_tray_preview"))
            } else {
                Rect::NOTHING
            };
            if !members.is_empty() {
                shown_card = Some((id, anchor, card));
            }
        }
        match shown_card {
            Some((id, anchor, card)) => {
                let resting = pointer
                    .is_some_and(|pos| card.contains(pos) || slot_rects.iter().any(|(slot_id, rect)| *slot_id == id && rect.contains(pos)));
                let left = if resting {
                    None
                } else {
                    hold.as_ref().filter(|h| h.id == id).and_then(|h| h.left).or(Some(now))
                };
                ctx.data_mut(|d| d.insert_temp(hold_id, PreviewHold { id, anchor, card, left }));
            }
            None => {
                ctx.data_mut(|d| d.remove_temp::<PreviewHold>(hold_id));
            }
        }
    } else {
        crate::ui::widgets::tray::hover_aged(&ctx, None);
        ctx.data_mut(|d| d.remove_temp::<PreviewHold>(Id::unique("window_tray_preview_hold")));
    }
    painted
}

/// The flat entry index of the first member of the grouped slot.
fn tray_order_slot(entries: &[&crate::ui::widgets::tray::Entry], groups: &[Vec<&crate::ui::widgets::tray::Entry>], slot: usize) -> usize {
    groups
        .get(slot)
        .and_then(|group| group.first())
        .and_then(|entry| entries.iter().position(|candidate| candidate.id == entry.id))
        .unwrap_or(0)
}

/// An overflow row's right-click menu: the window it belongs to (id and
/// instance), where the pointer asked for it, and whether it still shows.
#[derive(Clone)]
struct RowMenu {
    id: String,
    instance: u64,
    pos: Pos2,
    open: bool,
}

impl Default for RowMenu {
    fn default() -> Self {
        RowMenu {
            id: String::new(),
            instance: 0,
            pos: Pos2::ZERO,
            open: false,
        }
    }
}

/// The tray's own right-click menu: where the pointer asked for it and
/// whether it still shows.
#[derive(Clone, Copy)]
struct TrayMenu {
    pos: Pos2,
    open: bool,
}

impl Default for TrayMenu {
    fn default() -> Self {
        TrayMenu {
            pos: Pos2::ZERO,
            open: false,
        }
    }
}

/// The preview card last shown: its window, the chicklet it hangs on, its
/// rect, and when the pointer left it (to cross the gap to the card).
#[derive(Clone)]
struct PreviewHold {
    id: String,
    anchor: Rect,
    card: Rect,
    left: Option<f64>,
}

impl Default for PreviewHold {
    fn default() -> Self {
        PreviewHold {
            id: String::new(),
            anchor: Rect::NOTHING,
            card: Rect::NOTHING,
            left: None,
        }
    }
}

/// The right-click menu of one tray window, shared by the chicklets and the
/// overflow rows: the dock's rules, one window instance at a time. Restore
/// brings the window front and expands it when minimized, Minimize reduces
/// it, Close follows the window's own close cross, Close others takes the
/// other closable windows of the tray.
fn tray_entry_menu(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    p: &Palette,
    entry: &crate::ui::widgets::tray::Entry,
    entries: &[&crate::ui::widgets::tray::Entry],
    front: Option<&str>,
) {
    let frontmost = front == Some(entry.id.as_str());
    let restore = entry.minimized || !frontmost;
    if crate::ui::menu::item_if(ui, p, "restore", aurora_i18n::tr!("window-tray-restore"), restore) {
        crate::ui::widgets::bring_floater_front_of(ctx, &entry.id, entry.instance);
    }
    if crate::ui::menu::item_if(ui, p, "minus", aurora_i18n::tr!("window-tray-minimize"), !entry.minimized) {
        crate::ui::widgets::minimize_floater_of(ctx, &entry.id, entry.instance);
    }
    if entry.closable && crate::ui::menu::item(ui, p, "x", aurora_i18n::tr!("common-close")) {
        crate::ui::widgets::close_floater_of(ctx, &entry.id, entry.instance);
    }
    let others: Vec<&crate::ui::widgets::tray::Entry> = entries
        .iter()
        .copied()
        .filter(|other| other.id != entry.id && other.closable)
        .collect();
    if crate::ui::menu::item_if(ui, p, "circle-x", aurora_i18n::tr!("window-tray-close-others"), !others.is_empty()) {
        for other in others {
            crate::ui::widgets::close_floater_of(ctx, &other.id, other.instance);
        }
    }
}

/// The tray's own menu: every orphan window at once, each through its own
/// window instance. Right click on the tray, the top of the overflow list,
/// or a grouped chicklet.
fn tray_global_menu(ctx: &egui::Context, ui: &mut egui::Ui, p: &Palette, entries: &[&crate::ui::widgets::tray::Entry]) {
    let any_open = entries.iter().any(|entry| !entry.minimized);
    let any_minimized = entries.iter().any(|entry| entry.minimized);
    if crate::ui::menu::item_if(ui, p, "minus", aurora_i18n::tr!("window-tray-minimize-all"), any_open) {
        crate::ui::widgets::tray::minimize_all(ctx, entries);
    }
    if crate::ui::menu::item_if(ui, p, "restore", aurora_i18n::tr!("window-tray-restore-all"), any_minimized) {
        crate::ui::widgets::tray::restore_all(ctx, entries);
    }
    crate::ui::menu::separator(ui, p);
    if crate::ui::menu::item(ui, p, "refresh", aurora_i18n::tr!("window-tray-reset")) {
        crate::ui::toolbar::request_window_tray_reset(ctx);
    }
}

/// One window row of a tray list (the overflow list or a grouped chicklet):
/// a click follows the chicklet rule, and a right click stores the window's
/// menu for the next frame, when the list has closed.
fn tray_window_row(ui: &mut egui::Ui, ctx: &egui::Context, p: &Palette, entry: &crate::ui::widgets::tray::Entry, front: Option<&str>) {
    let state = if entry.minimized {
        aurora_i18n::tr!("window-tray-minimized")
    } else if front == Some(entry.id.as_str()) {
        aurora_i18n::tr!("window-tray-active")
    } else {
        aurora_i18n::tr!("window-tray-open")
    };
    let label = format!("{} — {}", entry.title, state);
    let row = crate::ui::menu::item_row(ui, p, entry.icon(), &label);
    if row.clicked() {
        crate::ui::widgets::tray::click(ctx, &entry.id, entry.instance);
        ui.close();
    }
    if row.secondary_clicked() {
        let at = row.interact_pointer_pos().or(row.hover_pos()).unwrap_or(row.rect.center());
        ctx.data_mut(|d| {
            d.insert_temp(
                Id::unique("window_tray_row_menu"),
                RowMenu {
                    id: entry.id.clone(),
                    instance: entry.instance,
                    pos: at,
                    open: true,
                },
            );
        });
        ui.close();
    }
}

/// Draw the same last expanded frame used by tray chicklets, anchored to
/// the toolbar control that can restore the window.
pub(crate) fn show_toolbar_preview(ui: &mut egui::Ui, p: &Palette, icons: &Icons) {
    #[derive(Clone, Copy)]
    struct Hold {
        target: tray::ToolbarHover,
        card: Rect,
        left: Option<f64>,
    }

    impl Default for Hold {
        fn default() -> Self {
            Self {
                target: tray::ToolbarHover::default(),
                card: Rect::NOTHING,
                left: None,
            }
        }
    }

    let ctx = ui.ctx().clone();
    let timer = Id::unique("toolbar_window_hover_timer");
    let hold_id = Id::unique("toolbar_window_preview_hold");
    let hovered = tray::toolbar_hover(&ctx);
    let previous = ctx.data(|d| d.get_temp::<Hold>(hold_id));
    let now = ctx.input(|i| i.time);
    let pointer = ctx.pointer_hover_pos();
    let aged = tray::hover_aged_at(
        &ctx,
        timer,
        hovered.map(|target| Id::unique((target.button, target.window, target.instance))),
    );
    let target = if let Some(hovered) = hovered {
        let same = previous.is_some_and(|hold| {
            hold.target.button == hovered.button && hold.target.window == hovered.window && hold.target.instance == hovered.instance
        });
        (aged || same).then_some(hovered)
    } else {
        previous
            .filter(|hold| pointer.is_some_and(|pos| hold.card.contains(pos)) || now - hold.left.unwrap_or(now) <= 0.25)
            .map(|hold| hold.target)
    };
    let next = (|| {
        if egui::Popup::is_any_open(&ctx) || crate::ui::widgets::window_dragging(&ctx) {
            return None;
        }
        let target = target?;
        let (anchor, vertical) = tray::toolbar_anchor(&ctx, target.button)?;
        let entries = tray::entries(&ctx);
        let entry = entries
            .iter()
            .find(|entry| Id::unique(entry.id.as_str()) == target.window && entry.instance == target.instance)?;
        let local_anchor = crate::ui::bar_scale::to_local(&ctx, anchor);
        let side = preview_side(vertical, local_anchor, crate::ui::bar_scale::screen(&ctx));
        let targets = tray::toolbar_members(&ctx, target.button);
        let members: Vec<(&crate::ui::widgets::tray::Entry, std::sync::Arc<crate::ui::widgets::tray::Cached>)> = entries
            .iter()
            .filter(|candidate| targets.contains(&(Id::unique(candidate.id.as_str()), candidate.instance)))
            .filter_map(|candidate| tray::preview(&ctx, &candidate.id, candidate.instance).map(|cached| (candidate, cached)))
            .collect();
        let card = if members.len() > 1 {
            let refs: Vec<_> = members.iter().map(|(member, cached)| (*member, &**cached)).collect();
            tray_previews_card(ui, p, icons, &refs, local_anchor, side, Id::unique("toolbar_window_preview"))
        } else {
            let cached = tray::preview(&ctx, &entry.id, entry.instance)?;
            tray_preview_card(
                ui,
                p,
                icons,
                entry,
                local_anchor,
                &cached,
                side,
                Id::unique("toolbar_window_preview"),
            )
        };
        let card = crate::ui::bar_scale::to_screen(&ctx, card);
        let resting = pointer.is_some_and(|pos| anchor.contains(pos) || card.contains(pos));
        let left = (!resting).then(|| previous.and_then(|hold| hold.left).unwrap_or(now));
        Some(Hold { target, card, left })
    })();
    ctx.data_mut(|d| {
        if let Some(next) = next {
            d.insert_temp(hold_id, next);
        } else {
            d.remove_temp::<Hold>(hold_id);
        }
    });
}

fn preview_title(ui: &egui::Ui, p: &Palette, icons: &Icons, entry: &TrayEntry, section: Rect) {
    let center_y = section.top() + 12.0;
    paint_icon(
        ui,
        icons,
        entry.icon(),
        Rect::from_min_size(Pos2::new(section.left() + 8.0, center_y - 8.0), Vec2::splat(16.0)),
        14.0,
        p.muted,
    );
    let actions = if entry.closable { 66.0 } else { 44.0 };
    let available = (section.width() - 36.0 - actions).max(8.0);
    let painter = ui.painter();
    let font = egui::FontId::proportional(12.0);
    let title = tray::elided(&entry.title, available, |text| {
        painter.layout_no_wrap(text.to_string(), font.clone(), p.ink).size().x
    });
    painter.text(
        Pos2::new(section.left() + 28.0, center_y),
        egui::Align2::LEFT_CENTER,
        title,
        font,
        p.ink,
    );
}

fn preview_snap_buttons(ui: &mut egui::Ui, p: &Palette, entry: &tray::Entry, cached: &tray::Cached, section: Rect, card_id: Id) -> bool {
    let mut clicked = false;
    for (index, zone, glyph, label) in [
        (0, crate::ui::snap::Zone::Left, "◧", aurora_i18n::tr!("window-tray-snap-left")),
        (1, crate::ui::snap::Zone::Right, "◨", aurora_i18n::tr!("window-tray-snap-right")),
    ] {
        let right = section.right() - if entry.closable { 32.0 } else { 10.0 } - index as f32 * 22.0;
        let rect = Rect::from_min_size(Pos2::new(right - 20.0, section.top() + 3.0), Vec2::splat(20.0));
        let response = ui.interact(rect, card_id.with(("snap", index, &entry.id, entry.instance)), Sense::click());
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            glyph,
            egui::FontId::proportional(15.0),
            p.muted,
        );
        if response.clicked() && tray::instance_of(ui.ctx(), &entry.id) == Some(entry.instance) {
            crate::ui::widgets::bring_floater_front_of(ui.ctx(), &entry.id, entry.instance);
            crate::ui::layout::snap_from_preview(ui.ctx(), Id::unique(entry.id.as_str()), cached.rect, zone);
            clicked = true;
        }
        response.on_hover_text(label);
    }
    clicked
}

/// One chicklet's preview card above it: the island's glass under the
/// window's title, the window itself
/// reduced, its own shapes scaled into the card, and a close cross when
/// the window has one. A click on the card brings the window front; the
/// card's rect is returned for the hover hold.
fn tray_preview_card(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    entry: &crate::ui::widgets::tray::Entry,
    anchor: Rect,
    cached: &crate::ui::widgets::tray::Cached,
    side: crate::ui::widgets::tray::PreviewSide,
    card_id: Id,
) -> Rect {
    let ctx = ui.ctx().clone();
    let layout = crate::ui::widgets::tray::preview_layout_side(anchor, cached.rect, crate::ui::bar_scale::screen(&ctx), side);
    crate::ui::bar_scale::mark_local(&ctx, egui::LayerId::new(egui::Order::Foreground, card_id));
    egui::Area::new(card_id)
        .constrain_to(crate::ui::bar_scale::screen(&ctx))
        .order(egui::Order::Foreground)
        .fixed_pos(layout.card.min)
        .interactable(true)
        .fade_in(false)
        .show(&ctx, |ui| {
            ui.set_min_size(layout.card.size());
            let painter = ui.painter().clone();
            painter.add(crate::ui::widgets::island_shape(&ctx, p, layout.card));
            // the card's click brings the window front; its close cross,
            // drawn over it, takes its own clicks and follows the window's
            // close cross, like the chicklet menu's Close
            let body = ui.interact(layout.card, card_id.with(("body", &entry.id, entry.instance)), Sense::click());
            let close = entry.closable.then(|| {
                let rect = Rect::from_center_size(Pos2::new(layout.card.right() - 16.0, layout.card.top() + 13.0), Vec2::splat(18.0));
                let resp = ui.interact(rect, card_id.with(("close", &entry.id, entry.instance)), Sense::click());
                (rect, resp)
            });
            let mut closed = preview_snap_buttons(ui, p, entry, cached, layout.card, card_id);
            if let Some((rect, resp)) = &close {
                if resp.clicked() {
                    crate::ui::widgets::close_floater_of(&ctx, &entry.id, entry.instance);
                    closed = true;
                }
                if resp.hovered() || resp.has_focus() {
                    painter.rect_filled(*rect, ui.visuals().window_corner_radius, p.ink.gamma_multiply(0.20));
                }
                paint_icon(ui, icons, "x", *rect, 12.0, if resp.hovered() { p.ink } else { p.muted });
                resp.clone().on_hover_text(aurora_i18n::tr!("common-close"));
            }
            if body.clicked() && !closed {
                crate::ui::widgets::bring_floater_front_of(&ctx, &entry.id, entry.instance);
            }
            preview_title(ui, p, icons, entry, layout.card);
            // a minimized window's thumbnail is its last expanded frame
            // ghosted: replayed slightly transparent, as the window itself
            // is only a memory until clicked back
            let replay = if entry.minimized {
                let mut ghost = painter.clone();
                ghost.set_opacity(0.55);
                ghost
            } else {
                painter.clone()
            };
            for cs in cached.shapes.iter() {
                let clip =
                    Rect::from_min_max(layout.transform * cs.clip_rect.min, layout.transform * cs.clip_rect.max).intersect(layout.thumb);
                if clip.width() <= 0.0 || clip.height() <= 0.0 {
                    continue;
                }
                let mut shape = cs.shape.clone();
                shape.transform(layout.transform);
                replay.with_clip_rect(clip).add(shape);
            }
        });
    layout.card
}

/// Where a preview stands for `anchor`: above a horizontal bar's control,
/// beside a vertical bar's, towards the middle of the screen.
fn preview_side(vertical: bool, anchor: Rect, screen: Rect) -> tray::PreviewSide {
    if !vertical {
        tray::PreviewSide::Above
    } else if anchor.center().x > screen.center().x {
        tray::PreviewSide::Left
    } else {
        tray::PreviewSide::Right
    }
}

/// One card with every member's preview stacked: a combined chicklet (or
/// a toolbar button holding several windows) shows all of them, each
/// clickable to bring its window front, each with its own close cross.
#[allow(clippy::too_many_arguments)]
fn tray_previews_card(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    members: &[(&crate::ui::widgets::tray::Entry, &crate::ui::widgets::tray::Cached)],
    anchor: Rect,
    side: tray::PreviewSide,
    card_id: Id,
) -> Rect {
    let ctx = ui.ctx().clone();
    let wins: Vec<Rect> = members.iter().map(|(_, cached)| cached.rect).collect();
    let (card, layouts) = tray::previews_layout(anchor, &wins, crate::ui::bar_scale::screen(&ctx), side);
    crate::ui::bar_scale::mark_local(&ctx, egui::LayerId::new(egui::Order::Foreground, card_id));
    egui::Area::new(card_id)
        .constrain_to(crate::ui::bar_scale::screen(&ctx))
        .order(egui::Order::Foreground)
        .fixed_pos(card.min)
        .interactable(true)
        .fade_in(false)
        .show(&ctx, |ui| {
            ui.set_min_size(card.size());
            let painter = ui.painter().clone();
            painter.add(crate::ui::widgets::island_shape(&ctx, p, card));
            let mut geometry_left = 24_000usize;
            for ((entry, cached), layout) in members.iter().zip(&layouts) {
                let section = layout.card;
                let body = ui.interact(section, card_id.with(("body", &entry.id, entry.instance)), Sense::click());
                let close = entry.closable.then(|| {
                    let rect = Rect::from_center_size(Pos2::new(section.right() - 16.0, section.top() + 13.0), Vec2::splat(18.0));
                    let resp = ui.interact(rect, card_id.with(("close", &entry.id, entry.instance)), Sense::click());
                    (rect, resp)
                });
                let mut closed = preview_snap_buttons(ui, p, entry, cached, section, card_id);
                if let Some((rect, resp)) = &close {
                    if resp.clicked() {
                        crate::ui::widgets::close_floater_of(&ctx, &entry.id, entry.instance);
                        closed = true;
                    }
                    if resp.hovered() || resp.has_focus() {
                        painter.rect_filled(*rect, ui.visuals().window_corner_radius, p.ink.gamma_multiply(0.20));
                    }
                    paint_icon(ui, icons, "x", *rect, 12.0, if resp.hovered() { p.ink } else { p.muted });
                    resp.clone().on_hover_text(aurora_i18n::tr!("common-close"));
                }
                if body.clicked() && !closed {
                    crate::ui::widgets::bring_floater_front_of(&ctx, &entry.id, entry.instance);
                }
                preview_title(ui, p, icons, entry, section);
                let replay = if entry.minimized {
                    let mut ghost = painter.clone();
                    ghost.set_opacity(0.55);
                    ghost
                } else {
                    painter.clone()
                };
                for cs in cached.shapes.iter() {
                    let cost = tray::shape_cost(&cs.shape);
                    if cost > geometry_left {
                        break;
                    }
                    geometry_left -= cost;
                    let clip = Rect::from_min_max(layout.transform * cs.clip_rect.min, layout.transform * cs.clip_rect.max)
                        .intersect(layout.thumb);
                    if clip.width() <= 0.0 || clip.height() <= 0.0 {
                        continue;
                    }
                    let mut shape = cs.shape.clone();
                    shape.transform(layout.transform);
                    replay.with_clip_rect(clip).add(shape);
                }
            }
        });
    card
}

/// The chat island: the field with "Nearby chat" as its placeholder and the
/// emoji picker at its end, the button of the local chat and the
/// conversations (`with_button`: else the field takes its room), and the
/// width handle on the island's right edge (double click: the default).
#[allow(clippy::too_many_arguments)]
pub(super) fn chat_island(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    panels: &mut Panels,
    chat: &mut crate::ui::chat::ChatUi,
    gestures: &crate::gestures::Manager,
    mut emoji: Option<&mut crate::ui::emoji::Emoji>,
    row: &Row,
    geo: Geometry,
    with_button: bool,
    chat_width: &mut f32,
    committed: &mut bool,
) -> Option<crate::ui::chat::OutgoingChat> {
    let island = geo.chat;
    // the field and the button, centred in the islands' common height
    let slot = geo.button - 4.0;
    let inset = (geo.height - slot) / 2.0;
    // the recent emojis over the field, with every chat style: the bar's
    // field stays at the foot of its island (the human's choice,
    // 2026-11-27; the Legacy style keeps them under the field in
    // Conversations alone, `Recent::above`)
    let recent = if emoji.is_some() { chat.recent_emojis.height() } else { 0.0 };
    // In the top bar the island hangs under the bar's row instead of rising
    // over it (`chrome::lift_chat`): the field stays on the bar's line, at
    // the head of its island, and the row comes under it, towards the chat
    // lines. Nothing of the line moves when the row comes and goes.
    let hangs = row.bar == crate::ui::toolbar::Bar::Top && !row.floating;
    let bottom = island.bottom();
    let top = if hangs { island.top() + inset } else { bottom - inset - slot };
    let button = Rect::from_min_size(Pos2::new(island.right() - PAD - slot, top), Vec2::splat(slot));
    let field_right = if with_button { button.left() - GAP } else { island.right() - PAD };
    let field = if hangs {
        Rect::from_min_max(Pos2::new(island.left() + PAD, top), Pos2::new(field_right, bottom - inset - recent))
    } else {
        Rect::from_min_max(
            Pos2::new(island.left() + PAD, island.top() + inset + recent),
            Pos2::new(field_right, bottom - inset),
        )
    };
    let radius = ui.visuals().window_corner_radius;
    ui.painter().rect_filled(field, radius, p.field);

    // the emoji, at the field's end
    let smile = Rect::from_center_size(
        Pos2::new(field.right() - FIELD_PAD - EMOJI_ICON / 2.0, top + slot / 2.0),
        Vec2::splat(EMOJI_ICON),
    );
    let smile_resp = ui.interact(smile.expand(4.0), Id::unique("chat_island_emoji"), Sense::click());
    // (the button's own reading, not the layer's under the pointer: the
    // dock's chat block stands on a layer over the dock's, whose area is
    // only what stands out of the dock, `chrome::show_lifted_chat`)
    let on_smile = smile_resp.contains_pointer();
    let hot = smile_resp.hovered() || chat.bar_emoji_open;
    paint_icon(ui, icons, "mood-smile-filled", smile, EMOJI_ICON, slot_ink(p, hot, true));
    // the tooltip says what the right click does where the bar has a row,
    // as the arrow is only drawn there
    let smile_resp = smile_resp.on_hover_text(if emoji.is_some() {
        chat.recent_emojis.emoji_tip()
    } else {
        aurora_i18n::tr!("ui-chat-emoji").to_owned()
    });
    if smile_resp.clicked() {
        chat.bar_emoji_open = !chat.bar_emoji_open;
    }
    // its right click turns the recent emojis' row when Preferences › Chat
    // chooses it over the arrow
    if emoji.is_some() && smile_resp.secondary_clicked() && chat.recent_emojis.right_click_toggles() {
        chat.recent_emojis.ask_toggle();
        chat.focus_request = true;
    }
    if super::demo::get().open == Some(super::demo::Open::Emoji) && ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT) == 300 {
        chat.bar_emoji_open = true;
    }

    // the recent emojis' arrow, before the emoji (the human's request,
    // 2026-11-27; `emoji::recent`): up shows the row, down hides it; none
    // when Preferences › Chat chooses the right click or neither
    let mut text_right = smile.left();
    if emoji.is_some() && chat.recent_emojis.arrow_shown() {
        let arrow = Rect::from_center_size(
            Pos2::new(smile.left() - 8.0 - EMOJI_ICON / 2.0, smile.center().y),
            Vec2::splat(EMOJI_ICON),
        );
        let resp = ui.interact(arrow.expand(4.0), recent_arrow_id(), Sense::click());
        let (icon, tip) = if hangs {
            chat.recent_emojis.arrow_under()
        } else {
            chat.recent_emojis.arrow()
        };
        paint_icon(ui, icons, icon, arrow, EMOJI_ICON, slot_ink(p, resp.hovered(), true));
        if resp.on_hover_text(tip).clicked() {
            chat.recent_emojis.ask_toggle();
            // the keyboard stays in the field
            chat.focus_request = true;
        }
        text_right = arrow.left();
    }

    let text = Rect::from_min_max(
        Pos2::new(field.left() + FIELD_PAD, field.top()),
        Pos2::new(text_right - 6.0, field.bottom()),
    );
    // what is typed at the chat's text size (Preferences › Chat), the
    // placeholder at the interface's like the bar around it
    let size = crate::ui::fonts::chat_size(ui.ctx(), 12.5);
    let hint = RichText::new(aurora_i18n::tr!("common-nearby-chat")).size(12.5);
    let centre = crate::ui::widgets::field_text_margin(ui.ctx(), &egui::FontId::proportional(size));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(text)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    // egui paints a placeholder in the weak text colour, whatever its own
    child.visuals_mut().weak_text_color = Some(p.muted_dim);
    let out = crate::ui::chat::bar_input(&mut child, p, chat, gestures, emoji.as_deref_mut(), text.width(), |edit| {
        edit.frame(egui::Frame::NONE.inner_margin(centre))
            .font(egui::FontId::proportional(size))
            .text_color(p.ink)
            .hint_text(hint)
            .desired_width(text.width())
            .align(egui::Align2::LEFT_CENTER)
    });
    if recent > 0.0
        && let Some(emoji) = emoji.as_deref_mut()
    {
        let row = if hangs {
            Rect::from_min_max(
                Pos2::new(field.left(), field.bottom() + 2.0),
                Pos2::new(field.right(), bottom - inset),
            )
        } else {
            Rect::from_min_max(
                Pos2::new(field.left(), island.top() + inset),
                Pos2::new(field.right(), island.top() + inset + recent - 2.0),
            )
        };
        let id = crate::ui::chat::bar_input_id();
        if let Some(c) = chat.recent_emojis.row(ui, p, emoji, row, id) {
            crate::ui::emoji::recent::insert(ui.ctx(), id, &mut chat.input, c);
        }
    }
    if chat.bar_emoji_open {
        emoji_picker(ui, p, icons, chat, emoji, on_smile, island, row.bar);
    }

    if with_button {
        conversations_button(ui, p, icons, panels, chat, row, button);
    }

    // the width handle, along the island's right edge
    let handle = Rect::from_min_max(
        Pos2::new(island.right() - 4.0, island.top() + 6.0),
        Pos2::new(island.right() + 2.0, island.bottom() - 6.0),
    );
    let h = ui.interact(handle, Id::unique("chat_island_width"), Sense::click_and_drag());
    if h.hovered() || h.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if h.dragged() {
        // the geometry bounds it on the next frame, against the dock
        *chat_width = (island.width() + h.drag_delta().x).max(MIN_CHAT);
    }
    if h.drag_stopped() {
        *committed = true;
    }
    if h.double_clicked() {
        *chat_width = 0.0;
        *committed = true;
    }
    out
}

/// The recent emojis' arrow of the chat field.
pub(super) fn recent_arrow_id() -> Id {
    Id::unique("chat_island_recent_emojis")
}

/// The emoji picker of the chat field (the one of the Conversations
/// window), its bottom right corner at `corner`, above the island; a pick
/// goes at the end of the field, Shift keeps the picker open, a click away
/// from it and from its button (`on_button`: the pointer is on it) closes
/// it.
fn emoji_picker(
    ui: &egui::Ui,
    p: &Palette,
    icons: &Icons,
    chat: &mut crate::ui::chat::ChatUi,
    emoji: Option<&mut crate::ui::emoji::Emoji>,
    on_button: bool,
    island: Rect,
    bar: crate::ui::toolbar::Bar,
) {
    let Some(emoji) = emoji else {
        chat.bar_emoji_open = false;
        return;
    };
    let mut close = false;
    let mut escape = false;
    let mut starred = false;
    crate::ui::bar_scale::mark_local(
        ui.ctx(),
        egui::LayerId::new(egui::Order::Foreground, Id::unique("chat_island_emoji_picker")),
    );
    let shown = egui::Area::new(Id::unique("chat_island_emoji_picker"))
        .constrain_to(crate::ui::bar_scale::screen(ui.ctx()))
        .fade_in(false)
        .order(egui::Order::Foreground)
        .pivot(match bar {
            crate::ui::toolbar::Bar::Top => egui::Align2::RIGHT_TOP,
            crate::ui::toolbar::Bar::Left => egui::Align2::LEFT_CENTER,
            crate::ui::toolbar::Bar::Right => egui::Align2::RIGHT_CENTER,
            crate::ui::toolbar::Bar::Bottom => egui::Align2::RIGHT_BOTTOM,
        })
        .fixed_pos(match bar {
            crate::ui::toolbar::Bar::Top => island.right_bottom() + egui::vec2(0.0, 6.0),
            crate::ui::toolbar::Bar::Left => island.right_center() + egui::vec2(6.0, 0.0),
            crate::ui::toolbar::Bar::Right => island.left_center() - egui::vec2(6.0, 0.0),
            crate::ui::toolbar::Bar::Bottom => island.right_top() - egui::vec2(0.0, 6.0),
        })
        .show(ui.ctx(), |ui| {
            crate::ui::widgets::overlay(ui, p, egui::Margin::same(6), |ui| {
                ui.set_width(300.0);
                let picked = emoji.picker(ui, p, icons, chat.recent_emojis.favorites());
                if let Some(c) = picked.favorite {
                    chat.recent_emojis.toggle_favorite(c);
                    starred = true;
                }
                if let Some(c) = picked.chosen {
                    chat.input.push(c);
                    close = !ui.input(|i| i.modifiers.shift);
                }
                escape = picked.escape;
            });
        });
    // the emoji's menu can hang outside the picker: its click stays in it
    let away = shown.response.clicked_elsewhere() && !starred && !on_button;
    if escape {
        // the field gets the keyboard back, its caret where it was
        chat.bar_emoji_open = false;
        ui.ctx().memory_mut(|m| m.request_focus(crate::ui::chat::bar_input_id()));
    } else if close || away {
        chat.bar_emoji_open = false;
        chat.focus_request = true;
    }
}

/// The button of the chat island: the local chat and the conversations
/// (the human's choice: the Conversations button leaves the default dock).
/// It carries the one violet unread counter while the conversations are
/// closed or minimized, as Firestorm flashes its Conversations button
/// (LLIMMgr, flashCommand). A click shows the newest unread conversation,
/// else the local chat; on that conversation already, it closes the window.
/// With the nearby chat in its own window and nothing unread, it shows and
/// hides that window alone (#910).
pub(super) fn conversations_button(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    panels: &mut Panels,
    chat: &mut crate::ui::chat::ChatUi,
    row: &Row,
    button: Rect,
) {
    let _context = crate::ui::toolbar::native_context::Scope::new(ui.ctx(), "bar_chat");
    let minimized = crate::ui::widgets::floater_minimized(ui.ctx(), "conversations");
    let target = row.latest_unread.filter(|_| row.unread > 0);
    let apart = chat.nearby_apart() && target.is_none();
    let shown = if apart {
        chat.nearby_window_shown(ui.ctx())
    } else {
        panels.chat && !minimized
    };
    let on_target = shown
        && match target {
            Some(id) => chat.selected == Some(id),
            None => chat.selected.is_none() && !chat.contacts,
        };
    let resp = ui.interact(button, Id::unique("chat_island_open"), Sense::click());
    slot_face(ui, p, button, resp.hovered(), shown);
    // its flash while what it opens is put away (`ButtonFlash`), the
    // minimized bar's own mark
    if row.flash > 0.0 && !shown {
        crate::ui::widgets::attention_mark(ui.painter(), p, button, ui.visuals().window_corner_radius, row.flash);
    }
    // its right click: nearby chat left out of the flash
    let flash_nearby = chat.flash_nearby;
    crate::ui::menu::context_menu(&resp, p, |ui| {
        if let Some(choice) = crate::ui::chat::button_menu(ui, p, flash_nearby, chat.has_open_ims) {
            chat.button_menu = Some(choice);
        }
    });
    if chat.button_menu == Some(crate::ui::chat::ButtonMenu::Open) {
        chat.button_menu = None;
        open_conversations(ui.ctx(), panels, chat, target);
    }
    paint_icon(
        ui,
        icons,
        "message-filled",
        button,
        super::islands::ICON,
        slot_ink(p, resp.hovered() || shown, true),
    );
    let badge = row.unread > 0 && !shown;
    if badge {
        // as on the dock's buttons: 3 px in from the right edge, 1 px above
        let slot = Rect::from_min_max(
            Pos2::new(button.left(), button.top() - 1.0),
            Pos2::new(button.right() - 5.0, button.bottom()),
        );
        super::islands::count(ui, p, slot, row.unread, 1.0, false);
    }
    let name = if apart {
        aurora_i18n::tr!("common-nearby-chat")
    } else {
        aurora_i18n::tr!("ui-bars-nearby-chat-and-conversations")
    };
    let tip = if row.unread > 0 {
        aurora_i18n::tr!("ui-bars-unread", value0 = name.to_string(), unread = row.unread.to_string()).to_string()
    } else {
        name.to_string()
    };
    if resp.on_hover_text(tip).clicked() {
        if apart {
            chat.toggle_nearby_window(ui.ctx());
        } else if on_target {
            crate::ui::widgets::toggle_floater(ui.ctx(), "conversations", &mut panels.chat);
        } else {
            open_conversations(ui.ctx(), panels, chat, target);
        }
    }
}

/// The Conversations window on `target` (the newest unread conversation),
/// else on the local chat.
fn open_conversations(ctx: &egui::Context, panels: &mut Panels, chat: &mut crate::ui::chat::ChatUi, target: Option<uuid::Uuid>) {
    match target {
        Some(id) => chat.open(id),
        None => {
            chat.selected = None;
            chat.contacts = false;
        }
    }
    crate::ui::widgets::open_floater(ctx, "conversations", &mut panels.chat);
}

/// The skin's toolbar without the Conversations button, for the dock: the
/// chat island's button opens the conversations and counts their unread
/// lines. Only the default dock leaves it out: a saved dock that holds it
/// keeps it, and the toolbar's catalogue still offers it. With the chat bar
/// hidden (`ChatBar::hides`, #1009, #2696) the island goes away with its button: the
/// default dock keeps the skin's Conversations button. Kept from one frame
/// to the next, built again when the skin's toolbar changes.
#[derive(Default)]
pub struct DockLayout {
    source: Vec<crate::ui::skin::ToolButton>,
    layout: Option<crate::ui::skin::Layout>,
}

impl DockLayout {
    pub fn of<'a>(&'a mut self, skin: &'a crate::ui::skin::Layout, autohide: bool) -> &'a crate::ui::skin::Layout {
        if autohide {
            return skin;
        }
        if self.layout.is_none() || self.source != skin.toolbar {
            self.source.clone_from(&skin.toolbar);
            let mut layout = skin.clone();
            layout.toolbar.retain(|b| b.command != "conversations");
            self.layout = Some(layout);
        }
        self.layout.get_or_insert_with(|| skin.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #5338 on the bottom islands: the growth gets the room the dock
    /// has once the chat island is placed, and the block it grows keeps
    /// that width in the dock's layout.
    #[test]
    fn the_bottom_dock_grows_the_navigation_block_within_its_room() {
        let screen = screen(1600.0);
        let natural = |_| vec![120.0, 12.0, 34.0];
        let fixed = [false, true, false];
        let stretch = [false, true, false];
        let plain = geometry_fixed(
            screen,
            0.0,
            Style::default(),
            natural,
            |_, _| {},
            |_, _, _| 0.0,
            |_, _, _| 0.0,
            &fixed,
            &stretch,
            false,
            &[],
            true,
            0,
        );
        let grown = geometry_fixed(
            screen,
            0.0,
            Style::default(),
            natural,
            |natural, room| sizing::grow_within(natural, 0, 300.0, room, GAP),
            |_, _, _| 0.0,
            |_, _, _| 0.0,
            &fixed,
            &stretch,
            false,
            &[],
            true,
            0,
        );
        assert!(grown.widths[0] > plain.widths[0], "{:?} against {:?}", grown.widths, plain.widths);
        assert!(grown.widths[0] <= 300.0 + 0.5);
    }

    #[test]
    fn elastic_separators_leave_the_conversation_thumbnails_their_room() {
        let screen = screen(1600.0);
        let geo = geometry_fixed(
            screen,
            0.0,
            Style::default(),
            |_| vec![34.0, 12.0, 34.0],
            |_, _| {},
            |room, _, _| room.clamp(0.0, 80.0),
            |_, _, _| 0.0,
            &[false, true, false],
            &[false, true, false],
            false,
            &[],
            true,
            0,
        );
        assert_eq!(geo.thumbs.width(), 80.0);
        assert!(geo.widths[1] > 12.0);
        assert!(geo.dock.left() >= geo.thumbs.right() + AFTER_CHAT);
        assert!((geo.dock.right() - (screen.right() - MARGIN)).abs() < 0.5);
    }

    /// Aligned blocks and stretch separators place the dock outside the
    /// screen-centred branch, so the strip must keep `main`'s width (the
    /// gap probe would only hide faces).
    #[test]
    fn aligned_or_stretch_dock_keeps_main_thumbnail_strip() {
        let screen = screen(1440.0);
        let style = Style::default();
        assert_eq!(style.align, Align::Center);
        let natural = |square: f32| vec![square, 12.0, square, square];
        let thumbs = |room: f32, _: f32, _: f32| room.clamp(0.0, 80.0);
        // A small probe answer that would wrongly cap the strip if it ran.
        let probe = |_: f32, _: f32, _: f32| 28.0;
        let stretch = geometry_fixed(
            screen,
            0.0,
            style,
            natural,
            |_, _| {},
            thumbs,
            probe,
            &[false, true, false, false],
            &[false, true, false, false],
            false,
            &[],
            true,
            0,
        );
        assert_eq!(stretch.thumbs.width(), 80.0, "{:?}", stretch.thumbs);
        let scopes = [sizing::test_block(0..1, Some(Align::Start)), sizing::test_block(2..4, None)];
        let aligned = geometry_fixed(
            screen,
            0.0,
            style,
            natural,
            |_, _| {},
            thumbs,
            probe,
            &[false, true, false, false],
            &[false, false, false, false],
            true,
            &scopes,
            true,
            0,
        );
        assert_eq!(aligned.thumbs.width(), 80.0, "{:?}", aligned.thumbs);
    }

    #[test]
    fn inline_tray_spacing_and_capacity_match_the_host_row() {
        for gap in [GAP, 4.0] {
            let button = 32.0;
            let width = inline_tray_extent(4, button, 110.0, gap);
            let surface = TraySurface {
                rect: Rect::from_min_size(Pos2::new(80.0, 20.0), Vec2::new(width, 24.0)),
                button,
                vertical: false,
                inline_gap: Some(gap),
            };
            let slots = TraySlots::new(surface, 4).unwrap();
            assert_eq!(slots.shown, 2);
            assert!(slots.overflow);
            assert_eq!(slots.rect(0).left(), surface.rect.left());
            assert_eq!(slots.rect(1).left() - slots.rect(0).right(), gap);
            assert_eq!(slots.rect(2).right(), surface.rect.right());
        }
    }

    #[test]
    fn the_tray_defaults_above_the_dock_and_nothing_else() {
        let s = screen(1920.0);
        let with_tray = geometry_fixed(
            s,
            0.0,
            Style::default(),
            |square| vec![square; 4],
            |_, _| {},
            |_, _, _| 0.0,
            |_, _, _| 0.0,
            &[],
            &[],
            false,
            &[],
            true,
            3,
        );
        let without = geometry(s, 0.0, 4, false);
        assert_eq!(with_tray.dock, without.dock, "the dock does not move for the tray");
        // no placement item on any bar: the tray stands above the dock
        // (beside it only where the user put the item), never moving it
        assert_eq!(with_tray.tray.bottom(), with_tray.dock.top() - TRAY_GAP);
        assert_eq!(with_tray.tray.height(), with_tray.dock.height());
        assert_eq!(with_tray.tray.width(), PAD * 2.0 + 3.0 * with_tray.button + GAP * 2.0);
        assert!(with_tray.tray.right() <= s.right() - MARGIN + 0.5);
        assert_eq!(without.tray.width(), 0.0);
        // the width rule on its own: all, one overflow slot, or none
        assert_eq!(tray_width(0, 34.0, 500.0), 0.0);
        assert_eq!(tray_width(2, 34.0, 500.0), PAD * 2.0 + 2.0 * 34.0 + GAP);
        assert_eq!(tray_width(20, 34.0, 200.0), PAD * 2.0 + 5.0 * 34.0 + 4.0 * GAP);
        assert_eq!(tray_width(2, 34.0, 30.0), 0.0);
        assert_eq!(tray_width(2, 34.0, -5.0), 0.0);
    }

    /// With no placement item the tray stands above the dock whatever
    /// room the sides have, aligned as the dock is (right over a
    /// right-aligned dock, centred over one filling the row), and the
    /// islands then reserve its row too. The dock never moves anywhere.
    #[test]
    fn with_no_placement_item_the_tray_stands_above_the_dock() {
        let s = screen(1920.0);
        let fixed = |tray_count: usize, style: Style| {
            geometry_fixed(
                s,
                0.0,
                style,
                |square| vec![square; 4],
                |_, _| {},
                |_, _, _| 0.0,
                |_, _, _| 0.0,
                &[],
                &[],
                false,
                &[],
                true,
                tray_count,
            )
        };
        let end = Style {
            align: crate::ui::toolbar::Align::End,
            ..Default::default()
        };
        let right_aligned = fixed(3, end);
        let right_bare = fixed(0, end);
        assert_eq!(right_aligned.dock, right_bare.dock, "the dock does not move for the tray");
        assert!(right_aligned.tray.width() > 0.0, "{:?}", right_aligned.tray);
        assert_eq!(right_aligned.tray.right(), right_aligned.dock.right());
        assert_eq!(right_aligned.tray.bottom(), right_aligned.dock.top() - TRAY_GAP);

        // a thumbnails strip taking all the room before a right-aligned
        // dock: no side has room, so the tray stands above the dock,
        // aligned right with its right end (and the strip is untouched)
        let stripped = geometry_fixed(
            s,
            0.0,
            end,
            |square| vec![square; 4],
            |_, _| {},
            |room, _, _| room,
            |_, _, _| 0.0,
            &[],
            &[],
            false,
            &[],
            true,
            3,
        );
        let stripped_bare = geometry_fixed(
            s,
            0.0,
            end,
            |square| vec![square; 4],
            |_, _| {},
            |room, _, _| room,
            |_, _, _| 0.0,
            &[],
            &[],
            false,
            &[],
            true,
            0,
        );
        assert_eq!(stripped.dock, stripped_bare.dock, "the dock does not move for the tray");
        assert!(stripped.tray.width() > 0.0, "{:?}", stripped.tray);
        assert_eq!(stripped.tray.bottom(), stripped.dock.top() - TRAY_GAP);
        assert_eq!(stripped.tray.right(), stripped.dock.right());
        assert_eq!(stripped.thumbs, stripped_bare.thumbs);

        // a filled dock aligns its buttons from the start, yet the tray
        // above it stands centred
        let fill = Style {
            sizing: crate::ui::toolbar::Sizing::Fill,
            align: crate::ui::toolbar::Align::Start,
            ..Default::default()
        };
        let filled = fixed(3, fill);
        let filled_bare = fixed(0, fill);
        assert_eq!(filled.dock, filled_bare.dock, "the dock does not move for the tray");
        assert!(filled.tray.width() > 0.0, "{:?}", filled.tray);
        assert_eq!(filled.tray.bottom(), filled.dock.top() - TRAY_GAP);
        assert!((filled.tray.center().x - s.center().x).abs() <= 1.0, "{:?}", filled.tray);
        assert!(
            filled.reserved() > filled_bare.reserved() + filled.height,
            "{} vs {}",
            filled.reserved(),
            filled_bare.reserved()
        );
        // the stand/fly panel sits above the reserved room: clear of the tray
        assert!(
            s.bottom() - filled.reserved() <= filled.tray.top(),
            "the reserved room keeps the stand panel above the tray"
        );
    }

    /// A chicklet click lands on the release frame, never the press:
    /// covered raises, frontmost minimizes, minimized restores, with the
    /// frontmost read from the visible floater layers. The dock's order
    /// (publish, tray, then the windows) is the frame's order here too.
    #[test]
    fn a_chicklet_click_lands_on_release_and_follows_the_front() {
        use crate::ui::widgets::{Floater, tray};
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let mut open_a = true;
        let mut open_b = true;
        let entry = |id: &str, title: &str| tray::Entry {
            id: id.into(),
            title: title.into(),
            minimized: false,
            compact: false,
            headless: false,
            closable: true,
            attention: false,
            badge: false,
            instance: 0,
        };
        let mut entry_a = entry("tray_a", "Tray A");
        let mut entry_b = entry("tray_b", "Tray B");
        entry_a.instance = 1;
        entry_b.instance = 2;
        let entries: Vec<&tray::Entry> = vec![&entry_a, &entry_b];
        let geo = Geometry {
            chat: Rect::NOTHING,
            dock: Rect::NOTHING,
            thumbs: Rect::NOTHING,
            tray: Rect::from_min_size(Pos2::new(600.0, 500.0), Vec2::new(PAD * 2.0 + 2.0 * 34.0 + GAP, 42.0)),
            button: 34.0,
            height: 42.0,
            widths: Vec::new(),
            tray_bottom: true,
            tray_vertical: false,
            tray_cell: None,
        };
        let center = |i: usize| {
            let inner = geo.tray.shrink2(Vec2::new(PAD, V_PAD));
            Pos2::new(inner.left() + i as f32 * (34.0 + GAP) + 17.0, inner.top() + 17.0)
        };
        let frame = |events: Vec<egui::Event>, open_a: &mut bool, open_b: &mut bool| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    tray::publish(
                        ui.ctx(),
                        [egui::Id::unique("tray_a"), egui::Id::unique("tray_b")].into_iter().collect(),
                        true,
                    );
                    draw_tray(ui, &p, &icons, (&geo).into(), &TrayWindows::new(entries.clone()), true);
                    Floater::new("tray_a", "Tray A", Pos2::new(40.0, 40.0), Vec2::new(200.0, 120.0)).show(ui.ctx(), &p, open_a, |_| {});
                    Floater::new("tray_b", "Tray B", Pos2::new(300.0, 40.0), Vec2::new(200.0, 120.0)).show(ui.ctx(), &p, open_b, |_| {});
                },
            );
            out.textures_delta.clear();
        };
        let press = |pos: Pos2| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::default(),
                },
            ]
        };
        let release = |pos: Pos2| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::default(),
                },
            ]
        };
        // settle, then hover the chicklet, as a hand arriving does
        frame(vec![], &mut open_a, &mut open_b);
        frame(vec![egui::Event::PointerMoved(center(0))], &mut open_a, &mut open_b);
        frame(vec![], &mut open_a, &mut open_b);
        assert_eq!(tray::front_floater(&ctx).as_deref(), Some("tray_b"), "drawn last, in front");
        // covered A: the press alone does nothing, the release raises it
        frame(press(center(0)), &mut open_a, &mut open_b);
        assert!(!crate::ui::widgets::floater_is_front(&ctx, "tray_a"), "a press is not a click");
        frame(release(center(0)), &mut open_a, &mut open_b);
        frame(vec![], &mut open_a, &mut open_b);
        assert!(
            crate::ui::widgets::floater_is_front(&ctx, "tray_a"),
            "the covered window came front"
        );
        assert_eq!(tray::front_floater(&ctx).as_deref(), Some("tray_a"));
        // frontmost A: press does nothing, release minimizes it into the tray
        frame(press(center(0)), &mut open_a, &mut open_b);
        assert!(!crate::ui::widgets::floater_minimized(&ctx, "tray_a"), "still a press");
        frame(release(center(0)), &mut open_a, &mut open_b);
        frame(vec![], &mut open_a, &mut open_b);
        assert!(crate::ui::widgets::floater_minimized(&ctx, "tray_a"), "minimized on the release");
        assert_eq!(
            tray::front_floater(&ctx).as_deref(),
            Some("tray_b"),
            "the bar-less window is no front"
        );
        // minimized A: the click restores it
        frame(press(center(0)), &mut open_a, &mut open_b);
        assert!(crate::ui::widgets::floater_minimized(&ctx, "tray_a"), "a press restores nothing");
        frame(release(center(0)), &mut open_a, &mut open_b);
        frame(vec![], &mut open_a, &mut open_b);
        assert!(!crate::ui::widgets::floater_minimized(&ctx, "tray_a"), "restored on the release");
    }

    #[test]
    fn tray_grouping_preference_changes_slots_without_losing_windows() {
        let ctx = egui::Context::default();
        let entries = ["script_editor_one", "script_editor_two"].map(|id| TrayEntry {
            id: id.into(),
            title: id.into(),
            minimized: true,
            compact: false,
            headless: false,
            closable: true,
            attention: false,
            badge: false,
            instance: 0,
        });
        let settings = crate::ui::toolbar::ToolbarSettings::default();
        let layout = crate::ui::skin::Layout::default();
        let agent = uuid::Uuid::nil();
        let windows = || TrayWindows::from_snapshot(&ctx, Some(&entries), &settings, &layout, agent);
        assert_eq!(windows().count(), 1);
        ctx.data_mut(|data| data.insert_temp(Id::unique("group_tray_windows"), false));
        let separate = windows();
        assert_eq!(separate.count(), 2);
        assert_eq!(separate.groups.iter().map(Vec::len).sum::<usize>(), 2);
        ctx.data_mut(|data| data.insert_temp(Id::unique("group_tray_windows"), true));
        assert_eq!(windows().count(), 1);
    }

    #[test]
    fn one_tray_slot_publishes_every_window_through_overflow_in_both_orientations() {
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        for vertical in [false, true] {
            let ctx = egui::Context::default();
            let windows = [
                ("script_editor_demo", "Script"),
                ("notecard_demo", "Notecard"),
                ("texture_demo", "Texture"),
            ]
            .map(|(id, title)| TrayEntry {
                id: id.into(),
                title: title.into(),
                minimized: true,
                compact: false,
                headless: false,
                closable: true,
                attention: false,
                badge: false,
                instance: 0,
            });
            let windows = TrayWindows::new(windows.iter().collect());
            let surface = TraySurface {
                rect: Rect::from_min_size(Pos2::new(60.0, 60.0), Vec2::splat(42.0)),
                button: 34.0,
                vertical,
                inline_gap: None,
            };
            assert_eq!(windows.count(), 3);
            let slots = TraySlots::new(surface, windows.count()).unwrap();
            assert_eq!(slots.shown, 0);
            assert!(slots.overflow);
            let mut painted = false;
            for _ in 0..2 {
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    painted = windows.show(ui, &p, &icons, surface, false, false);
                    egui::Area::new(Id::unique("ordinary_window_over_tray"))
                        .fixed_pos(surface.rect.min)
                        .show(ui.ctx(), |ui| ui.set_min_size(surface.rect.size()));
                });
                output.textures_delta.clear();
            }
            assert!(painted);
            let overflow = ctx.read_response(Id::unique("window_tray_more")).unwrap();
            assert_eq!(ctx.layer_id_at(overflow.rect.center()), Some(overflow.layer_id));
            assert!(windows.entries.iter().all(|entry| tray::suppressed(&ctx, &entry.id)));
        }
    }

    /// The overflow list rows carry the chicklet's right-click menu too:
    /// Restore, Minimize, Close and Close others, with the same instance
    /// rules (no Close on a window without a close cross).
    #[test]
    fn overflow_rows_offer_the_chicklet_menu_with_close() {
        use crate::ui::widgets::{Floater, tray};
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let mut open_a = true;
        let mut open_b = true;
        let mut open_c = true;
        let geo = Geometry {
            chat: Rect::NOTHING,
            dock: Rect::NOTHING,
            thumbs: Rect::NOTHING,
            // two slots: A is a chicklet, B and C hide in the overflow list
            tray: Rect::from_min_size(Pos2::new(600.0, 500.0), Vec2::new(PAD * 2.0 + 2.0 * 34.0 + GAP, 42.0)),
            button: 34.0,
            height: 42.0,
            widths: Vec::new(),
            tray_bottom: true,
            tray_vertical: false,
            tray_cell: None,
        };
        let center = |i: usize| {
            let inner = geo.tray.shrink2(Vec2::new(PAD, V_PAD));
            Pos2::new(inner.left() + i as f32 * (34.0 + GAP) + 17.0, inner.top() + 17.0)
        };
        let frame = |events: Vec<egui::Event>, open_a: &mut bool, open_b: &mut bool, open_c: &mut bool| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let make = |id: &str, title: &str, closable: bool| tray::Entry {
                        id: id.into(),
                        title: title.into(),
                        minimized: crate::ui::widgets::floater_minimized(ui.ctx(), id),
                        compact: false,
                        headless: false,
                        closable,
                        attention: false,
                        badge: false,
                        instance: tray::instance_of(ui.ctx(), id).unwrap_or(0),
                    };
                    let entry_a = make("tray_a", "Tray A", true);
                    let entry_b = make("tray_b", "Tray B", true);
                    let entry_c = make("tray_c", "Tray C", false);
                    let entries: Vec<&tray::Entry> = vec![&entry_a, &entry_b, &entry_c];
                    tray::publish(
                        ui.ctx(),
                        ["tray_a", "tray_b", "tray_c"].into_iter().map(egui::Id::unique).collect(),
                        false,
                    );
                    draw_tray(ui, &p, &icons, (&geo).into(), &TrayWindows::new(entries.clone()), false);
                    Floater::new("tray_a", "Tray A", Pos2::new(40.0, 40.0), Vec2::new(200.0, 120.0)).show(ui.ctx(), &p, open_a, |_| {});
                    Floater::new("tray_b", "Tray B", Pos2::new(300.0, 40.0), Vec2::new(200.0, 120.0)).show(ui.ctx(), &p, open_b, |_| {});
                    Floater::new("tray_c", "Tray C", Pos2::new(300.0, 200.0), Vec2::new(200.0, 120.0)).show(ui.ctx(), &p, open_c, |_| {});
                },
            );
            out.textures_delta.clear();
            out
        };
        let pointer = |pos: Pos2, button: egui::PointerButton, pressed: bool| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: egui::Modifiers::default(),
                },
            ]
        };
        let find = |out: &egui::FullOutput, prefix: &str, exact: bool| {
            out.shapes.iter().find_map(|cs| match &cs.shape {
                egui::Shape::Text(t)
                    if if exact {
                        t.galley.text() == prefix
                    } else {
                        t.galley.text().starts_with(prefix)
                    } =>
                {
                    Some(t.pos + t.galley.size() / 2.0)
                }
                _ => None,
            })
        };
        let click = |at: Pos2, open_a: &mut bool, open_b: &mut bool, open_c: &mut bool| {
            frame(pointer(at, egui::PointerButton::Primary, true), open_a, open_b, open_c);
            frame(pointer(at, egui::PointerButton::Primary, false), open_a, open_b, open_c);
            for _ in 0..2 {
                frame(vec![], open_a, open_b, open_c);
            }
        };
        for _ in 0..3 {
            frame(vec![], &mut open_a, &mut open_b, &mut open_c);
        }
        // make sure the overflow list is showing its rows
        let ensure_overflow = |open_a: &mut bool, open_b: &mut bool, open_c: &mut bool| -> egui::FullOutput {
            let out = frame(vec![], open_a, open_b, open_c);
            if find(&out, "Tray B — ", false).is_some() || find(&out, "Tray C — ", false).is_some() {
                return out;
            }
            click(center(1), open_a, open_b, open_c);
            frame(vec![], open_a, open_b, open_c)
        };
        let open_menu = |prefix: &str, open_a: &mut bool, open_b: &mut bool, open_c: &mut bool| -> egui::FullOutput {
            let out = ensure_overflow(open_a, open_b, open_c);
            let at = find(&out, prefix, false).unwrap_or_else(|| panic!("missing overflow row {prefix}"));
            frame(pointer(at, egui::PointerButton::Secondary, true), open_a, open_b, open_c);
            frame(pointer(at, egui::PointerButton::Secondary, false), open_a, open_b, open_c);
            // the list closed on the row's right click: the menu shows next frame
            frame(vec![], open_a, open_b, open_c)
        };
        let choose = |out: &egui::FullOutput, text: &str, open_a: &mut bool, open_b: &mut bool, open_c: &mut bool| {
            let at = find(out, text, true).unwrap_or_else(|| panic!("missing menu row {text}"));
            frame(pointer(at, egui::PointerButton::Primary, true), open_a, open_b, open_c);
            frame(pointer(at, egui::PointerButton::Primary, false), open_a, open_b, open_c);
            for _ in 0..3 {
                frame(vec![], open_a, open_b, open_c);
            }
        };
        // overflow row B: the full menu, Restore raises the covered window
        let out = open_menu("Tray B — ", &mut open_a, &mut open_b, &mut open_c);
        for row in [
            aurora_i18n::tr!("window-tray-restore"),
            aurora_i18n::tr!("window-tray-minimize"),
            aurora_i18n::tr!("common-close"),
            aurora_i18n::tr!("window-tray-close-others"),
        ] {
            assert!(find(&out, row, true).is_some(), "overflow row menu offers {row}");
        }
        choose(&out, aurora_i18n::tr!("window-tray-restore"), &mut open_a, &mut open_b, &mut open_c);
        assert_eq!(
            tray::front_floater(&ctx).as_deref(),
            Some("tray_b"),
            "Restore raised the overflow window"
        );
        // Close on the overflow row closes B only
        let out = open_menu("Tray B — ", &mut open_a, &mut open_b, &mut open_c);
        choose(&out, aurora_i18n::tr!("common-close"), &mut open_a, &mut open_b, &mut open_c);
        assert!(!open_b, "Close on the overflow row closed the window");
        assert!(open_a && open_c, "the other windows stay open");
        // C has no close cross: its overflow menu offers Close others, no Close
        let out = open_menu("Tray C — ", &mut open_a, &mut open_b, &mut open_c);
        assert!(find(&out, aurora_i18n::tr!("window-tray-close-others"), true).is_some());
        assert!(
            find(&out, aurora_i18n::tr!("common-close"), true).is_none(),
            "no Close without a close cross"
        );
        choose(
            &out,
            aurora_i18n::tr!("window-tray-close-others"),
            &mut open_a,
            &mut open_b,
            &mut open_c,
        );
        assert!(!open_a, "Close others from the overflow row closed the other closable window");
        assert!(open_c, "the window without a close cross stays open");
    }

    /// Middle click closes a chicklet with the window's own close cross;
    /// windows of one kind share a chicklet counted in the corner whose
    /// click lists them; a right click on the tray's free face offers
    /// Minimize all and Restore all for every orphan window.
    #[test]
    fn middle_click_closes_a_chicklet_and_groups_open_their_list() {
        use crate::ui::widgets::{Floater, tray};
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let mut open_a = true;
        let mut open_b = true;
        let mut open_c = true;
        let geo = Geometry {
            chat: Rect::NOTHING,
            dock: Rect::NOTHING,
            thumbs: Rect::NOTHING,
            tray: Rect::from_min_size(Pos2::new(500.0, 500.0), Vec2::new(PAD * 2.0 + 4.0 * 34.0 + 3.0 * GAP, 42.0)),
            button: 34.0,
            height: 42.0,
            widths: Vec::new(),
            tray_bottom: true,
            tray_vertical: false,
            tray_cell: None,
        };
        let inner = geo.tray.shrink2(Vec2::new(PAD, V_PAD));
        let slot_at = |i: usize| Pos2::new(inner.left() + i as f32 * (34.0 + GAP) + 17.0, inner.top() + 17.0);
        let frame = |events: Vec<egui::Event>, open_a: &mut bool, open_b: &mut bool, open_c: &mut bool| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 600.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let make = |id: &str, title: &str| tray::Entry {
                        id: id.into(),
                        title: title.into(),
                        minimized: false,
                        compact: false,
                        headless: false,
                        closable: true,
                        attention: false,
                        badge: false,
                        instance: tray::instance_of(ui.ctx(), id).unwrap_or(0),
                    };
                    let entry_a = make("script_one", "Script One");
                    let entry_b = make("script_two", "Script Two");
                    let entry_c = make("other_window", "Other Window");
                    let entries = tray::ordered(ui.ctx(), vec![&entry_a, &entry_b, &entry_c]);
                    tray::publish(
                        ui.ctx(),
                        ["script_one", "script_two", "other_window"]
                            .into_iter()
                            .map(egui::Id::unique)
                            .collect(),
                        false,
                    );
                    draw_tray(ui, &p, &icons, (&geo).into(), &TrayWindows::new(entries.clone()), false);
                    Floater::new("script_one", "Script One", Pos2::new(40.0, 40.0), Vec2::new(200.0, 120.0)).show(
                        ui.ctx(),
                        &p,
                        open_a,
                        |_| {},
                    );
                    Floater::new("script_two", "Script Two", Pos2::new(280.0, 40.0), Vec2::new(200.0, 120.0)).show(
                        ui.ctx(),
                        &p,
                        open_b,
                        |_| {},
                    );
                    Floater::new("other_window", "Other Window", Pos2::new(40.0, 200.0), Vec2::new(200.0, 120.0)).show(
                        ui.ctx(),
                        &p,
                        open_c,
                        |_| {},
                    );
                },
            );
            out.textures_delta.clear();
            out
        };
        let pointer = |pos: Pos2, button: egui::PointerButton, pressed: bool| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: egui::Modifiers::default(),
                },
            ]
        };
        let find = |out: &egui::FullOutput, text: &str| {
            out.shapes.iter().find_map(|cs| match &cs.shape {
                egui::Shape::Text(t) if t.galley.text() == text => Some(t.pos + t.galley.size() / 2.0),
                _ => None,
            })
        };
        for _ in 0..3 {
            frame(vec![], &mut open_a, &mut open_b, &mut open_c);
        }
        // two script editors share the first chicklet with a count, the
        // other window stands alone in the second slot
        let out = frame(vec![], &mut open_a, &mut open_b, &mut open_c);
        assert!(find(&out, "2").is_some(), "grouped chicklet shows its count");
        // a click on the group opens the list of those two windows
        frame(
            pointer(slot_at(0), egui::PointerButton::Primary, true),
            &mut open_a,
            &mut open_b,
            &mut open_c,
        );
        frame(
            pointer(slot_at(0), egui::PointerButton::Primary, false),
            &mut open_a,
            &mut open_b,
            &mut open_c,
        );
        let mut out = frame(vec![], &mut open_a, &mut open_b, &mut open_c);
        for _ in 0..2 {
            out = frame(vec![], &mut open_a, &mut open_b, &mut open_c);
        }
        let row_b = out
            .shapes
            .iter()
            .find_map(|cs| match &cs.shape {
                egui::Shape::Text(t) if t.galley.text().starts_with("Script Two — ") => Some(t.pos + t.galley.size() / 2.0),
                _ => None,
            })
            .expect("group list shows Script Two");
        assert!(
            out.shapes
                .iter()
                .any(|cs| matches!(&cs.shape, egui::Shape::Text(t) if t.galley.text().starts_with("Script One — "))),
            "group list shows both script editors"
        );
        frame(
            pointer(row_b, egui::PointerButton::Primary, true),
            &mut open_a,
            &mut open_b,
            &mut open_c,
        );
        frame(
            pointer(row_b, egui::PointerButton::Primary, false),
            &mut open_a,
            &mut open_b,
            &mut open_c,
        );
        for _ in 0..2 {
            frame(vec![], &mut open_a, &mut open_b, &mut open_c);
        }
        assert_eq!(
            tray::front_floater(&ctx).as_deref(),
            Some("script_two"),
            "the list brings its window to the front"
        );
        // middle click on a group chicklet closes nothing: every member
        // at once would take unsaved editors with it
        frame(
            pointer(slot_at(0), egui::PointerButton::Middle, true),
            &mut open_a,
            &mut open_b,
            &mut open_c,
        );
        frame(
            pointer(slot_at(0), egui::PointerButton::Middle, false),
            &mut open_a,
            &mut open_b,
            &mut open_c,
        );
        for _ in 0..3 {
            frame(vec![], &mut open_a, &mut open_b, &mut open_c);
        }
        assert!(open_a && open_b, "middle click on a group closes no member");
        // middle click on the single chicklet closes its window
        frame(
            pointer(slot_at(1), egui::PointerButton::Middle, true),
            &mut open_a,
            &mut open_b,
            &mut open_c,
        );
        frame(
            pointer(slot_at(1), egui::PointerButton::Middle, false),
            &mut open_a,
            &mut open_b,
            &mut open_c,
        );
        for _ in 0..3 {
            frame(vec![], &mut open_a, &mut open_b, &mut open_c);
        }
        assert!(!open_c, "middle click closed the window");
        assert!(open_a && open_b, "the script editors stay open");
        // right click on the tray's free face: Minimize all and Restore all
        let free = Pos2::new(inner.right() - 8.0, inner.center().y);
        frame(
            pointer(free, egui::PointerButton::Secondary, true),
            &mut open_a,
            &mut open_b,
            &mut open_c,
        );
        frame(
            pointer(free, egui::PointerButton::Secondary, false),
            &mut open_a,
            &mut open_b,
            &mut open_c,
        );
        let out = frame(vec![], &mut open_a, &mut open_b, &mut open_c);
        let minimize = find(&out, aurora_i18n::tr!("window-tray-minimize-all")).expect("Minimize all on the tray menu");
        assert!(
            find(&out, aurora_i18n::tr!("window-tray-restore-all")).is_some(),
            "Restore all on the tray menu"
        );
        frame(
            pointer(minimize, egui::PointerButton::Primary, true),
            &mut open_a,
            &mut open_b,
            &mut open_c,
        );
        frame(
            pointer(minimize, egui::PointerButton::Primary, false),
            &mut open_a,
            &mut open_b,
            &mut open_c,
        );
        for _ in 0..3 {
            frame(vec![], &mut open_a, &mut open_b, &mut open_c);
        }
        assert!(crate::ui::widgets::floater_minimized(&ctx, "script_one"));
        assert!(crate::ui::widgets::floater_minimized(&ctx, "script_two"));
    }

    /// Dragging a chicklet to another slot reorders the tray and remembers
    /// that order with the UI layout; the next frame follows it.
    #[test]
    fn dragging_a_chicklet_reorders_the_tray_and_remembers_it() {
        use crate::ui::widgets::{Floater, tray};
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let mut open_a = true;
        let mut open_b = true;
        let mut open_c = true;
        let geo = Geometry {
            chat: Rect::NOTHING,
            dock: Rect::NOTHING,
            thumbs: Rect::NOTHING,
            tray: Rect::from_min_size(Pos2::new(600.0, 500.0), Vec2::new(PAD * 2.0 + 3.0 * 34.0 + 2.0 * GAP, 42.0)),
            button: 34.0,
            height: 42.0,
            widths: Vec::new(),
            tray_bottom: true,
            tray_vertical: false,
            tray_cell: None,
        };
        let center = |i: usize| {
            let inner = geo.tray.shrink2(Vec2::new(PAD, V_PAD));
            Pos2::new(inner.left() + i as f32 * (34.0 + GAP) + 17.0, inner.top() + 17.0)
        };
        let frame = |events: Vec<egui::Event>, open_a: &mut bool, open_b: &mut bool, open_c: &mut bool| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let make = |id: &str, title: &str| tray::Entry {
                        id: id.into(),
                        title: title.into(),
                        minimized: false,
                        compact: false,
                        headless: false,
                        closable: true,
                        attention: false,
                        badge: false,
                        instance: tray::instance_of(ui.ctx(), id).unwrap_or(0),
                    };
                    let entry_a = make("tray_a", "Tray A");
                    let entry_b = make("tray_b", "Tray B");
                    let entry_c = make("tray_c", "Tray C");
                    let entries = tray::ordered(ui.ctx(), vec![&entry_a, &entry_b, &entry_c]);
                    tray::publish(
                        ui.ctx(),
                        ["tray_a", "tray_b", "tray_c"].into_iter().map(egui::Id::unique).collect(),
                        false,
                    );
                    draw_tray(ui, &p, &icons, (&geo).into(), &TrayWindows::new(entries.clone()), false);
                    Floater::new("tray_a", "Tray A", Pos2::new(40.0, 40.0), Vec2::new(200.0, 120.0)).show(ui.ctx(), &p, open_a, |_| {});
                    Floater::new("tray_b", "Tray B", Pos2::new(300.0, 40.0), Vec2::new(200.0, 120.0)).show(ui.ctx(), &p, open_b, |_| {});
                    Floater::new("tray_c", "Tray C", Pos2::new(300.0, 200.0), Vec2::new(200.0, 120.0)).show(ui.ctx(), &p, open_c, |_| {});
                },
            );
            out.textures_delta.clear();
        };
        let button = |pos: Pos2, pressed: bool| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        for _ in 0..3 {
            frame(vec![], &mut open_a, &mut open_b, &mut open_c);
        }
        // drag the first chicklet to the third slot
        frame(
            vec![egui::Event::PointerMoved(center(0)), button(center(0), true)],
            &mut open_a,
            &mut open_b,
            &mut open_c,
        );
        frame(vec![egui::Event::PointerMoved(center(1))], &mut open_a, &mut open_b, &mut open_c);
        frame(vec![egui::Event::PointerMoved(center(2))], &mut open_a, &mut open_b, &mut open_c);
        frame(vec![button(center(2), false)], &mut open_a, &mut open_b, &mut open_c);
        for _ in 0..2 {
            frame(vec![], &mut open_a, &mut open_b, &mut open_c);
        }
        let mut a = tray::Entry {
            id: "tray_a".into(),
            title: "Tray A".into(),
            minimized: false,
            compact: false,
            headless: false,
            closable: true,
            attention: false,
            badge: false,
            instance: 1,
        };
        let mut b = a.clone();
        b.id = "tray_b".into();
        b.instance = 2;
        let mut c = a.clone();
        c.id = "tray_c".into();
        c.instance = 3;
        a.instance = 1;
        let order: Vec<String> = tray::ordered(&ctx, vec![&a, &b, &c]).iter().map(|e| e.id.clone()).collect();
        assert_eq!(order, ["tray_b", "tray_c", "tray_a"], "the dragged chicklet moved to the last slot");
        // the order persists with the layout
        let saved: Vec<String> = ctx
            .data_mut(|d| d.get_persisted::<Vec<String>>(egui::Id::unique("window_tray_order")))
            .expect("saved order");
        assert_eq!(saved, ["tray_b", "tray_c", "tray_a"]);
    }

    /// The preview card: a click on it brings its window front (the dock's
    /// rule), and its close cross closes the window through the same close
    /// request as the chicklet menu, leaving the other window open.
    #[test]
    fn the_preview_card_brings_its_window_front_and_closes_it() {
        use crate::ui::widgets::{Floater, tray};
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 700.0));
        let anchor = Rect::from_min_size(Pos2::new(400.0, 620.0), Vec2::new(34.0, 34.0));
        let cached = tray::Cached {
            shapes: std::sync::Arc::new(Vec::new()),
            rect: Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0)),
        };
        let layout = tray::preview_layout(anchor, cached.rect, screen);
        let close_at = Pos2::new(layout.card.right() - 16.0, layout.card.top() + 13.0);
        let body_at = layout.thumb.center();
        let mut open_a = true;
        let mut open_b = true;
        let frame = |events: Vec<egui::Event>, open_a: &mut bool, open_b: &mut bool| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ui| {
                    Floater::new("preview_a", "Preview A", Pos2::new(40.0, 40.0), Vec2::new(200.0, 120.0)).show(
                        ui.ctx(),
                        &p,
                        open_a,
                        |_| {},
                    );
                    Floater::new("preview_b", "Preview B", Pos2::new(300.0, 40.0), Vec2::new(200.0, 120.0)).show(
                        ui.ctx(),
                        &p,
                        open_b,
                        |_| {},
                    );
                    let entry = tray::Entry {
                        id: "preview_a".into(),
                        title: "Preview A".into(),
                        minimized: true,
                        compact: false,
                        headless: false,
                        closable: true,
                        attention: false,
                        badge: false,
                        instance: tray::instance_of(ui.ctx(), "preview_a").unwrap_or(0),
                    };
                    tray_preview_card(
                        ui,
                        &p,
                        &icons,
                        &entry,
                        anchor,
                        &cached,
                        tray::PreviewSide::Above,
                        Id::unique("window_tray_preview"),
                    );
                },
            );
            let has_text = |text| {
                out.shapes
                    .iter()
                    .any(|shape| matches!(&shape.shape, egui::Shape::Text(rendered) if rendered.galley.text() == text))
            };
            assert!(!has_text(aurora_i18n::tr!("window-tray-minimized")));
            out.textures_delta.clear();
        };
        let click = |at: Pos2, open_a: &mut bool, open_b: &mut bool| {
            let event = |pressed| {
                vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::default(),
                    },
                ]
            };
            frame(event(true), open_a, open_b);
            frame(event(false), open_a, open_b);
            for _ in 0..2 {
                frame(vec![], open_a, open_b);
            }
        };
        for _ in 0..3 {
            frame(vec![], &mut open_a, &mut open_b);
        }
        assert_eq!(tray::front_floater(&ctx).as_deref(), Some("preview_b"), "B is drawn last, in front");
        click(body_at, &mut open_a, &mut open_b);
        assert_eq!(
            tray::front_floater(&ctx).as_deref(),
            Some("preview_a"),
            "the card's click brought its window front"
        );
        click(close_at, &mut open_a, &mut open_b);
        assert!(!open_a, "the preview card's close cross closed the window");
        assert!(open_b, "the other window stays open");
    }

    /// The chicklet's right-click menu: Restore brings a covered or minimized
    /// window front, Minimize reduces it, Close follows the window's own
    /// cross, and Close others closes the other closable tray windows only,
    /// each action dropped once its window instance has changed.
    #[test]
    fn tray_context_menu_restores_minimizes_closes_and_closes_others() {
        use crate::ui::widgets::{Floater, tray};
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let mut open_a = true;
        let mut open_b = true;
        let mut open_c = true;
        let geo = Geometry {
            chat: Rect::NOTHING,
            dock: Rect::NOTHING,
            thumbs: Rect::NOTHING,
            tray: Rect::from_min_size(Pos2::new(600.0, 500.0), Vec2::new(PAD * 2.0 + 3.0 * 34.0 + 2.0 * GAP, 42.0)),
            button: 34.0,
            height: 42.0,
            widths: Vec::new(),
            tray_bottom: true,
            tray_vertical: false,
            tray_cell: None,
        };
        let center = |i: usize| {
            let inner = geo.tray.shrink2(Vec2::new(PAD, V_PAD));
            Pos2::new(inner.left() + i as f32 * (34.0 + GAP) + 17.0, inner.top() + 17.0)
        };
        let frame = |events: Vec<egui::Event>, open_a: &mut bool, open_b: &mut bool, open_c: &mut bool| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let make = |id: &str, title: &str, closable: bool| tray::Entry {
                        id: id.into(),
                        title: title.into(),
                        minimized: crate::ui::widgets::floater_minimized(ui.ctx(), id),
                        compact: false,
                        headless: false,
                        closable,
                        attention: false,
                        badge: false,
                        instance: tray::instance_of(ui.ctx(), id).unwrap_or(0),
                    };
                    let entry_a = make("tray_a", "Tray A", true);
                    let entry_b = make("tray_b", "Tray B", true);
                    let entry_c = make("tray_c", "Tray C", false);
                    let entries: Vec<&tray::Entry> = vec![&entry_a, &entry_b, &entry_c];
                    tray::publish(
                        ui.ctx(),
                        ["tray_a", "tray_b", "tray_c"].into_iter().map(egui::Id::unique).collect(),
                        false,
                    );
                    draw_tray(ui, &p, &icons, (&geo).into(), &TrayWindows::new(entries.clone()), false);
                    Floater::new("tray_a", "Tray A", Pos2::new(40.0, 40.0), Vec2::new(200.0, 120.0)).show(ui.ctx(), &p, open_a, |_| {});
                    Floater::new("tray_b", "Tray B", Pos2::new(300.0, 40.0), Vec2::new(200.0, 120.0)).show(ui.ctx(), &p, open_b, |_| {});
                    Floater::new("tray_c", "Tray C", Pos2::new(300.0, 200.0), Vec2::new(200.0, 120.0)).show(ui.ctx(), &p, open_c, |_| {});
                },
            );
            out.textures_delta.clear();
            out
        };
        let pointer = |pos: Pos2, button: egui::PointerButton, pressed: bool| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: egui::Modifiers::default(),
                },
            ]
        };
        let label = |out: &egui::FullOutput, text: &str| {
            out.shapes.iter().find_map(|cs| match &cs.shape {
                egui::Shape::Text(t) if t.galley.text() == text => Some(t.pos + t.galley.size() / 2.0),
                _ => None,
            })
        };
        // settle: the three windows record their instances, C drawn last
        for _ in 0..3 {
            frame(vec![], &mut open_a, &mut open_b, &mut open_c);
        }
        let right_click = |at: Pos2, open_a: &mut bool, open_b: &mut bool, open_c: &mut bool| {
            frame(pointer(at, egui::PointerButton::Secondary, true), open_a, open_b, open_c);
            frame(pointer(at, egui::PointerButton::Secondary, false), open_a, open_b, open_c);
            frame(vec![], open_a, open_b, open_c)
        };
        let click_label = |out: &egui::FullOutput, text: &str, open_a: &mut bool, open_b: &mut bool, open_c: &mut bool| {
            let at = label(out, text).unwrap_or_else(|| panic!("missing menu row {text}"));
            frame(pointer(at, egui::PointerButton::Primary, true), open_a, open_b, open_c);
            frame(pointer(at, egui::PointerButton::Primary, false), open_a, open_b, open_c);
            for _ in 0..2 {
                frame(vec![], open_a, open_b, open_c);
            }
        };
        // covered A: Restore brings it to the front
        let out = right_click(center(0), &mut open_a, &mut open_b, &mut open_c);
        click_label(&out, aurora_i18n::tr!("window-tray-restore"), &mut open_a, &mut open_b, &mut open_c);
        assert_eq!(
            tray::front_floater(&ctx).as_deref(),
            Some("tray_a"),
            "Restore raised the covered window"
        );
        // front A: Minimize reduces it into the tray
        let out = right_click(center(0), &mut open_a, &mut open_b, &mut open_c);
        click_label(
            &out,
            aurora_i18n::tr!("window-tray-minimize"),
            &mut open_a,
            &mut open_b,
            &mut open_c,
        );
        assert!(
            crate::ui::widgets::floater_minimized(&ctx, "tray_a"),
            "Minimize reduced the front window"
        );
        // minimized A: Restore expands it and brings it front
        let out = right_click(center(0), &mut open_a, &mut open_b, &mut open_c);
        click_label(&out, aurora_i18n::tr!("window-tray-restore"), &mut open_a, &mut open_b, &mut open_c);
        assert!(
            !crate::ui::widgets::floater_minimized(&ctx, "tray_a"),
            "Restore expanded the minimized window"
        );
        assert_eq!(tray::front_floater(&ctx).as_deref(), Some("tray_a"));
        // Close others on B closes A, never the non-closable C nor B itself
        let out = right_click(center(1), &mut open_a, &mut open_b, &mut open_c);
        click_label(
            &out,
            aurora_i18n::tr!("window-tray-close-others"),
            &mut open_a,
            &mut open_b,
            &mut open_c,
        );
        assert!(!open_a, "Close others closed the other closable window");
        assert!(open_b, "Close others kept the window it was asked on");
        assert!(open_c, "Close others kept the window without a close cross");
        // Close on B closes B
        let out = right_click(center(1), &mut open_a, &mut open_b, &mut open_c);
        click_label(&out, aurora_i18n::tr!("common-close"), &mut open_a, &mut open_b, &mut open_c);
        assert!(!open_b, "Close closed the window");
        // C has no close cross: its menu offers Close others but no Close
        let out = right_click(center(2), &mut open_a, &mut open_b, &mut open_c);
        assert!(
            label(&out, aurora_i18n::tr!("window-tray-close-others")).is_some(),
            "Close others is still offered"
        );
        assert!(
            label(&out, aurora_i18n::tr!("common-close")).is_none(),
            "no Close without a close cross"
        );
    }

    /// Suppression follows painting: a tray clipped to not one slot paints
    /// nothing, the dock publishes an empty set for it, and the minimized
    /// window's floating title bar draws again that very frame.
    #[test]
    fn a_clipped_tray_paints_nothing_and_the_title_bar_stays() {
        use crate::ui::widgets::{Floater, tray};
        let ctx = egui::Context::default();
        ctx.options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let entry = tray::Entry {
            id: "tray_a".into(),
            title: "Tray A".into(),
            minimized: true,
            compact: false,
            headless: false,
            closable: true,
            attention: false,
            badge: false,
            instance: 0,
        };
        let entries: Vec<&tray::Entry> = vec![&entry];
        let geo = |left: f32| Geometry {
            chat: Rect::NOTHING,
            dock: Rect::NOTHING,
            thumbs: Rect::NOTHING,
            tray: Rect::from_min_size(Pos2::new(left, 500.0), Vec2::new(PAD * 2.0 + 34.0, 42.0)),
            button: 34.0,
            height: 42.0,
            widths: Vec::new(),
            tray_bottom: true,
            tray_vertical: false,
            tray_cell: None,
        };
        let mut open = true;
        let frame = |left: f32, open: &mut bool| -> (bool, bool) {
            let mut painted = false;
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
                    ..Default::default()
                },
                |ui| {
                    painted = TrayWindows::new(entries.clone()).show(ui, &p, &icons, (&geo(left)).into(), !left.is_finite(), true);
                    Floater::new("tray_a", "Tray A", Pos2::new(40.0, 40.0), Vec2::new(200.0, 120.0)).show(ui.ctx(), &p, open, |_| {});
                },
            );
            out.textures_delta.clear();
            let bar_drawn = ctx.memory(|m| {
                m.layer_ids()
                    .any(|layer| layer.id == egui::Id::unique("tray_a") && m.areas().is_visible(&layer))
            });
            (painted, bar_drawn)
        };
        // expanded first, so the window has a frame to minimize from
        // Give the floater an area before the tray first appears.
        frame(f32::INFINITY, &mut open);
        frame(f32::INFINITY, &mut open);
        crate::ui::widgets::minimize_floater(&ctx, "tray_a");
        let (painted, bar) = frame(600.0, &mut open);
        assert!(!painted && bar, "an invisible sizing pass keeps the title bar");
        let (painted, bar) = frame(795.0, &mut open);
        assert!(!painted && bar, "a clipped slot cannot replace the title bar");
        assert!(crate::ui::widgets::floater_minimized(&ctx, "tray_a"));
        let (painted, bar) = frame(600.0, &mut open);
        assert!(painted && !bar, "a reachable slot replaces the title bar");
    }

    /// A suppressed tray window never registers with Ctrl+W: while its
    /// chicklet stands in for it, the key closes the window behind it,
    /// not the invisible one.
    #[test]
    fn a_suppressed_tray_window_never_answers_ctrl_w() {
        use crate::ui::widgets::{Floater, tray};
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let mut open_a = true;
        let mut open_b = true;
        let frame = |events: Vec<egui::Event>, open_a: &mut bool, open_b: &mut bool| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    crate::ui::close_key::begin(ui.ctx());
                    tray::publish(ui.ctx(), [egui::Id::unique("tray_a")].into_iter().collect(), true);
                    Floater::new("tray_a", "Tray A", Pos2::new(40.0, 40.0), Vec2::new(200.0, 120.0)).show(ui.ctx(), &p, open_a, |_| {});
                    Floater::new("tray_b", "Tray B", Pos2::new(300.0, 40.0), Vec2::new(200.0, 120.0)).show(ui.ctx(), &p, open_b, |_| {});
                },
            );
            out.textures_delta.clear();
        };
        // both expanded first, so both stand registered with the close key
        frame(vec![], &mut open_a, &mut open_b);
        crate::ui::widgets::minimize_floater(&ctx, "tray_a");
        // A suppressed now: it draws nothing and registers nothing
        frame(vec![], &mut open_a, &mut open_b);
        assert!(open_a && open_b, "nothing asked to close yet");
        // Ctrl+W: B, the last registered window, closes; A stays open in its tray
        frame(
            vec![egui::Event::Key {
                key: egui::Key::W,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }],
            &mut open_a,
            &mut open_b,
        );
        assert!(open_a, "the invisible tray window did not answer Ctrl+W");
        assert!(!open_b, "Ctrl+W closed the window behind it");
        // Ctrl+Shift+W closes every window, the suppressed one included:
        // it stays registered as an extra, for Close All only. The W of
        // Ctrl+W comes up first, or the second press reads as a repeat.
        open_b = true;
        frame(
            vec![egui::Event::Key {
                key: egui::Key::W,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }],
            &mut open_a,
            &mut open_b,
        );
        frame(
            vec![egui::Event::Key {
                key: egui::Key::W,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
            }],
            &mut open_a,
            &mut open_b,
        );
        assert!(!open_a, "Close All took the suppressed window too");
        assert!(!open_b, "and the window behind it");
    }

    /// The keyboard path over the chicklets: Tab reaches the first one
    /// (with its focus ring), Space and Enter activate it exactly as a
    /// mouse click does (covered raises, frontmost minimizes, minimized
    /// restores), and the arrow keys move between the chicklets.
    #[test]
    fn tray_chicklets_take_keyboard_focus_and_arrows() {
        use crate::ui::widgets::{Floater, tray};
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let mut open_a = true;
        let mut open_b = true;
        let entry = |id: &str, title: &str, instance: u64| tray::Entry {
            id: id.into(),
            title: title.into(),
            minimized: false,
            compact: false,
            headless: false,
            closable: true,
            attention: false,
            badge: false,
            instance,
        };
        let entry_a = entry("tray_a", "Tray A", 1);
        let entry_b = entry("tray_b", "Tray B", 2);
        let entries: Vec<&tray::Entry> = vec![&entry_a, &entry_b];
        let geo = Geometry {
            chat: Rect::NOTHING,
            dock: Rect::NOTHING,
            thumbs: Rect::NOTHING,
            tray: Rect::from_min_size(Pos2::new(600.0, 500.0), Vec2::new(PAD * 2.0 + 2.0 * 34.0 + GAP, 42.0)),
            button: 34.0,
            height: 42.0,
            widths: Vec::new(),
            tray_bottom: true,
            tray_vertical: false,
            tray_cell: None,
        };
        let frame = |events: Vec<egui::Event>, open_a: &mut bool, open_b: &mut bool| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    tray::publish(
                        ui.ctx(),
                        [egui::Id::unique("tray_a"), egui::Id::unique("tray_b")].into_iter().collect(),
                        true,
                    );
                    draw_tray(ui, &p, &icons, (&geo).into(), &TrayWindows::new(entries.clone()), false);
                    Floater::new("tray_a", "Tray A", Pos2::new(40.0, 40.0), Vec2::new(200.0, 120.0)).show(ui.ctx(), &p, open_a, |_| {});
                    Floater::new("tray_b", "Tray B", Pos2::new(300.0, 40.0), Vec2::new(200.0, 120.0)).show(ui.ctx(), &p, open_b, |_| {});
                },
            );
            out.textures_delta.clear();
            out.shapes
        };
        let key = |k: egui::Key, pressed: bool| egui::Event::Key {
            key: k,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::default(),
        };
        let tap = |k: egui::Key, open_a: &mut bool, open_b: &mut bool| {
            frame(vec![key(k, true)], open_a, open_b);
            frame(vec![key(k, false)], open_a, open_b);
        };
        let focused = || ctx.memory(|m| m.focused());
        let id_a = egui::Id::unique(("window_tray", "tray_a"));
        let id_b = egui::Id::unique(("window_tray", "tray_b"));
        // settle, so the slots stand in egui's focus order
        frame(vec![], &mut open_a, &mut open_b);
        frame(vec![], &mut open_a, &mut open_b);
        // Tab reaches the first chicklet, and its ring paints
        tap(egui::Key::Tab, &mut open_a, &mut open_b);
        assert_eq!(focused(), Some(id_a), "Tab lands on the first chicklet");
        let shapes = frame(vec![], &mut open_a, &mut open_b);
        let ring = shapes
            .iter()
            .any(|clipped| matches!(&clipped.shape, egui::Shape::Rect(r) if r.stroke.width == 1.5 && r.stroke.color == p.violet_light));
        assert!(ring, "the focused chicklet draws its focus ring");
        // Space on the covered A raises it, as a click does. egui fires
        // the keyboard click on the press, and only there: the release
        // must not fire again. The tray's own front determination, not
        // floater_is_front: the focused chicklet's tooltip layer stands
        // over every floater.
        frame(vec![key(egui::Key::Space, true)], &mut open_a, &mut open_b);
        assert_eq!(
            tray::front_floater(&ctx).as_deref(),
            Some("tray_a"),
            "Space pressed raised the covered window"
        );
        frame(vec![key(egui::Key::Space, false)], &mut open_a, &mut open_b);
        frame(vec![], &mut open_a, &mut open_b);
        assert_eq!(
            tray::front_floater(&ctx).as_deref(),
            Some("tray_a"),
            "the release does not fire again"
        );
        // Enter on the frontmost A minimizes it
        tap(egui::Key::Enter, &mut open_a, &mut open_b);
        frame(vec![], &mut open_a, &mut open_b);
        assert!(
            crate::ui::widgets::floater_minimized(&ctx, "tray_a"),
            "Enter minimized the frontmost window"
        );
        // Right moves to B, and Space minimizes it too (frontmost now)
        tap(egui::Key::ArrowRight, &mut open_a, &mut open_b);
        assert_eq!(focused(), Some(id_b), "Right moved to the second chicklet");
        tap(egui::Key::Space, &mut open_a, &mut open_b);
        frame(vec![], &mut open_a, &mut open_b);
        assert!(
            crate::ui::widgets::floater_minimized(&ctx, "tray_b"),
            "Space minimized B from the keyboard"
        );
        // Left returns to A, and Enter restores the minimized window
        tap(egui::Key::ArrowLeft, &mut open_a, &mut open_b);
        assert_eq!(focused(), Some(id_a), "Left moved back to the first chicklet");
        tap(egui::Key::Enter, &mut open_a, &mut open_b);
        frame(vec![], &mut open_a, &mut open_b);
        assert!(
            !crate::ui::widgets::floater_minimized(&ctx, "tray_a"),
            "Enter restored the minimized window"
        );
        assert_eq!(tray::front_floater(&ctx).as_deref(), Some("tray_a"), "and brought it front");
    }

    fn screen(w: f32) -> Rect {
        Rect::from_min_size(Pos2::ZERO, Vec2::new(w, w * 9.0 / 16.0))
    }

    /// The mockup's dock: 17 buttons (Speak among them) centred on the
    /// screen, 34 px buttons (32 at 1280), the chat island 380 px (300).
    #[test]
    fn the_dock_is_centred_after_the_chat_island() {
        for (w, chat_w, button) in [(1280.0, 300.0, 32.0), (1536.0, 380.0, 34.0), (1920.0, 380.0, 34.0)] {
            let s = screen(w);
            let g = geometry(s, 0.0, 17, true);
            assert_eq!(g.chat.width(), chat_w);
            assert_eq!(g.button, button);
            assert_eq!(g.chat.left(), MARGIN);
            assert_eq!(g.chat.bottom(), s.bottom() - MARGIN);
            assert_eq!(g.dock.bottom(), s.bottom() - MARGIN);
            assert_eq!(g.dock.height(), button + V_PAD * 2.0);
            assert_eq!(g.chat.height(), g.dock.height());
            assert!((g.dock.center().x - s.center().x).abs() <= 1.0, "{w}: dock {:?}", g.dock);
            assert!(g.dock.left() >= g.chat.right() + AFTER_CHAT);
            assert_eq!(g.dock.width(), PAD * 2.0 + 16.0 * button + DOCK_MIC_W + GAP * 16.0);
        }
    }

    /// A wide chat island pushes the dock right; the dock never leaves the
    /// screen: its buttons narrow, then the chat island gives way.
    #[test]
    fn the_dock_stays_on_screen() {
        let s = screen(1280.0);
        let g = geometry(s, 700.0, 17, true);
        assert_eq!(g.chat.width(), 700.0);
        assert_eq!(g.dock.left(), g.chat.right() + AFTER_CHAT);
        assert!(g.dock.right() <= s.right() - MARGIN);
        assert_eq!(g.button, MIN_BUTTON);
        let g = geometry(s, 2000.0, 30, true);
        assert!(g.dock.right() <= s.right() - MARGIN + 0.5, "{:?}", g);
        assert!(g.chat.width() >= MIN_CHAT);
        // an empty dock keeps a slot to drop a button on
        let g = geometry(s, 0.0, 0, false);
        assert_eq!(g.dock.width(), PAD * 2.0 + g.button);
    }

    /// The chat island and the dock share their top and their bottom (the
    /// human's rule), at the three widths, with the full or the reduced
    /// buttons and a widened chat island; Speak stays within them.
    #[test]
    fn the_chat_island_and_the_dock_share_their_top_and_bottom() {
        for w in [1280.0, 1536.0, 1920.0] {
            for (chat, buttons) in [(0.0, 18), (700.0, 18), (0.0, 30), (900.0, 24)] {
                let g = geometry(screen(w), chat, buttons, true);
                let case = format!("{w} chat {chat} buttons {buttons}: {g:?}");
                assert!((g.chat.top() - g.dock.top()).abs() <= 0.5, "{case}");
                assert!((g.chat.bottom() - g.dock.bottom()).abs() <= 0.5, "{case}");
                assert!([32.0, 34.0, MIN_BUTTON].contains(&g.button), "{case}");
                assert_eq!(g.height, g.button + V_PAD * 2.0, "{case}");
            }
        }
        // the frame's Speak button, within the dock's buttons' row
        let mut bench = Bench::shown();
        bench.frame(vec![]);
        let speak = bench
            .ctx
            .data(|d| d.get_temp::<Rect>(Id::unique("dock_speak_rect")))
            .expect("the dock's Speak button");
        let layout = crate::ui::skin::Layout::default();
        let docked = super::DockLayout::default().of(&layout, false).toolbar.len();
        let g = geometry(screen(1536.0), 0.0, docked, true);
        assert!(
            speak.top() >= g.dock.top() + V_PAD - 0.5 && speak.bottom() <= g.dock.bottom() - V_PAD + 0.5,
            "{speak:?} {g:?}"
        );
        assert_eq!(speak.height(), g.button);
    }

    #[test]
    fn paragraph_chat_grows_upwards_and_keeps_toolbar_on_its_baseline() {
        let mut bench = Bench::shown();
        // Area sizing precedes the editor's first height measurement, which
        // its parent applies on the next frame. Capture a settled baseline.
        for _ in 0..20 {
            bench.frame(vec![]);
        }
        let field = crate::ui::chat::bar_input_id();
        let before = bench.ctx.read_response(field).unwrap().interact_rect;
        let background = |bench: &Bench| {
            let center = bench.ctx.read_response(field).unwrap().interact_rect.center();
            let fill = crate::theme::Theme::default().palette().field;
            bench
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.fill == fill && r.rect.contains(center) => Some(r.rect),
                    _ => None,
                })
                .expect("the chat field's background")
        };
        let anchored = background(&bench);
        let speak = || Id::unique("dock_speak_rect");
        let toolbar = bench.ctx.data(|d| d.get_temp::<Rect>(speak())).unwrap();
        bench.chat.input = "one 🙂\ntwo\nthree\nfour\nfive\nsix".into();
        // Measure after the scrollbar's appearance animation settles.
        for _ in 0..20 {
            bench.frame(vec![]);
        }
        let expanded = bench.ctx.read_response(field).unwrap().interact_rect;
        assert!(expanded.top() < before.top() - 10.0, "{before:?} -> {expanded:?}");
        // The short editor is vertically centred inside the field. Compare
        // its background's anchor, rather than the text's interaction rect.
        assert!((background(&bench).bottom() - anchored.bottom()).abs() < 0.5);
        assert!(expanded.height() <= 100.0);
        assert_eq!(bench.ctx.data(|d| d.get_temp::<Rect>(speak())).unwrap(), toolbar);
        for _ in 0..30 {
            bench.frame(vec![]);
        }
        assert_eq!(bench.ctx.read_response(field).unwrap().interact_rect, expanded);
        bench.chat.input.clear();
        // Let the scrollbar's disappearance animation settle as well.
        for _ in 0..20 {
            bench.frame(vec![]);
        }
        assert_eq!(bench.ctx.read_response(field).unwrap().interact_rect, before);
    }

    /// One viewer frame of the bottom islands on a 1536 × 864 screen.
    struct Bench {
        ctx: egui::Context,
        panels: Panels,
        chat: crate::ui::chat::ChatUi,
        width: f32,
        toolbar: crate::ui::toolbar::ToolbarUi,
        unread: usize,
        latest: Option<uuid::Uuid>,
        /// The Conversations button's flash given to the frame.
        flash: f32,
        /// What the last frame painted.
        shapes: Vec<egui::epaint::ClippedShape>,
        /// A saved dock (None: the skin's, through DockLayout like the app).
        buttons: Option<Vec<crate::ui::skin::ToolButton>>,
        left: Vec<crate::ui::skin::ToolButton>,
        right: Vec<crate::ui::skin::ToolButton>,
    }

    impl Bench {
        fn new() -> Self {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            Bench {
                ctx,
                panels: Panels::from_settings(&crate::settings::Settings::default()),
                chat: Default::default(),
                width: 0.0,
                toolbar: Default::default(),
                unread: 0,
                latest: None,
                flash: 0.0,
                shapes: Vec::new(),
                buttons: None,
                left: Vec::new(),
                right: Vec::new(),
            }
        }

        /// The islands are egui areas: shown from their second frame on.
        fn shown() -> Self {
            let mut bench = Self::new();
            bench.frame(vec![]);
            bench.frame(vec![]);
            bench
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> (Option<crate::ui::chat::OutgoingChat>, f32, bool) {
            let p = crate::theme::Theme::default().palette();
            let skin = crate::ui::skin::Layout::default();
            // Same as app.rs: the default dock leaves Conversations to the
            // island unless the chat bar is autohidden.
            let layout = DockLayout::default().of(&skin, self.chat.bar_mode.hides()).clone();
            let settings = crate::ui::toolbar::ToolbarSettings {
                buttons: self.buttons.clone(),
                left: self.left.clone(),
                right: self.right.clone(),
                ..Default::default()
            };
            let view = super::super::favorites::View::default();
            let row = Row {
                unread: self.unread,
                latest_unread: self.latest,
                flash: self.flash,
                flying: false,
                seated: false,
                mouselook: false,
                ao_active: false,
                locked: false,
                favorites: &view,
                bar: crate::ui::toolbar::Bar::Bottom,
                style: Style::default(),
                editing: false,
                floating: false,
            };
            let mut result = (None, 0.0, false);
            let mut output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen(1536.0)),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let (out, _, top, set) = bottom(
                        ui,
                        &p,
                        &Icons::default(),
                        &layout,
                        &mut self.toolbar,
                        &settings,
                        &mut self.panels,
                        &mut self.chat,
                        &crate::gestures::Manager::default(),
                        None,
                        &row,
                        &mut self.width,
                        &mut MicButton::default(),
                        true,
                        true,
                        uuid::Uuid::nil(),
                    );
                    result = (out, top, set);
                },
            );
            output.textures_delta.clear();
            self.shapes = output.shapes;
            result
        }

        /// Where the text `label` was painted in the last frame.
        fn text_rect(&self, label: &str) -> Option<Rect> {
            fn find(shape: &egui::epaint::Shape, label: &str) -> Option<Rect> {
                match shape {
                    egui::epaint::Shape::Text(t) if t.galley.text() == label => Some(Rect::from_min_size(t.pos, t.galley.size())),
                    egui::epaint::Shape::Vec(v) => v.iter().find_map(|s| find(s, label)),
                    _ => None,
                }
            }
            self.shapes.iter().find_map(|s| find(&s.shape, label))
        }

        /// A click of `button` at `pos`, then a frame for what it opened.
        fn click(&mut self, pos: Pos2, button: egui::PointerButton) {
            let press = |pressed| egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: Default::default(),
            };
            self.frame(vec![egui::Event::PointerMoved(pos), press(true)]);
            self.frame(vec![press(false)]);
            self.frame(vec![]);
            self.frame(vec![]);
        }
    }

    /// The chat island's Conversations button wears the minimized bar's
    /// mark while it flashes. Its right click opens the window, or leaves
    /// nearby chat out of the flash (the app keeps the choice).
    #[test]
    fn the_conversations_button_menu_opens_the_window_and_leaves_nearby_chat_out() {
        let mut bench = Bench::shown();
        // the window closed: what the button opens is put away
        bench.panels.chat = false;
        bench.flash = 0.3;
        bench.frame(vec![]);
        let button = bench.ctx.read_response(Id::unique("chat_island_open")).expect("the button").rect;
        let stroke = bench.shapes.iter().any(|s| {
            matches!(&s.shape, egui::epaint::Shape::Rect(r) if r.rect.intersects(button) && (r.stroke.width - (1.5 + 4.0 * 0.3)).abs() < 1e-3)
        });
        assert!(stroke, "the flash's outline, as on the minimized bar");
        bench.flash = 0.0;
        bench.chat.flash_nearby = true;
        bench.click(button.center(), egui::PointerButton::Secondary);
        let off = bench
            .text_rect(aurora_i18n::tr!("ui-bars-conversations-no-nearby-flash"))
            .expect("the nearby chat row");
        bench.click(off.center(), egui::PointerButton::Primary);
        assert_eq!(bench.chat.button_menu.take(), Some(crate::ui::chat::ButtonMenu::NearbyFlash(false)));
        assert!(!bench.panels.chat);
        bench.chat.has_open_ims = true;
        bench.click(button.center(), egui::PointerButton::Secondary);
        let close_all = bench
            .text_rect(aurora_i18n::tr!("ui-chat-close-all-ims"))
            .expect("the close all row");
        bench.click(close_all.center(), egui::PointerButton::Primary);
        assert_eq!(bench.chat.button_menu.take(), Some(crate::ui::chat::ButtonMenu::CloseAll));
        assert!(!bench.panels.chat, "closing IMs does not open their window");
        bench.click(button.center(), egui::PointerButton::Secondary);
        let open = bench
            .text_rect(aurora_i18n::tr!("ui-bars-conversations-open"))
            .expect("the open row");
        bench.click(open.center(), egui::PointerButton::Primary);
        assert!(bench.panels.chat, "the window opened");
        assert_eq!(bench.chat.button_menu, None, "handled by the button");
    }

    fn key(key: egui::Key, pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        }
    }

    /// The island's field is the chat bar's: Enter says, the Shout key set
    /// (Ctrl+Enter here) shouts,
    /// `/5` picks the channel, and the islands keep the 56 px of the dock.
    #[test]
    fn the_chat_island_says_and_shouts_like_the_chat_bar() {
        let mut bench = Bench::shown();
        bench.chat.focus_request = true;
        let (_, top, _) = bench.frame(vec![]);
        assert_eq!(top, 864.0 - geometry(screen(1536.0), 0.0, 17, true).reserved());
        bench.frame(vec![egui::Event::Text("hello".into())]);
        let (out, _, _) = bench.frame(vec![key(egui::Key::Enter, true, egui::Modifiers::NONE)]);
        let out = out.expect("said");
        assert_eq!((out.message.as_str(), out.channel), ("hello", 0));
        assert_eq!(out.chat_type, aurora_net::ChatType::Normal);
        assert!(bench.chat.input.is_empty());
        bench.chat.focus_request = true;
        bench.frame(vec![]);
        bench.frame(vec![egui::Event::Text("/5 loud".into())]);
        crate::ui::chat::shortcuts::publish(&bench.ctx, &crate::ui::chat::shortcuts::ctrl_enter_shout());
        let (out, _, _) = bench.frame(vec![
            egui::Event::ModifiersChanged(egui::Modifiers::CTRL),
            key(egui::Key::Enter, true, egui::Modifiers::CTRL),
        ]);
        let out = out.expect("shouted");
        assert_eq!((out.message.as_str(), out.channel), ("loud", 5));
        assert_eq!(out.chat_type, aurora_net::ChatType::Shout);
    }

    /// The Enter that starts the chat (the viewer's shortcut, in the same
    /// frame as its request) gives the field the keyboard: it is not taken
    /// as Enter on an empty bar, which hands the keyboard back to the world.
    #[test]
    fn the_enter_that_starts_the_chat_keeps_the_keyboard() {
        let mut bench = Bench::shown();
        bench.frame(vec![]);
        bench.chat.focus_request = true;
        bench.frame(vec![key(egui::Key::Enter, true, egui::Modifiers::NONE)]);
        bench.frame(vec![]);
        assert!(bench.chat.has_focus);
        bench.frame(vec![egui::Event::Text("hi".into())]);
        assert_eq!(bench.chat.input, "hi");
        // Enter on the empty bar still returns to the world
        bench.chat.input.clear();
        bench.frame(vec![key(egui::Key::Enter, true, egui::Modifiers::NONE)]);
        bench.frame(vec![]);
        assert!(!bench.chat.has_focus);
    }

    #[test]
    fn gesture_chat_focuses_the_bar_and_preserves_its_draft() {
        let slash = winit::keyboard::Key::Character("/".into());
        let code = winit::keyboard::KeyCode::NumpadDivide;
        let mods = crate::keybinds::Mods::default();
        for draft in ["", "a draft with é", "/5 pending", " "] {
            let mut bench = Bench::shown();
            bench.chat.input = draft.into();
            crate::ui::chat::cursor_to_end(&bench.ctx, crate::ui::chat::bar_input_id(), draft);
            let im = uuid::Uuid::from_u128(100);
            bench.chat.selected = Some(im);
            *bench.chat.draft_mut(Some(im)) = "an IM draft".into();
            *bench.chat.draft_mut(None) = "the nearby conversation draft".into();
            assert!(bench.chat.gesture_key(&bench.ctx, &slash, code, true, mods));
            assert!(!bench.chat.focus_request);
            bench.frame(vec![
                key(egui::Key::Slash, true, egui::Modifiers::NONE),
                egui::Event::Text("/".into()),
            ]);
            assert_eq!(bench.chat.input, draft);
            assert!(bench.chat.gesture_key(&bench.ctx, &slash, code, false, mods));
            // The native action runs on release; the press's text already
            // passed through egui without the bar owning the keyboard.
            bench.frame(vec![key(egui::Key::Slash, false, egui::Modifiers::NONE)]);
            bench.frame(vec![]);
            assert!(bench.chat.has_focus);
            let expected = if draft.is_empty() { "/" } else { draft };
            assert_eq!(bench.chat.input, expected);
            assert_eq!(bench.chat.selected, Some(im));
            assert_eq!(bench.chat.draft_mut(Some(im)), "an IM draft");
            assert_eq!(bench.chat.draft_mut(None), "the nearby conversation draft");
            // With the caret at the end, a channel command remains ready.
            bench.frame(vec![egui::Event::Text("hello".into())]);
            assert_eq!(bench.chat.input, format!("{expected}hello"));
            let (sent, _, _) = bench.frame(vec![key(egui::Key::Enter, true, egui::Modifiers::NONE)]);
            let sent = sent.expect("the command is ready to send");
            if draft == "/5 pending" {
                assert_eq!((sent.channel, sent.message.as_str()), (5, "pendinghello"));
            } else {
                assert_eq!(sent.channel, 0);
                assert_eq!(sent.message, format!("{expected}hello").trim());
            }
            bench.frame(vec![]);
            bench.chat.input = "réserve".into();
            crate::ui::chat::cursor_to_end(&bench.ctx, crate::ui::chat::bar_input_id(), "r");
            assert!(bench.chat.gesture_key(&bench.ctx, &slash, code, true, mods));
            assert!(bench.chat.gesture_key(&bench.ctx, &slash, code, false, mods));
            bench.frame(vec![]);
            bench.frame(vec![egui::Event::Text("X".into())]);
            assert_eq!(bench.chat.input, "rXéserve", "an existing draft keeps its caret");
        }
    }

    /// With "keep the chat bar active" (`keep_focus`): a message sent leaves
    /// the field with the keyboard, and Enter on the empty field leaves it
    /// there too. Escape gives it back to the world. Off, a message sent
    /// lets the keyboard go, as before.
    #[test]
    fn the_chat_bar_can_keep_the_keyboard_after_sending() {
        let mut bench = Bench::shown();
        bench.chat.keep_focus = true;
        bench.chat.focus_request = true;
        bench.frame(vec![]);
        bench.frame(vec![egui::Event::Text("one".into())]);
        let (out, _, _) = bench.frame(vec![key(egui::Key::Enter, true, egui::Modifiers::NONE)]);
        assert_eq!(out.expect("sent").message, "one");
        bench.frame(vec![]);
        bench.frame(vec![]);
        assert!(bench.chat.has_focus, "the bar kept the keyboard after sending");
        // the next message goes straight in
        bench.frame(vec![egui::Event::Text("two".into())]);
        assert_eq!(bench.chat.input, "two");
        let (out, _, _) = bench.frame(vec![key(egui::Key::Enter, true, egui::Modifiers::NONE)]);
        assert_eq!(out.expect("sent").message, "two");
        bench.frame(vec![]);
        bench.frame(vec![]);
        assert!(bench.chat.has_focus);
        // Enter on the empty bar keeps it (CloseChatOnReturn off).
        let (out, _, _) = bench.frame(vec![key(egui::Key::Enter, true, egui::Modifiers::NONE)]);
        assert!(out.is_none());
        bench.frame(vec![]);
        assert!(bench.chat.has_focus, "Enter on the empty bar kept the keyboard");
        // Escape still leaves
        bench.frame(vec![key(egui::Key::Escape, true, egui::Modifiers::NONE)]);
        bench.frame(vec![]);
        assert!(!bench.chat.has_focus, "Escape let the keyboard go");
        // the viewer's Enter shortcut asks for the bar again
        bench.chat.focus_request = true;
        bench.frame(vec![key(egui::Key::Enter, true, egui::Modifiers::NONE)]);
        bench.frame(vec![]);
        assert!(bench.chat.has_focus, "the next Enter took the bar again");

        // off: a message sent lets the keyboard go
        let mut bench = Bench::shown();
        bench.chat.focus_request = true;
        bench.frame(vec![]);
        bench.frame(vec![egui::Event::Text("three".into())]);
        let (out, _, _) = bench.frame(vec![key(egui::Key::Enter, true, egui::Modifiers::NONE)]);
        assert!(out.is_some());
        bench.frame(vec![]);
        bench.frame(vec![]);
        assert!(!bench.chat.has_focus, "off: the bar let the keyboard go after sending");
    }

    /// Keep-active on: the Enter after a sent line, on the empty bar, leaves
    /// the keyboard there. FSNearbyChatControl::autohide drops focus only
    /// when CloseChatOnReturn is on (indra/newview/fsnearbychatcontrol.cpp).
    #[test]
    fn an_empty_enter_keeps_the_bar_when_it_stays_active() {
        let mut bench = Bench::shown();
        bench.chat.keep_focus = true;
        bench.chat.focus_request = true;
        bench.frame(vec![]);
        bench.frame(vec![egui::Event::Text("one".into())]);
        let (out, _, _) = bench.frame(vec![key(egui::Key::Enter, true, egui::Modifiers::NONE)]);
        assert_eq!(out.expect("sent").message, "one");
        bench.frame(vec![]);
        bench.frame(vec![]);
        assert!(bench.chat.has_focus);
        let (out, _, _) = bench.frame(vec![key(egui::Key::Enter, true, egui::Modifiers::NONE)]);
        assert!(out.is_none());
        bench.frame(vec![]);
        assert!(bench.chat.has_focus, "the Enter after the message kept the bar");
    }

    /// Keep-active off: Text, Enter, Enter in one frame sends the line, and
    /// the second Enter takes the bar back (start-chat). Return is handled
    /// per key (LLViewerWindow::handleUnicodeChar).
    #[test]
    fn a_second_enter_in_the_same_frame_takes_the_bar_back() {
        let mut bench = Bench::shown();
        bench.chat.focus_request = true;
        bench.frame(vec![]);
        bench.frame(vec![]);
        assert!(bench.chat.has_focus);
        let (out, _, _) = bench.frame(vec![
            egui::Event::Text("one".into()),
            key(egui::Key::Enter, true, egui::Modifiers::NONE),
            key(egui::Key::Enter, true, egui::Modifiers::NONE),
        ]);
        assert_eq!(out.expect("sent").message, "one");
        bench.frame(vec![]);
        assert!(bench.chat.has_focus, "the second Enter took the bar back");
    }

    /// Letters after Enter in the same frame are the next line, not part of
    /// the one just sent.
    #[test]
    fn letters_after_enter_in_the_same_frame_stay_for_the_next_line() {
        let mut bench = Bench::shown();
        bench.chat.keep_focus = true;
        bench.chat.focus_request = true;
        bench.frame(vec![]);
        bench.frame(vec![]);
        assert!(bench.chat.has_focus);
        let (out, _, _) = bench.frame(vec![
            egui::Event::Text("one".into()),
            key(egui::Key::Enter, true, egui::Modifiers::NONE),
            egui::Event::Text("two".into()),
        ]);
        assert_eq!(out.expect("sent").message, "one");
        assert_eq!(bench.chat.input, "two");
        bench.frame(vec![]);
        assert!(bench.chat.has_focus);
    }

    #[test]
    fn a_paste_after_send_at_a_selection_is_kept_in_the_next_draft() {
        let mut bench = Bench::shown();
        bench.chat.keep_focus = true;
        bench.chat.focus_request = true;
        bench.frame(vec![]);
        bench.frame(vec![egui::Event::Text("public message".into())]);
        let id = crate::ui::chat::bar_input_id();
        let mut edit = egui::TextEdit::load_state(&bench.ctx, id).unwrap();
        let start = egui::text::CCursor::new(0);
        let end = egui::text::CCursor::new(6);
        edit.cursor.set_char_range(Some(egui::text::CCursorRange::two(start, end)));
        egui::TextEdit::store_state(&bench.ctx, id, edit);
        let enter = || key(egui::Key::Enter, true, egui::Modifiers::NONE);
        let (out, _, _) = bench.frame(vec![enter(), egui::Event::Paste("next message".into())]);
        assert_eq!(out.unwrap().message, "public message");
        assert_eq!(bench.chat.input, "next message");
        let (next, _, _) = bench.frame(vec![enter()]);
        assert_eq!(next.unwrap().message, "next message");
    }

    #[test]
    fn two_completed_lines_in_one_frame_are_sent_in_order() {
        let mut bench = Bench::shown();
        bench.chat.keep_focus = true;
        bench.chat.focus_request = true;
        bench.frame(vec![]);
        bench.frame(vec![]);
        let enter = || key(egui::Key::Enter, true, egui::Modifiers::NONE);
        let (first, _, _) = bench.frame(vec![
            egui::Event::Text("first".into()),
            enter(),
            egui::Event::Text("second".into()),
            enter(),
            egui::Event::Text("draft".into()),
        ]);
        assert_eq!(first.unwrap().message, "first");
        let (second, _, _) = bench.frame(vec![]);
        assert_eq!(second.unwrap().message, "second");
        assert_eq!(bench.chat.input, "draft");
        assert!(bench.frame(vec![]).0.is_none());
    }

    /// #1009: autohidden, the chat island shows only while the chat is used
    /// (Enter, a draft), without its button when the dock holds
    /// Conversations; Escape puts the draft away until Enter. A saved dock
    /// without Conversations keeps the island's button alone.
    #[test]
    fn the_autohidden_chat_island_shows_while_the_chat_is_used() {
        let hint = aurora_i18n::tr!("common-nearby-chat");
        let escape = || vec![key(egui::Key::Escape, true, egui::Modifiers::NONE)];
        let mut bench = Bench::new();
        bench.chat.bar_mode = crate::settings::ChatBar::WhenTyping;
        bench.frame(vec![]);
        bench.frame(vec![]);
        assert!(bench.text_rect(hint).is_none(), "out of use: no field");
        assert!(
            bench.ctx.read_response(Id::unique("chat_island_open")).is_none(),
            "the dock holds Conversations"
        );
        // Enter: the field, with the keyboard
        bench.chat.focus_request = true;
        bench.frame(vec![]);
        bench.frame(vec![]);
        assert!(bench.chat.has_focus, "the bar took the keyboard");
        assert!(bench.text_rect(hint).is_some(), "the field shows");
        assert!(
            bench.ctx.read_response(Id::unique("chat_island_open")).is_none(),
            "without its button"
        );
        bench.frame(vec![egui::Event::Text("draft".into())]);
        assert!(bench.frame(escape()).0.is_none());
        bench.frame(vec![]);
        assert!(!bench.chat.has_focus && !bench.chat.bar_shown() && !bench.chat.in_use());
        assert_eq!(bench.chat.input, "draft");
        bench.chat.start_chat(&bench.ctx, false, |_| false);
        assert!(bench.frame(vec![key(egui::Key::Enter, true, egui::Modifiers::NONE)]).0.is_none());
        bench.frame(vec![]);
        assert!(bench.chat.has_focus && bench.chat.bar_shown());
        assert_eq!(bench.chat.input, "draft");
        // empty, Escape also puts it away
        bench.chat.input.clear();
        bench.chat.focus_request = true;
        bench.frame(vec![]);
        bench.frame(escape());
        bench.frame(vec![]);
        bench.frame(vec![]);
        assert!(!bench.chat.bar_shown());
        assert!(bench.text_rect(hint).is_none(), "Escape put the bar away");

        // a saved dock without Conversations: the island's button alone
        let mut bench = Bench::new();
        bench.chat.bar_mode = crate::settings::ChatBar::WhenTyping;
        bench.buttons = Some(DockLayout::default().of(&crate::ui::skin::Layout::default(), false).toolbar.clone());
        bench.frame(vec![]);
        bench.frame(vec![]);
        assert!(bench.text_rect(hint).is_none());
        let button = bench
            .ctx
            .read_response(Id::unique("chat_island_open"))
            .expect("the button alone")
            .rect;
        assert!(button.right() < 2.0 * MARGIN + 2.0 * PAD + 40.0, "in the corner: {button:?}");
    }

    #[test]
    fn clicking_the_world_puts_away_the_draft_and_enter_restores_it() {
        let mut bench = Bench::new();
        bench.chat.bar_mode = crate::settings::ChatBar::WhenTyping;
        bench.chat.start_chat(&bench.ctx, false, |_| false);
        bench.frame(vec![]);
        bench.frame(vec![]);
        bench.frame(vec![egui::Event::Text("nearby draft".into())]);

        let field = crate::ui::chat::bar_input_id();
        let inside = bench.ctx.read_response(field).expect("nearby editor").rect.center();
        let outside = screen(1536.0).center();
        for pos in [inside, outside] {
            bench.frame(vec![egui::Event::PointerMoved(pos)]);
            let over_ui = crate::ui::widgets::pointer_over_ui(&bench.ctx, pos);
            assert_eq!(over_ui, pos == inside, "only the world takes the second press");
            if !over_ui {
                assert!(crate::app::release_world_keyboard(
                    &bench.ctx,
                    &mut bench.chat,
                    winit::event::MouseButton::Left
                ));
            }
            for pressed in [true, false] {
                let (out, _, _) = bench.frame(vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }]);
                assert!(out.is_none());
            }
            bench.frame(vec![]);
            assert_eq!(bench.chat.bar_shown(), pos == inside);
            assert_eq!(bench.chat.input, "nearby draft");
        }

        bench.chat.start_chat(&bench.ctx, false, |_| false);
        assert!(bench.frame(vec![key(egui::Key::Enter, true, egui::Modifiers::NONE)]).0.is_none());
        assert!(bench.chat.has_focus && bench.chat.bar_shown());
        assert_eq!(bench.chat.input, "nearby draft");
        assert!(bench.chat.draft_mut(None).is_empty());
    }

    /// #2993: Conversations on a side toolbar keeps the island's
    /// "Nearby chat and Conversations" button away in all three chat bar modes.
    #[test]
    fn conversations_on_a_side_toolbar_hides_the_island_button() {
        use crate::settings::ChatBar;
        use crate::ui::toolbar::Bar;

        let conv = crate::ui::skin::Layout::default()
            .toolbar
            .into_iter()
            .find(|b| b.command == "conversations")
            .expect("skin Conversations");
        let without = DockLayout::default().of(&crate::ui::skin::Layout::default(), false).toolbar.clone();
        for (side, bar_mode) in [
            (Bar::Left, ChatBar::Always),
            (Bar::Right, ChatBar::Always),
            (Bar::Left, ChatBar::WhenTyping),
            (Bar::Right, ChatBar::WhenTyping),
            (Bar::Left, ChatBar::ConversationsOnly),
            (Bar::Right, ChatBar::ConversationsOnly),
        ] {
            let mut bench = Bench::new();
            bench.chat.bar_mode = bar_mode;
            bench.buttons = Some(without.clone());
            match side {
                Bar::Left => bench.left = vec![conv.clone()],
                Bar::Right => bench.right = vec![conv.clone()],
                Bar::Bottom | Bar::Top => unreachable!(),
            }
            bench.chat.focus_request = bar_mode == ChatBar::Always;
            bench.frame(vec![]);
            bench.frame(vec![]);
            assert!(
                bench.ctx.read_response(Id::unique("chat_island_open")).is_none(),
                "Conversations on {side:?}, {bar_mode:?}: no island button"
            );
            assert_eq!(
                bench.text_rect(aurora_i18n::tr!("common-nearby-chat")).is_some(),
                bar_mode == ChatBar::Always,
                "nearby chat field on {side:?}, {bar_mode:?}"
            );
        }
    }

    /// The default dock keeps the skin's Conversations button while the
    /// chat bar is autohidden, and leaves it to the chat island otherwise.
    #[test]
    fn the_autohidden_chat_bar_gives_the_dock_its_conversations_button() {
        let skin = crate::ui::skin::Layout::default();
        let mut dock = DockLayout::default();
        let has = |l: &crate::ui::skin::Layout| l.toolbar.iter().any(|b| b.command == "conversations");
        assert!(!has(dock.of(&skin, false)));
        assert!(has(dock.of(&skin, true)));
        assert!(!has(dock.of(&skin, false)));
    }

    /// #3552: conversation thumbnails fill only the gap before a centred
    /// dock; they never shove it off centre (LLChicletPanel keeps its strip
    /// and scrolls instead).
    #[test]
    fn many_conversation_thumbnails_do_not_move_a_centred_dock() {
        let s = screen(1920.0);
        let style = Style::default();
        assert_eq!(style.align, Align::Center);
        let natural = |square: f32| vec![square; 12];
        let empty = geometry_styled(s, 0.0, style, natural, |_, _, _| 0.0, |_, _, _| 0.0);
        let full = geometry_styled(s, 0.0, style, natural, |room, _, _| room, |room, _, _| room);
        assert!((empty.dock.center().x - s.center().x).abs() <= 1.0, "{:?}", empty.dock);
        assert_eq!(empty.dock.left(), full.dock.left());
        assert!(full.thumbs.width() > 0.0, "{:?}", full.thumbs);
        assert!(
            full.thumbs.right() + AFTER_CHAT <= full.dock.left() + 0.5,
            "thumbs {:?} dock {:?}",
            full.thumbs,
            full.dock
        );
        // the option off (the probe answers 0): the strip takes the room
        // `main` gave it and the dock stands right after it, off centre
        let moved = geometry_styled(s, 0.0, style, natural, |room, _, _| room, |_, _, _| 0.0);
        assert!(moved.thumbs.width() > full.thumbs.width(), "{:?} {:?}", moved.thumbs, full.thumbs);
        assert!(moved.dock.left() > full.dock.left(), "{:?} {:?}", moved.dock, full.dock);
        assert!(
            (moved.dock.left() - (moved.thumbs.right() + AFTER_CHAT)).abs() < 0.5,
            "thumbs {:?} dock {:?}",
            moved.thumbs,
            moved.dock
        );
        // start-aligned: thumbnails stay beside the chat, dock after them
        let left = Style {
            align: Align::Start,
            ..style
        };
        let left = geometry_styled(s, 0.0, left, natural, |room, _, _| room.min(80.0), |_, _, _| 0.0);
        assert!(left.thumbs.width() > 0.0, "{:?}", left.thumbs);
        assert!(
            (left.dock.left() - (left.thumbs.right() + AFTER_CHAT)).abs() < 0.5,
            "thumbs {:?} dock {:?}",
            left.thumbs,
            left.dock
        );
        // narrow centred: gap before the dock holds no square, so the strip
        // stays left of the dock and the dock moves after it
        let narrow = screen(1280.0);
        let room_thumbs = |room: f32, _: f32, _: f32| if room < 30.0 { 0.0 } else { 28.0 };
        let crowded = geometry_styled(narrow, 0.0, style, |square| vec![square; 21], room_thumbs, room_thumbs);
        assert!(crowded.thumbs.width() > 0.0, "{:?}", crowded.thumbs);
        assert!(
            crowded.thumbs.right() + AFTER_CHAT <= crowded.dock.left() + 0.5,
            "thumbs {:?} dock {:?}",
            crowded.thumbs,
            crowded.dock
        );
    }

    /// The handle on the island's right edge sets its width, saved on
    /// release; a double click goes back to the default.
    #[test]
    fn the_chat_island_width_follows_its_handle() {
        let mut bench = Bench::shown();
        let buttons = crate::ui::skin::Layout::default().toolbar.len();
        let g = geometry(screen(1536.0), 0.0, buttons, true);
        let from = Pos2::new(g.chat.right() - 1.0, g.chat.center().y);
        let target = bench.ctx.read_response(Id::unique("dock_drop")).expect("the toolbar drop target");
        assert!(
            !target.rect.contains(from),
            "the toolbar target must leave the chat handle interactive"
        );
        let to = from + Vec2::new(60.0, 0.0);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        bench.frame(vec![egui::Event::PointerMoved(from), button(from, true)]);
        bench.frame(vec![egui::Event::PointerMoved(from + Vec2::new(30.0, 0.0))]);
        bench.frame(vec![egui::Event::PointerMoved(to)]);
        let (_, _, set) = bench.frame(vec![button(to, false)]);
        assert!(set, "saved on release");
        // egui counts the drag from its threshold on: 30 to 60 px wider
        assert!((410.0..=441.0).contains(&bench.width), "{}", bench.width);
        let g = geometry(screen(1536.0), bench.width, buttons, true);
        assert!(g.dock.left() >= g.chat.right() + AFTER_CHAT);
    }
    /// The default dock leaves the Conversations button to the chat
    /// island; a saved dock that holds it keeps it.
    #[test]
    fn the_default_dock_leaves_conversations_to_the_chat_island() {
        let skin = crate::ui::skin::Layout::default();
        assert!(skin.toolbar.iter().any(|b| b.command == "conversations"));
        let mut dock = DockLayout::default();
        let layout = dock.of(&skin, false);
        assert!(layout.toolbar.iter().all(|b| b.command != "conversations"));
        assert_eq!(layout.toolbar.len(), skin.toolbar.len() - 1);
        let saved = crate::ui::toolbar::ToolbarSettings {
            buttons: Some(skin.toolbar.clone()),
            ..Default::default()
        };
        assert!(saved.buttons(dock.of(&skin, false)).iter().any(|b| b.command == "conversations"));
    }

    /// The chat island's button: the newest unread conversation while there
    /// are unread lines, else the local chat; a second click on the same
    /// tab closes the window.
    #[test]
    fn the_chat_button_opens_the_newest_unread_conversation_or_the_local_chat() {
        let mut bench = Bench::shown();
        let g = geometry(screen(1536.0), 0.0, 17, true);
        let at = Pos2::new(g.chat.right() - PAD - (g.button - 4.0) / 2.0, g.chat.center().y);
        let click = |bench: &mut Bench| {
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            bench.frame(vec![egui::Event::PointerMoved(at), button(true)]);
            bench.frame(vec![button(false)]);
        };
        let im = uuid::Uuid::from_u128(42);
        bench.panels.chat = false;
        bench.unread = 3;
        bench.latest = Some(im);
        click(&mut bench);
        assert!(bench.panels.chat);
        assert_eq!(bench.chat.selected, Some(im));
        click(&mut bench);
        assert!(!bench.panels.chat, "the same conversation again closes the window");
        bench.unread = 0;
        bench.latest = None;
        bench.chat.selected = Some(im);
        click(&mut bench);
        assert!(bench.panels.chat);
        assert_eq!(bench.chat.selected, None, "the local chat");
    }

    /// The tray uses the row space reserved for its placement marker.
    #[test]
    fn anchored_tray_uses_the_item_slot_or_keeps_the_fallback() {
        use crate::ui::toolbar::Bar;
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 800.0));
        let ctx = egui::Context::default();
        for bar in [Bar::Top, Bar::Left, Bar::Right] {
            let marker = Rect::from_min_size(
                Pos2::new(300.0, 200.0),
                if bar.vertical() {
                    Vec2::new(34.0, 70.0)
                } else {
                    Vec2::new(58.0, 34.0)
                },
            );
            if bar.vertical() {
                record_side_tray_anchor(&ctx, bar, 0, &[marker], marker.expand(8.0), 34.0, false);
            } else {
                record_tray_anchor(&ctx, bar, 0, &[marker]);
            }
            let surface = tray_anchor(&ctx).unwrap().inline_surface(screen).unwrap();
            assert_eq!(surface.rect, marker);
            assert_eq!(TraySlots::new(surface, 2).unwrap().shown, 2);
        }
        let anchor = Rect::from_min_size(Pos2::new(560.0, 760.0), Vec2::new(34.0, 32.0));
        assert!(anchored_tray(Bar::Bottom, anchor, 0, 28.0, 32.0, screen, &[], false).is_none());
        let offscreen = anchor.translate(Vec2::new(1500.0, 0.0));
        assert!(anchored_tray(Bar::Bottom, offscreen, 2, 28.0, 32.0, screen, &[], false).is_none());
    }

    /// A top or side anchored tray does not reserve the screen's bottom.
    #[test]
    fn side_tray_uses_the_surface_edge_and_the_measured_marker_position() {
        use crate::ui::toolbar::Bar;
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        for (bar, left) in [(Bar::Left, 8.0), (Bar::Right, 692.0)] {
            let surface = Rect::from_min_size(Pos2::new(left, 90.0), Vec2::new(100.0, 120.0));
            let narrow_x = if bar == Bar::Left { left + 4.0 } else { surface.right() - 34.0 };
            let rects = [
                Rect::from_min_size(Pos2::new(narrow_x, 94.0), Vec2::new(30.0, 30.0)),
                Rect::from_min_size(Pos2::new(left + 4.0, 126.0), Vec2::new(92.0, 30.0)),
                Rect::from_min_size(Pos2::new(narrow_x, 178.0), Vec2::new(30.0, 0.0)),
            ];
            record_side_tray_anchor(&ctx, bar, 2, &rects, surface, 34.0, false);
            let anchor = tray_anchor(&ctx).unwrap().item_rect();
            let tray = anchored_tray(bar, anchor, 2, 34.0, 42.0, screen, &[surface], false).unwrap();
            assert_eq!(tray.top(), rects[2].top());
            if bar == Bar::Left {
                assert_eq!(tray.left(), surface.right() + TRAY_GAP);
            } else {
                assert_eq!(tray.right(), surface.left() - TRAY_GAP);
            }
        }
    }

    #[test]
    fn only_bottom_relative_trays_add_bottom_reservation() {
        let base = Geometry {
            chat: Rect::ZERO,
            dock: Rect::from_min_size(Pos2::new(400.0, 780.0), Vec2::new(400.0, 32.0)),
            thumbs: Rect::NOTHING,
            tray: Rect::from_min_size(Pos2::new(560.0, 80.0), Vec2::new(100.0, 32.0)),
            button: 32.0,
            height: 32.0,
            widths: Vec::new(),
            tray_bottom: false,
            tray_vertical: false,
            tray_cell: None,
        };
        assert_eq!(base.reserved(), MARGIN + 32.0 + MARGIN);
        let mut bottom = base.clone();
        bottom.tray = Rect::from_min_size(Pos2::new(560.0, 740.0), Vec2::new(100.0, 32.0));
        bottom.tray_bottom = true;
        assert!(bottom.reserved() > base.reserved());
    }

    /// The placement item's rect follows its order in the bar, not a fixed
    /// screen rectangle: when a button before it grows, the item moves with
    /// the row's layout.
    #[test]
    fn tray_anchor_follows_the_item_order_in_the_bar() {
        use crate::ui::toolbar::Bar;
        let ctx = egui::Context::default();
        let rects = [
            Rect::from_min_size(Pos2::new(10.0, 5.0), Vec2::new(20.0, 30.0)),
            Rect::from_min_size(Pos2::new(34.0, 5.0), Vec2::new(0.0, 30.0)),
        ];
        record_tray_anchor(&ctx, Bar::Top, 1, &rects);
        let first = tray_anchor(&ctx).unwrap().item_rect();
        assert_eq!(first, rects[1]);
        let grown = [
            Rect::from_min_size(Pos2::new(10.0, 5.0), Vec2::new(50.0, 30.0)),
            Rect::from_min_size(Pos2::new(64.0, 5.0), Vec2::new(0.0, 30.0)),
        ];
        record_tray_anchor(&ctx, Bar::Top, 1, &grown);
        let second = tray_anchor(&ctx).unwrap().item_rect();
        assert_eq!(second, grown[1]);
        assert!((second.left() - first.left() - 30.0).abs() < 0.01);
        let row = row_order_rect(2, &[20.0, 0.0, 30.0], 100.0, 50.0, 30.0, 4.0, 28.0);
        assert_eq!(row, Rect::from_min_size(Pos2::new(128.0, 50.0), Vec2::new(30.0, 30.0)));
    }

    #[test]
    fn customize_keeps_the_bottom_tray_marker_visible_without_open_windows() {
        use crate::ui::toolbar::Bar;
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 600.0));
        let anchor = TrayAnchor {
            frame: 0,
            bar: Bar::Bottom,
            order: 1,
            sizes: vec![34.0, 34.0],
            row: TrayRow::Horizontal {
                left: 0.0,
                top: 0.0,
                height: 34.0,
                gap: GAP,
            },
            side_slot: None,
            inline_slot: None,
            screen,
            flush: false,
        };
        let geometry = geometry_fixed_at(
            screen,
            0.0,
            Style::default(),
            |_| vec![34.0, 34.0],
            |_, _| {},
            |_, _, _| 0.0,
            |_, _, _| 0.0,
            &[],
            &[],
            false,
            &[],
            false,
            0,
            Some(1),
            Some(anchor),
        );
        assert!(geometry.widths[1] > 0.0, "the editable tray marker must have a hit target");
    }

    /// An anchor recorded before a resize (or a move to a display with
    /// another scaling, which also changes the screen rect in points)
    /// must not place the tray: the row layout it carries is stale.
    #[test]
    fn a_tray_anchor_from_before_a_resize_is_stale() {
        use crate::ui::toolbar::Bar;
        let ctx = egui::Context::default();
        let rects = [
            Rect::from_min_size(Pos2::new(10.0, 5.0), Vec2::new(20.0, 30.0)),
            Rect::from_min_size(Pos2::new(34.0, 5.0), Vec2::new(0.0, 30.0)),
        ];
        let frame = |ctx: &egui::Context, width: f32, record: bool| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 600.0))),
                    ..Default::default()
                },
                |ui| {
                    if record {
                        record_tray_anchor(ui.ctx(), Bar::Top, 1, &rects);
                    }
                },
            );
            out.textures_delta.clear();
        };
        frame(&ctx, 900.0, true);
        frame(&ctx, 900.0, false);
        assert!(tray_anchor(&ctx).is_some(), "same screen: the anchor stands");
        frame(&ctx, 800.0, false);
        assert!(tray_anchor(&ctx).is_none(), "resized: the anchor is stale");
        frame(&ctx, 800.0, true);
        frame(&ctx, 800.0, false);
        assert!(tray_anchor(&ctx).is_some(), "recorded afresh at the new size");
    }
}
