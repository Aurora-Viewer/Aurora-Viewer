// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Second Life viewer] newview/llfloaterimsessiontab.cpp
//     Copyright (C) 2012, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/fsfloaterim.cpp, newview/fsfloaterim.h,
//   newview/fsfloaterimcontainer.cpp, newview/fsfloaterimcontainer.h,
//   newview/llfloaterimsession.cpp, newview/llfloaterimsession.h,
//   newview/llgiveinventory.cpp, newview/llgiveinventory.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Cinder Roxley (timestamp options)
//   [Firestorm] newview/fsfloaternearbychat.cpp,
//   newview/fsfloaternearbychat.h,
//   newview/fsnearbychathub.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Aurora's workspace (the conversations' "Aurora" and "Compact" styles,
//! the human's choice of 2026-10-15): the window of conversations laid
//! out as a desktop chat. The column of conversations (`sidebar.rs`) at
//! the left; at the right the conversation shown: its head (`head.rs`),
//! its call (`stage.rs`), its messages grouped by author or in compact rows
//! (`thread.rs`, on the virtualised view of `view.rs`) with the members'
//! panel of a group or conference beside them (`members.rs`), the find
//! bar, then the field (`compose.rs`). FSFloaterIMContainer and its
//! FSFloaterIM / FSFloaterNearbyChat panels: the same conversations and
//! actions, another layout.

use super::{
    ChatUi, ConvAction, Lines, Rows, ToField, compose, conversation_lines, find, head, mark_read, members, sidebar, stage, thread, view,
};
use crate::theme::Palette;
use crate::ui::give_drop;
use crate::world::{ChatLine, World};
use std::collections::{HashMap, VecDeque};
use uuid::Uuid;

/// Below this width the column becomes a rail of pictures.
pub(super) const RAIL_BELOW: f32 = 600.0;
/// From this width the button can open the column in a narrow window.
/// Narrower, the conversation's head has no room left for a name, and a
/// resident's name and the field's hint wrap. The column does not fit: the
/// button is greyed out and the column opened closes.
pub(super) const OPEN_FROM: f32 = 560.0;
/// The members' panel shows when the messages keep at least this width.
const MESSAGES_MIN: f32 = 360.0;
/// The messages' least width beside a panel asked for in a window that
/// cannot be wide enough for it.
const MESSAGES_LEAST: f32 = 160.0;
/// How far past a threshold a window must go back before the layout
/// switches back (the human's report of 2026-10-16: resized around 600
/// points the column and the rail swapped at every point).
const HYSTERESIS: f32 = 40.0;
/// Time the column and the members' panel take to reach their new width
/// once the window's size crossed a threshold without a drag (a window
/// maximised or restored, docked): the messages slide instead of jumping
/// 170 or 210 points in one frame. While its edge is dragged the layout
/// follows the edge at once: easing behind it, the content looked shrunk
/// and catching up (the human's report of 2026-10-16).
const LAYOUT_EASE: f32 = 0.15;

/// A width easing to `target` in `LAYOUT_EASE`, linearly, or at once when
/// `instant` (a drag of the window's edge). It moves on the frame its
/// target changes, a frame's step already: egui's `animate_value_with_time`
/// gives the old value then, and the messages, narrowed by the window
/// alone for that frame, wrapped again.
fn ease(ctx: &egui::Context, id: egui::Id, target: f32, instant: bool) -> f32 {
    let (now, dt) = ctx.input(|i| (i.time, f64::from(i.stable_dt.min(0.1))));
    // (from, to, start)
    let stored = ctx.data(|d| d.get_temp::<(f32, f32, f64)>(id)).filter(|_| !instant);
    let Some((from, to, start)) = stored else {
        ctx.data_mut(|d| d.insert_temp(id, (target, target, now)));
        return target;
    };
    let at = |from: f32, to: f32, start: f64| from + (to - from) * ((now - start) / f64::from(LAYOUT_EASE)).clamp(0.0, 1.0) as f32;
    let (from, start) = if to == target {
        (from, start)
    } else {
        let here = at(from, to, start);
        ctx.data_mut(|d| d.insert_temp(id, (here, target, now - dt)));
        (here, now - dt)
    };
    let value = at(from, target, start);
    if value != target {
        ctx.request_repaint();
    }
    value
}

