// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/fsnearbychatcontrol.cpp, newview/fsnearbychatcontrol.h
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//   [Firestorm] newview/llfloaterimnearbychat.cpp,
//   newview/llfloaterimnearbychat.h, llui/lltoolbar.cpp, llui/lltoolbar.h,
//   newview/lltoolbarview.cpp, newview/lltoolbarview.h
//     Copyright (C) 2010-2011, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llviewerwindow.cpp, newview/llviewerwindow.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, chiclets at the bottom)
//   [Firestorm] newview/skins/default/xui/en/panel_toolbar_view.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//     with changes by Ansariel Hiller (FS:Ansariel, chiclets at the bottom)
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

use super::islands::{GAP, MARGIN, PAD, area, slot_face, slot_ink};
use super::{BarAction, ButtonLook, DOCK_MIC_W, MicButton, Row, natural_width, paint_icon, sizing, toolbar_row};
use crate::theme::Palette;
use crate::ui::Panels;
use crate::ui::icons::Icons;
use crate::ui::toolbar::{Align, ButtonMode, Style};
use egui::{Id, Pos2, Rect, RichText, Sense, Vec2};

/// Room between an island's edge and its buttons, above and below.
const V_PAD: f32 = 4.0;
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
    pub button: f32,
    pub height: f32,
    pub widths: Vec<f32>,
}

impl Geometry {
    /// What the windows keep free above the bottom islands: the islands
    /// and the usual 8 px gap (`islands::work_area`).
    pub fn reserved(&self) -> f32 {
        MARGIN + self.chat.height().max(self.height) + MARGIN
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
        |_, _, _| false,
        &[],
        &[],
        false,
        &[],
        true,
        ChatBlock::Absent,
    )
}

