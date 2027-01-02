// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/fsfloaterim.cpp, newview/fsfloaterim.h, llui/llfloater.cpp,
//   llui/llfloater.h, llui/llmultifloater.cpp, llui/llmultifloater.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/fsfloaternearbychat.cpp, newview/fsnearbychathub.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//     with changes by Arrehn Oberlander (AO, nearby chat in the container)
//   [Firestorm] newview/fsfloaterimcontainer.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kitty Barnett (SL:KB, Catznip, Chat-NearbyChatBar)
//     and Ansariel Hiller (tabs torn off, FIRE-16587)
//   [Second Life viewer] newview/llfloaterimnearbychat.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/skins/default/xui/en/floater_fs_nearby_chat.xml,
//   newview/skins/default/xui/en/floater_fs_im_session.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Conversations in their own windows (#717): a conversation popped out of
//! the Conversations window and docked back into it, as a tab of the Legacy
//! Viewer's IM container torn off (LLFloater::onClickTearOff, indra/llui/
//! llfloater.cpp; FSFloaterIM torn off, fsfloaterim.cpp), and the option
//! that opens the conversations asked for in their own window, its separate
//! IM windows (FSChatWindow 0, the tabbed window its default).
//!
//! - Popped out, a conversation leaves the column. The Conversations window
//!   shows another one, as LLMultiFloater::removeFloater does.
//! - The window's cross closes the conversation, as the cross of a torn-off
//!   IM window does; its title button docks it back. The nearby chat's
//!   window is only put away (#6938): it stays detached, across sessions
//!   too, until it is docked back.
//! - A popped-out window is a conversation in sight like a shown tab
//!   (FSFloaterIM::getVisible: a torn-off floater is visible on its own):
//!   its lines are read while it is drawn, not minimized.
//! - Nearby chat's docking and visibility are restored at the next login;
//!   IM sessions are not. Its place and size follow
//!   floater_fs_nearby_chat.xml (`save_rect`), in a cascade group of its
//!   own so an IM cannot overwrite them. A torn-off IM opens where the
//!   last one was, cascaded from the windows already open
//!   (floater_fs_im_session.xml, save_rect).
//! - An entry of the list dragged out of the Conversations window pops its
//!   conversation out where it is let go (#910, `reorder.rs`).
//! - The nearby chat in its own window: the chat island's button shows and
//!   hides that window alone (#910), until it is docked back. The
//!   Conversations button shows it too when it has nothing else to show.
//!
//! Each window draws the pane of the Conversations window (the workspace's
//! or the tabs'): what that pane keeps for its window (the conversation
//! shown, the keyboard, the selection, the emoji picker…) is swapped into
//! `ChatUi` while it draws (`View`).

use super::{ChatUi, ConvAction, select, typing, workspace};
use crate::theme::Palette;
use crate::world::World;
use std::collections::HashMap;
use uuid::Uuid;

/// The Legacy Viewer's IM window (floater_fs_im_session.xml): 394 × 332,
/// 250 × 150 at the least.
const DEFAULT_SIZE: egui::Vec2 = egui::vec2(394.0, 332.0);
const MIN_SIZE: egui::Vec2 = egui::vec2(250.0, 150.0);

/// What a window of conversations keeps for itself: the Conversations
/// window in `ChatUi`, each window of its own here, swapped into `ChatUi`
/// while it draws.
#[derive(Default)]
pub(super) struct View {
    selected: Option<Uuid>,
    contacts: bool,
    reveal: Option<Uuid>,
    conv_focus_request: bool,
    selection: (Option<Uuid>, select::Selection),
    emoji_open: bool,
    gif_open: bool,
    show_profile: bool,
    members_open: bool,
    stage_mini: bool,
    layout_narrow: Option<bool>,
    layout_members_room: Option<bool>,
    layout_width: Option<f32>,
    layout_dragged: bool,
    layout_jump: bool,
    layout_pane: Option<f32>,
    members_ask: bool,
    members_forced: bool,
    typing_field: Option<typing::Field>,
}

impl View {
    fn swap(&mut self, st: &mut ChatUi) {
        std::mem::swap(&mut self.selected, &mut st.selected);
        std::mem::swap(&mut self.contacts, &mut st.contacts);
        std::mem::swap(&mut self.reveal, &mut st.reveal);
        std::mem::swap(&mut self.conv_focus_request, &mut st.conv_focus_request);
        std::mem::swap(&mut self.selection, &mut st.selection);
        std::mem::swap(&mut self.emoji_open, &mut st.emoji_open);
        std::mem::swap(&mut self.gif_open, &mut st.gif_open);
        std::mem::swap(&mut self.show_profile, &mut st.show_profile);
        std::mem::swap(&mut self.members_open, &mut st.members_open);
        std::mem::swap(&mut self.stage_mini, &mut st.stage_mini);
        std::mem::swap(&mut self.layout_narrow, &mut st.layout_narrow);
        std::mem::swap(&mut self.layout_members_room, &mut st.layout_members_room);
        std::mem::swap(&mut self.layout_width, &mut st.layout_width);
        std::mem::swap(&mut self.layout_dragged, &mut st.layout_dragged);
        std::mem::swap(&mut self.layout_jump, &mut st.layout_jump);
        std::mem::swap(&mut self.layout_pane, &mut st.layout_pane);
        std::mem::swap(&mut self.members_ask, &mut st.members_ask);
        std::mem::swap(&mut self.members_forced, &mut st.members_forced);
        std::mem::swap(&mut self.typing_field, &mut st.typing_field);
    }
}

/// A conversation in its own window.
struct Window {
    /// None: the nearby chat.
    conversation: Option<Uuid>,
    /// Its floater's id, `conversation:<uuid>` or `conversation:nearby`.
    floater: String,
    view: View,
    /// Bring it to the front, expanded, on its next frame.
    raise: bool,
    /// Not drawn this frame (`Popped::hold`).
    held: bool,
    /// Put away by its cross, Ctrl+W or the chat island's button (the
    /// nearby chat): not drawn until shown again, still out of the
    /// Conversations window.
    hidden: bool,
}

/// The conversations in their own windows, in the order they were popped out.
#[derive(Default)]
pub(crate) struct Popped {
    windows: Vec<Window>,
    /// The floaters of the windows put away, docked back or closed with
    /// their conversation since the last frame: like any window the user
    /// closes, they open inside the next time (`widgets::closed_by_user`,
    /// in [`show`]).
    let_go: Vec<String>,
}

impl Popped {
    pub(super) fn nearby_state(&self) -> crate::settings::NearbyChatWindow {
        use crate::settings::NearbyChatWindow;
        match self.windows.iter().find(|w| w.conversation.is_none()) {
            None => NearbyChatWindow::Docked,
            Some(w) if w.hidden => NearbyChatWindow::Hidden,
            Some(_) => NearbyChatWindow::Detached,
        }
    }

    pub(super) fn restore_nearby(&mut self, state: crate::settings::NearbyChatWindow) {
        use crate::settings::NearbyChatWindow;
        if state != NearbyChatWindow::Docked {
            self.pop_out(None, false, false, false);
            if let Some(w) = self.windows.last_mut() {
                // Raising expands a minimized floater: restoring is not a
                // request to open it. Keep the saved minimized state too.
                w.raise = false;
                w.hidden = state == NearbyChatWindow::Hidden;
            }
        }
    }

    pub(super) fn contains(&self, conversation: Option<Uuid>) -> bool {
        self.windows.iter().any(|w| w.conversation == conversation)
    }

    /// The conversations in their own windows.
    pub(super) fn conversations(&self) -> impl Iterator<Item = Option<Uuid>> + '_ {
        self.windows.iter().map(|w| w.conversation)
    }

    /// Pop `conversation` out into its own window, or raise its window when
    /// it has one. `members_open` and `stage_mini`: how the Conversations
    /// window showed its members and its call, which the new window keeps;
    /// `focus`: its field takes the keyboard.
    pub(super) fn pop_out(&mut self, conversation: Option<Uuid>, members_open: bool, stage_mini: bool, focus: bool) {
        if let Some(w) = self.windows.iter_mut().find(|w| w.conversation == conversation) {
            w.raise = true;
            w.hidden = false;
            w.view.conv_focus_request |= focus;
            return;
        }
        self.windows.push(Window {
            conversation,
            floater: floater_id(conversation),
            view: View {
                selected: conversation,
                members_open,
                stage_mini,
                conv_focus_request: focus,
                ..View::default()
            },
            raise: true,
            held: false,
            hidden: false,
        });
    }

    /// The floater of `conversation`'s own window: a conference that got its
    /// id from the server keeps the one it was opened with ([`Self::rekey`]).
    pub(super) fn floater(&self, conversation: Option<Uuid>) -> Option<&str> {
        self.windows
            .iter()
            .find(|w| w.conversation == conversation)
            .map(|w| w.floater.as_str())
    }

    pub(super) fn rekey(&mut self, from: Uuid, to: Uuid) {
        if let Some(w) = self.windows.iter_mut().find(|w| w.conversation == Some(from)) {
            // Keep the floater's identity, geometry and minimized state.
            w.conversation = Some(to);
            w.view.selected = Some(to);
            if w.view.selection.0 == Some(from) {
                w.view.selection.0 = Some(to);
            }
            if w.view.reveal == Some(from) {
                w.view.reveal = Some(to);
            }
        }
    }

    /// The window of `conversation` waits for the next frame to draw: the
    /// Conversations window drew that conversation in this one (one field,
    /// one selection in a frame).
    pub(super) fn hold(&mut self, conversation: Option<Uuid>) {
        if let Some(w) = self.windows.iter_mut().find(|w| w.conversation == conversation) {
            w.held = true;
        }
    }

    /// Raise the window of `conversation`, shown again if put away; false
    /// when it has none.
    pub(super) fn raise(&mut self, conversation: Option<Uuid>, focus: bool) -> bool {
        match self.windows.iter_mut().find(|w| w.conversation == conversation) {
            Some(w) => {
                w.raise = true;
                w.hidden = false;
                w.view.conv_focus_request |= focus;
                true
            }
            None => false,
        }
    }

    /// The window of `conversation` is on screen: popped out, not put away.
    pub(super) fn shown(&self, conversation: Option<Uuid>) -> bool {
        self.windows.iter().any(|w| w.conversation == conversation && !w.hidden)
    }

    #[cfg(test)]
    pub(super) fn raise_pending(&self, conversation: Option<Uuid>) -> bool {
        self.windows.iter().any(|w| w.conversation == conversation && w.raise)
    }

    #[cfg(test)]
    pub(super) fn focus_requested(&self, conversation: Option<Uuid>) -> bool {
        self.windows
            .iter()
            .find(|w| w.conversation == conversation && !w.hidden)
            .is_some_and(|w| w.view.conv_focus_request)
    }

    /// Put the window of `conversation` away, or show it back; false when
    /// it has none.
    pub(super) fn set_hidden(&mut self, conversation: Option<Uuid>, hidden: bool) -> bool {
        match self.windows.iter_mut().find(|w| w.conversation == conversation) {
            Some(w) => {
                w.hidden = hidden;
                w.raise |= !hidden;
                if hidden {
                    // a picker closes with its window (`one_picker`)
                    w.view.emoji_open = false;
                    w.view.gif_open = false;
                    self.let_go.push(w.floater.clone());
                }
                true
            }
            None => false,
        }
    }

    /// Close the window of `conversation`, whether it was docked back or the
    /// conversation closed; false when it had none.
    pub(super) fn remove(&mut self, conversation: Option<Uuid>) -> bool {
        let Some(at) = self.windows.iter().position(|w| w.conversation == conversation) else {
            return false;
        };
        self.let_go.push(self.windows.remove(at).floater);
        true
    }
}

thread_local! {
    /// The window drawing (`window`).
    static WINDOW: std::cell::Cell<Option<Option<Uuid>>> = const { std::cell::Cell::new(None) };
}

/// A window of conversations: None for the Conversations window, the
/// conversation of a window of its own.
pub(super) type WindowKey = Option<Option<Uuid>>;

/// The window being drawn: None for the Conversations window, the
/// conversation of a window of its own while it draws. The ids of the
/// pane's controls take it (`sidebar::control_id`, `classic_id`): the same
/// conversation pane drawn in two windows in a frame never uses an id twice.
pub(super) fn window() -> WindowKey {
    WINDOW.with(std::cell::Cell::get)
}