/// What the button in the column's head (`sidebar::column_toggle`)
/// asked. There is no mode to choose: all false is the automatic layout,
/// and each field departs from it for as long as it means something.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ColumnChoice {
    /// A rail at any width, until the button expands it again. The
    /// settings keep it (`Settings::chat_column_collapsed`).
    pub collapsed: bool,
    /// The whole column in a window narrow enough for the rail, from
    /// `OPEN_FROM`. It ends with that band: a window widened past it has
    /// the column anyway, one narrowed below it no longer has the room,
    /// and either is automatic again.
    pub opened: bool,
}

impl ColumnChoice {
    /// The column is a rail, `narrow` being the automatic answer.
    pub(super) fn rail(self, narrow: bool) -> bool {
        self.collapsed || (narrow && !self.opened)
    }

    /// The column is what a click asked, not what the window decides.
    pub(super) fn by_hand(self) -> bool {
        self.collapsed || self.opened
    }

    /// The choice after a click on the button. Closing what was opened in
    /// a narrow window goes back to automatic, without collapsing the
    /// column for the day the window is wide again.
    pub(super) fn toggled(self, narrow: bool) -> ColumnChoice {
        ColumnChoice {
            collapsed: !self.rail(narrow) && !self.opened,
            opened: self.rail(narrow) && narrow,
        }
    }
}

/// The window is narrow enough for the rail at this width, given what it
/// was last frame.
fn narrow_now(was: Option<bool>, width: f32) -> bool {
    match was {
        Some(true) => width < RAIL_BELOW + HYSTERESIS,
        _ => width < RAIL_BELOW,
    }
}

/// The messages leave room for the members' panel at this pane width,
/// given what they did last frame.
fn members_room_now(was: Option<bool>, width: f32) -> bool {
    let left = width - members::WIDTH;
    match was {
        Some(true) => left >= MESSAGES_MIN - HYSTERESIS,
        _ => left >= MESSAGES_MIN,
    }
}

/// Before a window of conversations draws: what its members' button asked
/// at the last frame, so that the panel and the window's width change
/// together (outside the viewer, the system sizes it in its own time). The window `id` widens by what the panel lacks, from the size
/// it has, as a torn-off group chat does for its list in the Second Life
/// viewer and Alchemy (LLFloaterIMSessionTab::onSlide and forceReshape,
/// indra/newview/llfloaterimsessiontab.cpp), where Firestorm narrows the
/// messages instead (FSFloaterIM::onSlide). Aurora's own: it takes its width
/// back once the panel is closed, or gone with the style (`workspace` false).
pub(super) fn members_asked(ctx: &egui::Context, id: &str, workspace: bool, st: &mut ChatUi) {
    use crate::ui::widgets::panel_room;
    st.layout_jump = false;
    if std::mem::take(&mut st.members_ask) && workspace {
        let room = st.layout_members_room == Some(true);
        st.members_open = !(st.members_open && (room || st.members_forced));
        if st.members_open && !room {
            panel_room::take(ctx, id, members_lack(st));
            st.members_forced = true;
            st.layout_jump = true;
        }
    }
    if !(workspace && st.members_open) {
        st.members_forced = false;
        st.layout_jump |= panel_room::give_back(ctx, id);
    }
}

/// `AURORA_DEMO_CONV_MEMBERS=1`: scripted clicks on the members' button.
pub(crate) fn members_demo() -> bool {
    static ENABLED: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var("AURORA_DEMO_CONV_MEMBERS").is_ok_and(|v| v == "1"));
    *ENABLED
}