#[allow(clippy::too_many_arguments)]
fn geometry_fixed(
    screen: Rect,
    chat_width: f32,
    style: Style,
    natural: impl Fn(f32) -> Vec<f32>,
    grow: impl Fn(&mut [f32], f32),
    thumbs: impl Fn(f32, f32, f32) -> f32,
    centred_gap: impl Fn(f32, f32, f32) -> f32,
    // the strip in this room would be a lone "+N" (beside a chat block)
    lone: impl Fn(f32, f32, f32) -> bool,
    fixed: &[bool],
    stretch: &[bool],
    blocks: bool,
    scopes: &[sizing::BlockSizing],
    chat_space: bool,
    chat_block: ChatBlock,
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
    let natural_widths = widths.clone();
    let width = row_width(&widths, button);
    let height = button.max(if blocks { super::islands::HEIGHT } else { 0.0 }) + V_PAD * 2.0;
    // the dock laid out with `thumbs_w` of thumbnails before it: its widths
    // and its left edge
    let place_dock = |thumbs_w: f32| {
        let mut widths = natural_widths.clone();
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
        (widths, x)
    };
    // The chat as a block of the dock (#3552): the dock is laid out without
    // the thumbnails and never moves for them, or the chat, one of its
    // blocks, would move with every conversation, as Firestorm's nearby chat
    // bar never moves for its chiclets (its `chat_bar_layout_panel` keeps
    // its width, panel_toolbar_view.xml; the chiclets have a container of
    // their own, `chiclet_container` at the top right or
    // `chiclet_container_bottom`, llviewerwindow.cpp). They stand in
    // the room after the chat's island (the gap before the next block, or
    // the room after the dock when the chat ends it), else the room before
    // the dock, else the room after it: the first where they show more than
    // a lone "+N" (`sizing::room_beside_chat`), so a narrow gap never takes
    // them while a wider room stays empty. With no room at all, none here
    // (they go to the top right).
    let inline = match chat_block {
        ChatBlock::Absent => None,
        ChatBlock::Ends(sep) => {
            let (widths, x) = place_dock(0.0);
            let after = match sep.filter(|(sep, last)| *sep <= *last && *last < widths.len()) {
                Some((sep, last)) => {
                    let sep_left = x + PAD + widths[..sep].iter().sum::<f32>() + GAP * sep as f32;
                    // up to the next block: every separator side by side
                    // after the chat's block (a default gap and a stretched
                    // one both stay, structure::Display)
                    let last_right = x + PAD + widths[..=last].iter().sum::<f32>() + GAP * last as f32;
                    // the chat block's island ends PAD after its last
                    // button, the next one starts PAD before its first
                    (sep_left - GAP + PAD + AFTER_CHAT, last_right + GAP - PAD - AFTER_CHAT)
                }
                // the chat's block is the dock's last: the room after it
                None => (x + row_width(&widths, button) + AFTER_CHAT, right),
            };
            let before = (start, x - AFTER_CHAT);
            let past = (x + row_width(&widths, button) + AFTER_CHAT, right);
            // (a dock wider than the screen can put a room past its edge:
            // each room keeps within it, so an unseen one is never chosen)
            let within = |(from, to): (f32, f32)| (from.max(start), to.min(right));
            let rect = sizing::room_beside_chat(
                [within(after), within(before), within(past)],
                |room| thumbs(room, button, height),
                |room| lone(room, button, height),
            )
            .map(|(from, thumbs_w)| Rect::from_min_size(Pos2::new(from, bottom - height), Vec2::new(thumbs_w, height)));
            Some((
                widths,
                x,
                rect.unwrap_or(Rect::from_min_size(Pos2::new(start, bottom - height), Vec2::ZERO)),
            ))
        }
    };
    let (widths, x, thumbs) = inline.unwrap_or_else(|| {
        let (widths, x, thumbs_w) = {
            // Screen-centred gap probe (#3552) only when the dock is really
            // placed by the centred branch: an aligned block or a stretch
            // separator goes through align_blocks / distribute instead, so
            // capping the strip would only hide faces without keeping the
            // dock put.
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
            let (widths, x) = place_dock(thumbs_w);
            (widths, x, thumbs_w)
        };
        (
            widths,
            x,
            Rect::from_min_size(Pos2::new(start, bottom - height), Vec2::new(thumbs_w, height)),
        )
    });
    let width = row_width(&widths, button);
    let chat = Rect::from_min_max(Pos2::new(left, bottom - height), Pos2::new(chat_right, bottom));
    let dock = Rect::from_min_max(Pos2::new(x, bottom - height), Pos2::new(x + width, bottom));
    Geometry {
        chat,
        dock,
        thumbs,
        button,
        height,
        widths,
    }
}

/// Where the chat stands in the dock, for the conversations' thumbnails
/// (#3552).
#[derive(Clone, Copy, Debug, PartialEq)]
enum ChatBlock {
    /// No chat block in the dock (its own island, or none), or the option to
    /// keep the bar put is off: the thumbnails stand before the dock and may
    /// move it.
    Absent,
    /// The chat is a block of the dock, ended by the separators from the
    /// first to the last of this pair, side by side (None: it is the dock's
    /// last block). The dock never moves for the thumbnails.
    Ends(Option<(usize, usize)>),
}

/// The dock's drop target kept clear of thumbnails right after the dock
/// (the chat its last block, #3552) while they are drawn: editing or
/// dragging a button hides them (`thumbnails::show`), and the bar there
/// takes a button again.
fn clear_of_thumbs_after(drop: Rect, thumbs: Rect, contents: Rect, drawn: bool) -> Rect {
    let mut drop = drop;
    if drawn && thumbs.width() > 0.0 && thumbs.left() >= contents.right() {
        drop.max.x = drop.max.x.min(thumbs.left());
    }
    drop
}