/// The id of the control `name` in the window of its own of `conversation`.
#[cfg(test)]
pub(super) fn control_id(conversation: Option<Uuid>, name: &str) -> egui::Id {
    WINDOW.with(|cell| cell.set(Some(conversation)));
    let id = super::sidebar::control_id(name);
    WINDOW.with(|cell| cell.set(None));
    id
}

/// One picker open at a time, emoji or GIF: the windows share the
/// pickers' state (`emoji::Emoji`: its search, its tab, its field; the GIF
/// picker's search and tiles). Before the frame, the picker opened last
/// stays and the others close; with none left, the GIF picker frees its
/// tiles.
pub(super) fn one_picker(st: &mut ChatUi) {
    let open: Vec<WindowKey> = (st.emoji_open || st.gif_open)
        .then_some(None)
        .into_iter()
        .chain(
            st.popped
                .windows
                .iter()
                .filter(|w| w.view.emoji_open || w.view.gif_open)
                .map(|w| Some(w.conversation)),
        )
        .collect();
    let keep = open
        .iter()
        .copied()
        .rfind(|w| Some(*w) != st.picker_window)
        .or_else(|| open.first().copied());
    for w in open.into_iter().filter(|w| Some(*w) != keep) {
        match w {
            None => {
                st.emoji_open = false;
                st.gif_open = false;
            }
            Some(c) => {
                if let Some(other) = st.popped.windows.iter_mut().find(|o| o.conversation == c) {
                    other.view.emoji_open = false;
                    other.view.gif_open = false;
                }
            }
        }
    }
    st.picker_window = keep;
    let gif_shown = st.gif_open || st.popped.windows.iter().any(|w| w.view.gif_open);
    if !gif_shown {
        st.gifs.close();
    }
}

/// The emoji picker may draw in this frame: none drew yet. One opened by
/// a click while another showed waits for the next frame, when
/// `one_picker` has closed the other.
pub(super) fn claim_picker(ctx: &egui::Context) -> bool {
    let id = egui::Id::unique("conversation_emoji_picker_frame");
    let frame = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
    let free = ctx.data(|d| d.get_temp::<u64>(id)) != Some(frame);
    if free {
        ctx.data_mut(|d| d.insert_temp(id, frame));
    }
    free
}

/// A press away from the emoji or GIF picker drawn as `picker` (its
/// `Area`) closes it (#4867), as it does the chat bar's (`bars/dock.rs`)
/// and the Legacy Viewer's emoji picker, an `auto_close` floater
/// (LLFloater::goneFromFront, indra/llui/llfloater.cpp, originally LGPL
/// 2.1): a mouse button going down anywhere else, a drag and a right click
/// included, or the focus going to another window of the viewer, whose
/// pointer this window never sees (`outside::focus_went_elsewhere`). On
/// the pass it first shows, only a press after the click that opened it
/// counts. Not a left press on `buttons` (its own and the other picker's,
/// which open or close it on their click; a right press there opens the
/// button's menu, away from this picker), nor a press on a menu open over
/// it: an emoji's favourite menu, a field's right-click menu
/// (`text_menu.rs`), a submenu (`menu::is_menu_layer`). A toast, in the
/// foreground too, is not a menu. The keyboard a widget of the picker
/// holds leaves with it: a press on the world gives the keyboard up before
/// the pass (`release_world_keyboard`), and the picker's search, finding
/// it free, takes it back as it draws; kept, it would hold the world's
/// next key.
pub(super) fn pressed_away(ctx: &egui::Context, picker: &egui::Response, buttons: &[egui::Rect]) -> bool {
    let away = landed_away(ctx, picker, buttons);
    if away
        && let Some(id) = ctx.memory(|m| m.focused())
        && ctx.read_response(id).is_some_and(|r| r.layer_id == picker.layer_id)
    {
        ctx.memory_mut(|m| m.surrender_focus(id));
    }
    away
}

/// Whether this pass's input closes `picker` ([`pressed_away`]).
fn landed_away(ctx: &egui::Context, picker: &egui::Response, buttons: &[egui::Rect]) -> bool {
    let id = picker.id.with("pressed_away_pass");
    let pass = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
    let focus = crate::outside::focused_window(ctx);
    let seen = ctx.data_mut(|d| {
        let last = d.get_temp::<(u64, Option<egui::ViewportId>)>(id);
        d.insert_temp(id, (pass, focus));
        last.filter(|(last, _)| last + 1 == pass)
    });
    if let Some((_, was)) = seen
        && crate::outside::focus_went_elsewhere(ctx.viewport_id(), was, focus)
    {
        return true;
    }
    // each press's own position: a release in the same pass (a quick tap, a
    // slow frame) has already cleared `PointerState::press_origin`, and a
    // slow frame may hold a press in the picker and then one away
    let events: Vec<(egui::Pos2, egui::PointerButton, bool)> = ctx.input(|i| {
        i.events
            .iter()
            .filter_map(|e| match e {
                egui::Event::PointerButton { pos, button, pressed, .. } => Some((*pos, *button, *pressed)),
                _ => None,
            })
            .collect()
    });
    // on the pass it first shows, the click that opened it ends with the
    // first release, and a press after it (a slow frame) is a press away
    let from = match seen {
        Some(_) => 0,
        None => events.iter().position(|e| !e.2).map_or(events.len(), |i| i + 1),
    };
    let mut presses = events[from..].iter().filter(|e| e.2).map(|&(pos, button, _)| (pos, button));
    presses.any(|(pos, button)| match ctx.layer_id_at(pos) {
        // a menu's area takes its popup's id (egui::Popup::show); a menu
        // opened with a bool or a submenu is known by its popup's body
        Some(layer) if layer == picker.layer_id || egui::Popup::is_id_open(ctx, layer.id) || crate::ui::menu::is_menu_layer(ctx, layer) => {
            false
        }
        _ => !(button == egui::PointerButton::Primary && buttons.iter().any(|b| b.expand(4.0).contains(pos))),
    })
}

/// The pickers close when the conversation shown changes, or the Contacts
/// tab takes its place, however it happened (a tab, a name's menu, a
/// conversation that asked for the front): a picker belongs to the field
/// it opened from. The conversations in their own window never change
/// theirs. Called when the window's pass starts, and again just before its
/// pane draws, after what changes the conversation during the pass
/// (`select_main`, Ctrl+W, a tab). A picker open before the window's first
/// pass (`AURORA_DEMO_EMOJI_PICKER`, `AURORA_DEMO_GIFS`) stays open.
pub(super) fn pickers_follow_view(st: &mut ChatUi) {
    if window().is_some() {
        return;
    }
    let view = (st.selected, st.contacts);
    if st.picker_view.is_some_and(|seen| seen != view) {
        st.emoji_open = false;
        st.gif_open = false;
    }
    st.picker_view = Some(view);
}

/// `conversation:<uuid>`, or `conversation:nearby` for the nearby chat.
pub(crate) fn floater_id(conversation: Option<Uuid>) -> String {
    match conversation {
        Some(id) => format!("conversation:{id}"),
        None => "conversation:nearby".to_owned(),
    }
}

/// Where a conversation asked for (`Social::focus_im`: a name's menu, a
/// toast, the bell, a call) shows: in its window when it has one, in a new
/// window of its own with the option on (the nearby chat excepted), in the
/// Conversations window otherwise.
pub(super) fn opens_in_own_window(popped: &Popped, conversation: Option<Uuid>, own_windows: bool) -> bool {
    popped.contains(conversation) || (own_windows && conversation.is_some())
}

/// What the Conversations window shows, given `selected` and the order of
/// its entries: never a conversation in its own window. The next entry
/// that has none; None when every conversation is detached.
pub(super) fn main_selection(popped: &Popped, selected: Option<Uuid>, order: &[Option<Uuid>]) -> Option<Option<Uuid>> {
    if !popped.contains(selected) {
        return Some(selected);
    }
    let at = order.iter().position(|c| *c == selected).unwrap_or(0);
    order
        .iter()
        .skip(at + 1)
        .chain(order.iter().take(at))
        .copied()
        .find(|c| !popped.contains(*c))
}

/// The popped-out conversations, read by the column's menus while the
/// Conversations window draws (`conv_menu.rs`).
fn shared_id() -> egui::Id {
    egui::Id::unique("conversations_popped_out")
}

pub(super) fn share(ctx: &egui::Context, popped: &Popped) {
    let list: Vec<Option<Uuid>> = popped.conversations().collect();
    ctx.data_mut(|d| d.insert_temp(shared_id(), list));
}

fn shared_contains(ctx: &egui::Context, conversation: Option<Uuid>) -> bool {
    ctx.data(|d| d.get_temp::<Vec<Option<Uuid>>>(shared_id()))
        .is_some_and(|list| list.contains(&conversation))
}

/// The row of a conversation's menu: "Detach" into its own window, or
/// "Attach to Conversations" when it has one.
pub(super) fn menu_row(ui: &mut egui::Ui, p: &Palette, actions: &mut Vec<ConvAction>, conversation: Option<Uuid>) {
    if shared_contains(ui.ctx(), conversation) {
        if crate::ui::menu::item(ui, p, "login-2", aurora_i18n::tr!("ui-chat-attach-to-conversations")) {
            actions.push(ConvAction::DockBack(conversation));
        }
    } else if crate::ui::menu::item(ui, p, "external-link", aurora_i18n::tr!("common-detach")) {
        actions.push(ConvAction::PopOut(conversation));
    }
}

/// The mark of an entry whose conversation is in its own window: the icon
/// of "Detach", in muted.
pub(super) const MARK_ICON: &str = "external-link";

/// That mark in `slot`, the place of the entry's unread count.
pub(super) fn paint_mark(ui: &egui::Ui, p: &Palette, slot: egui::Rect) {
    super::thread::paint_icon(
        ui.painter(),
        MARK_ICON,
        egui::Rect::from_center_size(slot.center(), egui::Vec2::splat(12.0)),
        p.muted,
    );
}

/// What the windows draw with.
pub(super) struct Env<'a> {
    pub p: &'a Palette,
    pub icons: &'a crate::ui::icons::Icons,
    pub emoji: &'a mut crate::ui::emoji::Emoji,
    pub pics: &'a HashMap<Uuid, egui::TextureHandle>,
    pub images: &'a HashMap<Uuid, egui::TextureHandle>,
    pub gestures: &'a crate::gestures::Manager,
    pub style: crate::settings::ChatStyle,
}