/// Where that button is, and in which window of the system.
pub(super) fn members_demo_mark(button: &egui::Response) {
    if members_demo() {
        let mark = (button.ctx.viewport_id(), button.rect.center());
        button.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("chat_members_demo"), mark));
    }
}

/// The step of the clicks at `frame` (at 700, then again at 800): the
/// window they go to, the button's middle, and over it (0), down or up.
pub(crate) fn members_demo_step(ctx: &egui::Context, frame: u64) -> Option<(egui::ViewportId, egui::Pos2, u64)> {
    let step = match frame {
        700..=702 => frame - 700,
        800..=802 => frame - 800,
        _ => return None,
    };
    let (window, at) = ctx.data(|d| d.get_temp::<(egui::ViewportId, egui::Pos2)>(egui::Id::unique("chat_members_demo")))?;
    Some((window, at, step))
}

/// Those clicks in the viewer's own window; `App::outside_frame_start`
/// sends them to a window outside.
pub(super) fn members_demo_events(ctx: &egui::Context, frame: u64) -> Vec<egui::Event> {
    let Some((egui::ViewportId::ROOT, pos, step)) = members_demo_step(ctx, frame) else {
        return Vec::new();
    };
    if step == 0 {
        return vec![egui::Event::PointerMoved(pos)];
    }
    vec![egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: step == 1,
        modifiers: Default::default(),
    }]
}

/// How much wider the window must be for the members' panel, as it was laid
/// out last frame.
fn members_lack(st: &ChatUi) -> f32 {
    let pane = members::WIDTH + MESSAGES_MIN;
    let (needs, has) = match st.layout_width {
        // the Conversations window: the column takes its place too, whole
        // once the window is no longer narrow, unless it is collapsed
        Some(width) => {
            let column = if st.column.collapsed { sidebar::RAIL } else { sidebar::WIDTH };
            let wide = if st.layout_narrow == Some(true) {
                RAIL_BELOW + HYSTERESIS
            } else {
                0.0
            };
            ((pane + column).max(wide), width)
        }
        None => (pane, st.layout_pane.unwrap_or(pane)),
    };
    // (a point more: the sizes are rounded)
    (needs - has).max(0.0) + 1.0
}

/// What the workspace draws with.
pub(super) struct Env<'a> {
    pub p: &'a Palette,
    pub icons: &'a crate::ui::icons::Icons,
    pub emoji: &'a mut crate::ui::emoji::Emoji,
    pub pics: &'a HashMap<Uuid, egui::TextureHandle>,
    pub images: &'a HashMap<Uuid, egui::TextureHandle>,
    pub gestures: &'a crate::gestures::Manager,
    pub contacts: &'a mut crate::ui::contacts::ContactsUi,
    pub contacts_settings: &'a mut crate::ui::contacts::ContactsSettings,
    pub show_contacts_tab: bool,
    /// People's friends tab, the Contacts tab in Aurora's look of People;
    /// None: the contact list.
    pub friends: Option<crate::ui::people::FriendsPane<'a, 'a>>,
    pub docked: bool,
    pub compact: bool,
}