/// Where the chat's block ends in the dock's `buttons`: the thumbnails stand
/// after it when there is room (#3552), and the chat never moves for them,
/// as Firestorm's nearby chat bar keeps its place beside its chiclets
/// (`chat_bar_layout_panel`, indra/newview/skins/default/xui/en/
/// panel_toolbar_view.xml). Only with "Scroll the thumbnails with arrows" on
/// (`keep_put`, #4026): off, the chat block is treated as absent and the
/// thumbnails stand before the dock and move it.
fn chat_block_end(buttons: &[crate::ui::skin::ToolButton], keep_put: bool) -> ChatBlock {
    let Some(chat) = buttons.iter().position(|button| button.command == "bar_chat").filter(|_| keep_put) else {
        return ChatBlock::Absent;
    };
    let separator = |index: &usize| {
        buttons
            .get(*index)
            .is_some_and(|button| crate::ui::toolbar::structure::is_separator(&button.command))
    };
    ChatBlock::Ends((chat..buttons.len()).find(separator).map(|sep| {
        let last = (sep..buttons.len()).take_while(separator).last().unwrap_or(sep);
        (sep, last)
    }))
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
) -> (Option<crate::ui::chat::OutgoingChat>, BarAction, f32, bool) {
    let ctx = ui.ctx().clone();
    let screen = ui.max_rect();
    let display = crate::ui::toolbar::structure::Display::for_bar(&ctx, row.bar, toolbar_settings.buttons(layout), row.editing);
    let buttons = display.buttons();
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
    let chat_block = chat_block_end(buttons, chat.thumbnails.scrolls());
    let mut geo = geometry_fixed(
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
        |room, button, height| chat.thumbnails.lone_plus_n(thumb(button), (height - thumb(button)) / 2.0, room),
        &fixed,
        &crate::ui::toolbar::structure::stretch(&ctx, buttons),
        blocks,
        &sizing::block_styles(&ctx, buttons, style.sizing, style.mode != ButtonMode::IconsOnly),
        chat_space,
        chat_block,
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
        geo.dock.min.y = geo.dock.bottom() - geo.height;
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
    let dock_layer = super::islands::area_surface(&ctx, p, "dock", geo.dock, !split && !row.editing, |ui| {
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
        // nor the conversations' thumbnails before it (those after the
        // chat's block stand in a gap of the dock, where no button lands)
        if geo.thumbs.width() > 0.0 && geo.thumbs.right() <= contents.left() {
            drop_rect.min.x = drop_rect.min.x.max(geo.thumbs.right());
        }
        // nor those right after it (the chat the dock's last block)
        let drop_rect = clear_of_thumbs_after(
            drop_rect,
            geo.thumbs,
            contents,
            !crate::ui::toolbar::ToolbarUi::intercepting(ui.ctx()),
        );
        let drop = ui.interact(drop_rect, Id::unique("dock_drop"), Sense::hover());
        let full = display.full_rects(&rects);
        toolbar.drop_bar(&drop, row.bar, display.original(), &full, row.locked);
        ui.layer_id()
    });
    // thumbnails in a gap of the dock stand on a layer of their own right
    // above the dock's: a press on the dock raises its area, whose
    // background would then cover the gap and take their clicks (#3552).
    // While a toolbar button is dragged they stand right under it instead:
    // the drop target picks the bar under the pointer by its layer, and the
    // gap is a place to drop, even after a press on the thumbnails raised
    // them.
    if geo.thumbs.width() > 0.0 && geo.thumbs.intersects(geo.dock) {
        chat.thumbnails
            .stand_over(dock_layer, crate::ui::toolbar::ToolbarUi::dragging(&ctx));
    }
    (out, action, screen.bottom() - geo.reserved(), committed)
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
            |_, _, _| false,
            &fixed,
            &stretch,
            false,
            &[],
            true,
            ChatBlock::Absent,
        );
        let grown = geometry_fixed(
            screen,
            0.0,
            Style::default(),
            natural,
            |natural, room| sizing::grow_within(natural, 0, 300.0, room, GAP),
            |_, _, _| 0.0,
            |_, _, _| 0.0,
            |_, _, _| false,
            &fixed,
            &stretch,
            false,
            &[],
            true,
            ChatBlock::Absent,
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
            |_, _, _| false,
            &[false, true, false],
            &[false, true, false],
            false,
            &[],
            true,
            ChatBlock::Absent,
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
            |_, _, _| false,
            &[false, true, false, false],
            &[false, true, false, false],
            false,
            &[],
            true,
            ChatBlock::Absent,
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
            |_, _, _| false,
            &[false, true, false, false],
            &[false, false, false, false],
            true,
            &scopes,
            true,
            ChatBlock::Absent,
        );
        assert_eq!(aligned.thumbs.width(), 80.0, "{:?}", aligned.thumbs);
    }

    /// #3552: the chat's block ends at every separator side by side after it
    /// (a default gap and a stretched one), never at one before it.
    #[test]
    fn the_chat_block_ends_at_the_separators_right_after_it() {
        use crate::ui::toolbar::structure::separator;
        let button = |command: &str| crate::ui::skin::ToolButton {
            icon: String::new(),
            command: command.into(),
            tooltip: String::new(),
        };
        let (chat, map) = (|| button("bar_chat"), || button("map"));
        assert_eq!(chat_block_end(&[map(), separator("a")], true), ChatBlock::Absent);
        // the option off: the chat block changes nothing
        assert_eq!(chat_block_end(&[chat(), separator("a"), map()], false), ChatBlock::Absent);
        assert_eq!(chat_block_end(&[map(), separator("a"), chat()], true), ChatBlock::Ends(None));
        assert_eq!(
            chat_block_end(&[chat(), map(), separator("a"), map()], true),
            ChatBlock::Ends(Some((2, 2)))
        );
        assert_eq!(
            chat_block_end(
                &[separator("a"), chat(), separator("b"), separator("c"), map(), separator("d")],
                true
            ),
            ChatBlock::Ends(Some((2, 3)))
        );
    }

    /// #3552: with the chat as the dock's start block, its thumbnails stand
    /// after its island, and neither the chat nor the dock moves.
    #[test]
    fn thumbnails_after_the_chat_block_do_not_move_the_dock() {
        let screen = screen(1920.0);
        let scopes = [
            sizing::test_block(0..1, Some(Align::Start)),
            sizing::test_block(2..5, Some(Align::Center)),
        ];
        let layout = |thumbs: f32, after: ChatBlock| {
            geometry_fixed(
                screen,
                0.0,
                Style::default(),
                |_| vec![380.0, 12.0, 34.0, 34.0, 34.0],
                |_, _| {},
                |room, _, _| room.clamp(0.0, thumbs),
                |_, _, _| 0.0,
                |_, _, _| false,
                &[true, false, false, false, false],
                &[],
                true,
                &scopes,
                false,
                after,
            )
        };
        let none = layout(0.0, ChatBlock::Ends(Some((1, 1))));
        let many = layout(120.0, ChatBlock::Ends(Some((1, 1))));
        assert_eq!(many.dock, none.dock);
        assert_eq!(many.widths, none.widths);
        assert_eq!(many.thumbs.width(), 120.0);
        // after the chat block's island, before the centred block's
        let chat_island = many.dock.left() + PAD + 380.0 + PAD;
        assert_eq!(many.thumbs.left(), chat_island + AFTER_CHAT);
        let centred = many.dock.left() + PAD + 380.0 + GAP + many.widths[1] + GAP - PAD;
        assert!(many.thumbs.right() + AFTER_CHAT <= centred);
        // before the fix the strip stood first and pushed the whole dock
        let before = layout(120.0, ChatBlock::Absent);
        assert!(before.dock.left() > none.dock.left());
    }

    /// #3552: a default gap and a stretched one side by side after the chat
    /// (`structure::Display` keeps both): the thumbnails take the room up to
    /// the next block, and the dock does not move.
    #[test]
    fn thumbnails_take_the_stretched_gap_after_a_default_one() {
        let screen = screen(1240.0);
        let layout = |thumbs: f32, chat_block: ChatBlock| {
            geometry_fixed(
                screen,
                0.0,
                Style::default(),
                |_| vec![380.0, 12.0, 12.0, 34.0, 34.0],
                |_, _| {},
                |room, _, _| room.clamp(0.0, thumbs),
                |_, _, _| 0.0,
                |_, _, _| false,
                &[true, false, false, false, false],
                &[false, false, true, false, false],
                true,
                &[],
                false,
                chat_block,
            )
        };
        let pair = ChatBlock::Ends(Some((1, 2)));
        let none = layout(0.0, pair);
        let many = layout(200.0, pair);
        assert_eq!(many.dock, none.dock);
        assert_eq!(many.widths, none.widths);
        assert_eq!(many.thumbs.width(), 200.0);
        let chat_end = many.dock.left() + PAD + 380.0 + PAD;
        let next = many.dock.left() + PAD + many.widths[..3].iter().sum::<f32>() + GAP * 3.0 - PAD;
        assert!(many.thumbs.left() >= chat_end, "{:?}", many.thumbs);
        assert!(many.thumbs.right() + AFTER_CHAT <= next + 0.01, "{:?} {next}", many.thumbs);
        // the first gap alone is too narrow for the strip
        let first = layout(200.0, ChatBlock::Ends(Some((1, 1))));
        assert!(!(first.thumbs.width() > 0.0 && first.thumbs.left() >= chat_end && first.thumbs.right() <= next));
    }

    /// #3552: the drop target keeps clear of thumbnails right after the dock
    /// only while they are drawn: editing or dragging hides them, and the
    /// bar there takes a button again.
    #[test]
    fn drop_target_takes_the_room_of_hidden_thumbnails_after_the_dock() {
        let contents = Rect::from_min_max(Pos2::new(100.0, 0.0), Pos2::new(588.0, 40.0));
        let thumbs = Rect::from_min_max(Pos2::new(600.0, 4.0), Pos2::new(700.0, 36.0));
        let drop = Rect::from_min_max(Pos2::ZERO, Pos2::new(1000.0, 40.0));
        assert_eq!(clear_of_thumbs_after(drop, thumbs, contents, true).max.x, 600.0);
        assert_eq!(clear_of_thumbs_after(drop, thumbs, contents, false), drop);
        // thumbnails before the dock are not this rule's
        let before = Rect::from_min_max(Pos2::new(0.0, 4.0), Pos2::new(90.0, 36.0));
        assert_eq!(clear_of_thumbs_after(drop, before, contents, true), drop);
    }

    /// #3552: a dock wider than the screen (a wide separator after the chat)
    /// leaves no room past the screen's edge: the strip stays on screen or
    /// goes to the top right, and the dock does not move.
    #[test]
    fn thumbnails_never_stand_past_the_screen_edge() {
        let screen = screen(1240.0);
        let scopes = [
            sizing::test_block(0..1, Some(Align::Start)),
            sizing::test_block(2..3, Some(Align::Center)),
        ];
        let layout = |thumbs: f32| {
            geometry_fixed(
                screen,
                0.0,
                Style::default(),
                |_| vec![300.0, 1024.0, 34.0],
                |_, _| {},
                |room, _, _| room.clamp(0.0, thumbs),
                |_, _, _| 0.0,
                |_, _, _| false,
                &[true, true, false],
                &[],
                true,
                &scopes,
                false,
                ChatBlock::Ends(Some((1, 1))),
            )
        };
        let none = layout(0.0);
        let many = layout(4000.0);
        assert_eq!(many.dock, none.dock);
        assert!(many.thumbs.right() <= screen.right() - MARGIN + 0.01, "{:?}", many.thumbs);
    }

    /// #3552: a dock centred in one piece, the chat its first block and no
    /// room after it: however many conversations, the thumbnails keep to
    /// the room before the dock and the dock stays centred.
    #[test]
    fn thumbnails_beside_a_centred_chat_dock_keep_to_the_room_before_it() {
        let screen = screen(1920.0);
        let layout = |thumbs: f32| {
            geometry_fixed(
                screen,
                0.0,
                Style::default(),
                |_| vec![380.0, 12.0, 34.0, 34.0, 34.0],
                |_, _| {},
                |room, _, _| room.clamp(0.0, thumbs),
                |_, _, _| 0.0,
                |_, _, _| false,
                &[true, false, false, false, false],
                &[],
                true,
                &[],
                false,
                ChatBlock::Ends(Some((1, 1))),
            )
        };
        let none = layout(0.0);
        let many = layout(2000.0);
        assert_eq!(many.dock, none.dock);
        assert!(many.thumbs.width() > 0.0);
        assert_eq!(many.thumbs.left(), screen.left() + MARGIN);
        assert!(many.thumbs.right() + AFTER_CHAT <= many.dock.left() + 0.01);
    }

    /// #3552: the chat as the dock's last block (no separator after it), or
    /// after another block, or in a dock that fills the bar: whatever the
    /// count of conversations, the dock and the chat's place in it stay as
    /// they are with none; the thumbnails take the room after the chat's
    /// block, else the room before the dock, else none (the top right).
    #[test]
    fn thumbnails_never_move_a_chat_block_without_a_gap_after_it() {
        let natural = |_: f32| vec![34.0, 12.0, 380.0, 12.0, 34.0, 34.0];
        let geometry = |screen: Rect, style: Style, scopes: &[sizing::BlockSizing], thumbs: f32, chat_block: ChatBlock| {
            geometry_fixed(
                screen,
                0.0,
                style,
                natural,
                |_, _| {},
                |room, _, _| room.clamp(0.0, thumbs),
                |_, _, _| 0.0,
                |_, _, _| false,
                &[false, true, true, true, false, false],
                &[],
                true,
                scopes,
                false,
                chat_block,
            )
        };
        let chat_x = |geo: &Geometry| geo.dock.left() + PAD + geo.widths[..2].iter().sum::<f32>() + GAP * 2.0;
        let start = Style {
            align: Align::Start,
            ..Style::default()
        };
        // a block (a drawer's button) before the chat, the chat last
        let last = [sizing::test_block(0..1, None), sizing::test_block(2..3, None)];
        let last_natural = |_: f32| vec![34.0, 12.0, 380.0];
        let last_geo = |screen: Rect, style: Style, thumbs: f32| {
            geometry_fixed(
                screen,
                0.0,
                style,
                last_natural,
                |_, _| {},
                |room, _, _| room.clamp(0.0, thumbs),
                |_, _, _| 0.0,
                |_, _, _| false,
                &[false, true, true],
                &[],
                true,
                &last,
                false,
                ChatBlock::Ends(None),
            )
        };
        for width in [1920.0, 1240.0] {
            let screen = screen(width);
            for style in [start, Style::default()] {
                let none = last_geo(screen, style, 0.0);
                for thumbs in [40.0, 400.0, 4000.0] {
                    let many = last_geo(screen, style, thumbs);
                    assert_eq!(many.dock, none.dock, "{width} {thumbs}");
                    assert_eq!(many.widths, none.widths);
                    assert!(many.thumbs.width() > 0.0);
                    // right after the chat's block, the dock's last
                    assert_eq!(many.thumbs.left(), none.dock.right() + AFTER_CHAT);
                    assert!(many.thumbs.right() <= screen.right() - MARGIN + 0.01);
                }
            }
            // the chat between two blocks, no gap after it (one piece,
            // centred): the room before the dock only
            let scopes = [
                sizing::test_block(0..1, None),
                sizing::test_block(2..3, None),
                sizing::test_block(4..6, None),
            ];
            let none = geometry(screen, Style::default(), &scopes, 0.0, ChatBlock::Ends(Some((3, 3))));
            for thumbs in [40.0, 4000.0] {
                let many = geometry(screen, Style::default(), &scopes, thumbs, ChatBlock::Ends(Some((3, 3))));
                assert_eq!(many.dock, none.dock);
                assert_eq!(chat_x(&many), chat_x(&none));
                assert!(many.thumbs.right() + AFTER_CHAT <= many.dock.left() + 0.01);
            }
            // a start-aligned dock that leaves no room before it nor in
            // its gap: the thumbnails take the room after the dock, and the
            // dock does not move
            let none = geometry(screen, start, &scopes, 0.0, ChatBlock::Ends(Some((3, 3))));
            let many = geometry(screen, start, &scopes, 4000.0, ChatBlock::Ends(Some((3, 3))));
            assert_eq!(many.dock, none.dock);
            assert_eq!(chat_x(&many), chat_x(&none));
            assert_eq!(many.thumbs.left(), none.dock.right() + AFTER_CHAT);
            // a dock that fills the bar: no room anywhere, none here
            let fill = Style {
                sizing: crate::ui::toolbar::Sizing::Fill,
                ..start
            };
            let none = geometry(screen, fill, &[], 0.0, ChatBlock::Ends(Some((3, 3))));
            let many = geometry(screen, fill, &[], 4000.0, ChatBlock::Ends(Some((3, 3))));
            assert_eq!(many.dock, none.dock);
            assert_eq!(many.widths, none.widths);
            assert_eq!(many.thumbs.width(), 0.0);
        }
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

    /// One frame of a dock and of the conversations' thumbnails standing in
    /// a gap of it, as `bottom` and `thumbnails::show` lay them: their
    /// areas' layers. `over`: the thumbnails stand over the dock's layer
    /// (`Thumbnails::stand_over`). The sublayer call of `show` is repeated
    /// here, not run: the tests that use this cover the dock's side of the
    /// ordering only.
    fn dock_and_gap_strip(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        dock: Rect,
        strip: Rect,
        // the strip's sublayer: right above the dock (false), right under it
        // (true, a toolbar drag), none
        over: Option<bool>,
    ) -> (egui::LayerId, egui::LayerId) {
        let p = crate::theme::Theme::default().palette();
        let mut layers = None;
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen(1536.0)),
                events,
                ..Default::default()
            },
            |ui| {
                let ctx = ui.ctx().clone();
                let dock_layer = super::super::islands::area_surface(&ctx, &p, "dock", dock, true, |ui| {
                    ui.interact(dock, Id::unique("toolbar_background"), Sense::click());
                    ui.layer_id()
                });
                let thumbs_layer = area(&ctx, &p, "conversation_thumbnails", strip, |ui| {
                    match over {
                        Some(true) => ui.ctx().set_sublayer(ui.layer_id(), dock_layer),
                        Some(false) => ui.ctx().set_sublayer(dock_layer, ui.layer_id()),
                        None => {}
                    }
                    ui.interact(strip, Id::unique("thumbnail"), Sense::click());
                    ui.layer_id()
                });
                layers = Some((dock_layer, thumbs_layer));
            },
        );
        crate::ui::login::test_output(output);
        layers.expect("both areas shown")
    }

    /// #3552: thumbnails in a gap of the dock keep their clicks after a press
    /// on the dock. egui raises an area pressed on, and the dock's background
    /// covers its whole rect, the gap included: the strip stands on a layer
    /// above the dock's, which follows it up.
    #[test]
    fn thumbnails_in_a_gap_of_the_dock_keep_their_clicks_after_a_press_on_it() {
        let dock = Rect::from_min_size(Pos2::new(100.0, 800.0), Vec2::new(600.0, 44.0));
        let strip = Rect::from_min_size(Pos2::new(300.0, 804.0), Vec2::new(120.0, 36.0));
        let on_dock = Pos2::new(150.0, 820.0);
        let press = |pressed| egui::Event::PointerButton {
            pos: on_dock,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        for over in [true, false] {
            let over = over.then_some(false);
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            dock_and_gap_strip(&ctx, vec![], dock, strip, over);
            dock_and_gap_strip(&ctx, vec![], dock, strip, over);
            dock_and_gap_strip(&ctx, vec![egui::Event::PointerMoved(on_dock), press(true)], dock, strip, over);
            dock_and_gap_strip(&ctx, vec![press(false)], dock, strip, over);
            let (dock_layer, thumbs_layer) = dock_and_gap_strip(&ctx, vec![], dock, strip, over);
            let at = ctx.layer_id_at(strip.center());
            if over.is_some() {
                assert_eq!(at, Some(thumbs_layer), "the strip takes the gap's clicks");
            } else {
                // what the fix answers: the pressed dock covers the strip
                assert_eq!(at, Some(dock_layer));
            }
        }
    }

    /// #3552: while a toolbar button is dragged, a strip in a gap of the
    /// dock yields the gap to the dock's drop target, even after a press on
    /// the strip raised its area above the dock's.
    #[test]
    fn thumbnails_in_a_gap_of_the_dock_yield_drops_during_a_button_drag() {
        let dock = Rect::from_min_size(Pos2::new(100.0, 800.0), Vec2::new(600.0, 44.0));
        let strip = Rect::from_min_size(Pos2::new(300.0, 804.0), Vec2::new(120.0, 36.0));
        let on_strip = strip.center();
        let press = |pressed| egui::Event::PointerButton {
            pos: on_strip,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        for yields in [true, false] {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            // a click on a thumbnail, outside any drag: the strip above
            dock_and_gap_strip(&ctx, vec![], dock, strip, Some(false));
            dock_and_gap_strip(&ctx, vec![], dock, strip, Some(false));
            dock_and_gap_strip(
                &ctx,
                vec![egui::Event::PointerMoved(on_strip), press(true)],
                dock,
                strip,
                Some(false),
            );
            dock_and_gap_strip(&ctx, vec![press(false)], dock, strip, Some(false));
            // then a button dragged over the gap
            let mode = if yields { Some(true) } else { None };
            dock_and_gap_strip(&ctx, vec![], dock, strip, mode);
            let (dock_layer, thumbs_layer) = dock_and_gap_strip(&ctx, vec![], dock, strip, mode);
            let at = ctx.layer_id_at(on_strip);
            if yields {
                assert_eq!(at, Some(dock_layer), "the gap is the dock's drop target");
            } else {
                // what the fix answers: the raised strip hides the drop target
                assert_eq!(at, Some(thumbs_layer));
            }
        }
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

    /// #3552, #4026: the option reaches the dock. Off, the thumbnails stand
    /// before it and move it, the chat block too; on, it keeps its place.
    #[test]
    fn the_dock_keeps_its_place_for_the_thumbnails_only_with_the_option() {
        let button = |command: &str| crate::ui::skin::ToolButton {
            icon: String::new(),
            command: command.into(),
            tooltip: String::new(),
        };
        let dock = |count: u128, scroll: bool| {
            let mut bench = Bench::new();
            bench.buttons = Some(vec![button("bar_chat"), button("map"), button("bar_inventory")]);
            bench.chat.thumbnails.open_for_test(count, scroll);
            for _ in 0..3 {
                bench.frame(vec![]);
            }
            let dock = bench.ctx.read_response(Id::unique("toolbar_background")).unwrap().rect;
            (dock, bench.chat.thumbnails.reserved_for_test())
        };
        let (empty, _) = dock(0, false);
        let (off, strip) = dock(30, false);
        assert!(off.left() > empty.left(), "{off:?} {empty:?}");
        assert!(strip.unwrap().right() <= off.left(), "{strip:?} {off:?}");
        let (on, strip) = dock(30, true);
        assert_eq!(on, empty);
        assert!(strip.is_some_and(|strip| strip.width() > 0.0), "{strip:?}");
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
}