/// Draw the windows of their own. A conversation that ended loses its
/// window; a window closed by its cross closes its conversation (the nearby
/// chat's is put away, still detached), its title button docks it back.
pub(super) fn show(ctx: &egui::Context, env: Env, world: &mut World, st: &mut ChatUi, actions: &mut Vec<ConvAction>, main_open: &mut bool) {
    let Env {
        p,
        icons,
        emoji,
        pics,
        images,
        gestures,
        style,
    } = env;
    for floater in st.popped.let_go.drain(..) {
        crate::ui::widgets::closed_by_user(ctx, &floater);
    }
    let sessions: HashMap<Uuid, usize> = st.reorder.sessions(world).into_iter().collect();
    st.popped
        .windows
        .retain(|w| w.conversation.is_none_or(|id| sessions.contains_key(&id)));
    if st.popped.windows.is_empty() {
        return;
    }
    let own_name = world.own_name();
    let work = crate::ui::layout::work_area(ctx);
    let default = egui::Rect::from_center_size(work.center(), DEFAULT_SIZE);
    // (taken out while they draw: the panes reach `st`)
    let mut windows = std::mem::take(&mut st.popped.windows);
    let mut closed = Vec::new();
    let mut docked = Vec::new();
    for w in &mut windows {
        if w.hidden {
            continue;
        }
        if std::mem::take(&mut w.held) {
            ctx.request_repaint();
            continue;
        }
        if std::mem::take(&mut w.raise) {
            let mut open = true;
            crate::ui::widgets::open_floater(ctx, &w.floater, &mut open);
            ctx.move_to_top(egui::LayerId::new(egui::Order::Middle, egui::Id::unique(w.floater.as_str())));
        }
        let (title, unread) = match w.conversation {
            None => (aurora_i18n::tr!("common-nearby-chat").to_owned(), world.chat_badge),
            Some(id) => (super::sidebar::tab_title(world, &id), sessions.get(&id).copied().unwrap_or(0)),
        };
        let mut open = true;
        let mut dock = super::docking::title_drop(ctx, p, &w.floater);
        let mut floater = crate::ui::widgets::Floater::new(&w.floater, title, default.min, default.size())
            .chat()
            .action("login-2", aurora_i18n::tr!("ui-chat-attach-to-conversations"), &mut dock)
            .attention(unread > 0)
            .steady_size();
        // Nearby chat keeps its own save_rect (floater_fs_nearby_chat.xml),
        // not Conversation's: an IM must not overwrite its place and size.
        floater = floater.cascade(match w.conversation {
            Some(_) => crate::ui::widgets::CascadeGroup::Conversation,
            None => crate::ui::widgets::CascadeGroup::Nearby,
        });
        if style.workspace() {
            floater = floater.flush_body();
        }
        floater.min_size = floater.min_size.max(MIN_SIZE);
        w.view.swap(st);
        workspace::members_asked(ctx, &w.floater, style.workspace(), st);
        WINDOW.with(|cell| cell.set(Some(w.conversation)));
        let (conversation, minimized) = (w.conversation, crate::ui::widgets::floater_minimized(ctx, &w.floater));
        floater.show(ctx, p, &mut open, |ui| {
            let focus_before = super::focus_before_body(ui);
            if style.workspace() {
                let h = ui.available_height().max(MIN_SIZE.y - 40.0);
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    ui.set_height(h);
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    let compact = style == crate::settings::ChatStyle::Compact;
                    workspace::pane(ui, p, icons, emoji, pics, images, gestures, world, st, actions, compact, false, h);
                });
            } else {
                let h = (ui.available_height() - 6.0).max(140.0);
                ui.vertical(|ui| {
                    super::classic_pane(ui, p, icons, emoji, pics, gestures, world, st, actions, h, &own_name);
                });
            }
            if !minimized {
                super::press_focuses_field(ui, focus_before, egui::Id::unique(("conv_input", conversation)));
            }
        });
        WINDOW.with(|cell| cell.set(None));
        // the keyboard of the field drawn in this window
        let field = st.typing_field.take();
        w.view.swap(st);
        if let Some(f) = field.filter(|f| f.to.is_some() || f.typed || f.sent) {
            st.typing_field = Some(f);
        } else if st.typing_field.is_none() {
            st.typing_field = field;
        }
        if dock {
            docked.push(w.conversation);
        } else if !open {
            closed.push(w.conversation);
        }
    }
    // windows popped out while these drew (none so far) come after them
    windows.append(&mut st.popped.windows);
    st.popped.windows = windows;
    for c in docked {
        st.dock_back(ctx, c, main_open);
    }
    for c in closed {
        match c {
            Some(id) => {
                st.popped.remove(c);
                actions.push(ConvAction::Close(id));
            }
            // Closed is not attached (#6938): ChatHistoryTornOff changes
            // only when the nearby chat leaves its container or joins it
            // (FSFloaterIMContainer::removeFloater, addFloater), and
            // FSFloaterNearbyChat::openFloater then shows it in its own
            // window. The Second Life viewer and Alchemy do the same
            // (LLFloaterIMNearbyChat::closeHostedFloater only hides it,
            // onTearOffClicked alone writes NearbyChatIsNotTornOff). This
            // reverses, for closing only, #1026, which docked it here.
            None => {
                st.popped.set_hidden(None, true);
            }
        }
    }
}