pub(super) fn show(ui: &mut egui::Ui, env: Env, world: &mut World, st: &mut ChatUi, actions: &mut Vec<ConvAction>) {
    let Env {
        p,
        icons,
        emoji,
        pics,
        images,
        gestures,
        contacts,
        contacts_settings,
        show_contacts_tab,
        mut friends,
        docked,
        compact,
    } = env;
    let size = ui.available_size();
    let h = size.y.max(160.0);
    // the window's edge dragged: its width changes under a held button
    st.layout_dragged = ui.input(|i| i.pointer.primary_down()) && st.layout_width.is_some_and(|w| (w - size.x).abs() > 0.1);
    st.layout_width = Some(size.x);
    let narrow = narrow_now(st.layout_narrow, size.x);
    st.layout_narrow = Some(narrow);
    st.column.opened &= narrow && size.x >= OPEN_FROM;
    let column = ease(
        ui.ctx(),
        ui.scope_id().with("column_width"),
        if st.column.rail(narrow) { sidebar::RAIL } else { sidebar::WIDTH },
        st.layout_dragged || st.layout_jump,
    );
    // the entries take the rail's look once the column is closer to it
    let rail = column < (sidebar::RAIL + sidebar::WIDTH) / 2.0;
    // the window moves by its title bar only: a drag on the workspace's
    // background (the column, the head, the strips) leaves it in place, as
    // one on the lines (#427)
    let all = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(size.x, h));
    ui.interact(all, ui.scope_id().with("workspace_still"), egui::Sense::drag());
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let contacts_sub = match &friends {
            Some(f) if f.st.pane_groups => sidebar::ContactsSub::Groups,
            Some(_) => sidebar::ContactsSub::Friends,
            None => sidebar::ContactsSub::Lists,
        };
        let contacts_clicked = sidebar::show(
            ui,
            p,
            pics,
            images,
            emoji,
            world,
            st,
            actions,
            show_contacts_tab,
            contacts_sub,
            docked,
            rail,
            narrow,
            column,
            h,
        );
        if contacts_clicked && let Some(friends) = friends.as_mut() {
            friends.st.close_sheet();
        }
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            ui.set_height(h);
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            if st.contacts {
                let pane = ui.available_rect_before_wrap();
                let pane = egui::Rect::from_min_size(pane.min, egui::vec2(pane.width(), h));
                contacts_pane(ui, p, pane, |ui| match friends {
                    Some(friends) => {
                        for a in crate::ui::people::friends_pane(ui, p, world, friends, contacts) {
                            actions.push(ConvAction::People(a));
                        }
                    }
                    None => {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                        let pics = crate::ui::contacts::Pics { avatars: pics, images };
                        for a in crate::ui::contacts::panel(ui, p, world, contacts, contacts_settings, &pics) {
                            actions.push(ConvAction::Contacts(a));
                        }
                    }
                });
                return;
            }
            pane(ui, p, icons, emoji, pics, images, gestures, world, st, actions, compact, narrow, h);
        });
    });
}

/// The Contacts tab's pane, at the right of the column: the conversation
/// pane's ground, and its content over the whole height (inside a row of
/// the layout, the lists took the height of one line).
fn contacts_pane(ui: &mut egui::Ui, p: &Palette, pane: egui::Rect, content: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_rect(pane, egui::Sense::hover());
    let corner = ui.visuals().window_corner_radius;
    let radius = egui::CornerRadius {
        se: corner.se,
        ..egui::CornerRadius::ZERO
    };
    ui.painter().rect_filled(pane, radius, p.field.gamma_multiply(0.55));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("conversation_contacts")
            .max_rect(pane.shrink2(egui::vec2(CONTACTS_MARGIN.x, CONTACTS_MARGIN.y)))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    content(&mut child);
}

/// The Contacts pane's margins: the conversation's head and lines keep
/// about these.
const CONTACTS_MARGIN: egui::Vec2 = egui::vec2(12.0, 10.0);

