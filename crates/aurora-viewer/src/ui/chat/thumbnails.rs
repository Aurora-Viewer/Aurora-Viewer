// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaterim.cpp, newview/fsfloaterim.h, newview/llchiclet.cpp,
//   newview/llchicletbar.cpp, newview/llchicletbar.h
//     Copyright (C) 2010-2011, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/fsfloaternearbychat.cpp, newview/fsnearbychathub.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The thumbnails of the open conversations (#1134): the Legacy Viewer's IM
//! chiclets (LLChicletPanel with its LLIMP2PChiclet, LLIMGroupChiclet and
//! LLAdHocChiclet, llchiclet.cpp; one per session from
//! LLChicletBar::sessionAdded, none with FSDisableIMChiclets). One square
//! per conversation, in the order of the Conversations list: a resident's
//! picture with their status, a group's insignia, the conference glyph. Its
//! unread count wears the one red counter, none while the conversation is
//! shown (LLIMChiclet::setCounter from LLChicletPanel::onMessageCountChanged).
//! A click shows the conversation, or puts it away when it is already shown
//! (FSFloaterIM::toggle); a right click opens the conversation's menu, the
//! list's own, which holds those of menu_imchiclet_p2p / group / adhoc.xml
//! (profile, add friend, show, end the session).
//!
//! Aurora's differences, the human's choices: they stand beside the chat
//! bar by default (the Legacy Viewer keeps them at the top right, the other
//! choice of Preferences › Chat); a message flashes the thumbnail like an
//! entry of the list (`flash.rs`: eight soft rises with the Conversations
//! button's mark, then a faint mark until it is read), where the Legacy
//! Viewer flashes its IM well only; where it scrolls the chiclets with two
//! arrows, a "+N" slot lists those that do not fit, the unread ones kept in
//! sight first. Without room beside the chat bar (a dock aligned against
//! the chat island, a narrow bar) they go to the top right.

use super::{ChatUi, ConvAction, presence, sidebar};
use crate::settings::ChatThumbnails;
use crate::theme::Palette;
use crate::ui::Panels;
use crate::ui::bars::islands;
use crate::world::World;
use egui::{Align2, Pos2, Rect, Sense, Vec2};
use std::collections::HashMap;
use uuid::Uuid;

/// Room between two thumbnails: the counter of one overhangs its right
/// edge by 2 points.
const GAP: f32 = 4.0;
/// A thumbnail in the Legacy Viewer's bottom bar: the height of its buttons.
pub const BAR_SIZE: f32 = 22.0;

/// The thumbnails' state, kept in `ChatUi`.
#[derive(Default)]
pub struct Thumbnails {
    /// Where they stand and whether they flash (Preferences › Chat), and
    /// Reduce motion, given every frame by the app (`prepare`).
    place: ChatThumbnails,
    flash: bool,
    still: bool,
    /// The conversations and their unread counts, in the list's order.
    items: Vec<(Uuid, usize)>,
    /// The room the bottom bar left them this frame (`reserve`).
    slot: Option<Slot>,
    flashes: super::flash::Flashes,
    /// What their right-click menus asked, handed to `chat::show`.
    pub(super) actions: Vec<ConvAction>,
}

/// Where the thumbnails are drawn: a row of `size` squares in `rect`, in
/// a glass island of their own (`island`) or in the Legacy Viewer's bar.
#[derive(Debug, Clone, Copy)]
struct Slot {
    rect: Rect,
    size: f32,
    island: bool,
    layer: Option<egui::LayerId>,
    clip: Option<Rect>,
    vertical: bool,
}

impl Slot {
    /// The room before the first square and after the last. A toolbar's
    /// slot (`layer`) is as high as its row, which a chat block beside it
    /// raises (a paragraph, the recent emojis' row): its ends keep the
    /// island's padding, or a higher row would hold fewer squares.
    fn padding(self) -> f32 {
        let height = if self.vertical || self.layer.is_some() {
            islands::HEIGHT
        } else {
            self.rect.height()
        };
        (height - self.size) / 2.0
    }

    fn square(self, index: usize) -> Rect {
        let along = self.padding() + index as f32 * (self.size + GAP);
        let min = if self.vertical {
            Pos2::new(self.rect.center().x - self.size / 2.0, self.rect.top() + along)
        } else {
            Pos2::new(self.rect.left() + along, self.rect.center().y - self.size / 2.0)
        };
        Rect::from_min_size(min, Vec2::splat(self.size))
    }
}