/// The conversations in sight in their own windows: drawn, not minimized,
/// no close waiting.
pub(super) fn in_sight<'a>(ctx: &'a egui::Context, popped: &'a Popped) -> impl Iterator<Item = Option<Uuid>> + 'a {
    popped
        .windows
        .iter()
        .filter(|w| {
            !w.hidden && !crate::ui::widgets::floater_minimized(ctx, &w.floater) && !crate::ui::widgets::close_waits(ctx, &w.floater)
        })
        .map(|w| w.conversation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::ChatStyle;

    fn id(n: u128) -> Option<Uuid> {
        Some(Uuid::from_u128(n))
    }

    #[test]
    fn session_layout_round_trip_keeps_nearby_without_account_state() {
        use crate::settings::{NearbyChatWindow, Settings};
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(old.nearby_chat_window, NearbyChatWindow::Docked);
        assert!(!old.show_camera_controls && !old.show_movement_controls);
        for state in [NearbyChatWindow::Docked, NearbyChatWindow::Detached, NearbyChatWindow::Hidden] {
            for camera in [false, true] {
                for movement in [false, true] {
                    let mut settings = Settings {
                        nearby_chat_window: state,
                        show_camera_controls: camera,
                        show_movement_controls: movement,
                        ..Settings::default()
                    };
                    let mut st = ChatUi::from_settings(&settings);
                    // Private conversation state is deliberately not a layout.
                    st.popped.pop_out(id(77), false, false, true);
                    st.input = "private unsent draft".into();
                    st.remember_layout(&mut settings);
                    let saved = serde_json::to_string(&settings).unwrap();
                    let loaded: Settings = serde_json::from_str(&saved).unwrap();
                    let restored = ChatUi::from_settings(&loaded);
                    assert_eq!(restored.popped.nearby_state(), state);
                    assert!(!restored.popped.contains(id(77)));
                    assert!(restored.input.is_empty());
                    assert!(!restored.focus_request && !restored.conv_focus_request);
                    if let Some(w) = restored.popped.windows.first() {
                        assert_eq!(w.floater, "conversation:nearby");
                        assert!(!w.raise && !w.view.conv_focus_request);
                        assert_eq!(w.hidden, state == NearbyChatWindow::Hidden);
                    }
                    let panels = crate::ui::Panels::from_settings(&loaded);
                    assert_eq!(panels.camera_controls, camera);
                    assert_eq!(panels.movement_controls, movement);
                }
            }
        }
    }

    #[test]
    fn session_layout_tracks_hide_show_and_dock() {
        use crate::settings::{NearbyChatWindow, Settings};
        let mut settings = Settings::default();
        let mut st = ChatUi::from_settings(&settings);
        st.popped.pop_out(None, false, false, false);
        st.remember_layout(&mut settings);
        assert_eq!(settings.nearby_chat_window, NearbyChatWindow::Detached);
        st.popped.set_hidden(None, true);
        st.remember_layout(&mut settings);
        assert_eq!(settings.nearby_chat_window, NearbyChatWindow::Hidden);
        // Same reset path as logout: nearby remains detached but hidden.
        st = ChatUi::from_settings(&settings);
        assert!(st.nearby_apart());
        st.popped.raise(None, false);
        st.remember_layout(&mut settings);
        assert_eq!(settings.nearby_chat_window, NearbyChatWindow::Detached);
        st.popped.remove(None);
        st.remember_layout(&mut settings);
        assert_eq!(settings.nearby_chat_window, NearbyChatWindow::Docked);
        assert!(!ChatUi::from_settings(&settings).nearby_apart());
    }

    #[test]
    fn session_layout_keeps_nearby_geometry_after_memory_reload() {
        use crate::settings::{NearbyChatWindow, Settings};
        let p = crate::theme::Theme::default().palette();
        for style in [ChatStyle::Aurora, ChatStyle::Compact, ChatStyle::Bubbles, ChatStyle::Legacy] {
            let mut kit = Kit::new(style);
            kit.st = ChatUi::from_settings(&Settings {
                nearby_chat_window: NearbyChatWindow::Detached,
                ..Settings::default()
            });
            let mut frames = crate::ui::widgets::elide_tests::Frames::new();
            for _ in 0..4 {
                frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
            }
            crate::ui::widgets::place_floater(&frames.ctx, &floater_id(None), egui::pos2(72.0, 110.0), egui::vec2(460.0, 380.0));
            for _ in 0..4 {
                frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
            }
            let key = egui::Id::unique(floater_id(None));
            let before = frames.ctx.memory(|m| m.area_rect(key)).unwrap();
            let saved = crate::ui::layout::text(&frames.ctx).unwrap();
            let mut settings = Settings::default();
            kit.st.remember_layout(&mut settings);
            // Recreate both UI and egui memory, like a process restart.
            kit.st = ChatUi::from_settings(&settings);
            let mut next = crate::ui::widgets::elide_tests::Frames::new();
            let memory: egui::Memory = ron::from_str(&saved).unwrap();
            next.ctx.memory_mut(|m| *m = memory);
            for _ in 0..4 {
                next.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
            }
            let after = next.ctx.memory(|m| m.area_rect(key)).unwrap();
            assert!((before.min - after.min).length() < 1.0, "{style:?}: {before:?} -> {after:?}");
            assert!((before.size() - after.size()).length() < 1.0, "{style:?}: {before:?} -> {after:?}");
        }
    }

    /// Nearby's save_rect alone restores size when egui's AreaState was lost
    /// (the case that fell back to the default 394 × 332 without CascadeGroup::Nearby).
    #[test]
    fn nearby_save_rect_restores_size_without_area_state() {
        use crate::settings::{NearbyChatWindow, Settings};
        let p = crate::theme::Theme::default().palette();
        let wanted = egui::vec2(460.0, 380.0);
        let mut kit = Kit::new(ChatStyle::Aurora);
        kit.st = ChatUi::from_settings(&Settings {
            nearby_chat_window: NearbyChatWindow::Detached,
            ..Settings::default()
        });
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        for _ in 0..4 {
            frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
        }
        crate::ui::widgets::place_floater(&frames.ctx, &floater_id(None), egui::pos2(72.0, 110.0), wanted);
        for _ in 0..4 {
            frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
        }
        let saved_id = crate::ui::widgets::CascadeGroup::Nearby.test_saved_id();
        let rect = frames
            .ctx
            .data_mut(|d| d.get_persisted::<egui::Rect>(saved_id))
            .expect("Nearby save_rect");
        assert!((rect.size() - wanted).length() < 1.0, "{rect:?}");
        let mut settings = Settings::default();
        kit.st.remember_layout(&mut settings);
        kit.st = ChatUi::from_settings(&settings);
        // Fresh memory: only the Nearby rect, no AreaState for the floater.
        let mut next = crate::ui::widgets::elide_tests::Frames::new();
        next.ctx.data_mut(|d| d.insert_persisted(saved_id, rect));
        for _ in 0..6 {
            next.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
        }
        let after = next
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique(floater_id(None))))
            .expect("nearby window");
        assert!(
            (after.size() - wanted).length() < 1.0,
            "expected {wanted:?}, got {:?}",
            after.size()
        );
        assert!((after.min - rect.min).length() < 1.0, "pos {after:?} vs {rect:?}");
    }

    /// Cold start before a Nearby save_rect exists: egui keeps pivot_pos but
    /// drops size. Cascade must not shove the window to the work-area centre.
    #[test]
    fn nearby_cold_start_keeps_persisted_place_without_save_rect() {
        use crate::settings::{NearbyChatWindow, Settings};
        let p = crate::theme::Theme::default().palette();
        let place = egui::pos2(120.0, 180.0);
        let mut kit = Kit::new(ChatStyle::Aurora);
        kit.st = ChatUi::from_settings(&Settings {
            nearby_chat_window: NearbyChatWindow::Detached,
            ..Settings::default()
        });
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        for _ in 0..4 {
            frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
        }
        crate::ui::widgets::place_floater(&frames.ctx, &floater_id(None), place, egui::vec2(520.0, 400.0));
        for _ in 0..4 {
            frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
        }
        let key = egui::Id::unique(floater_id(None));
        let before = frames.ctx.memory(|m| m.area_rect(key)).unwrap();
        // Like egui's disk restore: keep pivot_pos, drop size and save_rect.
        let pivot = egui::AreaState::load(&frames.ctx, key).and_then(|s| s.pivot_pos).expect("pivot");
        let mut settings = Settings::default();
        kit.st.remember_layout(&mut settings);
        kit.st = ChatUi::from_settings(&settings);
        let mut next = crate::ui::widgets::elide_tests::Frames::new();
        next.ctx.memory_mut(|m| {
            m.areas_mut().set_state(
                egui::LayerId::new(egui::Order::Middle, key),
                egui::AreaState {
                    pivot_pos: Some(pivot),
                    ..Default::default()
                },
            );
        });
        for _ in 0..6 {
            next.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
        }
        let after = next.ctx.memory(|m| m.area_rect(key)).unwrap();
        assert!(
            (after.min - before.min).length() < 2.0,
            "place must survive without save_rect: before={before:?} after={after:?}"
        );
        let center = crate::ui::layout::work_area(&next.ctx).center() - DEFAULT_SIZE * 0.5;
        assert!(
            (after.min - center).length() > 40.0,
            "must not jump to the default centre ({center:?}), got {after:?}"
        );
    }

    const JANE: Uuid = Uuid::from_u128(0xA);

    /// The Conversations window closed and Jane's conversation in its own.
    struct Kit {
        world: World,
        st: ChatUi,
        icons: Option<crate::ui::icons::Icons>,
        emoji: crate::ui::emoji::Emoji,
        contacts: crate::ui::contacts::ContactsUi,
        contacts_settings: crate::ui::contacts::ContactsSettings,
        gestures: crate::gestures::Manager,
        actions: Vec<ConvAction>,
        /// The Conversations window is open.
        main_open: bool,
        show_contacts_tab: bool,
        contacts_open: bool,
    }

    impl Kit {
        fn new(style: ChatStyle) -> Kit {
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            for k in 0..30 {
                world.conversation_line(
                    JANE,
                    crate::world::ChatLine {
                        time: std::time::SystemTime::now(),
                        from: "Jane".into(),
                        text: format!("line {k} {}", "long words ".repeat(k % 7)),
                        kind: crate::world::ChatKind::Im,
                        source: JANE,
                        origin: crate::world::Origin::Live,
                        blocked: false,
                        beyond_range: false,
                        speaker: Default::default(),
                        private_history: false,
                    },
                );
            }
            let mut st = ChatUi {
                style,
                ..ChatUi::default()
            };
            st.popped.pop_out(Some(JANE), false, false, false);
            Kit {
                world,
                st,
                icons: None,
                emoji: crate::ui::emoji::Emoji::load(),
                contacts: Default::default(),
                contacts_settings: Default::default(),
                gestures: Default::default(),
                actions: Vec::new(),
                main_open: false,
                show_contacts_tab: false,
                contacts_open: false,
            }
        }

        fn show(&mut self, ctx: &egui::Context, p: &Palette) {
            let icons = self.icons.get_or_insert_with(|| crate::ui::icons::Icons::load(ctx, None));
            let pics = HashMap::new();
            crate::ui::close_key::begin(ctx);
            let mut open = self.main_open;
            self.actions.extend(super::super::show(
                ctx,
                p,
                icons,
                &mut self.emoji,
                &pics,
                &pics,
                &mut self.world,
                &self.gestures,
                &mut self.st,
                &mut self.contacts,
                &mut self.contacts_settings,
                self.show_contacts_tab,
                None,
                &mut open,
            ));
            self.main_open = open;
            if self.contacts_settings.torn_off {
                let (actions, _) = crate::ui::contacts::window(
                    ctx,
                    p,
                    &mut self.world,
                    &mut self.contacts,
                    &mut self.contacts_settings,
                    &crate::ui::contacts::Pics {
                        avatars: &pics,
                        images: &pics,
                    },
                    None,
                    &mut self.contacts_open,
                );
                if actions
                    .iter()
                    .any(|a| matches!(a, crate::ui::contacts::ContactsAction::ToggleTornOff))
                {
                    self.contacts_settings.torn_off = false;
                    self.contacts_open = false;
                    self.st.contacts = true;
                    self.main_open = true;
                }
            }
        }
    }

    fn docking_fixture(style: ChatStyle, scale: f32) -> (Kit, crate::ui::widgets::elide_tests::Frames) {
        let mut kit = Kit::new(style);
        kit.main_open = true;
        kit.show_contacts_tab = true;
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        frames.ctx.set_pixels_per_point(scale);
        crate::ui::widgets::place_floater(&frames.ctx, "conversations", egui::pos2(520.0, 40.0), egui::vec2(700.0, 650.0));
        crate::ui::widgets::place_floater(&frames.ctx, &floater_id(Some(JANE)), egui::pos2(40.0, 60.0), DEFAULT_SIZE);
        for _ in 0..4 {
            frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &crate::theme::Theme::default().palette()));
        }
        (kit, frames)
    }

    fn pointer_drag(frames: &mut crate::ui::widgets::elide_tests::Frames, kit: &mut Kit, from: egui::Pos2, to: egui::Pos2) {
        let p = crate::theme::Theme::default().palette();
        frames.run(vec![egui::Event::PointerMoved(from)], |ui| kit.show(ui.ctx(), &p));
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frames.run(vec![button(from, true)], |ui| kit.show(ui.ctx(), &p));
        frames.run(vec![egui::Event::PointerMoved(to)], |ui| kit.show(ui.ctx(), &p));
        frames.run(vec![button(to, false)], |ui| kit.show(ui.ctx(), &p));
        for _ in 0..4 {
            frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
        }
    }

    /// A chat's window put away or docked back opens inside the next time;
    /// the ones left alone stay outside.
    #[test]
    fn a_chat_window_outside_put_away_or_docked_opens_inside_the_next_time() {
        let p = crate::theme::Theme::default().palette();
        let (mut kit, mut frames) = docking_fixture(ChatStyle::Aurora, 1.0);
        let ctx = frames.ctx.clone();
        let window = egui::Id::unique(floater_id(Some(JANE)));
        crate::outside::want(&ctx, window, true);
        frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
        assert!(crate::outside::wanted(&ctx, window));
        assert!(kit.st.popped.set_hidden(Some(JANE), true));
        frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
        assert!(!crate::outside::wanted(&ctx, window));
        assert!(kit.st.popped.set_hidden(Some(JANE), false));
        crate::outside::want(&ctx, window, true);
        frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
        assert!(crate::outside::wanted(&ctx, window));
        assert!(kit.st.popped.remove(Some(JANE)));
        frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
        assert!(!crate::outside::wanted(&ctx, window));
    }

    #[test]
    fn detached_entries_leave_every_chat_style_and_return_when_docked() {
        let p = crate::theme::Theme::default().palette();
        for style in [ChatStyle::Aurora, ChatStyle::Compact, ChatStyle::Bubbles, ChatStyle::Legacy] {
            let (mut kit, mut frames) = docking_fixture(style, 1.0);
            for (id, name, group) in [
                (Uuid::from_u128(0xB), "Group dock test", true),
                (Uuid::from_u128(0xC), "Conference dock test", false),
            ] {
                let mut session = crate::world::groups::SessionInfo::default();
                session.name = name.into();
                session.group = group;
                kit.world.groups.sessions.insert(id, session);
                kit.world.conversation_line(
                    id,
                    crate::world::ChatLine {
                        time: std::time::SystemTime::now(),
                        from: name.into(),
                        text: "hello".into(),
                        kind: crate::world::ChatKind::Im,
                        source: id,
                        origin: crate::world::Origin::Live,
                        blocked: false,
                        beyond_range: false,
                        speaker: Default::default(),
                        private_history: false,
                    },
                );
                kit.st.popped.pop_out(Some(id), false, false, false);
                kit.st.popped.set_hidden(Some(id), true);
            }
            // The names must be absent specifically from the host's column,
            // even while the detached conversation still renders its name.
            let host = frames.ctx.memory(|m| m.area_rect(egui::Id::unique("conversations"))).unwrap();
            let name = kit.world.session_title(&JANE);
            let in_column = |texts: &[crate::ui::widgets::elide_tests::Text], name: &str| {
                texts
                    .iter()
                    .any(|t| t.source == name && host.contains(t.rect.center()) && t.rect.right() < host.left() + 250.0)
            };
            let texts = frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
            assert!(!in_column(&texts, &name), "{style:?}: detached IM is absent");
            assert!(!in_column(&texts, "Group dock test"), "{style:?}: detached group is absent");
            assert!(
                !in_column(&texts, "Conference dock test"),
                "{style:?}: detached conference is absent"
            );
            kit.st.dock_back(&frames.ctx, Some(JANE), &mut kit.main_open);
            let mut texts = Vec::new();
            for _ in 0..4 {
                texts = frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
            }
            assert!(in_column(&texts, &name), "{style:?}: docked IM returns");
            kit.st.popped.pop_out(None, false, false, false);
            crate::ui::widgets::place_floater(&frames.ctx, &floater_id(None), egui::pos2(40.0, 450.0), DEFAULT_SIZE);
            kit.contacts_settings.torn_off = true;
            for _ in 0..4 {
                texts = frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
            }
            assert!(
                !in_column(&texts, aurora_i18n::tr!("common-nearby-chat")),
                "{style:?}: detached nearby chat"
            );
            assert!(
                !in_column(&texts, aurora_i18n::tr!("common-contacts")),
                "{style:?}: detached Contacts"
            );
        }
    }

    #[test]
    fn title_drops_dock_conversations_and_contacts_in_every_style() {
        for style in [ChatStyle::Aurora, ChatStyle::Compact, ChatStyle::Bubbles, ChatStyle::Legacy] {
            for scale in [1.0, 1.5] {
                for source in [Some(JANE), None] {
                    let (mut kit, mut frames) = docking_fixture(style, scale);
                    // as the theme: a long title takes no drag for its text
                    frames.ctx.all_styles_mut(|s| s.interaction.selectable_labels = false);
                    if source.is_none() {
                        kit.st.popped.pop_out(None, false, false, false);
                        crate::ui::widgets::place_floater(&frames.ctx, &floater_id(None), egui::pos2(40.0, 450.0), DEFAULT_SIZE);
                    }
                    kit.st.drafts.insert(source, "Keep my draft".into());
                    let p = crate::theme::Theme::default().palette();
                    for _ in 0..4 {
                        frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
                    }
                    let title = frames
                        .ctx
                        .read_response(egui::Id::unique(floater_id(source)).with("title_double_click"))
                        .unwrap()
                        .rect;
                    let target = frames
                        .ctx
                        .memory(|m| m.area_rect(egui::Id::unique("conversations")))
                        .unwrap()
                        .center();
                    pointer_drag(&mut frames, &mut kit, title.center(), target);
                    assert!(
                        !kit.st.popped.contains(source),
                        "{style:?} at {scale}: {source:?} docks on title release"
                    );
                    assert!(kit.main_open && !kit.st.contacts && kit.st.selected == source);
                    assert_eq!(kit.st.drafts.get(&source).map(String::as_str), Some("Keep my draft"));
                    assert!(!kit.actions.iter().any(|a| matches!(a, ConvAction::Close(_))));
                }
                let (mut kit, mut frames) = docking_fixture(style, scale);
                kit.contacts_settings.torn_off = true;
                kit.contacts_open = true;
                crate::ui::widgets::place_floater(&frames.ctx, "contacts", egui::pos2(40.0, 450.0), egui::vec2(430.0, 390.0));
                for _ in 0..4 {
                    frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &crate::theme::Theme::default().palette()));
                }
                let title = frames
                    .ctx
                    .read_response(egui::Id::unique("contacts").with("title_double_click"))
                    .unwrap()
                    .rect;
                let target = frames
                    .ctx
                    .memory(|m| m.area_rect(egui::Id::unique("conversations")))
                    .unwrap()
                    .center();
                pointer_drag(&mut frames, &mut kit, title.center(), target);
                assert!(
                    !kit.contacts_settings.torn_off && kit.st.contacts,
                    "{style:?} at {scale}: Contacts docks"
                );
            }
        }
    }

    #[test]
    fn docking_requires_a_title_drag_and_an_expanded_visible_host() {
        for mode in ["outside", "body", "resize", "closed", "minimized", "click"] {
            let (mut kit, mut frames) = docking_fixture(ChatStyle::Aurora, 1.0);
            let source = egui::Id::unique(floater_id(Some(JANE)));
            let title = frames.ctx.read_response(source.with("title_double_click")).unwrap().rect;
            let source_rect = frames.ctx.memory(|m| m.area_rect(source)).unwrap();
            if mode == "closed" {
                kit.main_open = false;
            }
            if mode == "minimized" {
                frames
                    .ctx
                    .data_mut(|d| d.insert_persisted(egui::Id::unique(("conversations", "minimized")), true));
            }
            let from = match mode {
                "body" => source_rect.center(),
                "resize" => source_rect.max - egui::vec2(1.0, 1.0),
                _ => title.center(),
            };
            let to = match mode {
                "outside" => egui::pos2(450.0, 300.0),
                "click" => from + egui::vec2(2.0, 1.0),
                _ => egui::pos2(900.0, 300.0),
            };
            pointer_drag(&mut frames, &mut kit, from, to);
            assert!(kit.st.popped.contains(Some(JANE)), "{mode} must leave the conversation detached");
        }
    }

    #[test]
    fn closing_a_conversation_leaves_a_torn_off_nearby_chat_alone() {
        let mut st = ChatUi::default();
        st.popped.pop_out(None, false, false, false);
        // the user put the nearby chat away (the same state as minimizing it)
        assert!(st.popped.set_hidden(None, true));
        st.popped.windows.iter_mut().for_each(|w| w.raise = false);
        st.selected = Some(JANE);
        // the last conversation closes: the nearby chat is what is left
        st.select_after_close(None);
        assert_eq!(
            st.selected,
            Some(JANE),
            "the window does not show the nearby chat, which has its own"
        );
        assert!(!st.popped.shown(None), "the torn-off nearby chat stays put away");
        assert!(!st.popped.raise_pending(None), "it is not asked to come to the front");
        // a conversation in its own window still comes forward when it is the next one
        st.popped.pop_out(Some(JANE), false, false, false);
        st.popped.windows.iter_mut().for_each(|w| w.raise = false);
        st.select_after_close(Some(JANE));
        assert!(st.popped.raise_pending(Some(JANE)));
    }

    const STYLES: [ChatStyle; 4] = [ChatStyle::Aurora, ChatStyle::Compact, ChatStyle::Bubbles, ChatStyle::Legacy];
    /// Where the tests below put the nearby chat's window or Contacts: not
    /// where either opens by itself.
    const PLACE: egui::Pos2 = egui::pos2(56.0, 420.0);
    const SIZE: egui::Vec2 = egui::vec2(452.0, 402.0);

    fn settle(frames: &mut crate::ui::widgets::elide_tests::Frames, kit: &mut Kit) {
        let p = crate::theme::Theme::default().palette();
        for _ in 0..4 {
            frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
        }
    }

    /// Clicks a title bar button of `floater`: `floater_close`, or the
    /// action whose icon is `icon`.
    fn click_title(frames: &mut crate::ui::widgets::elide_tests::Frames, kit: &mut Kit, floater: &str, icon: Option<&str>) {
        let id = match icon {
            Some(icon) => egui::Id::unique(("floater_action", floater, icon)),
            None => egui::Id::unique(("floater_close", floater)),
        };
        let pos = frames
            .ctx
            .data(|d| d.get_temp::<egui::Rect>(id))
            .unwrap_or_else(|| panic!("{icon:?} is shown in {floater}"))
            .center();
        let p = crate::theme::Theme::default().palette();
        frames.run(vec![egui::Event::PointerMoved(pos)], |ui| kit.show(ui.ctx(), &p));
        for pressed in [true, false] {
            let button = egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frames.run(vec![button], |ui| kit.show(ui.ctx(), &p));
        }
        settle(frames, kit);
    }

    /// Closes `floater`, by its cross or with Ctrl+W.
    fn close(frames: &mut crate::ui::widgets::elide_tests::Frames, kit: &mut Kit, floater: &str, cross: bool) {
        if cross {
            return click_title(frames, kit, floater, None);
        }
        let p = crate::theme::Theme::default().palette();
        frames
            .ctx
            .move_to_top(egui::LayerId::new(egui::Order::Middle, egui::Id::unique(floater)));
        frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
        // (released too: a key still down makes the next press a repeat)
        for pressed in [true, false] {
            let key = egui::Event::Key {
                key: egui::Key::W,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            };
            frames.run(vec![key], |ui| kit.show(ui.ctx(), &p));
        }
        settle(frames, kit);
    }

    fn drawn(frames: &crate::ui::widgets::elide_tests::Frames, floater: &str) -> bool {
        let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::unique(floater));
        frames.ctx.memory(|m| m.areas().visible_last_frame(&layer))
    }

    fn rect_of(frames: &crate::ui::widgets::elide_tests::Frames, floater: &str) -> egui::Rect {
        frames.ctx.memory(|m| m.area_rect(egui::Id::unique(floater))).expect("its window")
    }

    fn same_place(before: egui::Rect, after: egui::Rect, what: &str) {
        assert!(
            (before.min - after.min).length() < 1.0 && (before.size() - after.size()).length() < 1.0,
            "{what}: {before:?} -> {after:?}"
        );
    }

    /// Conversations closed, Jane's conversation in its own window, and the
    /// nearby chat (or Contacts) detached at `PLACE`.
    fn detached_fixture(style: ChatStyle, contacts: bool) -> (Kit, crate::ui::widgets::elide_tests::Frames, String) {
        let mut kit = Kit::new(style);
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        crate::ui::widgets::place_floater(&frames.ctx, &floater_id(Some(JANE)), egui::pos2(800.0, 60.0), DEFAULT_SIZE);
        let source = if contacts {
            kit.contacts_settings.torn_off = true;
            kit.contacts_open = true;
            "contacts".to_owned()
        } else {
            kit.st.popped.pop_out(None, false, false, false);
            floater_id(None)
        };
        settle(&mut frames, &mut kit);
        crate::ui::widgets::place_floater(&frames.ctx, &source, PLACE, SIZE);
        settle(&mut frames, &mut kit);
        assert!(drawn(&frames, &source), "{style:?}: {source} shows");
        (kit, frames, source)
    }

    /// A close that still waits (the window outside closed while the
    /// interface is hidden) counts as done: each way in brings the nearby
    /// chat back, and the close no longer takes it away.
    #[test]
    fn the_user_brings_back_a_nearby_chat_whose_close_still_waits() {
        type WayIn = fn(&mut Kit, &egui::Context);
        let ways: [(&str, WayIn); 6] = [
            ("the shortcut", |kit, ctx| kit.st.toggle_nearby_chat(ctx, &mut kit.main_open)),
            ("the chat island's button", |kit, ctx| kit.st.toggle_nearby_window(ctx)),
            ("the Conversations button", |kit, ctx| {
                crate::ui::widgets::toggle_floater(ctx, "conversations", &mut kit.main_open);
            }),
            ("Enter, back to the last field used", |kit, ctx| {
                kit.st.bar_mode = crate::settings::ChatBar::ConversationsOnly;
                kit.st.enter_last_field = true;
                kit.st.last_field = super::super::ChatField::Conversation(None);
                kit.st.start_chat(ctx, kit.main_open, |_| true);
                kit.st.follow_bar_mode(ctx, &mut kit.main_open);
            }),
            ("a notification clicked", |kit, _| {
                kit.world.social.focus_im = Some(Uuid::nil());
                kit.world.social.focus_im_to_type = true;
            }),
            ("a notification of the desktop clicked", |kit, ctx| {
                assert!(kit.st.show_nearby_window(ctx));
            }),
        ];
        for style in STYLES {
            for (way, open) in ways {
                let (mut kit, mut frames, source) = detached_fixture(style, false);
                let ctx = frames.ctx.clone();
                crate::ui::widgets::close_floater(&ctx, &source);
                open(&mut kit, &ctx);
                settle(&mut frames, &mut kit);
                assert!(drawn(&frames, &source), "{style:?}, {way}: shown again");
                assert!(kit.st.popped.shown(None), "{style:?}, {way}: not put away");
            }
        }
    }

    /// A call shows a conversation whose close still waits, while something
    /// else asked for the keyboard in the same frame: the user's close stays.
    #[test]
    fn a_call_leaves_a_close_that_still_waits() {
        for style in STYLES {
            let (mut kit, mut frames, source) = detached_fixture(style, false);
            let ctx = frames.ctx.clone();
            crate::ui::widgets::close_floater(&ctx, &source);
            kit.st.conv_focus_request = true;
            kit.world.social.focus_im = Some(Uuid::nil());
            settle(&mut frames, &mut kit);
            assert!(!drawn(&frames, &source) && !kit.st.popped.shown(None), "{style:?}: closed");
        }
    }

    /// A click on a desktop notification while the interface is hidden: the
    /// nearby chat counts as shown at once, for a logout before the next draw.
    #[test]
    fn a_notification_clicked_shows_the_nearby_chat_before_it_is_drawn() {
        let (mut kit, mut frames, source) = detached_fixture(ChatStyle::Aurora, false);
        close(&mut frames, &mut kit, &source, true);
        assert!(!kit.st.popped.shown(None));
        assert!(kit.st.show_nearby_window(&frames.ctx.clone()));
        assert!(kit.st.popped.shown(None));
        assert!(!kit.st.popped.focus_requested(None), "the keyboard stays where it is");
    }

    /// Conversations opened by its shortcut while the interface is hidden,
    /// with every conversation detached: the nearby chat is saved as shown by
    /// a logout that comes before the next draw. Not when the viewer opened
    /// the window, nor when it was closed again or has something to show.
    #[test]
    fn conversations_asked_before_a_logout_saves_the_nearby_chat_shown() {
        use crate::settings::NearbyChatWindow;
        for (toggles, contacts_tab, jane_detached, saved) in [
            (1, false, true, NearbyChatWindow::Detached),
            (0, false, true, NearbyChatWindow::Hidden),
            (2, false, true, NearbyChatWindow::Hidden),
            (1, true, true, NearbyChatWindow::Hidden),
            (1, false, false, NearbyChatWindow::Hidden),
        ] {
            let case = format!("{toggles} times, Contacts tab {contacts_tab}, Jane detached {jane_detached}");
            let (mut kit, mut frames, source) = detached_fixture(ChatStyle::Aurora, false);
            let ctx = frames.ctx.clone();
            kit.main_open = false;
            settle(&mut frames, &mut kit);
            close(&mut frames, &mut kit, &source, true);
            assert!(kit.st.popped.contains(Some(JANE)) && !kit.st.popped.shown(None), "{case}");
            if !jane_detached {
                kit.st.popped.remove(Some(JANE));
            }
            if toggles == 0 {
                kit.st.open_unasked(&ctx, &mut kit.main_open);
            }
            for _ in 0..toggles {
                crate::ui::widgets::toggle_floater(&ctx, "conversations", &mut kit.main_open);
            }
            kit.st.answer_asked_open(&ctx, &mut kit.world, kit.main_open, contacts_tab, false);
            let mut settings = crate::settings::Settings::default();
            kit.st.remember_layout(&mut settings);
            assert_eq!(settings.nearby_chat_window, saved, "{case}");
            // the next session does not take the request for its own
            kit.st.end_session(&ctx, &settings);
            assert!(!crate::ui::widgets::open_is_asked(&ctx, "conversations"), "{case}");
        }
    }

    /// Whatever else waits with that request, a logout before the next draw
    /// saves the nearby chat as that draw would leave it: a call about to
    /// open its conversation in a window of its own, and the nearby chat put
    /// away before the request or after it.
    #[test]
    fn a_logout_before_the_draw_saves_what_the_draw_would() {
        use crate::settings::NearbyChatWindow;
        type Steps = fn(&mut Kit, &egui::Context);
        fn ask(kit: &mut Kit, ctx: &egui::Context) {
            crate::ui::widgets::toggle_floater(ctx, "conversations", &mut kit.main_open);
        }
        // as the cross of its window outside (`app/outside.rs`)
        fn close_outside(kit: &mut Kit, ctx: &egui::Context) {
            crate::ui::widgets::close_floater(ctx, &floater_id(None));
            kit.st.nearby_closed_outside(ctx, &mut kit.world);
        }
        fn call(kit: &mut Kit, ctx: &egui::Context) {
            kit.st.popped.remove(Some(JANE));
            kit.st.popped.set_hidden(None, true);
            kit.world.social.focus_im = Some(JANE);
            kit.st.open_unasked(ctx, &mut kit.main_open);
            crate::ui::widgets::asked_open(ctx, "conversations", true);
        }
        let cases: [(&str, bool, Steps, NearbyChatWindow); 11] = [
            ("a call's own window", true, call, NearbyChatWindow::Detached),
            ("a call in Conversations", false, call, NearbyChatWindow::Hidden),
            (
                "asked, then closed outside",
                true,
                |kit, ctx| {
                    ask(kit, ctx);
                    close_outside(kit, ctx);
                },
                NearbyChatWindow::Hidden,
            ),
            (
                "closed outside, then asked",
                true,
                |kit, ctx| {
                    close_outside(kit, ctx);
                    ask(kit, ctx);
                },
                NearbyChatWindow::Detached,
            ),
            (
                "asked, closed outside, asked again",
                true,
                |kit, ctx| {
                    ask(kit, ctx);
                    close_outside(kit, ctx);
                    ask(kit, ctx);
                    ask(kit, ctx);
                },
                NearbyChatWindow::Detached,
            ),
            (
                "asked, then put away by the chat island's button",
                true,
                |kit, ctx| {
                    ask(kit, ctx);
                    kit.st.toggle_nearby_window(ctx);
                },
                NearbyChatWindow::Hidden,
            ),
            (
                "put away by the chat island's button, then asked",
                true,
                |kit, ctx| {
                    kit.st.toggle_nearby_window(ctx);
                    ask(kit, ctx);
                },
                NearbyChatWindow::Detached,
            ),
            ("closed outside alone", true, close_outside, NearbyChatWindow::Hidden),
            (
                "a desktop notification clicked, then put away by the chat island's button",
                true,
                |kit, ctx| {
                    kit.st.popped.set_hidden(None, true);
                    assert!(kit.st.show_nearby_window(ctx));
                    kit.st.toggle_nearby_window(ctx);
                },
                NearbyChatWindow::Hidden,
            ),
            (
                "a notification clicked, then closed outside",
                true,
                |kit, ctx| {
                    kit.world.social.focus_im = Some(Uuid::nil());
                    kit.world.social.focus_im_to_type = true;
                    close_outside(kit, ctx);
                },
                NearbyChatWindow::Hidden,
            ),
            (
                "asked, a detached conference getting its id",
                true,
                |kit, ctx| {
                    let conference = Uuid::from_u128(0xC0F);
                    for session in kit.world.social.ims.iter_mut().filter(|s| s.other == JANE) {
                        session.other = conference;
                    }
                    kit.world.social.conference_rekeys.push((JANE, conference));
                    kit.st.popped.set_hidden(None, true);
                    ask(kit, ctx);
                },
                NearbyChatWindow::Detached,
            ),
        ];
        for (case, own_windows, steps, saved) in cases {
            for draw in [false, true] {
                let (mut kit, mut frames, _) = detached_fixture(ChatStyle::Aurora, false);
                let ctx = frames.ctx.clone();
                kit.main_open = false;
                settle(&mut frames, &mut kit);
                kit.show_contacts_tab = false;
                // (set at the draw: not yet before the first one)
                kit.st.own_windows = draw && own_windows;
                steps(&mut kit, &ctx);
                if draw {
                    settle(&mut frames, &mut kit);
                }
                kit.st.answer_asked_open(&ctx, &mut kit.world, kit.main_open, false, own_windows);
                let mut settings = crate::settings::Settings::default();
                kit.st.remember_layout(&mut settings);
                // (as `App::remember_chat_windows`)
                if crate::ui::widgets::close_waits(&ctx, &floater_id(None)) {
                    settings.nearby_chat_window = NearbyChatWindow::Hidden;
                }
                assert_eq!(settings.nearby_chat_window, saved, "{case}, drawn {draw}");
            }
        }
    }

    /// A conference keeps its window's floater when the server gives it its
    /// id: the close that waits is that floater's.
    #[test]
    fn a_close_that_waits_is_dropped_for_a_conference_with_a_new_id() {
        let (mut kit, frames, _) = detached_fixture(ChatStyle::Aurora, false);
        let (ctx, source) = (frames.ctx.clone(), floater_id(Some(JANE)));
        let conference = Uuid::from_u128(0xC0F);
        kit.st.popped.rekey(JANE, conference);
        crate::ui::widgets::close_floater(&ctx, &source);
        assert!(crate::ui::widgets::close_waits(&ctx, &source));
        kit.st.drop_waiting_close(&ctx, Some(conference));
        assert!(!crate::ui::widgets::close_waits(&ctx, &source));
    }

    /// The Contacts tab opened by the user in the frame a call shows a
    /// conversation with its own window: Conversations stays open on it.
    #[test]
    fn contacts_opened_with_a_call_stays_open() {
        for style in STYLES {
            for asked in [false, true] {
                let (mut kit, mut frames, _) = detached_fixture(style, false);
                let ctx = frames.ctx.clone();
                kit.show_contacts_tab = true;
                kit.main_open = false;
                settle(&mut frames, &mut kit);
                kit.world.social.focus_im = Some(JANE);
                kit.st.open_unasked(&ctx, &mut kit.main_open);
                if asked {
                    // (`App::reveal_contacts`, docked)
                    kit.st.open_asked(&ctx, &mut kit.main_open);
                    kit.st.contacts = true;
                }
                settle(&mut frames, &mut kit);
                assert_eq!(kit.main_open, asked, "{style:?}");
                assert!(!asked || kit.st.contacts, "{style:?}: on Contacts");
            }
        }
    }

    /// #6938: closing a detached nearby chat or Contacts puts its window
    /// away, still detached, and each way in brings that window back where
    /// it was, at its size.
    #[test]
    fn closing_detached_pinned_windows_keeps_them_detached_and_shows_them_back_in_place() {
        type WayIn = (&'static str, fn(&mut Kit, &egui::Context));
        let nearby: [WayIn; 5] = [
            ("the chat bar's button", |kit, ctx| kit.st.toggle_nearby_window(ctx)),
            ("Communicate › Nearby Chat, Ctrl+H", |kit, ctx| {
                kit.st.toggle_nearby_chat(ctx, &mut kit.main_open);
            }),
            ("the Conversations button", |kit, ctx| {
                crate::ui::widgets::toggle_floater(ctx, "conversations", &mut kit.main_open);
            }),
            ("Enter with Conversations window only", |kit, ctx| {
                kit.st.bar_mode = crate::settings::ChatBar::ConversationsOnly;
                kit.st.start_chat(ctx, kit.main_open, |_| true);
                kit.st.follow_bar_mode(ctx, &mut kit.main_open);
            }),
            ("a notification of the nearby chat", |kit, ctx| {
                kit.world.social.focus_im = Some(Uuid::nil());
                crate::ui::notifications::open_conversations(ctx, &mut kit.main_open);
            }),
        ];
        let contacts: [WayIn; 1] = [("Communicate › Contacts", |kit, ctx| {
            crate::ui::widgets::open_floater(ctx, "contacts", &mut kit.contacts_open);
        })];
        for style in STYLES {
            for (is_contacts, ways) in [(false, &nearby[..]), (true, &contacts[..])] {
                for cross in [false, true] {
                    let (mut kit, mut frames, source) = detached_fixture(style, is_contacts);
                    let before = rect_of(&frames, &source);
                    for (way, open) in ways {
                        let what = format!("{style:?}, {source}, cross {cross}, {way}");
                        close(&mut frames, &mut kit, &source, cross);
                        assert!(!drawn(&frames, &source), "{what}: closed");
                        assert!(!kit.main_open, "{what}: Conversations stays closed");
                        if is_contacts {
                            assert!(kit.contacts_settings.torn_off, "{what}: still detached");
                        } else {
                            assert!(
                                kit.st.nearby_apart() && !kit.st.popped.shown(None),
                                "{what}: put away, still detached"
                            );
                        }
                        let ctx = frames.ctx.clone();
                        open(&mut kit, &ctx);
                        settle(&mut frames, &mut kit);
                        assert!(drawn(&frames, &source), "{what}: shown again");
                        assert!(!kit.main_open, "{what}: in its own window alone");
                        same_place(before, rect_of(&frames, &source), &what);
                    }
                    assert!(!kit.actions.iter().any(|a| matches!(a, ConvAction::Close(_))));
                    // its title button still attaches it
                    click_title(&mut frames, &mut kit, &source, Some("login-2"));
                    assert!(kit.main_open, "{style:?}, {source}: attaching opens Conversations");
                    assert!(
                        !kit.contacts_settings.torn_off && !kit.st.nearby_apart(),
                        "{style:?}, {source}: attached"
                    );
                }
            }
        }
    }

    /// Closed at the last exit, the nearby chat starts detached and put
    /// away, and opens again where it was.
    #[test]
    fn a_closed_nearby_chat_survives_a_restart() {
        use crate::settings::{NearbyChatWindow, Settings};
        for style in STYLES {
            let (mut kit, mut frames, source) = detached_fixture(style, false);
            let before = rect_of(&frames, &source);
            close(&mut frames, &mut kit, &source, true);
            let mut settings = Settings::default();
            kit.st.remember_layout(&mut settings);
            assert_eq!(settings.nearby_chat_window, NearbyChatWindow::Hidden);
            let file = serde_json::to_string(&settings).unwrap();
            let memory = crate::ui::layout::text(&frames.ctx).unwrap();
            // both read back, as at the next start
            let mut kit = Kit::new(style);
            kit.st = ChatUi::from_settings(&serde_json::from_str(&file).unwrap());
            kit.st.style = style;
            kit.world.social.ims.clear();
            let mut frames = crate::ui::widgets::elide_tests::Frames::new();
            let memory: egui::Memory = ron::from_str(&memory).unwrap();
            frames.ctx.memory_mut(|m| *m = memory);
            // Conversations opens with the session, with nothing to show
            kit.main_open = true;
            settle(&mut frames, &mut kit);
            assert!(!kit.main_open && !drawn(&frames, &source), "{style:?}: still put away");
            assert!(kit.st.nearby_apart(), "{style:?}: still detached");
            let ctx = frames.ctx.clone();
            kit.st.toggle_nearby_window(&ctx);
            settle(&mut frames, &mut kit);
            assert!(drawn(&frames, &source), "{style:?}: shown again");
            same_place(before, rect_of(&frames, &source), &format!("{style:?}"));
        }
    }

    /// A picker left open closes with its window: hidden, it would keep the
    /// GIF tiles loaded.
    #[test]
    fn a_window_put_away_closes_its_picker() {
        let mut popped = Popped::default();
        popped.pop_out(None, false, false, false);
        popped.windows[0].view.emoji_open = true;
        popped.windows[0].view.gif_open = true;
        popped.set_hidden(None, true);
        let view = &popped.windows[0].view;
        assert!(!view.emoji_open && !view.gif_open);
    }

    /// The Conversations button with the nearby chat put away: it always
    /// shows something, and only a press on it brings the nearby chat back.
    #[test]
    fn the_conversations_button_is_never_dead_with_the_nearby_chat_put_away() {
        for style in STYLES {
            // the window was open when the last session ended: at the start,
            // with nothing to show, it closes and the nearby chat stays away
            let mut kit = Kit::new(style);
            kit.st.popped.pop_out(None, false, false, false);
            kit.st.popped.set_hidden(None, true);
            kit.main_open = true;
            let mut frames = crate::ui::widgets::elide_tests::Frames::new();
            settle(&mut frames, &mut kit);
            assert!(!kit.main_open && !kit.st.popped.shown(None), "{style:?}: nothing asked for it");
            // pressed before the first draw: it answers all the same
            let mut quick = Kit::new(style);
            quick.st.popped.pop_out(None, false, false, false);
            quick.st.popped.set_hidden(None, true);
            let mut first = crate::ui::widgets::elide_tests::Frames::new();
            crate::ui::widgets::toggle_floater(&first.ctx.clone(), "conversations", &mut quick.main_open);
            settle(&mut first, &mut quick);
            assert!(!quick.main_open && quick.st.popped.shown(None), "{style:?}: asked at once");
            // opened by the viewer (a call, offline messages) for Jane's
            // conversation, in its own window: the nearby chat stays away
            let ctx = frames.ctx.clone();
            kit.st.open_unasked(&ctx, &mut kit.main_open);
            settle(&mut frames, &mut kit);
            assert!(!kit.main_open && !kit.st.popped.shown(None), "{style:?}: not asked by the user");
            // by both, before it is drawn
            kit.st.open_unasked(&ctx, &mut kit.main_open);
            kit.st.open_unasked(&ctx, &mut kit.main_open);
            settle(&mut frames, &mut kit);
            assert!(!kit.main_open && !kit.st.popped.shown(None), "{style:?}: asked twice by the viewer");
            // the user in between: the nearby chat comes back
            kit.st.open_unasked(&ctx, &mut kit.main_open);
            kit.st.open_asked(&ctx, &mut kit.main_open);
            kit.st.open_unasked(&ctx, &mut kit.main_open);
            settle(&mut frames, &mut kit);
            assert!(!kit.main_open && kit.st.popped.shown(None), "{style:?}: asked by the user");
            close(&mut frames, &mut kit, &floater_id(None), true);
            // closed and opened again by the shortcut, still before it is drawn
            kit.st.open_unasked(&ctx, &mut kit.main_open);
            for _ in 0..2 {
                crate::ui::widgets::toggle_floater(&ctx, "conversations", &mut kit.main_open);
            }
            settle(&mut frames, &mut kit);
            assert!(!kit.main_open && kit.st.popped.shown(None), "{style:?}: the shortcut twice");
            close(&mut frames, &mut kit, &floater_id(None), true);
            // opened, then closed: nothing is left of it
            kit.st.open_asked(&ctx, &mut kit.main_open);
            crate::ui::widgets::toggle_floater(&ctx, "conversations", &mut kit.main_open);
            kit.st.open_unasked(&ctx, &mut kit.main_open);
            settle(&mut frames, &mut kit);
            assert!(!kit.main_open && !kit.st.popped.shown(None), "{style:?}: closed by the user");
            // a call on Jane's detached conversation, alone then with the user
            for asked in [false, true] {
                kit.world.social.focus_im = Some(JANE);
                kit.st.open_unasked(&ctx, &mut kit.main_open);
                if asked {
                    kit.st.open_asked(&ctx, &mut kit.main_open);
                }
                settle(&mut frames, &mut kit);
                assert_eq!((kit.main_open, kit.st.popped.shown(None)), (false, asked), "{style:?}: a call");
            }
            // (Ctrl+W: the call left Jane's window above it)
            close(&mut frames, &mut kit, &floater_id(None), false);
            assert!(!kit.st.popped.shown(None) && kit.st.popped.shown(Some(JANE)), "{style:?}");
            // pressed: the nearby chat, ready to type in
            crate::ui::widgets::toggle_floater(&ctx, "conversations", &mut kit.main_open);
            settle(&mut frames, &mut kit);
            assert!(!kit.main_open && drawn(&frames, &floater_id(None)), "{style:?}: the nearby chat");
            // minimized: pressed again, expanded
            crate::ui::widgets::minimize_floater(&ctx, &floater_id(None));
            settle(&mut frames, &mut kit);
            assert!(!kit.st.nearby_window_shown(&ctx), "{style:?}: minimized");
            crate::ui::widgets::toggle_floater(&ctx, "conversations", &mut kit.main_open);
            settle(&mut frames, &mut kit);
            assert!(kit.st.nearby_window_shown(&ctx), "{style:?}: expanded");
            // a conversation to show: Conversations, the nearby chat left away
            close(&mut frames, &mut kit, &floater_id(None), true);
            kit.st.popped.remove(Some(JANE));
            crate::ui::widgets::toggle_floater(&ctx, "conversations", &mut kit.main_open);
            settle(&mut frames, &mut kit);
            assert!(kit.main_open && kit.st.selected == Some(JANE), "{style:?}: Jane's");
            assert!(!kit.st.popped.shown(None), "{style:?}");
            // that last conversation closed: the empty window closes too
            kit.st.close_im(&mut kit.world, JANE);
            settle(&mut frames, &mut kit);
            assert!(!kit.main_open && !kit.st.popped.shown(None), "{style:?}: nothing asked for it");
            // the Contacts tab, when it is there
            kit.show_contacts_tab = true;
            crate::ui::widgets::toggle_floater(&ctx, "conversations", &mut kit.main_open);
            settle(&mut frames, &mut kit);
            assert!(
                kit.main_open && kit.st.contacts && !kit.st.popped.shown(None),
                "{style:?}: Contacts"
            );
        }
    }

    #[test]
    fn title_docking_handles_coalesced_motion_and_escape_cancels_the_drop() {
        let p = crate::theme::Theme::default().palette();
        for cancel in [false, true] {
            let (mut kit, mut frames) = docking_fixture(ChatStyle::Aurora, 1.0);
            let title = frames
                .ctx
                .read_response(egui::Id::unique(floater_id(Some(JANE))).with("title_double_click"))
                .unwrap()
                .rect;
            let from = title.center();
            let to = egui::pos2(900.0, 300.0);
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frames.run(vec![egui::Event::PointerMoved(from)], |ui| kit.show(ui.ctx(), &p));
            frames.run(
                vec![button(from, true), egui::Event::PointerMoved(from + egui::vec2(2.0, 1.0))],
                |ui| kit.show(ui.ctx(), &p),
            );
            frames.run(vec![egui::Event::PointerMoved(to)], |ui| kit.show(ui.ctx(), &p));
            if cancel {
                frames.run(
                    vec![egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Default::default(),
                    }],
                    |ui| kit.show(ui.ctx(), &p),
                );
            }
            frames.run(vec![button(to, false)], |ui| kit.show(ui.ctx(), &p));
            assert_eq!(kit.st.popped.contains(Some(JANE)), cancel, "Escape cancellation: {cancel}");
        }
    }

    /// #995: the title button works before opening an IM, and when all
    /// other conversations already have their own windows.
    #[test]
    fn the_last_docked_nearby_chat_detaches_and_attaches_from_its_title() {
        let p = crate::theme::Theme::default().palette();
        for style in [ChatStyle::Aurora, ChatStyle::Compact, ChatStyle::Bubbles, ChatStyle::Legacy] {
            for (other_detached, contacts_docked) in [(false, false), (true, false), (false, true)] {
                let mut kit = Kit::new(style);
                if !other_detached {
                    kit.world.social.ims.clear();
                    kit.st.popped = Popped::default();
                }
                kit.main_open = true;
                kit.show_contacts_tab = contacts_docked;
                let mut frames = crate::ui::widgets::elide_tests::Frames::new();
                for _ in 0..4 {
                    frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
                }
                let click = |frames: &mut crate::ui::widgets::elide_tests::Frames, kit: &mut Kit, floater: &str, icon: &str| {
                    let rect = frames
                        .ctx
                        .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(("floater_action", floater, icon))))
                        .unwrap_or_else(|| panic!("{style:?}, other detached {other_detached}: {icon} is shown in {floater}"));
                    let pos = rect.center();
                    frames.run(vec![egui::Event::PointerMoved(pos)], |ui| kit.show(ui.ctx(), &p));
                    for pressed in [true, false] {
                        frames.run(
                            vec![egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: Default::default(),
                            }],
                            |ui| kit.show(ui.ctx(), &p),
                        );
                    }
                    for _ in 0..4 {
                        frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
                    }
                };
                click(&mut frames, &mut kit, "conversations", "external-link");
                assert!(kit.st.nearby_apart(), "{style:?}: the nearby chat stays detached");
                assert_eq!(
                    kit.main_open, contacts_docked,
                    "{style:?}: only Contacts can remain in Conversations"
                );
                assert_eq!(kit.st.contacts, contacts_docked);
                assert!(kit.st.nearby_window_shown(&frames.ctx), "{style:?}: its own window is visible");
                assert_eq!(kit.st.popped.contains(Some(JANE)), other_detached);
                click(&mut frames, &mut kit, &floater_id(None), "login-2");
                assert!(!kit.st.nearby_apart(), "{style:?}: the nearby chat attaches back");
                assert!(
                    kit.main_open && kit.st.selected.is_none(),
                    "{style:?}: Conversations reopens on nearby chat"
                );
                assert!(!kit.st.contacts);
                assert_eq!(kit.st.popped.contains(Some(JANE)), other_detached);
                if !other_detached {
                    click(&mut frames, &mut kit, "conversations", "external-link");
                    kit.world.conversation_line(
                        JANE,
                        crate::world::ChatLine {
                            time: std::time::SystemTime::now(),
                            from: "Jane".into(),
                            text: "A new private conversation".into(),
                            kind: crate::world::ChatKind::Im,
                            source: JANE,
                            origin: crate::world::Origin::Live,
                            blocked: false,
                            beyond_range: false,
                            speaker: Default::default(),
                            private_history: false,
                        },
                    );
                    kit.world.social.focus_im = Some(JANE);
                    kit.main_open = true;
                    for _ in 0..4 {
                        frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
                    }
                    assert!(kit.st.nearby_apart(), "{style:?}: opening an IM leaves nearby chat detached");
                    assert_eq!(kit.st.selected, Some(JANE));
                    click(&mut frames, &mut kit, "conversations", "external-link");
                    assert!(
                        kit.st.nearby_apart() && kit.st.popped.contains(Some(JANE)),
                        "{style:?}: the last IM detaches too"
                    );
                    assert_eq!(kit.main_open, contacts_docked);
                }
            }
        }
    }

    /// A conversation's own window keeps its size, its field inside it, in
    /// the workspace's style and the tabs' (`widgets::steady_size`).
    #[test]
    fn a_window_of_its_own_keeps_its_size() {
        for style in [ChatStyle::Aurora, ChatStyle::Legacy] {
            let name = Kit::new(style).world.session_title(&JANE);
            let bottom = if style.workspace() {
                aurora_i18n::tr!("ui-chat-write-to", name = name.as_str())
            } else {
                aurora_i18n::tr!("ui-chat-at", value0 = name.as_str())
            };
            crate::ui::widgets::steady_tests::assert_window_steady(
                &floater_id(Some(JANE)),
                &[egui::vec2(394.0, 332.0), egui::vec2(260.0, 200.0)],
                &bottom,
                || Kit::new(style),
                |kit, ctx, p| kit.show(ctx, p),
            );
        }
    }

    /// Ctrl+W (the window's cross) closes the conversation of the window in
    /// front; a conversation that ends elsewhere takes its window along.
    #[test]
    fn the_cross_closes_the_conversation_and_an_ended_one_loses_its_window() {
        let mut kit = Kit::new(ChatStyle::Aurora);
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        let p = crate::theme::Theme::default().palette();
        for _ in 0..3 {
            frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
        }
        assert!(kit.st.popped.contains(Some(JANE)));
        let ctrl_w = vec![egui::Event::Key {
            key: egui::Key::W,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }];
        frames.run(ctrl_w, |ui| kit.show(ui.ctx(), &p));
        frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
        assert!(!kit.st.popped.contains(Some(JANE)), "the window closed");
        assert!(
            kit.actions.iter().any(|a| matches!(a, ConvAction::Close(id) if *id == JANE)),
            "and its conversation with it"
        );
        // popped out again, then ended from elsewhere (the column's ×)
        kit.st.popped.pop_out(Some(JANE), false, false, false);
        kit.st.forget(JANE);
        assert!(!kit.st.popped.contains(Some(JANE)));
    }

    /// Whether a frame painted egui's warning of a widget id used twice.
    fn clash(texts: &[crate::ui::widgets::elide_tests::Text]) -> bool {
        texts
            .iter()
            .any(|t| t.source.contains("Double use of") || t.source.contains("First use of"))
    }

    /// The Conversations window and a window of its own, each with its find
    /// and filter fields open, then each with the emoji picker: their
    /// fields and controls have their own ids, one picker shows at a time
    /// (the one opened last), and egui warns of no id used twice.
    #[test]
    fn two_windows_never_share_their_find_field_nor_their_emoji_picker() {
        const BOB: Uuid = Uuid::from_u128(0xB);
        let p = crate::theme::Theme::default().palette();
        // the warning this test looks for does show in these frames
        let mut frames = crate::ui::widgets::elide_tests::Frames::new();
        frames.ctx.options_mut(|o| o.warn_on_id_clash = true);
        let mut texts = Vec::new();
        for _ in 0..2 {
            texts = frames.run(Vec::new(), |ui| {
                let mut a = String::new();
                let mut b = String::new();
                ui.add(egui::TextEdit::singleline(&mut a).id(egui::Id::unique("same")));
                ui.add(egui::TextEdit::singleline(&mut b).id(egui::Id::unique("same")));
            });
        }
        assert!(clash(&texts), "a clash is seen");
        for style in [ChatStyle::Aurora, ChatStyle::Legacy] {
            let mut kit = Kit::new(style);
            kit.world.conversation_line(
                BOB,
                crate::world::ChatLine {
                    time: std::time::SystemTime::now(),
                    from: "Bob".into(),
                    text: "hello from Bob".into(),
                    kind: crate::world::ChatKind::Im,
                    source: BOB,
                    origin: crate::world::Origin::Live,
                    blocked: false,
                    beyond_range: false,
                    speaker: Default::default(),
                    private_history: false,
                },
            );
            kit.main_open = true;
            kit.st.selected = Some(BOB);
            for c in [Some(BOB), Some(JANE)] {
                let search = kit.st.searches.entry(c).or_default();
                search.open_find();
                search.filter = Some(String::new());
            }
            let mut frames = crate::ui::widgets::elide_tests::Frames::new();
            frames.ctx.options_mut(|o| o.warn_on_id_clash = true);
            crate::ui::widgets::place_floater(&frames.ctx, "conversations", egui::pos2(500.0, 40.0), egui::vec2(700.0, 500.0));
            let run = |frames: &mut crate::ui::widgets::elide_tests::Frames, kit: &mut Kit, what: &str| {
                for _ in 0..4 {
                    let texts = frames.run(Vec::new(), |ui| kit.show(ui.ctx(), &p));
                    let clashes: Vec<_> = texts.iter().filter(|t| t.source.contains(" use of ")).map(|t| t.rect).collect();
                    assert!(!clash(&texts), "{style:?}, {what}: no id used twice: {clashes:?}");
                }
            };
            run(&mut frames, &mut kit, "find fields");
            let field = |c: Option<Uuid>| frames.ctx.read_response(super::super::find::field_id(c)).map(|r| r.rect);
            let (bob, jane) = (field(Some(BOB)), field(Some(JANE)));
            assert!(
                bob.is_some() && jane.is_some(),
                "{style:?}: both find fields drawn: {bob:?} {jane:?}"
            );
            assert_ne!(bob, jane, "{style:?}: in their own windows");
            // both pickers asked: the one of the window opened last stays
            kit.st.emoji_open = true;
            kit.st.popped.windows[0].view.emoji_open = true;
            run(&mut frames, &mut kit, "both pickers asked");
            assert!(!kit.st.emoji_open && kit.st.popped.windows[0].view.emoji_open, "{style:?}");
            // the Conversations window's picker opened after: the other closes
            kit.st.emoji_open = true;
            run(&mut frames, &mut kit, "picker moved");
            assert!(kit.st.emoji_open && !kit.st.popped.windows[0].view.emoji_open, "{style:?}");
            assert!(kit.st.selected == Some(BOB) && kit.st.popped.contains(Some(JANE)));
        }
    }

    /// "Detach" waits a frame and gives the field the keyboard; "Attach to
    /// Conversations" shows the conversation there, the window opened.
    #[test]
    fn a_conversation_detaches_and_attaches_back() {
        let mut st = ChatUi {
            selected: Some(JANE),
            ..ChatUi::default()
        };
        st.pop_out(Some(JANE));
        let w = &st.popped.windows[0];
        assert!(w.held && w.view.conv_focus_request);
        let ctx = egui::Context::default();
        let mut open = false;
        st.selected = None;
        st.dock_back(&ctx, Some(JANE), &mut open);
        assert!(open, "the Conversations window opens");
        assert!(!st.popped.contains(Some(JANE)));
        assert_eq!(st.selected, Some(JANE));
        assert!(st.conv_focus_request);
        // a conversation without a window: nothing moves
        let mut open = false;
        st.dock_back(&ctx, Some(Uuid::from_u128(0xB)), &mut open);
        assert!(!open && st.selected == Some(JANE));
    }

    #[test]
    fn a_conversation_pops_out_once_and_raises_its_window_after() {
        let mut popped = Popped::default();
        popped.pop_out(id(1), true, false, true);
        assert!(popped.contains(id(1)));
        assert_eq!(popped.windows.len(), 1);
        let w = &popped.windows[0];
        assert_eq!(w.floater, format!("conversation:{}", Uuid::from_u128(1)));
        assert_eq!(w.view.selected, id(1));
        assert!(w.view.members_open && w.view.conv_focus_request && w.raise);
        popped.windows[0].raise = false;
        popped.windows[0].view.conv_focus_request = false;
        // popped out again: the same window, raised
        popped.pop_out(id(1), false, false, false);
        assert_eq!(popped.windows.len(), 1);
        assert!(popped.windows[0].raise);
        assert!(!popped.windows[0].view.conv_focus_request);
        assert!(popped.raise(id(1), true));
        assert!(popped.windows[0].view.conv_focus_request);
        assert!(!popped.raise(id(2), true));
    }

    #[test]
    fn a_window_docks_back_or_closes_with_its_conversation() {
        let mut popped = Popped::default();
        popped.pop_out(id(1), false, false, false);
        popped.pop_out(None, false, false, false);
        assert_eq!(floater_id(None), "conversation:nearby");
        assert!(popped.remove(id(1)));
        assert!(!popped.remove(id(1)));
        assert!(!popped.contains(id(1)));
        assert!(popped.contains(None));
    }

    /// The nearby chat's window put away by the chat island's button stays
    /// out of the Conversations window, out of sight; a click on its entry
    /// (a raise) or popping it out again shows it back.
    #[test]
    fn a_window_put_away_is_out_of_sight_until_shown_back() {
        let ctx = egui::Context::default();
        let mut popped = Popped::default();
        assert!(!popped.set_hidden(None, true), "no window to put away");
        popped.pop_out(None, false, false, false);
        assert!(popped.shown(None));
        assert!(popped.set_hidden(None, true));
        assert!(popped.contains(None) && !popped.shown(None));
        assert_eq!(in_sight(&ctx, &popped).count(), 0);
        assert!(popped.raise(None, true));
        assert!(popped.shown(None) && popped.windows[0].view.conv_focus_request);
        assert_eq!(in_sight(&ctx, &popped).collect::<Vec<_>>(), [None]);
        ctx.data_mut(|data| {
            data.insert_persisted(egui::Id::unique((floater_id(None), "minimized")), true);
        });
        assert!(
            in_sight(&ctx, &popped).all(|conversation| conversation.is_some()),
            "a collapsed nearby-chat floater is not in sight"
        );
        popped.set_hidden(None, true);
        popped.pop_out(None, false, false, false);
        assert!(popped.shown(None));
    }

    #[test]
    fn the_option_opens_conversations_in_their_own_window_but_not_the_nearby_chat() {
        let mut popped = Popped::default();
        assert!(!opens_in_own_window(&popped, id(1), false));
        assert!(opens_in_own_window(&popped, id(1), true));
        assert!(!opens_in_own_window(&popped, None, true));
        // a conversation with its window shows there whatever the option
        popped.pop_out(id(2), false, false, false);
        popped.pop_out(None, false, false, false);
        assert!(opens_in_own_window(&popped, id(2), false));
        assert!(opens_in_own_window(&popped, None, false));
    }

    #[test]
    fn the_conversations_window_shows_the_next_conversation_without_a_window() {
        let order = [None, id(1), id(2), id(3)];
        let mut popped = Popped::default();
        assert_eq!(main_selection(&popped, id(2), &order), Some(id(2)));
        popped.pop_out(id(2), false, false, false);
        assert_eq!(main_selection(&popped, id(2), &order), Some(id(3)));
        popped.pop_out(id(3), false, false, false);
        // past the end, from the start
        assert_eq!(main_selection(&popped, id(3), &order), Some(None));
        popped.pop_out(None, false, false, false);
        assert_eq!(main_selection(&popped, None, &order), Some(id(1)));
        // Every entry keeps its own window, including nearby chat.
        popped.pop_out(id(1), false, false, false);
        assert_eq!(main_selection(&popped, id(1), &order), None);
        assert!(popped.contains(None));
        assert!(popped.contains(id(1)));
    }

    /// What closes a picker (#4867), on the pass of the press: a press of
    /// either button away from it, on a toast or on a card built from menu
    /// rows, a whole click in one pass, a press away after one in it in the
    /// same pass, a right press on its buttons (their menu), a press after
    /// the click that opened it in the pass it first shows, the focus going
    /// to another window of the viewer. What keeps it: any other press on
    /// the pass it first shows, a press in it, a left press on its buttons,
    /// a press on a menu open over it, kept in memory (the favourite menu) or by a
    /// bool (the field's right-click menu, drawn after the conversations as
    /// in `App::frame`, so known from the pass before).
    #[test]
    fn a_press_away_or_another_window_closes_a_picker() {
        const PICKER: egui::Pos2 = egui::pos2(100.0, 100.0);
        const TOAST: egui::Pos2 = egui::pos2(600.0, 20.0);
        const MENU: egui::Pos2 = egui::pos2(320.0, 120.0);
        const TEXT_MENU: egui::Pos2 = egui::pos2(450.0, 200.0);
        const CARD: egui::Pos2 = egui::pos2(650.0, 300.0);
        let p = crate::theme::Theme::default().palette();
        let button = egui::Rect::from_min_size(egui::pos2(100.0, 320.0), egui::vec2(24.0, 24.0));
        let menu = egui::Id::unique("favourite menu");
        let pass = |ctx: &egui::Context, events: Vec<egui::Event>, text_menu: bool| {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                ..Default::default()
            };
            let mut away = false;
            let mut output = ctx.run_ui(raw, |ui| {
                let ctx = ui.ctx();
                egui::Area::new(egui::Id::unique("toast"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(TOAST)
                    .show(ctx, |ui| ui.allocate_space(egui::vec2(100.0, 40.0)));
                let picker = egui::Area::new(egui::Id::unique("picker"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(PICKER)
                    .show(ctx, |ui| ui.allocate_space(egui::vec2(200.0, 200.0)));
                egui::Popup::new(menu, ctx.clone(), MENU, picker.response.layer_id)
                    .open_memory(None)
                    .show(|ui| ui.allocate_space(egui::vec2(80.0, 40.0)));
                // a hover card of menu rows (the top bar's graphics card)
                egui::Area::new(egui::Id::unique("card"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(CARD)
                    .show(ctx, |ui| {
                        crate::ui::menu::item(ui, &p, "", "Low");
                        crate::ui::menu::item(ui, &p, "", "High");
                    });
                away = pressed_away(ctx, &picker.response, &[button]);
                // the field's right-click menu (`text_menu.rs`), after
                let mut open = text_menu;
                if open {
                    crate::ui::menu::popup_at(ctx, egui::Id::unique("text menu"), TEXT_MENU, &mut open, &p, |ui| {
                        crate::ui::menu::item(ui, &p, "", "Copy");
                        crate::ui::menu::item(ui, &p, "", "Paste");
                    });
                }
            });
            // no renderer here: the font atlas upload is dropped on purpose
            output.textures_delta.clear();
            away
        };
        let press = |pos: egui::Pos2, button: egui::PointerButton| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ]
        };
        let primary = |pos| press(pos, egui::PointerButton::Primary);
        let away = egui::pos2(500.0, 400.0);
        // shown once, the picker and what is over it laid out, then `events`
        let after_with = |events: Vec<egui::Event>, open_menu: bool, text_menu: bool| {
            let ctx = egui::Context::default();
            if open_menu {
                egui::Popup::open_id(&ctx, menu);
            }
            assert!(!pass(&ctx, Vec::new(), text_menu), "nothing happened");
            assert!(!pass(&ctx, Vec::new(), text_menu), "nothing happened");
            pass(&ctx, events, text_menu)
        };
        let after = |events, open_menu| after_with(events, open_menu, false);
        let first = egui::Context::default();
        assert!(!pass(&first, primary(away), false), "the press that opened it");
        let release = |pos| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        };
        let mut tap = primary(button.center());
        tap.push(release(button.center()));
        assert!(!pass(&egui::Context::default(), tap, false), "the quick click that opened it");
        let mut then_away = vec![release(button.center())];
        then_away.extend(primary(away));
        assert!(
            pass(&egui::Context::default(), then_away, false),
            "a press away after the click that opened it, in its first pass"
        );
        let mut click_away = vec![release(button.center())];
        click_away.extend(primary(away));
        click_away.push(release(away));
        assert!(
            pass(&egui::Context::default(), click_away, false),
            "a click away after the click that opened it, in its first pass"
        );
        assert!(after(primary(away), false), "a press away");
        let mut click = primary(away);
        click.push(egui::Event::PointerButton {
            pos: away,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        });
        assert!(after(click, false), "a press and its release in one pass");
        assert!(after(press(away, egui::PointerButton::Secondary), false), "a right press away");
        assert!(after(primary(TOAST + egui::vec2(10.0, 10.0)), false), "a press on a toast");
        assert!(
            after(primary(CARD + egui::vec2(10.0, 8.0)), false),
            "a press on a card of menu rows"
        );
        let mut in_then_away = primary(PICKER + egui::vec2(10.0, 10.0));
        in_then_away.extend(primary(away));
        assert!(after(in_then_away, false), "a press in it, then one away, in one pass");
        assert!(!after(primary(PICKER + egui::vec2(10.0, 10.0)), false), "a press in the picker");
        assert!(!after(primary(button.center()), false), "a press on its button");
        assert!(
            after(press(button.center(), egui::PointerButton::Secondary), false),
            "a right press on its button: the button's menu, not this picker's"
        );
        assert!(!after(primary(MENU + egui::vec2(10.0, 10.0)), true), "a press on its menu");
        assert!(after(primary(MENU + egui::vec2(10.0, 10.0)), false), "where the menu was, closed");
        let on_text_menu = primary(TEXT_MENU + egui::vec2(10.0, 8.0));
        assert!(!after_with(on_text_menu.clone(), false, true), "a press on the field's menu");
        assert!(after(on_text_menu, false), "where the field's menu was, closed");
        let ctx = egui::Context::default();
        assert!(!pass(&ctx, Vec::new(), false));
        crate::outside::focus_for_test(&ctx, Some(egui::Id::unique("people")));
        assert!(pass(&ctx, Vec::new(), false), "the focus in another window of the viewer");
    }
}