/// The conversation shown, at the right of the column, or alone in its
/// own window (`popout.rs`).
#[allow(clippy::too_many_arguments)]
pub(super) fn pane(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &crate::ui::icons::Icons,
    emoji: &mut crate::ui::emoji::Emoji,
    pics: &HashMap<Uuid, egui::TextureHandle>,
    images: &HashMap<Uuid, egui::TextureHandle>,
    gestures: &crate::gestures::Manager,
    world: &mut World,
    st: &mut ChatUi,
    actions: &mut Vec<ConvAction>,
    compact: bool,
    // the window, not the column: a column collapsed in a wide window
    // leaves the members' panel more room, not less
    narrow: bool,
    h: f32,
) {
    // the conversation may have changed since the pass began (Ctrl+W, a tab)
    super::popout::pickers_follow_view(st);
    let pane = ui.available_rect_before_wrap();
    let pane = egui::Rect::from_min_size(pane.min, egui::vec2(pane.width(), h));
    // the mockup's `.main`: the field's colour at 55 %, its bottom right
    // corner the window's
    let corner = ui.visuals().window_corner_radius;
    let radius = egui::CornerRadius {
        se: corner.se,
        ..egui::CornerRadius::ZERO
    };
    ui.painter().rect_filled(pane, radius, p.field.gamma_multiply(0.55));
    let width = pane.width();
    let kind = st.selected.map(|id| sidebar::kind(world, &id));
    drops(ui, p, pane, st, kind, actions);
    let members_room = !narrow && members_room_now(st.layout_members_room, width);
    st.layout_members_room = Some(members_room);
    st.layout_pane = Some(width);
    st.members_forced &= !members_room;
    let members_room = members_room || (st.members_forced && width - members::WIDTH >= MESSAGES_LEAST);
    // the panel's width eases to its new one when the room comes or goes
    // with the window's size; the head's button shows or hides it at once
    let room_w = ease(
        ui.ctx(),
        ui.scope_id().with("members_width"),
        if members_room { members::WIDTH } else { 0.0 },
        st.layout_dragged || st.layout_jump,
    );
    {
        let w: &World = world;
        head::show(ui, p, pics, images, w, st, actions, members_room);
        stage::show(ui, p, pics, w, st, actions);
    }
    // the filter field, while the filter is on (the "…" menu)
    let search = st.searches.entry(st.selected).or_default();
    if let Some(q) = search.filter.as_mut() {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            crate::ui::widgets::search_text_edit(ui, p, q, |edit| {
                edit.id(find::filter_id(st.selected))
                    .hint_text(aurora_i18n::tr!("ui-chat-filter"))
                    .desired_width(width - 24.0)
            });
        });
    }
    let conv_input = egui::Id::unique(("conv_input", st.selected));
    if find::wants_shortcut(ui, &[conv_input, find::field_id(st.selected), find::filter_id(st.selected)]) {
        search.open_find();
    }
    // (the find field is in the head's row: the messages keep their height)
    let recent = st.recent_emojis.height();
    let cap = compose::field_cap(pane.bottom() - ui.cursor().top(), recent);
    let lines_h = (pane.bottom() - ui.cursor().top() - compose::height(ui.ctx(), st.selected, recent, cap)).max(60.0);
    // ---- the messages, and the members beside them
    let read = mark_read(world, st.selected);
    note_new_line(ui, world, st, read);
    let w: &World = world;
    let own_name = w.own_name();
    let me = our_names(w, &own_name);
    let moderators = st.selected.and_then(|id| w.groups.sessions.get(&id)).map(|s| &s.moderators);
    let mut asked = Vec::new();
    let members_shown = st.members_open && matches!(kind, Some(k) if k != sidebar::Kind::Private) && room_w >= 1.0;
    let members_w = if members_shown { room_w } else { 0.0 };
    let lines_w = width - members_w;
    let mut to_field = ToField::Nothing;
    let body_top = ui.cursor().top();
    let give_to = st.selected.filter(|_| kind == Some(sidebar::Kind::Private));
    let give_id = ui.scope_id().with("give_drop");
    let fade = give_drop::fade(ui.ctx(), give_id, give_to.is_some());
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(lines_w);
            if fade > 0.0 {
                ui.multiply_opacity(1.0 - give_drop::DIM * fade);
            }
            let mut th = thread::Thread {
                compact,
                // FSShowTimestampsNearbyChat / FSShowTimestampsIM
                times: if st.selected.is_none() {
                    st.timestamps_nearby
                } else {
                    st.timestamps_im
                },
                moderators,
                me: &me,
                out: &mut asked,
            };
            let lines = Lines {
                icons,
                emoji,
                pics,
                world: w,
                own_name: &own_name,
                height: lines_h,
            };
            to_field = conversation_lines(ui, p, lines, st, Rows::Thread(&mut th));
        });
        if members_shown && let Some(id) = st.selected {
            members::show(ui, p, pics, w, st, actions, id, members_w, lines_h);
        }
    });
    ui.set_min_height(0.0);
    let after_lines = body_top + lines_h;
    if fade > 0.0
        && let Some(id) = give_to
    {
        // the hint over the faded messages; over the pane, where `drops`
        // outlines the zone, it takes the ink
        let area = egui::Rect::from_min_size(egui::pos2(pane.left(), body_top), egui::vec2(lines_w, lines_h));
        let over = ui.rect_contains_pointer(pane) && crate::ui::inventory::drag::give_count(ui.ctx()).is_some();
        give_drop::hint(ui.painter(), p, give_id, area, over, &world.session_title(&id), fade);
    }
    let mut quote = None;
    for a in asked {
        match a {
            thread::ThreadAction::Quote(q) => quote = Some(q),
        }
    }
    match to_field {
        ToField::Nothing => {}
        ToField::Focus => st.conv_focus_request = true,
        ToField::Text(t) => {
            st.drafts.entry(st.selected).or_default().push_str(&t);
            st.conv_focus_request = true;
        }
    }
    // ---- the field
    let strip_top = after_lines.max(ui.cursor().top() - 1.0);
    compose::show(ui, p, icons, emoji, gestures, w, st, actions, quote, cap);
    // the strip between the messages and the box keeps the normal cursor
    // unless a drag goes through it (#422)
    if let Some(pos) = ui.input(|i| i.pointer.hover_pos())
        && pos.y > strip_top
        && pos.y < strip_top + 18.0
        && pane.x_range().contains(pos.x)
        && !ui.input(|i| i.pointer.any_down())
    {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
    }
}