impl Thumbnails {
    /// The thumbnails beside the chat bar: the room they take, a row of
    /// `size` squares with `pad` at each end, at most `room` (0: none, or
    /// no room for one, they go to the top right).
    pub fn bar_width(&self, size: f32, pad: f32, room: f32) -> f32 {
        if self.place != ChatThumbnails::ChatBar || self.items.is_empty() {
            return 0.0;
        }
        match fit(room, size, pad) {
            0 => 0.0,
            n => row_width(n.min(self.items.len()), size, pad),
        }
    }

    /// The bottom bar left them `rect` (`bar_width` wide).
    pub fn reserve(&mut self, rect: Rect, size: f32, island: bool) {
        if rect.width() > 0.0 {
            self.slot = Some(Slot {
                rect,
                size,
                island,
                layer: None,
                clip: None,
                vertical: false,
            });
        }
    }

    /// How many thumbnails the top bars make room for (at the top right).
    pub fn top_count(&self) -> usize {
        if self.place == ChatThumbnails::TopRight {
            self.items.len()
        } else {
            0
        }
    }
}

/// The width of a row of `n` thumbnails of `size` with `pad` at each end,
/// within `room` (0: none): the top bars' room for them.
pub fn top_width(n: usize, size: f32, pad: f32, room: f32) -> f32 {
    match fit(room, size, pad).min(n) {
        0 => 0.0,
        n => row_width(n, size, pad),
    }
}

fn top_id() -> egui::Id {
    egui::Id::unique("conversation_thumbnails_top")
}

/// The top bars left the thumbnails `rect` this frame: an island of the
/// top row, or room in the Legacy Viewer's navigation bar.
pub fn reserve_top(ctx: &egui::Context, rect: Rect, size: f32, island: bool) {
    // (the frame read outside: the context is locked within `data_mut`)
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ctx.data_mut(|d| {
        d.insert_temp(
            top_id(),
            (
                frame,
                Slot {
                    rect,
                    size,
                    island,
                    layer: None,
                    clip: None,
                    vertical: false,
                },
            ),
        )
    });
}

pub fn reserve_toolbar(ctx: &egui::Context, rect: Rect, size: f32, layer: egui::LayerId, clip: Rect, vertical: bool) {
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ctx.data_mut(|data| {
        data.insert_temp(
            top_id(),
            (
                frame,
                Slot {
                    rect,
                    size,
                    island: false,
                    layer: Some(layer),
                    clip: Some(clip),
                    vertical,
                },
            ),
        )
    });
}

/// What `reserve_top` left this frame.
fn top_slot(ctx: &egui::Context) -> Option<Slot> {
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ctx.data(|d| d.get_temp::<(u64, Slot)>(top_id()))
        .filter(|(f, _)| *f == frame)
        .map(|(_, s)| s)
}

/// How many `size` squares a row `room` wide holds, with `pad` at each end.
fn fit(room: f32, size: f32, pad: f32) -> usize {
    ((room - pad * 2.0 + GAP) / (size + GAP)).floor().max(0.0) as usize
}

/// The width of a row of `n` squares of `size`, with `pad` at each end.
fn row_width(n: usize, size: f32, pad: f32) -> f32 {
    pad * 2.0 + n as f32 * size + n.saturating_sub(1) as f32 * GAP
}

/// What a row of `fit` squares shows of `items` (the list's order, with
/// their unread counts): all of them when they fit; else `fit - 1` of them
/// and the "+N" slot, the unread conversations kept in sight first, in the
/// list's order. Returns the indices shown and those left to the "+N" slot.
fn arrange(items: &[(Uuid, usize)], fit: usize) -> (Vec<usize>, Vec<usize>) {
    if items.len() <= fit {
        return ((0..items.len()).collect(), Vec::new());
    }
    let room = fit.saturating_sub(1);
    let unread = items.iter().enumerate().filter(|(_, (_, n))| *n > 0).map(|(i, _)| i);
    let read = items.iter().enumerate().filter(|(_, (_, n))| *n == 0).map(|(i, _)| i);
    let mut shown: Vec<usize> = unread.chain(read).take(room).collect();
    shown.sort_unstable();
    let rest = (0..items.len()).filter(|i| !shown.contains(i)).collect();
    (shown, rest)
}