/// Drops on the conversation: a resident joins it (LLFloaterIMSession::
/// handleDragAndDrop, DAD_PERSON / DAD_CALLINGCARD); inventory is given to
/// the resident of an IM (DAD_* items → LLGiveInventory,
/// indra/newview/llfloaterimsession.cpp). Shared by every conversation style
/// and detached window so resident handling cannot consume inventory cargo.
pub(super) fn drops(
    ui: &mut egui::Ui,
    p: &Palette,
    pane: egui::Rect,
    st: &ChatUi,
    kind: Option<sidebar::Kind>,
    actions: &mut Vec<ConvAction>,
) {
    if kind == Some(sidebar::Kind::Private) && give_demo().is_some() {
        ui.ctx().data_mut(|d| d.insert_temp(give_demo_id(), pane));
    }
    let Some(conversation) = st.selected else {
        return;
    };
    let outline = |ui: &egui::Ui| {
        ui.painter().rect_stroke(
            pane.shrink(1.0),
            ui.visuals().window_corner_radius,
            egui::Stroke::new(1.5, p.violet),
            egui::StrokeKind::Inside,
        );
    };
    let zone = ui.interact(pane, ui.scope_id().with("person_drop"), egui::Sense::hover());
    if zone.dnd_hover_payload::<crate::ui::call_invite::PersonDrag>().is_some() {
        outline(ui);
    }
    // egui's release takes the payload whatever its type: asked only for a
    // resident, else it threw away the inventory dropped on an IM (#627)
    if egui::DragAndDrop::has_payload_of_type::<crate::ui::call_invite::PersonDrag>(ui.ctx())
        && let Some(person) = zone.dnd_release_payload::<crate::ui::call_invite::PersonDrag>()
    {
        actions.push(ConvAction::AddPeople(conversation, vec![person.0]));
    }
    if kind == Some(sidebar::Kind::Private)
        && let Some((items, released)) = crate::ui::inventory::drag::give_target(ui, pane)
    {
        outline(ui);
        if released && !items.is_empty() {
            actions.push(ConvAction::GiveItems { to: conversation, items });
        }
    }
}