/// AURORA_DEMO_THUMBNAILS=bar|top|off: where the thumbnails stand for the
/// run, the settings left alone.
pub fn demo_place() -> Option<ChatThumbnails> {
    match std::env::var("AURORA_DEMO_THUMBNAILS").ok()?.as_str() {
        "bar" => Some(ChatThumbnails::ChatBar),
        "top" => Some(ChatThumbnails::TopRight),
        "off" => Some(ChatThumbnails::Off),
        _ => None,
    }
}

/// The conversations of this frame and the settings, before the bars
/// (they reserve the thumbnails' room).
pub fn prepare(st: &mut ChatUi, world: &World, place: ChatThumbnails, flash: bool, still: bool) {
    let t = &mut st.thumbnails;
    t.place = place;
    t.flash = flash;
    t.still = still;
    t.slot = None;
    t.items = if place == ChatThumbnails::Off {
        Vec::new()
    } else {
        st.reorder.sessions(world)
    };
}

/// Is `id` on screen: the conversation shown in the Conversations window,
/// or its own window (`popout.rs`) shown?
fn shown(ctx: &egui::Context, st: &ChatUi, conversations_open: bool, id: Uuid) -> bool {
    if st.popped.contains(Some(id)) {
        super::popout::in_sight(ctx, &st.popped).any(|conversation| conversation == Some(id))
    } else {
        conversations_open && !crate::ui::widgets::floater_minimized(ctx, "conversations") && st.selected == Some(id) && !st.contacts
    }
}

/// A click on the thumbnail of `id`: the conversation shown, with its field
/// taking the keyboard, or put away when it already is (FSFloaterIM::toggle).
fn toggle(ctx: &egui::Context, world: &mut World, st: &mut ChatUi, panels: &mut Panels, id: Uuid, on_screen: bool) {
    let apart = st.popped.contains(Some(id));
    match (on_screen, apart) {
        (true, true) => {
            st.popped.set_hidden(Some(id), true);
        }
        (true, false) => crate::ui::widgets::toggle_floater(ctx, "conversations", &mut panels.chat),
        (false, true) => {
            st.popped.raise(Some(id), true);
        }
        (false, false) => {
            world.focus_conversation(id, true);
            crate::ui::notifications::open_conversations(ctx, &mut panels.chat);
        }
    }
}

/// The thumbnails, after the bars: in the room the bars left them, else at
/// the top right of `work` (the windows' work area) when `top` (the top
/// bars are shown).
#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &mut World,
    st: &mut ChatUi,
    panels: &mut Panels,
    pics: &HashMap<Uuid, egui::TextureHandle>,
    images: &HashMap<Uuid, egui::TextureHandle>,
    work: Rect,
    top: bool,
) {
    let ctx = ui.ctx().clone();
    let t = &st.thumbnails;
    let editing = crate::ui::toolbar::ToolbarUi::intercepting(&ctx);
    if editing && top_slot(&ctx).is_none() {
        return;
    }
    if t.place == ChatThumbnails::TopRight
        && crate::ui::toolbar::appearance::settings(&ctx)
            .drawer_of("bar_conversations")
            .is_some()
        && top_slot(&ctx).is_none()
    {
        return;
    }
    if t.items.is_empty() {
        return;
    }
    let slot = match (t.place, t.slot, top_slot(&ctx)) {
        (ChatThumbnails::Off, _, _) => return,
        (ChatThumbnails::ChatBar, Some(slot), _) => slot,
        (ChatThumbnails::TopRight, _, Some(slot)) => slot,
        // the chat bar without room for one: the top right of the windows'
        // area
        _ if !top => return,
        _ => {
            let size = islands::SLOT;
            let height = islands::HEIGHT;
            let pad = (height - size) / 2.0;
            let n = fit(work.width() / 2.0, size, pad).min(t.items.len());
            if n == 0 {
                return;
            }
            let width = row_width(n, size, pad);
            let rect = Rect::from_min_size(Pos2::new(work.right() - width, work.top()), Vec2::new(width, height));
            Slot {
                rect,
                size,
                island: true,
                layer: None,
                clip: None,
                vertical: false,
            }
        }
    };
    let _context = crate::ui::toolbar::native_context::Scope::new(&ctx, "bar_conversations");
    let now = ctx.input(|i| i.time);
    st.thumbnails.flashes.begin(now);
    let mut moving = false;
    if slot.island {
        islands::area(&ctx, p, "conversation_thumbnails", slot.rect, |ui| {
            if editing {
                crate::ui::toolbar::edit_mode::preview(ui);
            }
            moving = row(ui, p, world, st, panels, pics, images, slot, now);
        });
    } else {
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(slot.rect)
                .layer_id(slot.layer.unwrap_or(ui.layer_id()))
                .layout(if slot.vertical {
                    egui::Layout::top_down(egui::Align::Center)
                } else {
                    egui::Layout::left_to_right(egui::Align::Center)
                }),
        );
        // the counters overhang the bar's thumbnails
        child.set_clip_rect(slot.rect.expand(8.0).intersect(slot.clip.unwrap_or(Rect::EVERYTHING)));
        if editing {
            crate::ui::toolbar::edit_mode::preview(&mut child);
        }
        moving = row(&mut child, p, world, st, panels, pics, images, slot, now);
    }
    if moving {
        ctx.request_repaint();
    }
}