/// `AURORA_DEMO_CONV_GIVE=away|over|many|drop|give|worn|next-owner` (with `AURORA_DEMO_CONV=aurora`).
fn give_demo() -> Option<&'static str> {
    static MODE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    MODE.get_or_init(|| {
        (std::env::var("AURORA_DEMO").as_deref() == Ok("1"))
            .then(|| std::env::var("AURORA_DEMO_CONV_GIVE").ok())
            .flatten()
            .filter(|mode| matches!(mode.as_str(), "away" | "over" | "many" | "drop" | "give" | "worn" | "next-owner"))
    })
    .as_deref()
}

fn give_demo_id() -> egui::Id {
    egui::Id::unique("conversation_give_demo")
}

/// The entries `drop` gives: seven of `AURORA_DEMO_INVENTORY`'s, its no-copy
/// and no-transfer objects among them (world/inventory/demo.rs).
const GIVE_DEMO_ITEMS: [u128; 7] = [8100, 8103, 8109, 8110, 8111, 8104, 8105];

/// From frame 700, inventory carried: the pointer left outside the window
/// (`away`), or on the conversation with one entry (`over`) or three
/// (`many`), never released; `drop` releases seven entries of the demo
/// inventory on it at frame 720, which opens the give confirmation, and
/// `give` then answers it with Enter at frame 740. `worn` and `next-owner`
/// drop the selected single item of the matching demo inventory at frame 720.
/// No button is pressed:
/// the payload alone lasts until a release.
pub(super) fn give_demo_events(ctx: &egui::Context, frame: u64) -> Vec<egui::Event> {
    let Some(mode) = give_demo().filter(|_| frame >= 700) else {
        return Vec::new();
    };
    let drop = matches!(mode, "drop" | "give" | "worn" | "next-owner");
    if mode == "give" && frame == 740 {
        return [true, false]
            .map(|pressed| egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Default::default(),
            })
            .to_vec();
    }
    if frame == 700 {
        let ids = match mode {
            "worn" => vec![Uuid::from_u128(720)],
            "next-owner" => vec![Uuid::from_u128(8100)],
            _ if drop => GIVE_DEMO_ITEMS.iter().map(|&n| Uuid::from_u128(n)).collect(),
            "many" => (1..=3)
                .map(|k| Uuid::from_u128(0xde40_9170_0000_0000_0000_0000_0000_0000 + k))
                .collect(),
            _ => vec![Uuid::from_u128(0xde40_9170_0000_0000_0000_0000_0000_0001)],
        };
        crate::ui::inventory::drag::demo_carry(ctx, ids);
    }
    let pane = ctx.data(|d| d.get_temp::<egui::Rect>(give_demo_id()));
    let pos = match (mode, pane) {
        ("away", _) | (_, None) => egui::pos2(4.0, 4.0),
        ("worn" | "next-owner", Some(pane)) => egui::pos2(pane.left() + pane.width() * 0.2, pane.center().y),
        (_, Some(pane)) => pane.center(),
    };
    let mut events = vec![egui::Event::PointerMoved(pos)];
    if drop && frame == 720 {
        events.push(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        });
    }
    if drop && frame > 720 {
        return Vec::new();
    }
    events
}

/// The conversation shown is in sight: its "New" line (`NewLines`).
fn note_new_line(ui: &egui::Ui, world: &World, st: &mut ChatUi, read: Option<(usize, usize)>) {
    let (first, lines) = match st.selected {
        None => (world.chat_clock.first, &world.chat),
        Some(id) => match world.social.ims.iter().find(|s| s.other == id) {
            Some(s) => (s.clock.first, &s.lines),
            None => return,
        },
    };
    let unread = read.map_or(0, |(unread, _)| unread);
    let looked = ui.input(|i| i.focused) && !st.views.get(&st.selected).is_some_and(view::View::is_paused);
    st.new_lines.frame(
        st.selected,
        ui.ctx().cumulative_frame_nr_for(egui::ViewportId::ROOT),
        looked,
        first,
        lines,
        unread,
    );
}

/// Where the "New" line of each conversation sits (the human's rule of
/// 2026-10-16): it marks what arrived while we were away from the
/// conversation, and stays where it is while we read and write there. Away
/// means not looking at it: another conversation or the Contacts tab
/// shown, the window closed or minimised, the viewer without the focus.
/// Coming back places it before the first line from someone else after
/// the last one seen, or removes it when nothing arrived.
#[derive(Default)]
pub(super) struct NewLines {
    /// The number the next line of each conversation had when it was last
    /// in sight.
    seen: HashMap<Option<Uuid>, u64>,
    /// The "New" line of each: above this line's number.
    at: HashMap<Option<Uuid>, u64>,
    /// The conversations in sight (one per window: the Conversations
    /// window's, those in their own, `popout.rs`), the frame each was last,
    /// and whether the viewer had the focus then.
    present: HashMap<Option<Uuid>, (u64, bool)>,
}

impl NewLines {
    /// Opening a message menu starts a new reading boundary below the
    /// messages already present, even if an older New marker was visible.
    pub(super) fn pause_at(&mut self, conv: Option<Uuid>, next: u64) {
        self.at.insert(conv, next);
        self.seen.insert(conv, next);
    }

    /// Nothing seen yet: the next sight of each conversation puts its
    /// "New" line above its unread lines (a demo's lines, given at once).
    pub(super) fn forget(&mut self) {
        *self = NewLines::default();
    }

    /// The line the "New" line of `conv` is above.
    pub(super) fn at(&self, conv: Option<Uuid>) -> Option<u64> {
        self.at.get(&conv).copied()
    }

    /// A frame showing `conv`, whose lines are numbered from `first`;
    /// `looked`: the viewer has the focus; `unread`: its lines nobody saw,
    /// for a conversation not yet seen since the login.
    pub(super) fn frame(&mut self, conv: Option<Uuid>, frame: u64, looked: bool, first: u64, lines: &VecDeque<ChatLine>, unread: usize) {
        let next = first + lines.len() as u64;
        // (gone from sight before the last frame: no longer present)
        self.present.retain(|_, (f, _)| *f + 1 >= frame);
        let was = self.present.get(&conv).copied();
        let stayed = was.is_some();
        let refocused = looked && matches!(was, Some((_, false)));
        if !stayed || refocused {
            let from = self
                .seen
                .get(&conv)
                .copied()
                .unwrap_or(next.saturating_sub(unread as u64))
                .max(first);
            // (without the focus, what is shown is not seen yet)
            self.seen.insert(conv, from);
            // (a blocked resident's line, kept in the history, is no news)
            let mine = |seq: u64| lines.get((seq - first) as usize).is_none_or(|l| l.kind.is_own() || l.blocked);
            match (from..next).find(|&seq| !mine(seq)) {
                Some(seq) => {
                    self.at.insert(conv, seq);
                }
                None => {
                    self.at.remove(&conv);
                }
            }
        }
        if looked {
            self.seen.insert(conv, next);
        }
        // A menu can put the boundary at the next, not-yet-received line.
        // Our own replies do not turn into unread arrivals at that boundary.
        if let Some(seq) = self.at.get_mut(&conv) {
            while seq
                .checked_sub(first)
                .and_then(|i| lines.get(i as usize))
                .is_some_and(|l| l.kind.is_own())
            {
                *seq += 1;
            }
        }
        self.present.insert(conv, (frame, looked));
    }
}

/// Our names, lowercase, whose mention marks a message: the name we show
/// and our user name (a first name alone would mark too much: "Aurora").
fn our_names(world: &World, own_name: &str) -> Vec<String> {
    let mut me = vec![own_name.to_lowercase()];
    let names = &world.social.avatar_names;
    if let Some(n) = names.get(&world.agent_id) {
        me.push(n.display(&names.options).to_lowercase());
        if let Some(user) = n.chat_username(&names.options) {
            me.push(user.to_lowercase());
        }
    }
    me.sort();
    me.dedup();
    me
}

#[cfg(test)]
#[path = "workspace_tests.rs"]
mod tests;