/// The row of thumbnails in `slot`; returns whether a flash moves.
#[allow(clippy::too_many_arguments)]
fn row(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &mut World,
    st: &mut ChatUi,
    panels: &mut Panels,
    pics: &HashMap<Uuid, egui::TextureHandle>,
    images: &HashMap<Uuid, egui::TextureHandle>,
    slot: Slot,
    now: f64,
) -> bool {
    let ctx = ui.ctx().clone();
    let pad = slot.padding();
    let fits = fit(if slot.vertical { slot.rect.height() } else { slot.rect.width() }, slot.size, pad);
    // what is unread in a conversation on screen is being read
    let items: Vec<(Uuid, usize)> = st
        .thumbnails
        .items
        .iter()
        .map(|&(id, n)| (id, if shown(&ctx, st, panels.chat, id) { 0 } else { n }))
        .collect();
    let (in_sight, rest) = arrange(&items, fits);
    let square = |i| slot.square(i);
    let mut moving = false;
    for (at, &i) in in_sight.iter().enumerate() {
        let (id, unread) = items[i];
        let on_screen = shown(&ctx, st, panels.chat, id);
        let rect = square(at);
        let (wash, flashing) = st.thumbnails.flashes.mark(id, unread, now, st.thumbnails.still);
        let wash = if st.thumbnails.flash { wash } else { 0.0 };
        moving |= flashing && st.thumbnails.flash;
        let resp = thumbnail(ui, p, world, st, pics, images, id, unread, on_screen, wash, rect);
        super::conv_menu::attach(&resp, p, world, &mut st.thumbnails.actions, Some(id));
        if resp.clicked() {
            toggle(&ctx, world, st, panels, id, on_screen);
        }
    }
    // the conversations left out keep their flash's timing
    for &i in &rest {
        let (id, unread) = items[i];
        st.thumbnails.flashes.mark(id, unread, now, st.thumbnails.still);
    }
    if !rest.is_empty() {
        let rect = square(in_sight.len());
        if let Some(id) = more(ui, p, world, &items, &rest, rect) {
            toggle(&ctx, world, st, panels, id, false);
        }
    }
    moving
}

/// One thumbnail at `rect`, its picture, flash and counter.
#[allow(clippy::too_many_arguments)]
fn thumbnail(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    st: &mut ChatUi,
    pics: &HashMap<Uuid, egui::TextureHandle>,
    images: &HashMap<Uuid, egui::TextureHandle>,
    id: Uuid,
    unread: usize,
    on_screen: bool,
    wash: f32,
    rect: Rect,
) -> egui::Response {
    let resp = ui.interact(rect, egui::Id::unique(("conversation_thumbnail", id)), Sense::click());
    islands::slot_face(ui, p, rect, resp.hovered(), on_screen);
    if wash > 0.0 {
        crate::ui::widgets::attention_mark(ui.painter(), p, rect, ui.visuals().window_corner_radius, wash);
    }
    let kind = sidebar::kind(world, &id);
    let name = sidebar::entry_name(world, &id, kind);
    let icon = match kind {
        sidebar::Kind::Private => {
            st.wanted_pics.insert(id);
            sidebar::Icon::Avatar(pics.get(&id), presence::of(world, &id), world.social.is_typing(&id))
        }
        sidebar::Kind::Group => {
            let insignia = sidebar::group_insignia(world, &id);
            if let Some(i) = insignia {
                st.wanted_images.insert(i);
            }
            sidebar::Icon::Group(insignia.and_then(|i| images.get(&i)))
        }
        sidebar::Kind::Conference => sidebar::Icon::Glyph("users", p.muted),
    };
    // a call rings there: the picture pulses, as its entry in the list
    if world.calls.invite_for(&id).is_some() {
        let pulse = ((ui.input(|i| i.time) as f32) * 3.0).sin().abs();
        ui.painter().rect_stroke(
            rect.expand(1.0 + pulse * 2.0),
            ui.visuals().window_corner_radius,
            egui::Stroke::new(2.0, p.success.gamma_multiply(1.0 - pulse * 0.7)),
            egui::StrokeKind::Outside,
        );
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
    }
    let inset = slot_inset(rect.width()).max(1.0);
    sidebar::paint_picture(ui, p, &icon, &name, rect.shrink(inset), p.bar);
    if unread > 0 {
        islands::count(ui, p, rect, unread, 1.0, false);
    }
    let tip = if unread > 0 {
        aurora_i18n::tr!("ui-bars-unread", value0 = name.clone(), unread = unread.to_string()).to_string()
    } else {
        name
    };
    resp.on_hover_text(tip)
}

/// Room between a thumbnail's face and its picture: the flash's outline
/// shows around it.
fn slot_inset(size: f32) -> f32 {
    (size * 0.1).round()
}

/// The "+N" slot at `rect`: the conversations left out (`rest`) and their
/// unread messages; a click lists them. Returns the one picked.
fn more(ui: &mut egui::Ui, p: &Palette, world: &World, items: &[(Uuid, usize)], rest: &[usize], rect: Rect) -> Option<Uuid> {
    let resp = ui.interact(rect, egui::Id::unique("conversation_thumbnails_more"), Sense::click());
    islands::slot_face(ui, p, rect, resp.hovered(), false);
    let unread: usize = rest.iter().map(|&i| items[i].1).sum();
    // under the counter of their unread messages, the number at the bottom
    // left of the square
    let (at, align) = if unread > 0 {
        (rect.left_bottom() + Vec2::new(3.0, -2.0), Align2::LEFT_BOTTOM)
    } else {
        (rect.center(), Align2::CENTER_CENTER)
    };
    ui.painter().text(
        at,
        align,
        format!("+{}", rest.len()),
        egui::FontId::new(11.0, crate::ui::fonts::semibold(ui.ctx())),
        if resp.hovered() { p.ink } else { p.muted },
    );
    if unread > 0 {
        islands::count(ui, p, rect, unread, 1.0, false);
    }
    let resp = resp.on_hover_text(aurora_i18n::tr!("ui-chat-thumbnails-more", n = rest.len() as i64));
    let mut picked = None;
    // above the bottom bar, below the top right's island
    let below = rect.center().y < ui.ctx().content_rect().center().y;
    let opens = if below {
        egui::RectAlign::BOTTOM_END
    } else {
        egui::RectAlign::TOP_END
    };
    crate::ui::menu::dropdown_placed(&resp, p, egui::PopupCloseBehavior::CloseOnClick, Some((opens, 8.0)), |ui| {
        for &i in rest {
            let (id, n) = items[i];
            let kind = sidebar::kind(world, &id);
            let name = sidebar::entry_name(world, &id, kind);
            let icon = match kind {
                sidebar::Kind::Private => "user-filled",
                sidebar::Kind::Group => "users-group",
                sidebar::Kind::Conference => "users",
            };
            let label = if n > 0 {
                aurora_i18n::tr!("ui-bars-unread", value0 = name, unread = n.to_string()).to_string()
            } else {
                name
            };
            if crate::ui::menu::item(ui, p, icon, &label) {
                picked = Some(id);
            }
        }
    });
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertical_slots_keep_square_icons_in_order_and_reserve_the_overflow_space() {
        let slot = Slot {
            rect: Rect::from_min_size(Pos2::new(10.0, 40.0), Vec2::new(120.0, row_width(4, 28.0, 4.0))),
            size: 28.0,
            island: false,
            layer: None,
            clip: None,
            vertical: true,
        };
        let (shown, rest) = arrange(&items(&[0, 0, 0, 0, 3, 1]), fit(slot.rect.height(), slot.size, slot.padding()));
        assert_eq!(shown, [0, 4, 5]);
        assert_eq!(rest, [1, 2, 3]);
        for index in 0..4 {
            let rect = slot.square(index);
            assert_eq!(rect.size(), Vec2::splat(28.0));
            assert_eq!(rect.center().x, slot.rect.center().x);
            assert!(slot.rect.contains_rect(rect));
            if index > 0 {
                assert!(rect.top() > slot.square(index - 1).bottom());
            }
        }
        let row = Slot {
            rect: Rect::from_min_size(slot.rect.min, Vec2::new(slot.rect.height(), 36.0)),
            vertical: false,
            ..slot
        };
        assert_eq!(row.square(0).center().y, row.square(1).center().y);
        assert!(row.square(1).left() > row.square(0).right());
    }

    /// A toolbar's row raised by the chat block beside it (a paragraph, the
    /// recent emojis' row) holds as many squares as before, centred in its
    /// height: the ends used to take half the extra height each, and the
    /// only conversation became "+1".
    #[test]
    fn a_higher_toolbar_row_keeps_its_squares() {
        let width = row_width(2, islands::SLOT, islands::PAD);
        let slot = |height: f32| Slot {
            rect: Rect::from_min_size(Pos2::new(10.0, 40.0), Vec2::new(width, height)),
            size: islands::SLOT,
            island: false,
            layer: Some(egui::LayerId::background()),
            clip: None,
            vertical: false,
        };
        let (usual, raised) = (slot(islands::HEIGHT), slot(islands::HEIGHT + 26.0));
        assert_eq!(fit(width, usual.size, usual.padding()), 2);
        assert_eq!(fit(width, raised.size, raised.padding()), 2, "as many in the higher row");
        for index in 0..2 {
            let (was, now) = (usual.square(index), raised.square(index));
            assert_eq!(now.size(), Vec2::splat(islands::SLOT));
            assert_eq!((now.left(), now.right()), (was.left(), was.right()), "same place along the row");
            assert_eq!(now.center().y, raised.rect.center().y, "centred in the row's height");
            assert!(raised.rect.contains_rect(now));
        }
        assert_eq!(usual.square(0).top(), usual.rect.top() + islands::PAD, "the usual row is unchanged");
    }

    fn items(unread: &[usize]) -> Vec<(Uuid, usize)> {
        unread
            .iter()
            .enumerate()
            .map(|(i, &n)| (Uuid::from_u128(i as u128 + 1), n))
            .collect()
    }

    #[test]
    fn a_row_holds_whole_squares_between_its_pads() {
        assert_eq!(fit(row_width(3, 28.0, 4.0), 28.0, 4.0), 3);
        assert_eq!(fit(row_width(3, 28.0, 4.0) - 1.0, 28.0, 4.0), 2);
        assert_eq!(fit(10.0, 28.0, 4.0), 0);
        assert_eq!(row_width(1, 22.0, 0.0), 22.0);
    }

    /// Everything fits: the list's order. Too many: the "+N" slot takes
    /// the last square and the unread conversations stay in sight, still
    /// in the list's order.
    #[test]
    fn the_unread_conversations_stay_in_sight_when_the_row_is_full() {
        assert_eq!(arrange(&items(&[0, 2, 0]), 3), (vec![0, 1, 2], vec![]));
        assert_eq!(arrange(&items(&[0, 0, 0, 5, 1]), 3), (vec![3, 4], vec![0, 1, 2]));
        assert_eq!(arrange(&items(&[0, 0, 0, 5]), 3), (vec![0, 3], vec![1, 2]));
        // one square: the "+N" slot alone
        assert_eq!(arrange(&items(&[1, 1]), 1), (vec![], vec![0, 1]));
    }

    #[test]
    fn the_bar_reserves_nothing_without_a_conversation_or_off() {
        let mut t = Thumbnails {
            place: ChatThumbnails::ChatBar,
            ..Default::default()
        };
        assert_eq!(t.bar_width(22.0, 0.0, 500.0), 0.0);
        t.items = items(&[0, 1]);
        assert_eq!(t.bar_width(22.0, 0.0, 500.0), row_width(2, 22.0, 0.0));
        // room for one square: it becomes the "+N" slot
        assert_eq!(t.bar_width(22.0, 0.0, 30.0), 22.0);
        assert_eq!(t.bar_width(22.0, 0.0, 10.0), 0.0);
        t.place = ChatThumbnails::TopRight;
        assert_eq!(t.bar_width(22.0, 0.0, 500.0), 0.0);
    }
}
