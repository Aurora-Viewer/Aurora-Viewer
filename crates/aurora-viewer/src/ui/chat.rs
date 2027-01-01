// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer, Firestorm and Alchemy sources (indra/):
//   [Firestorm] newview/fschathistory.cpp, newview/fschathistory.h,
//   newview/fsfloaterim.cpp, newview/fsfloaterim.h,
//   newview/fsfloaterimcontainer.cpp, newview/fsfloaterimcontainer.h,
//   llcharacter/llanimationstates.cpp, newview/llavataractions.cpp,
//   newview/llavataractions.h, newview/llchathistory.cpp,
//   newview/llchathistory.h, llui/llconsole.cpp, llui/llconsole.h,
//   llui/llfloater.cpp, llui/llfloater.h, newview/llfloaterimnearbychat.cpp,
//   newview/llfloaterimnearbychat.h, newview/llfloaterimnearbychathandler.cpp,
//   newview/llfloaterimnearbychathandler.h, llui/llfloaterreg.cpp,
//   llui/llfloaterreg.h, newview/llgesturemgr.cpp, newview/llgesturemgr.h,
//   newview/llimprocessing.cpp, llui/llmultifloater.cpp,
//   llui/llmultifloater.h, llui/llscrollbar.cpp, llui/llscrollbar.h,
//   llui/llscrollcontainer.cpp, llui/llscrollcontainer.h,
//   llui/lltabcontainer.cpp, llui/lltabcontainer.h,
//   llui/lltextbase.cpp, llui/lltextbase.h, llui/lltexteditor.cpp,
//   llui/lltexteditor.h, newview/lltoastnotifypanel.cpp,
//   newview/lltoastnotifypanel.h, llui/llurlentry.cpp, llui/llurlregistry.cpp,
//   llui/llurlregistry.h, newview/llviewerchat.cpp, newview/llviewerchat.h,
//   newview/llviewerinput.cpp, newview/llviewermessage.cpp,
//   newview/llviewerwindow.cpp, newview/llviewerwindow.h
//     Copyright (C) 2009-2018, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, group chat snooze; typing
//     chevron prefix), Kitty Barnett (Catznip viewer, group chat snooze) and
//     Zi Ree (FS:Zi, redirect chat channel messages, FIRE-24133)
//   [Firestorm] newview/fscommon.cpp, newview/fscommon.h,
//   newview/fsfloaterplacedetails.cpp, newview/fsfloaterplacedetails.h
//     Copyright (c) 2012 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//     with changes by Satomi Ahn (patch provided, MU* poses and OOC closing)
//   [Firestorm] newview/fsfloatercontacts.cpp, newview/fsfloatercontacts.h
//     Copyright (C) 2013, The Phoenix Firestorm Project, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/fsfloaternearbychat.cpp, newview/fsfloaternearbychat.h,
//   newview/fsnearbychatcontrol.cpp, newview/fsnearbychatcontrol.h,
//   newview/fsnearbychathub.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (typing animation during emotes)
//   [Firestorm] newview/fsmoneytracker.cpp, newview/fsmoneytracker.h
//     Copyright (c) 2011 Arrehn Oberlander
//     Copyright (c) 2015 Ansariel Hiller
//     originally LGPL 2.1 only
//   [Firestorm] newview/rlvcommon.cpp, newview/rlvcommon.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   [Second Life viewer] newview/skins/default/xui/en/menu_url_http.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   [Alchemy] newview/llchathistory.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Local chat window (nearby chat + instant messages).

mod action_marker;
mod app_links;
mod blocked;
pub(crate) use app_links::{group_name as app_link_group_name, take_wanted as take_app_link_wants};
mod bubbles;
mod call;
mod channel;
mod close_all;
mod completion;
mod compose;
mod console;
mod conv_menu;
pub mod conversation_options;
pub(crate) mod docking;
mod find;
mod flash;
pub use flash::{ButtonFlash, ButtonMenu, button_menu, nearby_flashes, nearby_out_of_sight};
mod gif_picker;
mod head;
mod header;
pub mod history;
pub(crate) mod input;
mod input_history;
mod invite_card;
mod keys;
mod latest;
mod line_menu;
mod link_label;
mod members;
pub mod moderation;
mod object_row;
mod offer_card;
mod payment_card;
mod plain;
pub(crate) mod popout;
pub mod previews;
mod reorder;
pub(crate) mod shortcuts;
pub use reorder::Demo as ReorderDemo;
pub(crate) mod select;
pub(crate) mod sidebar;
pub(crate) use sidebar::group_insignia;
pub mod snooze;
mod stage;
pub mod suggest;
mod thread;
pub mod thumbnails;
mod typing;
mod view;
mod workspace;

#[cfg(test)]
mod action_marker_tests;
#[cfg(test)]
mod buttons_tests;
#[cfg(test)]
mod chat_lines_tests;
#[cfg(test)]
mod contact_visual_tests;
#[cfg(test)]
mod earshot_tests;
#[cfg(test)]
mod volume_tests;

use super::context::CtxAction;
use super::presence;
use crate::theme::Palette;
use crate::world::chat_log::format::Slt;
use crate::world::names::{NameScope, TextScope};
use crate::world::{ChatKind, Origin, World};
use aurora_net::ChatType;
use egui::{Color32, RichText};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

/// Where a message was last sent from, for "Enter returns to the last chat
/// field used".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ChatField {
    /// The chat bar at the bottom.
    #[default]
    Bar,
    /// A conversation's field: `None` the nearby chat, `Some` an IM or a
    /// group chat.
    Conversation(Option<uuid::Uuid>),
}

#[derive(Default)]
pub struct ChatUi {
    /// Keyboard events for the next nearby line when two sends share a frame.
    deferred_bar_input: Vec<egui::Event>,
    pub input: String,
    pub focus_request: bool,
    /// `start_gesture` resumes a nonempty draft at its existing caret.
    gesture_keep_cursor: bool,
    /// The slash press reserved for `start_gesture`, until its release.
    gesture_key_down: Option<winit::keyboard::KeyCode>,
    pub has_focus: bool,
    /// The local chat field keeps the keyboard after a message is sent,
    /// and an empty Enter leaves it there (Preferences › Chat; the Legacy
    /// Viewer's CloseChatOnReturn off, FSNearbyChatControl::autohide).
    pub keep_focus: bool,
    /// No button back to the latest messages (Preferences › Chat ›
    /// Conversations, `Settings::chat_latest_button` off): `latest.rs`.
    pub hide_latest: bool,
    /// Enter on an empty field gives the keyboard back in every
    /// conversation, not only the nearby chat (Preferences › Chat, Aurora's).
    pub enter_toggles: bool,
    /// Enter from the world goes back to `last_field` (Preferences › Chat,
    /// Aurora's): `start_chat`.
    pub enter_last_field: bool,
    /// The chat field a message was last sent from.
    last_field: ChatField,
    /// When the chat bar shows (Preferences › Chat, given every frame by
    /// the app): always, only while it is used (the Legacy Viewer's
    /// AutohideChatBar, #1009), or never (#2696): `bar_shown`,
    /// `follow_bar_mode`.
    pub bar_mode: crate::settings::ChatBar,
    /// The toolbar's Chat bar put the bar away for this session (the Legacy
    /// Viewer's MainChatbarVisible off, not saved): `toggle_bar`. Enter or
    /// a letter key brings it back with the keyboard.
    pub bar_hidden: bool,
    /// A draft put away in WhenTyping stays in the editor for the next Enter.
    typing_dismissed: bool,
    /// The bar was shown before the pointer went down (`note_frame`): a
    /// press on the toolbar takes the keyboard from an autohidden bar, which
    /// then hides before the click lands on the Chat bar button.
    shown_before_click: bool,
    /// The pointer was over the chat bar the last time it was drawn: a
    /// click on it (its emoji, its handle) does not hide it under the
    /// pointer once the field lets the keyboard go.
    pub bar_hovered: bool,
    /// Conversation shown in the floater (None = local chat).
    pub selected: Option<uuid::Uuid>,
    /// Conversation whose entry the list scrolls to: one opened from
    /// elsewhere (a name's menu, a notification) may be out of its view.
    reveal: Option<uuid::Uuid>,
    /// The folded runs of a blocked resident's nearby lines opened by their
    /// Show, by the number of their first line (`blocked::fold_row`).
    blocked_opened: std::collections::BTreeSet<u64>,
    /// The "Contacts" tab is shown instead (FSFloaterContacts docked as
    /// the first tab of FSFloaterIMContainer).
    pub contacts: bool,
    /// What is being typed in each conversation's field (None = nearby
    /// chat): another tab keeps its own, like each FSFloaterIM's editor.
    drafts: HashMap<Option<uuid::Uuid>, String>,
    /// Sent text per conversation; both nearby chat fields share None.
    input_history: HashMap<Option<uuid::Uuid>, input_history::History>,
    /// The fields' mentions, gestures and names (#980): options given every
    /// frame by the app, residents around, `@Name` written.
    pub suggest: suggest::Shared,
    /// The field of the conversation shown takes the keyboard (its tab was
    /// clicked, a letter key started the nearby chat).
    pub conv_focus_request: bool,
    /// The text selected in the lines of a conversation (`select.rs`), and
    /// which conversation: another tab starts without one.
    selection: (Option<uuid::Uuid>, select::Selection),
    /// `AURORA_DEMO_CONV_SELECT`: a selection to make once lines are shown
    /// ("all", or "part" of three lines).
    pub demo_select: Option<String>,
    /// `AURORA_DEMO_CONV_MENU=local|im|group|conference`: the conversation
    /// of the list whose right-click menu the demo opens.
    pub demo_menu: Option<String>,
    /// Explicit offline pointer fixture for conversation rearrangement
    /// (`AURORA_DEMO_CONV_REORDER`).
    pub demo_reorder: Option<ReorderDemo>,
    /// `AURORA_DEMO_CONV_SCROLL`: this conversation goes to its top once it
    /// is shown with its lines laid out; `demo_scrolled` once it is there.
    pub demo_scroll: Option<uuid::Uuid>,
    pub demo_scrolled: bool,
    /// Presentation order of currently open conversations, shared by all styles.
    reorder: reorder::State,
    /// Avatars whose profile picture the conversation wants (filled while drawing).
    pub wanted_pics: HashSet<uuid::Uuid>,
    /// Textures the conversation wants by id (the groups' insignias), drawn
    /// from the app's UI images.
    pub wanted_images: HashSet<uuid::Uuid>,
    /// Names to resolve (mentions) — taken by the app.
    pub wanted_names: HashSet<uuid::Uuid>,
    /// Participants of the group / conference session shown.
    pub show_profile: bool,
    /// Filter and find bar of each conversation (None = nearby chat).
    searches: HashMap<Option<uuid::Uuid>, find::Search>,
    /// Laid-out rows of each conversation.
    views: HashMap<Option<uuid::Uuid>, view::View>,
    pub emoji_open: bool,
    /// The GIF picker of the conversation's field is open (one picker at a
    /// time: opening it closes the emoji one, and the other way round).
    pub gif_open: bool,
    /// The GIF picker's search and tiles, shared by the windows like the
    /// emoji picker's (`gif_picker.rs`); its settings given every frame by
    /// the app.
    pub gifs: gif_picker::GifPicker,
    /// The emoji picker of the chat island's field is open.
    pub bar_emoji_open: bool,
    /// The chat bar's channel menu is open: it keeps an autohidden bar shown
    /// while the pointer goes into the menu, as `bar_emoji_open` does.
    pub bar_channel_open: bool,
    /// The lines' style of the settings, given every frame by the app
    /// (`set_style`).
    pub style: crate::settings::ChatStyle,
    /// A demo scenario's style, which the settings do not keep, until the
    /// preferences choose another.
    pub demo_style: Option<crate::settings::ChatStyle>,
    /// `AURORA_DEMO_CONV=aurora:new`: open the menu of the column's "new
    /// conversation" button once it is drawn.
    pub demo_new_menu: bool,
    /// `AURORA_DEMO_CONV=aurora:local:volume`: open the menu of the nearby
    /// chat's volume once it is drawn.
    pub demo_volume_menu: bool,
    /// The emojis used last, the row under the fields.
    pub recent_emojis: super::emoji::recent::Recent,
    /// `AURORA_DEMO_CONV=aurora:local:channel`: the channel selector shown
    /// without changing the preferences.
    pub demo_channel: bool,
    /// What the button in the column's head asked; `collapsed` is
    /// given every frame by the app, from the settings.
    pub column: workspace::ColumnChoice,
    /// Demo mode: the column's state of this session, which stands in for
    /// the preferences (`AURORA_DEMO_CONV=aurora:collapsed` starts it
    /// collapsed; the button changes it, never the settings file).
    pub demo_column: Option<bool>,
    /// The workspace's layout last frame (None before the first): a window
    /// narrow enough for the rail, room for the members' panel. A threshold
    /// crossed back needs a margin past it (`workspace::narrow_now`), so a
    /// window resized around one does not flip at every point.
    layout_narrow: Option<bool>,
    layout_members_room: Option<bool>,
    /// During a call, how much taller the column needs to be to keep two
    /// whole entries above the call's panel (negative: to spare), as last
    /// frame laid them out (`sidebar::show`); the window's least height
    /// follows it. None without a call, and taken by each frame that reads
    /// it: a column not drawn since (another style, a closed window) leaves
    /// none behind.
    column_short: Option<f32>,
    /// The workspace's width last frame, and whether this frame's change of
    /// it comes from a drag of the window's edge: the layout then follows
    /// the edge at once, without easing (`workspace::ease`).
    layout_width: Option<f32>,
    layout_dragged: bool,
    /// `style` was given once: a change after it is the preferences'.
    style_given: bool,
    /// Voice is enabled (calls possible), given every frame by the app.
    pub voice_on: bool,
    pub conversation_voice_indicator: bool,
    /// The microphone in toggle mode (None: hold to talk), for the call's
    /// mute button.
    pub mic: Option<bool>,
    /// Residents' voice volumes, for the call's participants.
    pub volumes: std::collections::BTreeMap<uuid::Uuid, f32>,
    /// The times of the lines are shown (Preferences › Chat), in the nearby
    /// chat and in the conversations apart, given every frame by the app.
    pub timestamps_nearby: bool,
    pub timestamps_im: bool,
    /// Objects' lines take one small row (Preferences › Chat, #475, off),
    /// given every frame by the app.
    pub compact_automated: bool,
    /// A conversation's notices too (its sub-option, off), given every
    /// frame by the app.
    pub compact_im_notices: bool,
    /// Emotes join their sender's group in the Aurora style
    /// (Preferences › Chat, off), given every frame by the app.
    pub group_emotes: bool,
    /// The message lines leave out the username beside the display name
    /// (Preferences › Chat's switch turned off), given every frame by the
    /// app; a conversation's top bar does not read it.
    pub hide_usernames: bool,
    /// The Lines (Legacy) style writes each message as one line of plain
    /// text (PlainTextChatHistory, `plain.rs`), given every frame by the
    /// app; the other styles do not read it.
    pub plain_text: bool,
    /// The nearby chat's field shows its channel selector (Preferences ›
    /// Chat, off by default), given every frame by the app.
    pub show_channel: bool,
    /// The selector's channel (the Legacy Viewer's `ChatChannel` spinner):
    /// one for every nearby chat field, kept from one message to the next
    /// for the session, used when the text has no `/n` (`channel::resolve`).
    pub chat_channel: i32,
    /// Typing notices are sent (Preferences › Chat), given every frame by
    /// the app.
    pub send_typing: bool,
    /// "> " before the "… is typing" of a tab (FSTypingChevronPrefix,
    /// Preferences › Chat), given every frame by the app.
    pub typing_chevron: bool,
    /// The entries of conversations with news flash (Preferences › Chat),
    /// given every frame by the app; and where each flash stands.
    pub flash_unread: bool,
    /// How the column marks an unread conversation (Preferences › Chat),
    /// given every frame by the app.
    pub unread_mark: crate::settings::UnreadMark,
    flashes: flash::Flashes,
    /// The Conversations button's flash and the minimized bar's pulse,
    /// started by the app (Preferences › Chat).
    pub button_flash: flash::ButtonFlash,
    /// Nearby chat flashes the Conversations button too (Preferences ›
    /// Chat, or the button's right-click menu), given every frame by the
    /// app; and what that menu asked for this frame.
    pub flash_nearby: bool,
    pub button_menu: Option<ButtonMenu>,
    pub has_open_ims: bool,
    /// Pending voice confirmation and its “do not ask again” choice.
    close_all_prompt: Option<bool>,
    /// The thumbnails of the open conversations beside the chat bar or at
    /// the top right (`thumbnails.rs`, #1134).
    pub thumbnails: thumbnails::Thumbnails,
    /// The avatars in chat range and those of them who type, given every
    /// frame by the app (the radar) for the nearby chat.
    pub nearby_count: usize,
    pub nearby_typing: Vec<uuid::Uuid>,
    /// The audio outputs and the one in use, given by the app while a call
    /// is in progress.
    pub output_devices: Vec<String>,
    pub output_device: String,
    /// Aurora's workspace (`workspace.rs`): the members' panel of a group
    /// or a conference is open.
    pub members_open: bool,
    /// The stage of the call is reduced to its strip.
    pub stage_mini: bool,
    /// Where the "New" line of each conversation sits.
    new_lines: workspace::NewLines,
    /// The search field of the column.
    side_filter: String,
    /// The nearby chat's volume: whisper, say or shout.
    volume: compose::Volume,
    /// Our typing notices, and what the field did this frame.
    me_typing: typing::MeTyping,
    typing_field: Option<typing::Field>,
    /// An emote shows us typing in the nearby chat too (FSTypeDuringEmote,
    /// Preferences › Chat), given every frame by the app.
    pub type_during_emote: bool,
    /// ":" stands for "/me" (AllowMUpose), given every frame by the app.
    pub colon_emote: bool,
    /// Our typing in the nearby chat, and what its fields did this frame.
    local_typing: typing::LocalTyping,
    local_field: typing::LocalField,
    /// The resident picker of the column's "+", and what it starts.
    picker: super::avatar_picker::AvatarPicker,
    start: Start,
    /// The pictures and videos under links (`previews.rs`), their settings
    /// given every frame by the app.
    pub previews: previews::Previews,
    /// The duration asked before a group chat's snooze (`snooze.rs`).
    snooze: Option<snooze::Prompt>,
    /// The conversations in their own windows (`popout.rs`).
    popped: popout::Popped,
    /// The conversations asked for open in their own window (Preferences ›
    /// Chat, off), given every frame by the app.
    pub own_windows: bool,
    /// The Conversations window was open last frame.
    main_open: bool,
    main_was_minimized: bool,
    /// The windows were drawn once since this state was made: before that,
    /// an open Conversations window was restored, not asked for.
    drawn_once: bool,
    /// The Conversations window was opened by the viewer (`open_unasked`),
    /// until it is drawn.
    opened_unasked: bool,
    /// The window whose emoji picker is open (`popout::one_picker`).
    picker_window: Option<popout::WindowKey>,
    /// The conversation shown, and the Contacts tab, last frame
    /// (`popout::pickers_follow_view`).
    picker_view: Option<(Option<uuid::Uuid>, bool)>,
}

/// What the column's resident picker starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Start {
    #[default]
    Im,
    Conference,
}

/// How a conversation's lines are drawn (`LineEnv::bubbles`): legacy lines,
/// or bubbles with the sender's name opening each group where several
/// people write (a group or conference, the nearby chat).
pub(crate) fn line_style(style: crate::settings::ChatStyle, group: Option<bool>) -> Option<bool> {
    match (style, group) {
        (crate::settings::ChatStyle::Legacy, _) => None,
        (_, None) => Some(true),
        (_, Some(group)) => Some(group),
    }
}

impl ChatUi {
    /// Route text started from the world to the Nearby field that will
    /// actually receive keyboard focus (LLViewerWindow::handleKey).
    pub fn start_nearby_with(&mut self, ctx: &egui::Context, main_open: bool, text: &str) {
        let target = nearby_typing_target(
            self.nearby_window_shown(ctx),
            main_open && !self.contacts && self.selected.is_none() && !crate::ui::widgets::floater_minimized(ctx, "conversations"),
        );
        match target {
            NearbyTypingTarget::Detached => {
                self.draft_mut(None).push_str(text);
                self.raise_nearby(ctx);
            }
            NearbyTypingTarget::Main => {
                self.draft_mut(None).push_str(text);
                self.conv_focus_request = true;
            }
            NearbyTypingTarget::ChatBar => {
                self.input.push_str(text);
                self.focus_request = true;
            }
        }
    }

    /// How far residents can hear the selected nearby chat volume.
    pub(crate) fn earshot_range(&self, ranges: crate::world::radar::ChatRanges) -> f32 {
        match self.volume {
            compose::Volume::Whisper => ranges.whisper,
            compose::Volume::Say => ranges.say,
            compose::Volume::Shout => ranges.shout,
        }
    }

    /// The column's saved state, given every frame by the app
    /// (`Settings::chat_column_collapsed`), or the demo session's own.
    pub fn follow_column_setting(&mut self, saved: bool) {
        self.column.collapsed = self.demo_column.unwrap_or(saved);
    }

    /// The column's button changed `ColumnChoice::collapsed`
    /// (`ConvAction::ColumnCollapsed`): the setting keeps it, or in demo mode
    /// the session alone. True when the settings are to be saved.
    pub fn column_collapsed_by_button(&mut self, saved: &mut bool, collapsed: bool, demo: bool) -> bool {
        if demo {
            self.demo_column = Some(collapsed);
            return false;
        }
        *saved = collapsed;
        true
    }

    /// The column's search as the list and Alt+arrows apply it: none on the
    /// rail, which has no field to show it. The text stays, for the column.
    pub(super) fn side_search(&self) -> &str {
        if self.column.rail(self.layout_narrow.unwrap_or(false)) {
            ""
        } else {
            self.side_filter.trim()
        }
    }

    /// The search typed in the column's field, whatever the rail shows: the
    /// Dev Toolbox's Contacts report (J10) names it when it hides the entry.
    pub fn column_filter(&self) -> &str {
        self.side_filter.trim()
    }

    /// Recreate only the account-independent nearby window. IMs, messages,
    /// drafts and focus never cross sessions. Its stable floater id lets the
    /// existing layout restore position, size and minimized state.
    pub fn from_settings(settings: &crate::settings::Settings) -> Self {
        let mut st = Self::default();
        st.popped.restore_nearby(settings.nearby_chat_window);
        st
    }

    pub fn remember_layout(&self, settings: &mut crate::settings::Settings) {
        settings.nearby_chat_window = self.popped.nearby_state();
    }

    /// LLViewerWindow::handleKey lets keys a chat editor does not use reach
    /// LLGestureMgr::triggerGesture (indra/newview/llviewerwindow.cpp).
    /// Only function keys pass through our chat fields: text, navigation,
    /// other editors and popup menus keep their keyboard ownership.
    pub(crate) fn allows_gesture_key(&self, ctx: &egui::Context, key: Option<u8>) -> bool {
        if egui::Popup::is_any_open(ctx) {
            return false;
        }
        if !ctx.egui_wants_keyboard_input() {
            return true;
        }
        matches!(key, Some(0xa1..=0xac))
            && ctx.memory(|m| m.focused()).is_some_and(|focused| {
                focused == bar_input_id()
                    || std::iter::once(self.selected)
                        .chain(self.popped.conversations())
                        .any(|conversation| focused == egui::Id::unique(("conv_input", conversation)))
            })
    }

    /// `start_gesture` and FSNearbyChat::showDefaultChatBar
    /// (indra/newview/llviewerinput.cpp, fsnearbychathub.cpp): take the local
    /// bar's keyboard, adding `/` only to an empty editor. A conversation's
    /// draft stays separate, even when its nearby-chat tab is in sight.
    pub(crate) fn gesture_key(
        &mut self,
        ctx: &egui::Context,
        key: &winit::keyboard::Key,
        code: winit::keyboard::KeyCode,
        pressed: bool,
        mods: crate::keybinds::Mods,
    ) -> bool {
        let released = !pressed && self.gesture_key_down == Some(code);
        if released {
            self.gesture_key_down = None;
        }
        // A focused button or list is not a text editor. `egui_wants_keyboard_input`
        // includes those too, whereas the Legacy action checks acceptsTextInput.
        if ctx.text_edit_focused() || egui::Popup::is_any_open(ctx) || mods.ctrl || mods.alt {
            return false;
        }
        if pressed && (self.gesture_key_down == Some(code) || crate::keybinds::gesture_chat_key(key, mods)) {
            // Shift may be released before the slash key on AZERTY. Remember
            // its physical key so the changed release character still works.
            self.gesture_key_down = Some(code);
            return true;
        }
        if released {
            self.gesture_keep_cursor = !self.input.is_empty();
            if self.input.is_empty() {
                self.input.push('/');
            }
            self.focus_request = true;
        }
        released
    }

    pub(crate) fn cancel_gesture_key(&mut self) {
        self.gesture_key_down = None;
    }

    /// A demo scene's lines, given while its conversation is in sight,
    /// count as arrived while away: their "New" line shows.
    pub fn demo_lines_unseen(&mut self) {
        self.new_lines.forget();
    }

    /// Show a conversation, its entry brought into the view of the list.
    pub fn open(&mut self, conversation: uuid::Uuid) {
        self.selected = Some(conversation);
        self.reveal = Some(conversation);
        self.show_profile = false;
        self.contacts = false;
    }

    /// Ask how long to snooze a group chat, `minutes` proposed (the
    /// SnoozeDuration notification).
    pub fn ask_snooze(&mut self, group: uuid::Uuid, minutes: u32) {
        self.snooze = Some(snooze::Prompt::new(group, minutes));
    }

    /// A conversation closed: its filter, find bar, rows, draft and recall go with it.
    pub fn forget(&mut self, conversation: uuid::Uuid) {
        self.searches.remove(&Some(conversation));
        self.views.remove(&Some(conversation));
        self.drafts.remove(&Some(conversation));
        self.input_history.remove(&Some(conversation));
        self.popped.remove(Some(conversation));
    }

    /// Keep the editor, its selection and its window when the simulator gives
    /// the conference its permanent ID (processSessionInitializedReply).
    fn rekey_conference(&mut self, ctx: &egui::Context, from: uuid::Uuid, to: uuid::Uuid) {
        let (old, new) = (Some(from), Some(to));
        if self.last_field == ChatField::Conversation(old) {
            self.last_field = ChatField::Conversation(new);
        }
        if self.selected == old {
            self.selected = new;
        }
        if self.reveal == old {
            self.reveal = new;
        }
        if self.selection.0 == old {
            self.selection.0 = new;
        }
        if self.picker_window == Some(Some(old)) {
            self.picker_window = Some(Some(new));
        }
        if let Some((selected, contacts)) = self.picker_view
            && selected == old
        {
            self.picker_view = Some((new, contacts));
        }
        self.popped.rekey(from, to);
        if let Some(draft) = self.drafts.remove(&old) {
            self.drafts.insert(new, draft);
        }
        if let Some(history) = self.input_history.remove(&old) {
            self.input_history.insert(new, history);
        }
        if let Some(search) = self.searches.remove(&old) {
            self.searches.insert(new, search);
        }
        if let Some(view) = self.views.remove(&old) {
            self.views.insert(new, view);
        }
        let input = |conversation: Option<uuid::Uuid>| egui::Id::unique(("conv_input", conversation));
        for (before, after) in [
            (input(old), input(new)),
            (find::field_id(old), find::field_id(new)),
            (find::filter_id(old), find::filter_id(new)),
        ] {
            if let Some(state) = egui::TextEdit::load_state(ctx, before) {
                state.store(ctx, after);
            }
            ctx.memory_mut(|m| {
                if m.has_focus(before) {
                    m.request_focus(after);
                }
            });
        }
    }

    /// "Detach": `conversation` in its own window, its field taking the
    /// keyboard, from the next frame (the Conversations window drew it in
    /// this one).
    fn pop_out(&mut self, conversation: Option<uuid::Uuid>) {
        self.popped.pop_out(conversation, self.members_open, self.stage_mini, true);
        self.popped.hold(conversation);
    }

    /// "Attach to Conversations": the window of `conversation` closes, and
    /// the Conversations window, opened if closed, shows it.
    fn dock_back(&mut self, ctx: &egui::Context, conversation: Option<uuid::Uuid>, open: &mut bool) {
        if self.popped.remove(conversation) {
            self.select_tab(conversation);
            self.reveal = conversation;
            super::notifications::open_conversations(ctx, open);
        }
    }

    /// The channel selector's channel while Preferences show it: what a
    /// nearby line without `/n` is sent on (`channel::resolve`). Off channel
    /// 0 it is not said aloud, so no typing animation, as
    /// FSNearbyChat::handleChatBarKeystroke given the spinner's channel.
    pub fn selector_channel(&self) -> Option<i32> {
        self.show_channel.then_some(self.chat_channel)
    }

    /// The chat bar is drawn this frame: always, never with "Conversations
    /// window only", or with "Shown when typing" while it is used. As the Legacy Viewer's autohidden bar (FSNearbyChat::
    /// showDefaultChatBar, FSNearbyChatControl::autohide), Enter or a letter
    /// key brings it with the keyboard, and Escape or a message sent with
    /// "Keep the chat bar active" off puts it away. The editor keeps its draft.
    pub fn bar_shown(&self) -> bool {
        use crate::settings::ChatBar;
        if self.bar_mode == ChatBar::ConversationsOnly {
            return false;
        }
        if self.bar_hidden || (self.bar_mode == ChatBar::WhenTyping && self.typing_dismissed) {
            return self.focus_request;
        }
        self.bar_mode == ChatBar::Always
            || self.has_focus
            || self.focus_request
            || !self.input.trim().is_empty()
            || self.bar_emoji_open
            || self.bar_channel_open
            || self.bar_hovered
    }

    /// FSNearbyChatControl::autohide(false) leaves unsent text in the editor.
    /// An open picker or modal gets to dismiss itself first.
    pub(crate) fn dismiss_typing_bar(&mut self, ctx: &egui::Context) {
        if self.bar_mode == crate::settings::ChatBar::WhenTyping
            && !self.bar_emoji_open
            && !self.bar_channel_open
            && !egui::Popup::is_any_open(ctx)
            && ctx.memory(|m| m.top_modal_layer()).is_none()
        {
            self.typing_dismissed = true;
            self.has_focus = false;
            self.focus_request = false;
            self.shown_before_click = false;
        }
    }

    /// The toolbar's Chat bar (FSNearbyChat::onDefaultChatBarButtonClicked →
    /// showDefaultChatBar): a shown bar goes away, its draft kept; a hidden
    /// one comes back with the keyboard (setFocus(visible)). The Legacy
    /// Viewer hides the bar's whole panel; here the chat island keeps its
    /// Conversations button, as when autohidden (human decision).
    pub fn toggle_bar(&mut self) {
        if self.bar_shown() || self.shown_before_click {
            self.bar_hidden = true;
            self.has_focus = false;
            self.focus_request = false;
            self.shown_before_click = false;
        } else {
            self.bar_hidden = false;
            self.focus_request = true;
        }
    }

    /// Once a frame, after the bars are drawn: whether the bar shows is kept
    /// while a pointer button is down or released, for `toggle_bar`.
    pub fn note_frame(&mut self, pointer_busy: bool) {
        if !pointer_busy {
            self.shown_before_click = self.bar_shown();
        }
    }

    /// The nearby chat is being used, for the bars kept in mouselook or with
    /// the interface hidden: a draft put away with the Chat bar button does
    /// not count, a keyboard request does.
    pub fn in_use(&self) -> bool {
        if self.bar_mode == crate::settings::ChatBar::ConversationsOnly {
            return false;
        }
        self.focus_request || (self.bar_shown() && (self.has_focus || !self.input.trim().is_empty()))
    }

    /// Enter from the world (start_chat, indra/newview/llviewerinput.cpp):
    /// the chat bar takes the keyboard. With "Enter returns to the last chat
    /// field used", the conversation last talked in takes it instead while
    /// its window is open: its own window, or the Conversations window
    /// (`conversations_open`, expanded) on its tab. `exists`: the IM or
    /// group conversation is still there.
    pub fn start_chat(&mut self, ctx: &egui::Context, conversations_open: bool, exists: impl Fn(&uuid::Uuid) -> bool) {
        if self.enter_last_field
            && let ChatField::Conversation(to) = self.last_field
            && to.as_ref().is_none_or(exists)
        {
            if self.popped.contains(to) {
                // a conversation in its own window is only there
                if popout::in_sight(ctx, &self.popped).any(|shown| shown == to) {
                    self.popped.raise(to, true);
                    return;
                }
            } else if conversations_open && !super::widgets::floater_minimized(ctx, "conversations") {
                self.selected = to;
                self.contacts = false;
                self.show_profile = false;
                self.conv_focus_request = true;
                super::widgets::bring_floater_front(ctx, "conversations");
                return;
            }
        }
        self.focus_request = true;
    }

    /// "Conversations window only" (#2696), once a frame before the bars
    /// are drawn: what asked the chat bar for the keyboard (Enter, a letter
    /// key, the gesture key, the toolbar's Chat bar) gets the nearby chat's
    /// field instead, with what was typed for the bar. That field is the
    /// nearby chat's own window when it is torn off (#910), else the Nearby
    /// tab of the Conversations window: opened if closed (where it was
    /// left), expanded if minimized, brought to the front.
    pub fn follow_bar_mode(&mut self, ctx: &egui::Context, conversations_open: &mut bool) {
        if self.bar_mode != crate::settings::ChatBar::ConversationsOnly {
            return;
        }
        self.has_focus = false;
        self.bar_emoji_open = false;
        self.bar_channel_open = false;
        if !std::mem::take(&mut self.focus_request) {
            return;
        }
        self.gesture_keep_cursor = false;
        let typed = std::mem::take(&mut self.input);
        self.draft_mut(None).push_str(&typed);
        if self.raise_nearby(ctx) {
            return;
        }
        self.selected = None;
        self.contacts = false;
        self.show_profile = false;
        self.conv_focus_request = true;
        super::notifications::open_conversations(ctx, conversations_open);
        super::widgets::bring_floater_front(ctx, "conversations");
    }

    /// Enter on an empty conversation field gives the keyboard back
    /// (`compose::returns_to_world`): "Enter toggles typing in
    /// conversations", and the nearby chat's field with "Conversations
    /// window only", which takes the chat bar's place and so its rule.
    fn enter_toggles_in(&self, local: bool) -> bool {
        self.enter_toggles || (local && self.bar_mode == crate::settings::ChatBar::ConversationsOnly)
    }

    /// A conversation's field (`None`: nearby chat) was used: clicked or
    /// focused, or a message sent from it.
    pub(crate) fn used_conversation(&mut self, to: Option<uuid::Uuid>) {
        self.last_field = ChatField::Conversation(to);
    }

    /// The keyboard taken from every field (mouselook begun or ended,
    /// gFocusMgr.setKeyboardFocus(NULL)): a request not served yet goes
    /// too, so the field does not take it back next frame; the draft stays.
    pub fn let_keyboard_go(&mut self) {
        self.focus_request = false;
        self.conv_focus_request = false;
        self.has_focus = false;
    }

    /// The nearby chat is in its own window (#910): the chat island's
    /// button shows and hides that window.
    pub fn nearby_apart(&self) -> bool {
        self.popped.contains(None)
    }

    /// `conversation` is in a window of its own (`popout.rs`): showing it
    /// does not need the Conversations window.
    pub fn in_own_window(&self, conversation: uuid::Uuid) -> bool {
        self.popped.contains(Some(conversation))
    }

    /// The nearby chat's own window is on screen, expanded, and not asked
    /// to close.
    pub fn nearby_window_shown(&self, ctx: &egui::Context) -> bool {
        let id = popout::floater_id(None);
        self.popped.shown(None) && !super::widgets::floater_minimized(ctx, &id) && !super::widgets::close_waits(ctx, &id)
    }

    /// The user brings the nearby chat's own window back, its field taking
    /// the keyboard: a close that still waits does not take it away again.
    /// False when it has no window of its own.
    fn raise_nearby(&mut self, ctx: &egui::Context) -> bool {
        self.drop_waiting_close(ctx, None);
        self.popped.raise(None, true)
    }

    /// The user opens `conversation` (None = nearby chat): a close of its own
    /// window that still waits (the window outside closed while the interface
    /// is hidden) is over. A call or a message that shows it leaves the close.
    fn drop_waiting_close(&self, ctx: &egui::Context, conversation: Option<uuid::Uuid>) {
        if let Some(floater) = self.popped.floater(conversation) {
            super::widgets::drop_close(ctx, floater);
        }
    }

    /// The user puts the nearby chat's own window away: a Conversations
    /// window they opened before, not drawn yet (the interface hidden), does
    /// not bring it back.
    pub fn nearby_put_away(&self, ctx: &egui::Context) {
        super::widgets::answer_open(ctx, "conversations");
    }

    /// The nearby chat's window outside the viewer's is closed by its cross:
    /// put away, and a notification clicked before, not read yet, does not
    /// bring it back either.
    pub fn nearby_closed_outside(&self, ctx: &egui::Context, world: &mut World) {
        self.nearby_put_away(ctx);
        if world.social.focus_im.is_some_and(|f| f.is_nil()) {
            world.social.focus_im = None;
            world.social.focus_im_to_type = false;
        }
    }

    /// A notification of the nearby chat clicked: its own window, when it has
    /// one, is shown from now on, the keyboard left where it is. Not at its
    /// next draw: a logout may come first, and the window's state is saved
    /// there (`App::remember_chat_windows`). False when it has none.
    pub fn show_nearby_window(&mut self, ctx: &egui::Context) -> bool {
        self.drop_waiting_close(ctx, None);
        self.popped.raise(None, false)
    }

    /// The chat island's button with the nearby chat in its own window:
    /// that window shown (expanded, in front, its field taking the
    /// keyboard) or put away.
    pub fn toggle_nearby_window(&mut self, ctx: &egui::Context) {
        if self.nearby_window_shown(ctx) {
            self.popped.set_hidden(None, true);
            self.nearby_put_away(ctx);
        } else {
            self.raise_nearby(ctx);
        }
    }

    /// Communicate › Nearby Chat (menu_viewer.xml, `control|H`,
    /// Floater.ToggleOrBringToFront on `fs_nearby_chat`). Docked, that is
    /// the Conversations window on the nearby tab (FSFloaterNearbyChat::
    /// openFloater hosts it there; closeHostedFloater closes that window).
    /// Torn off, it is the nearby window: bring it forward, or put it away
    /// when it is already in front with the keyboard.
    pub fn toggle_nearby_chat(&mut self, ctx: &egui::Context, conversations_open: &mut bool) {
        let apart = self.nearby_apart();
        let id = if apart {
            popout::floater_id(None)
        } else {
            "conversations".to_owned()
        };
        let view = NearbyChatView {
            apart,
            // (its window outside closed while the interface is not drawn:
            // put away already, though its code has not run since)
            shown: if apart {
                self.popped.shown(None) && !super::widgets::close_waits(ctx, &id)
            } else {
                *conversations_open
            },
            minimized: super::widgets::floater_minimized(ctx, &id),
            front: super::widgets::floater_is_front(ctx, &id),
            focused: super::widgets::floater_holds_keyboard(ctx, &id),
            tab_visible: !self.contacts && self.selected.is_none(),
        };
        match nearby_chat_shortcut(view) {
            NearbyChatShortcut::RaiseDetached => {
                self.raise_nearby(ctx);
            }
            NearbyChatShortcut::HideDetached => {
                self.popped.set_hidden(None, true);
                self.nearby_put_away(ctx);
            }
            NearbyChatShortcut::ShowDocked => {
                self.selected = None;
                self.contacts = false;
                self.show_profile = false;
                self.conv_focus_request = true;
                self.open_asked(ctx, conversations_open);
                super::widgets::bring_floater_front(ctx, "conversations");
            }
            NearbyChatShortcut::CloseDocked => {
                *conversations_open = false;
                super::widgets::closed_by_user(ctx, "conversations");
            }
        }
    }

    /// `AURORA_DEMO_BARS=window…`: the nearby chat back in the
    /// Conversations window, whatever the profile saved.
    pub fn demo_dock_nearby(&mut self) {
        self.popped.remove(None);
    }

    /// `AURORA_DEMO_CONV_POPOUT`: `conversation` in its own window, at `pos`.
    pub fn demo_pop_out(&mut self, ctx: &egui::Context, conversation: Option<uuid::Uuid>, pos: egui::Pos2, size: egui::Vec2) {
        self.popped.pop_out(conversation, self.members_open, self.stage_mini, false);
        demo_place_window(ctx, conversation, pos, size);
    }

    /// The viewer opens the Conversations window by itself (a new call,
    /// offline messages): a nearby chat put away stays so, even when the
    /// window has nothing to show.
    pub fn open_unasked(&mut self, ctx: &egui::Context, open: &mut bool) {
        // (a call and offline messages can both ask before it is drawn)
        self.opened_unasked |= !*open;
        super::notifications::open_conversations(ctx, open);
    }

    /// The user opens the Conversations window: with nothing to show, it
    /// brings the nearby chat back, even when the viewer opened it as well
    /// before it is drawn ([`Self::open_unasked`]). What the user opened it
    /// for (Contacts, the nearby chat's tab) shows, even when a conversation
    /// with its own window is opened before that draw too.
    pub fn open_asked(&mut self, ctx: &egui::Context, open: &mut bool) {
        super::widgets::asked_open(ctx, "conversations", true);
        super::widgets::open_floater(ctx, "conversations", open);
    }

    /// The user opened the Conversations window, and it was not drawn since
    /// (the interface hidden): with every conversation detached and no
    /// Contacts tab, the nearby chat's window comes back now, as it would at
    /// that draw (`select_main` in [`conversations`]). A logout or a quit may
    /// come first, and the window's state is saved there
    /// (`App::remember_chat_windows`).
    pub fn answer_asked_open(&mut self, ctx: &egui::Context, world: &mut World, open: bool, contacts_tab: bool, own_windows: bool) {
        self.own_windows = own_windows;
        if !open || self.main_open || contacts_tab || !super::widgets::open_is_asked(ctx, "conversations") {
            return;
        }
        for (from, to) in world.social.conference_rekeys.drain(..) {
            self.rekey_conference(ctx, from, to);
        }
        // a conversation asked to show is opened first by that draw: in its
        // own window, or in this one, which then has something to show
        let opening = world.social.focus_im.filter(|f| !f.is_nil());
        if opening.is_some() && !popout::opens_in_own_window(&self.popped, opening, self.own_windows) {
            return;
        }
        let detached = |conversation| self.popped.contains(conversation) || (conversation.is_some() && conversation == opening);
        if detached(None) && detached(self.selected) && world.social.ims.iter().all(|s| detached(Some(s.other))) {
            self.raise_nearby(ctx);
        }
    }

    /// The session is over, its windows saved ([`Self::remember_layout`]):
    /// the next one starts from the settings, and a Conversations window
    /// asked for and not drawn yet is not the next session's request.
    pub fn end_session(&mut self, ctx: &egui::Context, settings: &crate::settings::Settings) {
        super::widgets::take_asked_open(ctx, "conversations");
        *self = Self::from_settings(settings);
    }

    /// `AURORA_DEMO_CONV_POPOUT=nearby-closed`: the nearby chat's own window
    /// closed as by its cross.
    pub fn demo_close_nearby(&mut self, ctx: &egui::Context) {
        super::widgets::close_floater(ctx, &popout::floater_id(None));
    }

    /// What is typed in a conversation's field (None = nearby chat).
    pub fn draft_mut(&mut self, conversation: Option<uuid::Uuid>) -> &mut String {
        self.drafts.entry(conversation).or_default()
    }

    /// Show a tab of the window and give its field the keyboard; a
    /// conversation in its own window raises that window instead.
    fn select_tab(&mut self, conversation: Option<uuid::Uuid>) {
        if self.popped.raise(conversation, true) {
            return;
        }
        self.selected = conversation;
        self.show_profile = false;
        self.contacts = false;
        self.conv_focus_request = true;
    }

    /// Show what follows a closed conversation (`keys::after_close`). The
    /// nearby chat torn off into its own window is not brought back for it:
    /// closing an IM leaves a window the user minimized or moved away alone.
    /// The selection stays on the closed conversation then, and
    /// `select_main` picks what the window shows next, once it is closed:
    /// selecting the nearby chat here would draw it in the window for one
    /// pass and mark its lines read (`mark_read`) while its own window
    /// stays minimized.
    fn select_after_close(&mut self, next: Option<uuid::Uuid>) {
        if next.is_none() && self.popped.contains(None) {
            return;
        }
        self.select_tab(next);
    }

    /// The style of the settings, every frame. A change made in the
    /// preferences shows at once, over a demo scenario's style too.
    pub fn set_style(&mut self, style: crate::settings::ChatStyle) {
        if self.style_given && self.style != style {
            self.demo_style = None;
        }
        self.style = style;
        self.style_given = true;
    }

    /// Open the resident picker of the column: one resident for an IM,
    /// several for a conference; a search typed in the column carries over.
    fn start_picker(&mut self, start: Start) {
        self.start = start;
        let query = self.side_search().to_owned();
        self.picker.open("conversations_start", start == Start::Conference);
        if !query.is_empty() {
            self.picker.set_query(&query);
        }
    }

    /// The names of the avatars in chat range who type.
    fn nearby_typing_names(&self, world: &World) -> Vec<String> {
        self.nearby_typing.iter().map(|id| world.social.display_name_of(id)).collect()
    }

    /// A nearby chat field drawn this frame: its keyboard, its text after
    /// a key, a line sent (FSNearbyChat::handleChatBarKeystroke).
    /// `said`: its text, after this frame's key, says something aloud
    /// (`typing::says_aloud`).
    fn local_field(&mut self, resp: &egui::Response, said: bool, sent: bool) {
        self.local_field.focused |= resp.has_focus();
        if resp.changed() {
            self.local_field.typed = Some(said);
        }
        self.local_field.sent |= sent;
    }

    /// Once per frame, after the fields are drawn: our typing in the nearby
    /// chat starts (Some(true)) or stops (Some(false)).
    pub fn local_typing_update(&mut self, now: std::time::Instant) -> Option<bool> {
        self.local_typing.update(now, std::mem::take(&mut self.local_field))
    }

    /// `local_typing_update` while RLVa holds the typing start back
    /// (`LocalTyping::update_held`).
    pub fn local_typing_update_held(&mut self, now: std::time::Instant) -> Option<bool> {
        self.local_typing.update_held(now, std::mem::take(&mut self.local_field))
    }

    /// `AURORA_DEMO_TYPING`: we type without a key, every frame; true when
    /// it starts.
    pub fn hold_local_typing(&mut self, now: std::time::Instant) -> bool {
        self.local_field = typing::LocalField::default();
        self.local_typing.hold(now)
    }

    /// We type in the nearby chat (AGENT_STATE_TYPING).
    pub fn local_typing(&self) -> bool {
        self.local_typing.typing()
    }

    /// Stop typing in the nearby chat (after a teleport); true when we were.
    pub fn stop_local_typing(&mut self) -> bool {
        self.local_typing.stop()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NearbyTypingTarget {
    Detached,
    Main,
    ChatBar,
}

fn nearby_typing_target(detached_visible: bool, main_visible: bool) -> NearbyTypingTarget {
    if detached_visible {
        NearbyTypingTarget::Detached
    } else if main_visible {
        NearbyTypingTarget::Main
    } else {
        NearbyTypingTarget::ChatBar
    }
}

/// Count residents whose known range is within the selected nearby chat range.
pub(crate) fn earshot_count(entries: impl IntoIterator<Item = Option<f32>>, range: f32) -> usize {
    entries.into_iter().filter(|distance| distance.is_some_and(|d| d <= range)).count()
}

pub struct OutgoingChat {
    pub message: String,
    pub channel: i32,
    pub chat_type: ChatType,
}

/// Whether a local line left empty by its channel or its gesture is still
/// said. FSFloaterNearbyChat::sendChat sends the line as typed ("/5" is not
/// empty) and send_chat_from_viewer then says an empty line on channel 5
/// ("Don't break null messages", #2095); a line a gesture trigger replaced
/// with nothing is not sent. The chat inputs never send an empty field.
pub fn sends_local_line(channel: i32, message: &str) -> bool {
    channel != 0 || !message.is_empty()
}

/// ANIM_AGENT_TALK, ANIM_AGENT_SHOUT and ANIM_AGENT_WHISPER
/// (indra/llcharacter/llanimationstates.cpp).
pub const ANIM_AGENT_TALK: uuid::Uuid = uuid::Uuid::from_u128(0x5c682a95_6da4_a463_0bf6_0f5b7be129d1);
pub const ANIM_AGENT_SHOUT: uuid::Uuid = uuid::Uuid::from_u128(0x6bd01860_4ebd_127a_bb3d_d1427e8e0c42);
pub const ANIM_AGENT_WHISPER: uuid::Uuid = uuid::Uuid::from_u128(0x7693f268_06c7_ea71_fa21_2b30d6533f8f);

/// The animation our avatar plays as it says a local line (PlayChatAnim),
/// as FSNearbyChat::sendChatFromViewer (indra/newview/fsnearbychathub.cpp)
/// picks it: talk, shout or whisper by the line's volume, after RLVa's
/// (`Rlva::chat_animation_volume`); nothing on another channel ("Don't
/// animate for chats people can't hear"). Emotes and OOC lines animate as
/// any other line; a chat bar command, a gesture's own chat step and a
/// line a gesture trigger emptied never come this far. Only a start is
/// sent: the animations do not loop and end by themselves.
pub fn chat_animation(channel: i32, chat_type: ChatType) -> Option<uuid::Uuid> {
    if channel != 0 {
        return None;
    }
    match chat_type {
        ChatType::Whisper => Some(ANIM_AGENT_WHISPER),
        ChatType::Normal => Some(ANIM_AGENT_TALK),
        ChatType::Shout => Some(ANIM_AGENT_SHOUT),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SendKey {
    Normal,
    Shout,
    Whisper,
    Ooc,
}

impl SendKey {
    /// OOC always uses normal volume, independently of the nearby volume
    /// selector (FSNearbyChat::sendChat, indra/newview/fsnearbychathub.cpp).
    fn chat_type(self, selected: ChatType) -> ChatType {
        match self {
            Self::Normal => selected,
            Self::Shout => ChatType::Shout,
            Self::Whisper => ChatType::Whisper,
            Self::Ooc => ChatType::Normal,
        }
    }
}

/// Honor the configurable chat shortcuts and the modifiers of this event.
fn classify_send(event: &egui::Event, keys: &shortcuts::ChatKeys) -> Option<SendKey> {
    use crate::keybinds::Action;
    let egui::Event::Key {
        key,
        physical_key,
        pressed: true,
        modifiers,
        ..
    } = event
    else {
        return None;
    };
    let hit = |a| keys.hit(a, *key, *physical_key, *modifiers);
    if hit(Action::ChatOoc) {
        Some(SendKey::Ooc)
    } else if hit(Action::ChatShout) {
        Some(SendKey::Shout)
    } else if hit(Action::ChatWhisper) {
        Some(SendKey::Whisper)
    } else if *key == egui::Key::Enter && !modifiers.alt {
        Some(SendKey::Normal)
    } else {
        None
    }
}

fn send_enter(i: &egui::InputState, keys: &shortcuts::ChatKeys) -> Option<SendKey> {
    i.events.iter().find_map(|event| classify_send(event, keys))
}

/// The editor must not insert the next draft into the outgoing message,
/// even when the caret is in the middle of a selection at send time.
#[derive(Default)]
struct BarSend {
    first: Option<SendKey>,
    another: bool,
    next_draft: String,
}

fn bar_send(ui: &egui::Ui, keep_focus: bool, deferred: &mut Vec<egui::Event>) -> BarSend {
    let bindings = shortcuts::get(ui.ctx());
    let mut send = BarSend::default();
    ui.input_mut(|i| {
        i.events.retain(|event| {
            let key = classify_send(event, &bindings);
            if send.first.is_none() {
                send.first = key;
                return true;
            }
            // The bar can produce one outgoing line per UI pass. Replay a
            // second send or an edit of the next line in the next pass.
            match event {
                egui::Event::Key { pressed: true, .. } if key.is_some() && !keep_focus && !send.another => {
                    send.another = true;
                }
                egui::Event::Text(text) | egui::Event::Paste(text) if deferred.is_empty() => {
                    send.next_draft.push_str(text);
                }
                egui::Event::Key { pressed: true, .. }
                | egui::Event::Paste(_)
                | egui::Event::Text(_)
                | egui::Event::Cut
                | egui::Event::Copy
                | egui::Event::Ime(_) => deferred.push(event.clone()),
                _ => return true,
            }
            false
        })
    });
    send
}

/// An OOC line as FSNearbyChat::sendChat (fsnearbychathub.cpp) and
/// FSFloaterIM::sendMsgFromInputEditor build it: the default FSOOCPrefix and
/// FSOOCPostfix around the text, before the channel is read.
fn ooc(text: &str) -> String {
    if text.is_empty() { String::new() } else { format!("(( {text} ))") }
}

/// Parse "/5 text" channel prefixes.
/// FSNearbyChat::stripChannelNumber (fsnearbychathub.cpp): a slash, an
/// optional minus sign, then the digits; the text after them, with or
/// without a space ("/5 cmd", "/5cmd", "/-4242 ping"). Used by the chat bar
/// and by gestures' chat steps alike.
pub fn parse_channel(text: &str) -> (i32, String) {
    if let Some(rest) = text.strip_prefix('/') {
        let sign = usize::from(rest.starts_with('-'));
        let digits = rest[sign..].chars().take_while(char::is_ascii_digit).count();
        if digits > 0
            && let Ok(ch) = rest[..sign + digits].parse::<i32>()
        {
            let msg = rest[sign + digits..].trim_start().to_owned();
            return (ch, msg);
        }
    }
    (0, text.to_owned())
}

/// The channel and message of a conversation line that opens with a channel
/// ("/1 hello", "/-5 ping"): FSFloaterIM::sendMsgFromInputEditor
/// (fsfloaterim.cpp, FIRE-24133) says such a line in nearby chat on that
/// channel, through FSNearbyChat::sendChatFromViewer, instead of sending it
/// to the conversation, in a 1:1 conversation as in a group. It is checked
/// after the Alt+Enter OOC wrap, which hides the channel behind "((", and
/// before the OOC close and the MU* pose, which the line does not take. A
/// number too long for a channel is not redirected and stays in the
/// conversation, where Firestorm would say it on channel 0 in public:
/// Aurora's own, safer rule. The line is trimmed first, as
/// sendMsgFromInputEditor trims it.
pub fn im_channel_redirect(text: &str) -> Option<(i32, String)> {
    let text = text.trim();
    let (channel, message) = parse_channel(text);
    // parse_channel gives the text back unchanged when it has no `/n`
    (message != text).then_some((channel, message))
}

/// The nearby chat's chat-type triggers (sChatTypeTriggers), in the
/// Second Life viewer's and Firestorm's order.
const CHAT_TYPE_TRIGGERS: [(&str, ChatType); 2] = [("/whisper", ChatType::Whisper), ("/shout", ChatType::Shout)];

/// "/whisper" or "/shout" at the start of a nearby chat line: the trigger
/// (and one space after it) leaves the line, and the line takes its volume
/// when it was going out at normal volume; a whisper or a shout chosen
/// otherwise (the volume menu, a send key) keeps its volume. Matched without
/// case and as a plain prefix, like the source: "/SHOUT hi" shouts "hi".
/// Port of FSNearbyChat::processChatTypeTriggers (Firestorm,
/// indra/newview/fsnearbychathub.cpp, originally LGPL 2.1); Firestorm's
/// copy of LLFloaterIMNearbyChat::processChatTypeTriggers
/// (indra/newview/llfloaterimnearbychat.cpp, from the Second Life viewer)
/// has the same rule.
pub fn chat_type_trigger(text: &mut String, chat_type: ChatType) -> ChatType {
    let start = text.len() - text.trim_start().len();
    for (trigger, volume) in CHAT_TYPE_TRIGGERS {
        let end = start + trigger.len();
        if !text.get(start..end).is_some_and(|head| head.eq_ignore_ascii_case(trigger)) {
            continue;
        }
        let cut = end + usize::from(text[end..].starts_with(' '));
        text.replace_range(..cut, "");
        return if chat_type == ChatType::Normal { volume } else { chat_type };
    }
    chat_type
}

/// The chat-type trigger a "/" line typed in the nearby chat completes to,
/// when no gesture completes it: the whole trigger and a space, the caret
/// after it (FSNearbyChat::handleChatBarKeystroke and
/// LLFloaterIMNearbyChat::onChatBoxKeystroke, matchChatTypeTrigger).
pub fn complete_chat_type_trigger(prefix: &str) -> Option<&'static str> {
    if prefix.len() < 2 {
        return None;
    }
    CHAT_TYPE_TRIGGERS
        .iter()
        .map(|(trigger, _)| *trigger)
        .find(|trigger| trigger.get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case(prefix)))
}

/// A MU* pose as an emote, when ":" stands for "/me" (AllowMUpose):
/// ":waves" becomes "/me waves" and ":'s here" "/me's here". A line of three
/// bytes or less, or a colon followed by a digit, a punctuation mark or a
/// space (":)", ":3", ": "), stays as it is: the smileys are kept.
/// Port of FSCommon::applyMuPose (indra/newview/fscommon.cpp, originally
/// LGPL 2.1), applied like it on channel 0 and in the conversations.
pub fn colon_emote(text: &mut String) {
    let with = match text.strip_prefix(':').and_then(|rest| rest.chars().next()) {
        _ if text.len() <= 3 => return,
        Some('\'') => "/me",
        Some(c) if !(c.is_ascii_digit() || c.is_ascii_punctuation() || c.is_ascii_whitespace()) => "/me ",
        _ => return,
    };
    text.replace_range(..1, with);
}

/// An out-of-character line closed for the roleplayer (AutoCloseOOC): a line
/// that opens "((" and never closes it gets "))", spaced like its opening
/// ("(( brb" → "(( brb ))"), and the same for "[[ ]]". A line already ending
/// with ")" gets a space first, so that it does not end ")))". Only the first
/// unclosed pair is closed, as in the source. Port of FSCommon::applyAutoCloseOoc
/// (indra/newview/fscommon.cpp, originally LGPL 2.1), applied like it before
/// the MU* pose on channel 0 and in the conversations.
pub fn auto_close_ooc(text: &mut String) {
    for (open, close, last) in [("((", "))", ')'), ("[[", "]]", ']')] {
        if !text.contains(open) || text.contains(close) {
            continue;
        }
        if text.contains(&format!("{open} ")) || text.ends_with(last) {
            text.push(' ');
        }
        text.push_str(close);
        return;
    }
}

/// How the Legacy Viewer rewrites a typed line before sending it, on channel
/// 0 and in the conversations: the OOC close (AutoCloseOOC) then the MU* pose
/// (AllowMUpose), in FSFloaterIM::sendMsg's and FSNearbyChat::sendChat's order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineRewrite {
    pub close_ooc: bool,
    pub colon_emote: bool,
}

impl LineRewrite {
    pub fn apply(self, text: &mut String) {
        if self.close_ooc {
            auto_close_ooc(text);
        }
        if self.colon_emote {
            colon_emote(text);
        }
    }
}

/// A channel-0 local line as the Legacy Viewer sends it: the OOC close, the
/// MU* pose and the gesture replacement apply first (`triggerAndReviseString`,
/// llgesturemgr.cpp), then the channel is read from the text really sent
/// (FSNearbyChat::sendChatFromViewer → stripChannelNumber, fsnearbychathub.cpp,
/// llfloaterimnearbychat.cpp). A replacement opening with "/1" therefore speaks
/// on channel 1 (#1916). The "/whisper" and "/shout" triggers are read
/// between the two ([`chat_type_trigger`], FSNearbyChat::sendChat), so a
/// gesture may say them and "/shout /5 hi" shouts on channel 5. The gesture
/// id is returned to be played, as triggerAndReviseString does.
pub fn prepare_local_line(
    manager: &mut crate::gestures::Manager,
    text: &str,
    rewrite: LineRewrite,
    chat_type: ChatType,
) -> (i32, String, ChatType, Option<uuid::Uuid>) {
    let mut text = text.to_owned();
    rewrite.apply(&mut text);
    let (mut revised, gesture) = manager.revise(&text);
    let chat_type = chat_type_trigger(&mut revised, chat_type);
    let (channel, message) = parse_channel(&revised);
    (channel, message, chat_type, gesture)
}

fn color_for(kind: ChatKind, p: &Palette) -> Color32 {
    match kind {
        // Preferences › Messages › My messages, as in the Classic style
        // (`colors::chat_color`; Firestorm's UserChatColor), not the
        // interface accent, which a red one turned into an error's (#6124)
        ChatKind::Own(_) => super::colors::own_chat_color(),
        ChatKind::Local(_) => p.ink,
        // a script error in red in the cards and the islands too (#1263)
        ChatKind::Object(ChatType::Debug) => super::colors::script_error_color(),
        ChatKind::Object(_) | ChatKind::ObjectIm => p.teal.gamma_multiply(0.85),
        ChatKind::System | ChatKind::Invite(_) | ChatKind::InventoryOffer(_) | ChatKind::Payment(_) => p.muted,
        ChatKind::Im => p.violet_light,
    }
}

/// LLChatHistory::appendMessage and LLFloaterIMNearbyChatToastPanel::init
/// (indra/newview): style by volume for residents and objects alike.
fn message_emphasis(kind: ChatKind, italics: bool) -> super::fonts::TextEmphasis {
    super::fonts::TextEmphasis {
        italics: italics || kind.volume() == Some(ChatType::Whisper),
        strong: kind.volume() == Some(ChatType::Shout),
    }
}

/// The same message tone in the conversation thread and its nearby-chat card.
/// An emote takes the colour of its sender's other lines, keyword included:
/// LLViewerChat::getChatColor (indra/newview/llviewerchat.cpp) has no colour
/// of its own for `/me`, only the italics (`message_emphasis`).
/// A keyword wins over a contact set's colour (`keyword_or_contact_color`);
/// a history line keeps its tone unless its contact set colours it.
/// A whisper or a shout keeps its sender's colour (an object's whisper in
/// Preferences' Objects colour, #6040): FSChatHistory::appendMessage
/// (Firestorm, indra/newview/fschathistory.cpp) and LLChatHistory::appendMessage
/// (Alchemy, indra/newview/llchathistory.cpp) take the colour of
/// LLViewerChat::getChatColor, which has none by volume, and mark the volume
/// with the font only (`message_emphasis`) and the WHISPERS / SHOUTS tag.
fn message_color(line: &crate::world::ChatLine, p: &Palette, world: &World) -> Color32 {
    let tone = history_tone(p, line.origin);
    super::colors::keyword_or_contact_color_toned(line, world, tone.is_some())
        .or(tone)
        .unwrap_or_else(|| super::colors::chat_color(line, world))
}

/// Time of a chat line, in Second Life time as the Legacy Viewer shows it
/// and as the transcripts have it ("hour,datetime,slt"), in 12 or 24 hours
/// as the bars' clock (`clock::chat_twelve_hours`). Empty for a line whose
/// time is unknown (history without a timestamp).
pub(crate) fn hhmm(t: std::time::SystemTime) -> String {
    hhmm_in(t, super::bars::clock::chat_twelve_hours())
}

/// `hhmm` in 24 hours whatever the clock, where the Legacy Viewer keeps 24
/// hours: the money tracker's times (FSMoneyTracker::getTime) and the
/// "(Saved at …)" of an offline group message (formatted_time).
pub(crate) fn hhmm_24(t: std::time::SystemTime) -> String {
    hhmm_in(t, false)
}

fn hhmm_in(t: std::time::SystemTime, twelve: bool) -> String {
    if t == std::time::UNIX_EPOCH {
        return String::new();
    }
    let t = Slt::of(t);
    super::bars::clock::hour_text(t.hour, t.minute, "", twelve)
}

/// Color of the name and text of a history line: Firestorm greys what comes
/// from the transcript (ChatHistoryMessageFromLog) and gives the chat
/// server's replay its own tone (ChatHistoryMessageFromServerLog), faded
/// as Preferences › Chat asks (`conversation_options::faded`).
pub(crate) fn history_tone(p: &Palette, origin: Origin) -> Option<Color32> {
    let tone = match origin {
        Origin::Live => return None,
        Origin::Log => p.muted_dim,
        Origin::ServerLog => p.muted_dim.lerp_to_gamma(p.success, 0.3),
    };
    Some(conversation_options::faded(&conversation_options::current(), tone))
}

/// `message_emphasis`, with a moderator's text style
/// (`conversation_options::moderator`).
fn line_emphasis(env: &LineEnv, line: &crate::world::ChatLine, italics: bool) -> super::fonts::TextEmphasis {
    let mut emphasis = message_emphasis(line.kind, italics);
    if let Some((_, text)) = moderator_look(env, line) {
        emphasis.italics |= text.italics;
        emphasis.strong |= text.strong;
    }
    emphasis
}

/// The name and text styles of a moderator's line in this conversation.
fn moderator_look(env: &LineEnv, line: &crate::world::ChatLine) -> Option<(super::fonts::TextEmphasis, super::fonts::TextEmphasis)> {
    conversation_options::moderator(&conversation_options::current(), env.moderators, line, env.world.agent_id)
}

/// The name shown over a line: "(You)" for ours with the option.
fn shown_name<'a>(line: &crate::world::ChatLine, name: &'a str) -> &'a str {
    conversation_options::you(&conversation_options::current(), line).unwrap_or(name)
}

/// Whether a system line is drawn in brackets: the option, but never the
/// radar's own lines, which the Legacy Viewer's chat leaves plain (its
/// CHAT_TYPE_RADAR, `notice_topics::Topic::Radar`).
fn system_brackets(world: &World, line: &crate::world::ChatLine) -> bool {
    let radar = world.notice_topics.of(line) == crate::world::notice_topics::Topic::Radar;
    conversation_options::system_brackets(&conversation_options::current(), radar)
}

/// The day a group of lines was said, between two lines of different days
/// (a history spans days; the times stay HH:MM).
fn date_marker(ui: &mut egui::Ui, p: &Palette, year: i64, month: i64, day: i64) {
    let month = super::land::months()[(month.clamp(1, 12) - 1) as usize];
    let text = aurora_i18n::tr!(
        "ui-chat-day",
        day = day.to_string(),
        month = month.to_string(),
        year = year.to_string()
    );
    ui.add_space(4.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(text).size(super::fonts::chat_size(ui.ctx(), 11.0)).color(p.muted_dim));
    });
}

/// A link of a chat bubble, clickable like in the conversation window.
#[derive(Debug, Clone, PartialEq)]
enum Link {
    Url(String),
    /// A web link whose text names another site (`link_label::other_site`).
    OtherSite {
        url: String,
        says: String,
    },
    Place(String, crate::slurl::PlaceLink),
    Agent(uuid::Uuid),
    /// A `secondlife:///app/...` command (`app_links.rs`).
    App(String, crate::slapp::AppLink),
}

impl Link {
    fn action(&self) -> Option<action_marker::Action> {
        Some(match self {
            Self::Url(_) | Self::OtherSite { .. } => return None,
            Self::Agent(_) => action_marker::Action::Profile,
            Self::Place(_, place) => action_marker::Action::place(place.teleport),
            Self::App(_, app) => action_marker::Action::app(app),
        })
    }
}

/// A line's text cut into pieces, links replaced by their labels as
/// Firestorm's chat console does (LLConsole::Paragraph with parse_urls,
/// indra/llui/llconsole.cpp): places read "Region (x,y,z)", agent links the
/// avatar's name, mentions "@name" like the conversation window, app
/// commands their label. `label_of` gives the label of an agent link, a
/// mention (without its "@") or an app command.
fn pieces(text: &str, mut label_of: impl FnMut(&Seg) -> String) -> Vec<(String, Option<Link>)> {
    segments(text)
        .into_iter()
        .map(|s| match s {
            Seg::Text(t) | Seg::Slurl(t) => (t.to_owned(), None),
            Seg::Url(u) => (u.to_owned(), Some(Link::Url(u.to_owned()))),
            Seg::Place(u, place) => (place.label.clone(), Some(Link::Place(u.to_owned(), place))),
            Seg::Agent(id) => (label_of(&s), Some(Link::Agent(id))),
            Seg::Anonym(_) => (label_of(&s), None),
            Seg::Mention(id) => (format!("@{}", label_of(&s)), Some(Link::Agent(id))),
            Seg::App(..) => {
                let label = label_of(&s);
                let Seg::App(u, link) = s else { unreachable!() };
                (label, Some(Link::App(u.to_owned(), link)))
            }
            Seg::Labelled(label, inner) => (
                label.to_string(),
                match *inner {
                    Seg::Url(u) => Some(match link_label::other_site(&label, u) {
                        Some(says) => Link::OtherSite { url: u.to_owned(), says },
                        None => Link::Url(u.to_owned()),
                    }),
                    Seg::Agent(id) | Seg::Mention(id) => Some(Link::Agent(id)),
                    Seg::App(u, link) => Some(Link::App(u.to_owned(), link)),
                    _ => None,
                },
            ),
        })
        .collect()
}

/// Check, warning triangle or cross before a web link (`link_trust`), with
/// its explanation.
/// `says`: the other site its text names, amber then.
fn link_badge_look(p: &Palette, url: &str, says: Option<&str>) -> (&'static str, Color32, String) {
    use crate::link_trust::Trust;
    let trust = crate::link_trust::classify(&web_target(url));
    if let (Some(says), Trust::Trusted | Trust::Unknown) = (says, trust) {
        return ("alert-triangle-filled", p.amber, other_site_words(url, says));
    }
    match trust {
        Trust::Trusted => ("circle-check-filled", p.success, aurora_i18n::tr!("ui-chat-trusted-site").into()),
        Trust::Unknown => (
            "alert-triangle-filled",
            p.amber,
            aurora_i18n::tr!("ui-chat-external-link-check-the-address-before-opening-it").into(),
        ),
        Trust::Dangerous(why) => (
            "circle-x-filled",
            p.danger,
            aurora_i18n::tr!("ui-chat-dangerous-link", why = why.to_string()),
        ),
    }
}

/// "This link says example.com but goes to discord.gg."
pub(crate) fn other_site_words(url: &str, says: &str) -> String {
    let site = crate::link_preview::host(&web_target(url)).unwrap_or_else(|| url.to_owned());
    aurora_i18n::tr!("ui-chat-link-says-another-site", says = says.to_owned(), site = site)
}

fn paint_link_badge(painter: &egui::Painter, p: &Palette, rect: egui::Rect, url: &str, says: Option<&str>, alpha: f32) {
    let (icon, col, _) = link_badge_look(p, url, says);
    if let Some(t) = super::icons::global(icon) {
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        painter.image(t.id(), rect, uv, col.gamma_multiply(alpha));
    }
}

/// The badge of a web link in a wrapping text (conversation, profile).
fn link_badge(ui: &mut egui::Ui, p: &Palette, url: &str, says: Option<&str>, size: f32) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(size + 3.0, size), egui::Sense::hover());
    let icon = egui::Rect::from_min_size(rect.min, egui::vec2(size, size)).shrink(1.0);
    paint_link_badge(ui.painter(), p, icon, url, says, 1.0);
    resp.on_hover_text(link_badge_look(p, url, says).2);
}

/// A place link of a text: its region's rating badge (as in the navigation
/// bar, once known), then its label, which teleports or opens the place's
/// details.
fn place_link(
    ui: &mut egui::Ui,
    p: &Palette,
    ratings: &crate::world::worldmap::RegionRatings,
    u: &str,
    place: crate::slurl::PlaceLink,
    size: f32,
    emphasis: super::fonts::TextEmphasis,
) {
    if place.location.grid.is_none() && super::widgets::region_badge_in_text(ui, p, ratings, &place.location.region, size).is_some() {
        ui.add_space(3.0);
    }
    let k = super::colors::get();
    let r = action_marker::link(
        ui,
        action_marker::Action::place(place.teleport),
        &place.label,
        size,
        super::colors::text(k.chat_slurl),
        None,
        emphasis,
        false,
    );
    place_menu(&r, p, u, &place);
    // TooltipTeleportUrl / TooltipSLURL; a place opens its
    // details (LLURLDispatcherImpl::regionHandleCallback,
    // SLURLTeleportDirectly off: FSFloaterPlaceDetails)
    let tip = if place.teleport {
        aurora_i18n::tr!("ui-chat-click-to-teleport-to-this-place")
    } else {
        aurora_i18n::tr!("ui-chat-click-to-learn-more-about-this-place")
    };
    if r.on_hover_text(format!("{tip}\n{u}")).clicked() {
        let l = place.location;
        super::context::request(
            ui.ctx(),
            if place.teleport {
                CtxAction::TeleportToPlace(l.target(), l.pos)
            } else {
                CtxAction::ShowPlaceInfo(l.target(), l.pos)
            },
        );
    }
}

/// A notification's or a script dialog's text: plain and selectable, its
/// links shown and clickable as in the chat: places with their region's
/// badge, avatars, groups and the other `secondlife:///app` commands by
/// their name (#898), web links. The Legacy Viewer's toasts and script
/// dialogs parse their links the same way (LLToastNotifyPanel's text editor,
/// panel_notification.xml `parse_urls`).
pub(crate) fn text_with_links(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    scope: TextScope,
    text: &str,
    names: &[crate::world::notifications::NameLink],
    size: f32,
    color: Color32,
) {
    text_with_links_emoji(ui, p, world, scope, text, names, size, color, None);
}

/// The same link dispatch, with color emoji in the script's ordinary text.
pub(crate) fn text_with_links_emoji(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    scope: TextScope,
    text: &str,
    names: &[crate::world::notifications::NameLink],
    size: f32,
    color: Color32,
    mut emoji: Option<&mut super::emoji::Emoji>,
) {
    // the names of its links, and what is rewritten of its labels
    let (scope, wording) = (scope.names, scope);
    let segs = segments(text);
    let color_emoji = emoji.is_some();
    if segs.iter().all(|s| matches!(s, Seg::Text(_))) {
        if text.is_empty() {
            return;
        }
        if let Some(emoji) = emoji {
            super::notifications::text::show_emoji(ui, p, emoji, text, names, size, color, scope);
        } else {
            super::notifications::text::show(ui, p, text, names, size, color, false, true, scope);
        }
        return;
    }
    // a piece between two links: the next one goes on after its last row
    let mut plain = |ui: &mut egui::Ui, t: &str| match emoji.as_deref_mut() {
        Some(emoji) if t.chars().any(|c| emoji.has(c)) => {
            super::notifications::text::show_emoji(ui, p, emoji, t, names, size, color, scope);
        }
        _ => super::notifications::text::show_piece(ui, p, t, names, size, color, scope),
    };
    let k = super::colors::get();
    let mut wanted = HashSet::new();
    let draw = |ui: &mut egui::Ui| {
        for s in segs {
            match s {
                Seg::Text(t) => plain(ui, t),
                Seg::Anonym(id) => plain(ui, &world.rlva_anonym_label(id)),
                Seg::Url(u) => web_link(ui, p, u, u, size, false.into()),
                Seg::Slurl(u) => {
                    select::label(ui, RichText::new(u).size(size).color(super::colors::text(k.chat_slurl))).on_hover_text(u);
                }
                Seg::Place(u, place) => place_link(ui, p, &world.map.ratings, u, place, size, false.into()),
                Seg::Labelled(label, inner) => match *inner {
                    Seg::Url(u) => web_link(ui, p, u, &label, size, false.into()),
                    // the label is text someone wrote: filtered like the
                    // text around it (RlvUtil::filterNames and filterLocation
                    // run on the raw text, the labels included)
                    Seg::Agent(id) => agent_link(
                        ui,
                        p,
                        world,
                        NameScope::Roster,
                        id,
                        &world.rlva_filter_text_in(wording, &label),
                        size,
                        false.into(),
                    ),
                    Seg::Mention(id) => agent_link(
                        ui,
                        p,
                        world,
                        wording.mentions,
                        id,
                        &world.rlva_filter_text_in(wording, &label),
                        size,
                        false.into(),
                    ),
                    // the text the link was written with, rewritten like
                    // the text around it (RlvUtil::filterNames runs on the
                    // raw line, the text of its links included)
                    Seg::App(u, link) => app_links::link(ui, p, world, u, &link, &world.rlva_filter_text_in(wording, &label), size),
                    _ => plain(ui, &label),
                },
                Seg::App(u, link) => {
                    let label = app_links::label(world, wording, &mut wanted, u, &link);
                    app_links::link(ui, p, world, u, &link, &label, size);
                }
                // a dialog has no mention highlight: the name, as a link. A
                // bare avatar link shows the name of its resident
                // (LLUrlEntryAgent has no RLVa test); a mention is rewritten
                // where RlvUtil::filterMentions runs, so not in a script's
                // prompt (`TextScope::mentions`)
                Seg::Agent(id) => {
                    wanted.insert(id);
                    agent_link(
                        ui,
                        p,
                        world,
                        NameScope::Roster,
                        id,
                        &world.social.name_in(NameScope::Roster, &id),
                        size,
                        false.into(),
                    );
                }
                Seg::Mention(id) => {
                    wanted.insert(id);
                    let names = wording.mentions;
                    agent_link(
                        ui,
                        p,
                        world,
                        names,
                        id,
                        &format!("@{}", world.social.name_in(names, &id)),
                        size,
                        false.into(),
                    );
                }
            }
        }
    };
    if color_emoji {
        super::emoji::text_rows_continued(ui, size, draw);
    } else {
        super::emoji::text_rows(ui, size, draw);
    }
    app_links::want_agents(wanted);
}

/// Open a web link of a text: trusted ones open at once, unknown ones after
/// a warning (unless turned off), dangerous ones always after a warning
/// (`CtxAction::OpenUrl`).
pub(crate) fn open_web_link(ctx: &egui::Context, url: &str) {
    super::context::request(ctx, CtxAction::OpenUrl(web_target(url).into_owned()));
}

/// `open_web_link` for a link with a text of its own: one that names another
/// site (`says`) asks first.
fn open_named_link(ctx: &egui::Context, url: &str, says: Option<&str>) {
    match says {
        None => open_web_link(ctx, url),
        Some(says) => super::context::request(
            ctx,
            CtxAction::OpenNamedLink {
                url: web_target(url).into_owned(),
                says: says.to_owned(),
            },
        ),
    }
}

/// The web addresses of a text and their byte ranges, in order, for the
/// places that draw a one-line text with clickable links (the location
/// field of the bars, `bars::place`): the Legacy Viewer linkifies the URLs
/// an owner typed in a parcel name (LLUrlRegistry, LLURLLineEditor). Place
/// and agent links stay text there.
pub(crate) fn web_links(text: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    let mut out = Vec::new();
    for (start, len, seg) in link_spans(text) {
        let Seg::Url(url) = seg else { continue };
        let range = start..start + len;
        // A bracketed link may resolve to its URL. Only the literal address is clickable here.
        if text.get(range.clone()) == Some(url) {
            out.push((range, url));
        }
    }
    out
}

/// Who wrote a bubble line, drawn before the name.
enum Sender {
    Avatar(uuid::Uuid),
    Object,
}

/// A chat bubble laid out: the text, the char range of each link, the char
/// of each link's badge, and the char where the sender's name starts (room
/// for its picture before it).
struct BubbleJob {
    job: egui::text::LayoutJob,
    links: Vec<(std::ops::Range<usize>, Link)>,
    badges: Vec<(usize, LinkBadge)>,
    sender: Option<(usize, Sender)>,
    /// The characters of the sender's name (none for a notice).
    name: Option<std::ops::Range<usize>>,
}

/// The badge before a link: a web link's trust, a place's region rating.
enum LinkBadge {
    /// The address, and the other site its text names (`Link::OtherSite`).
    Web(String, Option<String>),
    Rating(u8),
    Action(action_marker::Action),
}

/// Side of the sender's picture, for a text size.
fn pic_side(size: f32) -> f32 {
    size + 3.0
}

/// How a chat line is laid out: the full-width bar's "Name: text", the
/// islands' pill (name in semi-bold, no colon), or the body alone under the
/// head of a card (`console.rs`: the name, the time and the volume are in
/// the head; an emote keeps its name, which is part of its sentence).
#[derive(Clone, Copy)]
enum JobLook<'a> {
    Line,
    Pill(&'a egui::FontFamily),
    Body,
    /// An object's line on one small row (`object_row.rs`): the name in the
    /// colour of objects' names, no colon, the text muted.
    Compact,
}

#[allow(clippy::too_many_arguments)]
fn line_job(
    ctx: &egui::Context,
    line: &crate::world::ChatLine,
    p: &Palette,
    world: &World,
    want_names: &mut HashSet<uuid::Uuid>,
    width: f32,
    size: f32,
    times: bool,
    look: JobLook<'_>,
) -> BubbleJob {
    // the on-screen chat has no conversation: the line's kind tells its names
    let scope = line_names(world, &line.kind);
    // what a resident typed is shown as typed (`ChatKind::text_in`)
    let wording = line.wording(scope);
    // (a line is rewritten when it arrives, `World::rlva_freeze_line`; a
    // card's text while it is shown: the whole of it, the labels of its
    // links included)
    let filtered;
    let line = if wording.rewritten && world.rlva.enabled() {
        let mut copy = line.clone();
        copy.text = world.rlva_filter_text_in(wording, &copy.text).into_owned();
        filtered = copy;
        &filtered
    } else {
        line
    };
    let pill = match look {
        JobLook::Pill(family) => Some(family),
        _ => None,
    };
    let body_only = matches!(look, JobLook::Body);
    let compact = matches!(look, JobLook::Compact);
    // a line that holds a keyword takes its colour, name included unless
    // its contact set colours names (`contact_sender_color` below)
    let col = if body_only {
        message_color(line, p, world)
    } else {
        super::colors::keyword_or_contact_color(line, world).unwrap_or_else(|| {
            // a whisper in its sender's colour too (`message_color`)
            if compact {
                object_row::text_color(line, p)
            } else {
                color_for(line.kind, p)
            }
        })
    };
    let mut job = egui::text::LayoutJob::default();
    let small = egui::TextFormat {
        color: p.muted_dim,
        font_id: egui::FontId::proportional(size - 3.0),
        ..Default::default()
    };
    // (a compact row paints its time on the text's baseline itself: a
    // smaller section of the job sits on the bottom of the row, lower)
    if times && !body_only && !compact {
        job.append(&format!("[{}] ", hhmm(line.time)), 0.0, small);
    }
    let emote = line.text.starts_with("/me ") || line.text.starts_with("/me'");
    // the pills of the islands (the bars mockup's `.toasts`): a resident's
    // name in semi-bold, in the senders' colour (Preferences › Emitter ›
    // Avatars), no colon, a system line in italics; every other colour
    // stays the kind's
    let resident = matches!(line.kind, ChatKind::Local(_) | ChatKind::Own(_));
    let mut name_fmt = match pill {
        Some(family) => super::fonts::semibold_format(family, size, if resident { super::colors::sender_color(line) } else { col }),
        None if compact => egui::TextFormat {
            color: super::colors::sender_color(line),
            font_id: egui::FontId::proportional(size),
            ..Default::default()
        },
        None => egui::TextFormat {
            color: col,
            font_id: egui::FontId::proportional(size),
            ..Default::default()
        },
    };
    if let Some(color) = super::colors::contact_sender_color(line, world) {
        name_fmt.color = color;
    }
    let text_fmt = message_emphasis(line.kind, emote || ((pill.is_some() || body_only) && line.kind.is_notice())).format(ctx, size, col);
    // (before the name, after it, body)
    let (before, after, body) = match line.kind {
        ChatKind::System | ChatKind::Invite(_) | ChatKind::InventoryOffer(_) | ChatKind::Payment(_) => ("", "", &line.text[..]),
        _ if emote => ("", "", &line.text[3..]),
        _ if body_only => ("", "", &line.text[..]),
        ChatKind::Im => ("[IM] ", ": ", &line.text[..]),
        _ if line.kind.volume() == Some(ChatType::Shout) => ("", aurora_i18n::tr!("status-shouts"), &line.text[..]),
        _ if line.kind.volume() == Some(ChatType::Whisper) => ("", aurora_i18n::tr!("status-whispers"), &line.text[..]),
        _ if pill.is_some() || compact => ("", "", &line.text[..]),
        _ => ("", ": ", &line.text[..]),
    };
    // in a pill the body follows the name 4 px away instead of a colon, in
    // a compact row 5 px as in the conversations (an emote's body starts
    // with its own space)
    let name_gap = match (pill.is_some(), compact) {
        _ if !after.is_empty() || emote || line.kind.is_notice() => 0.0,
        (true, _) => 4.0,
        (_, true) => 5.0,
        _ => 0.0,
    };
    let mut sender = None;
    let mut name = None;
    // the body of a card: no name, except an emote's, in its own colour
    let name_fmt = if body_only { text_fmt.clone() } else { name_fmt };
    if !line.kind.is_notice() && (!body_only || emote) {
        job.append(before, 0.0, name_fmt.clone());
        let who = match line.kind {
            ChatKind::Object(_) | ChatKind::ObjectIm => Some(Sender::Object),
            _ if !line.source.is_nil() => Some(Sender::Avatar(line.source)),
            _ => None,
        };
        // room for the picture, painted over it once laid out (none in a
        // pill nor in a card, whose head has it)
        let who = who.filter(|_| pill.is_none() && !body_only);
        let lead = if who.is_some() { pic_side(size) + 4.0 } else { 0.0 };
        sender = who.map(|w| (job.text.chars().count(), w));
        let from = overlay_name(world, line);
        let start = job.text.chars().count();
        name = Some(start..start + from.chars().count());
        job.append(&from, lead, name_fmt.clone());
        job.append(after, 0.0, name_fmt);
    }
    let mut links = Vec::new();
    let mut badges = Vec::new();
    let mut at = job.text.chars().count();
    let name_of = |s: &Seg| match s {
        // a bare avatar link shows the name of its resident
        // (LLUrlEntryAgent has no RLVa test), a mention is rewritten
        Seg::Agent(id) => {
            want_names.insert(*id);
            world.social.name_in(NameScope::Roster, id)
        }
        Seg::Mention(id) => {
            want_names.insert(*id);
            world.social.name_in(scope, id)
        }
        Seg::Anonym(id) => world.rlva_anonym_label(*id),
        Seg::App(u, link) => app_links::label(world, wording, want_names, u, link),
        _ => String::new(),
    };
    // the badge of a web link takes the place of an invisible glyph glued to
    // the link (no space between them), so both wrap to the next row
    // together; a leading space would stay behind on the previous row
    let badge_fmt = egui::TextFormat {
        color: Color32::TRANSPARENT,
        font_id: egui::FontId::proportional(size * 1.15),
        ..Default::default()
    };
    let mut lead = name_gap;
    for (piece, link) in pieces(body, name_of) {
        let piece = if let Some(Link::Agent(id)) = &link
            && piece.starts_with('@')
            && !world.rlva_shows_name(scope, *id)
        {
            world.social.name_in(scope, id)
        } else if matches!(link, Some(Link::Agent(_))) {
            // the name of a bare avatar link, or a label the filter of the
            // whole text above has already read
            piece
        } else {
            world.rlva_filter_text_in(wording, &piece).into_owned()
        };
        let badge = match &link {
            Some(Link::Url(u)) => Some(LinkBadge::Web(u.clone(), None)),
            Some(Link::OtherSite { url, says }) => Some(LinkBadge::Web(url.clone(), Some(says.clone()))),
            Some(Link::Place(_, place)) if place.location.grid.is_none() => {
                world.map.ratings.get(&place.location.region).map(LinkBadge::Rating)
            }
            _ => None,
        };
        if let Some(badge) = badge {
            job.append("M", std::mem::take(&mut lead), badge_fmt.clone());
            badges.push((at, badge));
            at += 1;
        }
        let start = at;
        // links in the link colors, like in the conversation window
        let k = super::colors::get();
        let fmt = match &link {
            None => text_fmt.clone(),
            Some(Link::Url(_) | Link::OtherSite { .. }) => egui::TextFormat {
                color: super::colors::text(k.chat_urls),
                ..text_fmt.clone()
            },
            Some(_) => egui::TextFormat {
                color: super::colors::text(k.chat_slurl),
                ..text_fmt.clone()
            },
        };
        if let Some(action) = link.as_ref().and_then(Link::action) {
            badges.push((at, LinkBadge::Action(action)));
            action_marker::reserve_icon(&mut job, size, std::mem::take(&mut lead));
            at += 1;
            lead = 2.0;
        }
        let n = piece.chars().count();
        job.append(&piece, std::mem::take(&mut lead), fmt);
        if let Some(link) = link {
            links.push((start..at + n, link));
        }
        at += n;
    }
    job.wrap.max_width = width;
    BubbleJob {
        job,
        links,
        badges,
        sender,
        name,
    }
}

pub enum ConvAction {
    /// The column's button changed `ColumnChoice::collapsed`: to keep.
    ColumnCollapsed(bool),
    Local(OutgoingChat),
    Im {
        to: uuid::Uuid,
        text: String,
    },
    OfferTeleport(uuid::Uuid),
    /// "Send system information" (FSFloaterIM's sysinfo button): the About
    /// window's text to this resident, after a confirmation.
    SendSysinfo(uuid::Uuid),
    /// Open the People floater (0 = nearby, 1 = friends).
    OpenPeople(u8),
    /// From the "Contacts" tab.
    Contacts(super::contacts::ContactsAction),
    /// From the "Contacts" tab in Aurora's look: People's friends tab.
    People(super::people::PeopleAction),
    /// Block / unblock the avatar of a 1:1 conversation.
    ToggleBlock(uuid::Uuid),
    /// Close a conversation (the X of its tab in FSFloaterIMContainer): a
    /// group / conference session is left, a 1:1 conversation leaves the list.
    Close(uuid::Uuid),
    CloseAll,
    /// Stop receiving a group's chat (and leave its session).
    BlockGroupChat(uuid::Uuid),
    /// Snooze a group chat: closed without leaving, its messages ignored
    /// for a while (`snooze.rs`).
    Snooze(uuid::Uuid),
    /// Open an avatar's profile window.
    Profile(uuid::Uuid),
    /// Call the conversation's resident, group or conference.
    Call(uuid::Uuid),
    /// Hang up the call in progress.
    HangUp,
    /// Mute / unmute the microphone (toggle mode).
    ToggleMic,
    /// Answer the call invitation of a session from its strip.
    AnswerCall {
        session: uuid::Uuid,
        answer: crate::world::calls::InviteAnswer,
    },
    /// A participant's voice volume (0..1, 0.5 as sent).
    SetVolume(uuid::Uuid, f32),
    /// "Add" of the call strip: pick residents to add to the conversation.
    PickPeople(uuid::Uuid),
    /// Residents dropped on a conversation, to add to it.
    AddPeople(uuid::Uuid, Vec<uuid::Uuid>),
    /// Open a conversation with a resident (the column's search).
    OpenIm(uuid::Uuid),
    /// Open the chat of one of our groups (the column's "+").
    StartGroupChat(uuid::Uuid),
    /// We start or stop typing to a resident (IM_TYPING_START / STOP).
    Typing {
        to: uuid::Uuid,
        typing: bool,
    },
    /// Inventory dropped on a conversation with a resident: give it, once
    /// confirmed (the inventory's Share dialog).
    GiveItems {
        to: uuid::Uuid,
        items: Vec<uuid::Uuid>,
    },
    /// Open the inventory, to drag what to give from it.
    OpenInventory,
    /// The audio output of the call ("" = the system's default).
    SetOutputDevice(String),
    /// List the audio outputs again (their menu opens).
    ListOutputDevices,
    /// Pop a conversation out into its own window, or dock it back (None:
    /// the nearby chat; `popout.rs`). Done by `show` before it returns.
    PopOut(Option<uuid::Uuid>),
    DockBack(Option<uuid::Uuid>),
    /// An entry dragged out of the window (#910): its conversation in its
    /// own window, the window's top left corner where the entry was let go.
    PopOutAt(Option<uuid::Uuid>, egui::Pos2),
}

use super::widgets::initials;

/// Profile picture (or initials) of an avatar, `size` px square.
fn avatar_pic(ui: &mut egui::Ui, p: &Palette, pic: Option<&egui::TextureHandle>, name: &str, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    super::widgets::avatar_picture(ui, p, rect, pic, name, false);
}

/// The id of a button of the window of tabs (Bubbles and Lines styles) by
/// its icon ("send" for the send button); each window of its own has its
/// own (`popout::window`).
pub(crate) fn classic_id(icon: &str) -> egui::Id {
    egui::Id::unique(("conv_classic", icon, popout::window()))
}

/// Tabler icon button of the conversation toolbar.
fn tool(ui: &mut egui::Ui, p: &Palette, icons: &super::icons::Icons, icon: &str, tip: &str, enabled: bool, active: bool) -> bool {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(26.0, 22.0), egui::Sense::hover());
    // the same id every frame (the tests reach the buttons by their icon)
    let resp = ui.interact(rect, classic_id(icon), egui::Sense::click());
    let radius = ui.visuals().window_corner_radius;
    if active {
        ui.painter().rect_filled(rect, radius, p.violet.gamma_multiply(0.3));
    } else if enabled && resp.hovered() {
        ui.painter().rect_filled(rect, radius, p.raised);
    }
    if let Some(t) = icons.get(icon) {
        let tint = if !enabled {
            p.muted_dim.gamma_multiply(0.6)
        } else if resp.hovered() || active {
            p.ink
        } else {
            p.muted
        };
        let r = egui::Rect::from_center_size(rect.center(), egui::vec2(16.0, 16.0));
        ui.painter().image(
            t.id(),
            r,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            tint,
        );
    }
    resp.on_hover_text(tip).clicked() && enabled
}

/// Pieces of a chat message: plain text, web links, SL links and mentions.
#[derive(Debug, PartialEq)]
enum Seg<'a> {
    Text(&'a str),
    Url(&'a str),
    Slurl(&'a str),
    /// A place (maps.secondlife.com, secondlife://Region/x/y/z, app/region,
    /// app/teleport): shown as "Region (x,y,z)", clickable.
    Place(&'a str, crate::slurl::PlaceLink),
    /// secondlife:///app/agent/<id>/mention
    Mention(uuid::Uuid),
    /// secondlife:///app/agent/<id>/about (inspect, completename...): shown
    /// as the avatar's name, opens the profile (LLUrlEntryAgent).
    Agent(uuid::Uuid),
    /// secondlife:///app/agent/<id>/rlvanonym, the link RLVa writes for a
    /// hidden resident: their stand-in in plain text, never a link
    /// (LLUrlEntryAgentRLVAnonymizedName, indra/llui/llurlentry.cpp;
    /// `World::rlva_anonym_label`).
    Anonym(uuid::Uuid),
    /// A link written with its own text, `[https://example.org Text]` or
    /// `[secondlife:///app/... Text]` (LLUrlEntryHTTPLabel, LLUrlEntrySLLabel):
    /// shown as the text, it acts as the link inside (a web link, an agent
    /// link or another SL link; a place takes the text as its label).
    Labelled(Cow<'a, str>, Box<Seg<'a>>),
    /// Another `secondlife:///app/...` command (`slapp.rs`).
    App(&'a str, crate::slapp::AppLink),
}

/// The text mentions `agent` (LLUrlRegistry::containsAgentMention).
pub(crate) fn mentions(text: &str, agent: &uuid::Uuid) -> bool {
    text.contains("/mention") && segments(text).iter().any(|s| matches!(s, Seg::Mention(id) if id == agent))
}

/// A message as plain text, for a system notification or a short preview:
/// agents by their name (a mention with its "@"), places by their label,
/// app commands by `app` (their label, `app_links::label`), labelled links
/// by their text, web links as written. `name` is told whether the link is
/// a mention: RLVa rewrites a mention where it leaves a bare avatar link
/// alone (`TextScope::mentions`). `anonym`: the label of an `rlvanonym`
/// link (`World::rlva_anonym_label`).
pub(crate) fn plain_text(
    text: &str,
    name: impl Fn(&uuid::Uuid, bool) -> Option<String>,
    anonym: impl Fn(uuid::Uuid) -> String,
    app: impl Fn(&str, &crate::slapp::AppLink) -> String,
) -> String {
    let mut out = String::with_capacity(text.len());
    for seg in segments(text) {
        match seg {
            Seg::Text(t) | Seg::Url(t) | Seg::Slurl(t) => out.push_str(t),
            Seg::App(u, link) => out.push_str(&app(u, &link)),
            Seg::Place(_, place) => out.push_str(&place.label),
            Seg::Mention(id) => {
                out.push('@');
                out.push_str(&name(&id, true).unwrap_or_else(|| id.to_string()));
            }
            Seg::Agent(id) => out.push_str(&name(&id, false).unwrap_or_else(|| id.to_string())),
            Seg::Anonym(id) => out.push_str(&anonym(id)),
            Seg::Labelled(label, _) => out.push_str(&label),
        }
    }
    out
}

/// The label of an app command, for the texts drawn outside the chat (a
/// system notification), in a text shown as `wording` says.
pub(crate) fn app_label(world: &World, wording: impl Into<TextScope>, url: &str, link: &crate::slapp::AppLink) -> String {
    app_links::label(world, wording.into(), &mut HashSet::new(), url, link)
}

/// A message with its links shown as in the conversation, in plain text,
/// for the previews that cut it short (a conversation's last line in the
/// list, a message's card, #947): avatars by their name ("…" until it comes,
/// asked at the end of the frame), places, app commands and labelled links
/// by their label. The preview cuts the result, never a link's address in
/// its middle, as the Legacy Viewer's toasts show the labels of their text
/// (`parse_urls`, LLTextBase::appendTextImpl) before eliding it. `scope`:
/// where the text is shown (`conversation_names`), or `ChatKind::text_in`
/// for the text of a line.
pub(crate) fn resolved_text_in(world: &World, scope: impl Into<TextScope>, text: &str) -> String {
    let scope = scope.into();
    // as the text is drawn (`chat_text_marked`): its words, the labels it
    // was written with and what a label takes from an address are rewritten
    // as `scope` says; a bare avatar link names its resident
    // (LLUrlEntryAgent has no RLVa test: RlvUtil::filterNames ran on the
    // raw text, before the link was read), a mention follows
    // `TextScope::mentions`
    let hide = |t: &str| world.rlva_filter_text_in(scope, t).into_owned();
    let mut out = String::with_capacity(text.len());
    for seg in segments(text) {
        match seg {
            Seg::Text(t) | Seg::Url(t) | Seg::Slurl(t) => out.push_str(&hide(t)),
            Seg::App(u, link) => out.push_str(&app_label(world, scope, u, &link)),
            Seg::Place(_, place) => out.push_str(&hide(&place.label)),
            Seg::Labelled(label, _) => out.push_str(&hide(&label)),
            Seg::Anonym(id) => out.push_str(&world.rlva_anonym_label(id)),
            Seg::Mention(id) => {
                app_links::want_agents([id]);
                out.push('@');
                out.push_str(&world.social.name_in(scope.mentions, &id));
            }
            Seg::Agent(id) => {
                app_links::want_agents([id]);
                out.push_str(&world.social.name_in(NameScope::Roster, &id));
            }
        }
    }
    out
}

/// The schemes of the links of a text, with or without their own text.
const LINK_SCHEMES: [&str; 5] = ["https://", "http://", "secondlife://", "hop://", "x-grid-location-info://"];

/// Texts at least this long keep where their links are in `SEGMENT_CACHE`:
/// a profile's About, a pick or a group's charter is drawn every frame. A
/// chat line (at most 1023 bytes) is cut again each time, which costs little.
const CACHED_TEXT: usize = 1024;
/// The bytes `SEGMENT_CACHE` keeps at most (texts and their links), the
/// texts drawn least recently dropped first.
const CACHED_BYTES: usize = 1 << 20;

/// A long text cut lately, and where its links are (start, length).
type CachedLinks = (Box<str>, Box<[(usize, usize)]>);

thread_local! {
    /// The long texts cut lately, the most recently drawn last: their
    /// segments are rebuilt from where their links are, without reading the
    /// whole text for links again.
    static SEGMENT_CACHE: std::cell::RefCell<std::collections::VecDeque<CachedLinks>> =
        const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
}

/// A text cut into plain text and links.
fn segments(text: &str) -> Vec<Seg<'_>> {
    let links = if text.len() < CACHED_TEXT {
        link_spans(text)
    } else {
        cached_link_spans(text)
    };
    let mut out = Vec::with_capacity(2 * links.len() + 1);
    let mut at = 0;
    for (i, len, seg) in links {
        if i > at {
            out.push(Seg::Text(&text[at..i]));
        }
        out.push(seg);
        at = i + len;
    }
    if at < text.len() {
        out.push(Seg::Text(&text[at..]));
    }
    out
}

/// `link_spans` of a long text, from `SEGMENT_CACHE` when it was cut lately.
fn cached_link_spans(text: &str) -> Vec<(usize, usize, Seg<'_>)> {
    let hit = SEGMENT_CACHE.with_borrow_mut(|cache| {
        let entry = cache.remove(cache.iter().position(|(t, _)| **t == *text)?)?;
        let spans = entry.1.clone();
        cache.push_back(entry);
        Some(spans)
    });
    if let Some(spans) = hit {
        return spans.iter().map(|&(i, len)| (i, len, link_at(text, i, len))).collect();
    }
    let links = link_spans(text);
    let spans: Box<[(usize, usize)]> = links.iter().map(|&(i, len, _)| (i, len)).collect();
    let size = |(t, s): &CachedLinks| t.len() + std::mem::size_of_val(&**s);
    SEGMENT_CACHE.with_borrow_mut(|cache| {
        cache.push_back((text.into(), spans));
        let mut bytes: usize = cache.iter().map(size).sum();
        while bytes > CACHED_BYTES
            && let Some(old) = cache.pop_front()
        {
            bytes -= size(&old);
        }
    });
    links
}

/// The segment of a link that `link_spans` found at `i`, `len` bytes long.
fn link_at(text: &str, i: usize, len: usize) -> Seg<'_> {
    if text[i..].starts_with('[')
        && let Some((found, seg)) = Linker::new(text).labelled(i)
        && found == len
    {
        return seg;
    }
    link_seg(&text[i..i + len])
}

/// The links of a text in order: where each starts, its length and what it
/// is.
fn link_spans(text: &str) -> Vec<(usize, usize, Seg<'_>)> {
    let mut linker = Linker::new(text);
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(link) = linker.next_link(at) {
        at = link.0 + link.1;
        out.push(link);
    }
    out
}

/// The first place of a pattern at or after a position, kept while a text is
/// read from its start to its end: as the position only moves forward, each
/// pattern is searched once over the whole text, so finding the links of a
/// long text (a profile full of `[`) stays linear in its length.
#[derive(Clone, Copy, Default)]
struct Ahead {
    /// Searched from there…
    from: Option<usize>,
    /// …and found there (`None`: nowhere after `from`).
    at: Option<usize>,
}

impl Ahead {
    fn next(&mut self, pos: usize, find: impl FnOnce(usize) -> Option<usize>) -> Option<usize> {
        let known = self.from.is_some_and(|from| from <= pos) && self.at.is_none_or(|at| at >= pos);
        if !known {
            self.from = Some(pos);
            self.at = find(pos);
        }
        self.at
    }
}

/// Finds the links of one text, from its start to its end (`next_link`).
struct Linker<'a> {
    text: &'a str,
    schemes: [Ahead; LINK_SCHEMES.len()],
    web: Ahead,
    /// The next whitespace: where an address ends.
    space: Ahead,
    /// The next `]`: where the text of a `[` link ends.
    close: Ahead,
    /// What follows the address of the last `[` link tried: where the address
    /// ends, then the spaces before its text and where its `]` is, if it has
    /// a text. The `[` that follow share it until the next whitespace.
    after_url: Option<(usize, Option<(usize, usize)>)>,
}

/// The next whitespace of `text` at or after `from`.
fn space_from(text: &str, from: usize) -> Option<usize> {
    text[from..].find(char::is_whitespace).map(|i| i + from)
}

impl<'a> Linker<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text,
            schemes: Default::default(),
            web: Ahead::default(),
            space: Ahead::default(),
            close: Ahead::default(),
            after_url: None,
        }
    }

    /// The first link at or after `at`: where it starts, how long it is, and
    /// what it is. Links are found in the order of LLUrlRegistry::findUrl
    /// (indra/llui/llurlregistry.cpp): the one that starts first, so the `[`
    /// of a link with its own text wins over the address inside it.
    fn next_link(&mut self, at: usize) -> Option<(usize, usize, Seg<'a>)> {
        let text = self.text;
        let mut bare = self.web.next(at, |from| web_start(text, from));
        for (ahead, scheme) in self.schemes.iter_mut().zip(LINK_SCHEMES) {
            if let Some(i) = ahead.next(at, |from| text[from..].find(scheme).map(|i| i + from)) {
                bare = Some(bare.map_or(i, |b| b.min(i)));
            }
        }
        let before = &text[at..bare.unwrap_or(text.len())];
        if let Some(link) = before
            .match_indices('[')
            .find_map(|(i, _)| self.labelled(at + i).map(|(len, seg)| (at + i, len, seg)))
        {
            return Some(link);
        }
        let i = bare?;
        let tail = &text[i..];
        let mut end = self.space.next(i, |from| space_from(text, from)).map_or(tail.len(), |w| w - i);
        // trailing punctuation belongs to the sentence
        while end > 0 && tail[..end].ends_with(['.', ',', '!', '?', ')', ']', ';', ':', '"', '\'']) {
            end -= 1;
        }
        let link = &tail[..end.max(1)];
        let link = &link[..verb_end(link)];
        Some((i, link.len(), link_seg(link)))
    }

    /// `[https://example.org Text]` at `i`: its length and its segment. The
    /// pattern of LLUrlEntryHTTPLabel and LLUrlEntrySLLabel,
    /// `\[(https?|secondlife)://\S+[ \t]+[^\]]+\]`; the text is unescaped
    /// like getLabelFromWikiLink, and a text that is itself a link shows the
    /// address instead (LLUrlEntryHTTPLabel::getLabel), so it cannot pass for
    /// another destination. One that names another site is followed by the
    /// link's own (`link_label.rs`).
    fn labelled(&mut self, i: usize) -> Option<(usize, Seg<'a>)> {
        let text = self.text;
        let body = text[i..].strip_prefix('[')?;
        // the scheme first: a `[` that starts no address is passed at once
        if !LINK_SCHEMES
            .iter()
            .any(|s| body.get(..s.len()).is_some_and(|p| p.eq_ignore_ascii_case(s)))
        {
            return None;
        }
        let url_end = self.space.next(i + 1, |from| space_from(text, from))? - (i + 1);
        let url = &body[..url_end];
        if url.ends_with("://") {
            return None;
        }
        let (gap, close) = self.after_url(i + 1 + url_end)?;
        let label = body[url_end + gap..][..close].trim_end();
        let len = 1 + url_end + gap + close + 1;
        let inner = link_seg(url);
        let label = unescape(label);
        if !link_spans(&label).is_empty() {
            return Some((len, inner));
        }
        Some((
            len,
            match inner {
                Seg::Place(u, mut place) => {
                    place.label = label.into_owned();
                    Seg::Place(u, place)
                }
                Seg::Url(url) => Seg::Labelled(link_label::shown(label, url), Box::new(Seg::Url(url))),
                inner => Seg::Labelled(label, Box::new(inner)),
            },
        ))
    }

    /// After an address of a `[` link ending at `end`: the spaces or tabs
    /// before its text and where its `]` is, from the text's start, when the
    /// text is there. Kept for the next `[` of the same address.
    fn after_url(&mut self, end: usize) -> Option<(usize, usize)> {
        if let Some((at, found)) = self.after_url
            && at == end
        {
            return found;
        }
        let text = self.text;
        let after = &text[end..];
        let gap = after.len() - after.trim_start_matches([' ', '\t']).len();
        let found = if gap == 0 {
            None
        } else {
            let start = end + gap;
            self.close
                .next(start, |from| text[from..].find(']').map(|c| c + from))
                .map(|close| (gap, close - start))
                .filter(|&(_, close)| !text[start..start + close].trim().is_empty())
        };
        self.after_url = Some((end, found));
        found
    }
}

/// Where an agent, group, parcel or experience link ends: after the word of
/// its verb, as in LLUrlEntryAgent, LLUrlEntryGroup, LLUrlEntryParcel and
/// LLUrlEntryExperienceProfile (`/agent/[\da-f-]+/\w+`), which come before
/// the generic LLUrlEntrySL in LLUrlRegistry. So in "…/about's hat" the
/// link is "…/about" and "'s hat" stays text. Unlike the Legacy Viewer, a
/// verb followed by `/` or `?` keeps its arguments (`…/block/Old%20Sign`).
fn verb_end(link: &str) -> usize {
    fn strip<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
        s.get(..prefix.len())
            .filter(|p| p.eq_ignore_ascii_case(prefix))
            .map(|_| &s[prefix.len()..])
    }
    const KINDS: [&str; 5] = ["agent/", "agentself/", "group/", "parcel/", "experience/"];
    let Some(id) = strip(link, "secondlife:///app/").and_then(|rest| KINDS.iter().find_map(|k| strip(rest, k))) else {
        return link.len();
    };
    let id_len = id.find(|c: char| !(c.is_ascii_hexdigit() || c == '-')).unwrap_or(id.len());
    let Some(verb) = id[id_len..].strip_prefix('/').filter(|_| id_len > 0) else {
        return link.len();
    };
    let word = verb.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(verb.len());
    if word == 0 || verb[word..].starts_with(['/', '?']) {
        return link.len();
    }
    link.len() - (verb.len() - word)
}

/// Where an address without its scheme starts at or after `from`,
/// "www.example.org" (LLUrlEntryHTTPNoProtocol: `\bwww\.\S+\.([^\s<]*)?\b`).
/// A link ends before a whitespace, a punctuation mark or a `]`, so the
/// character before `from` tells a word's start as it would in the rest of
/// the text alone.
fn web_start(text: &str, from: usize) -> Option<usize> {
    let mut from = from;
    while let Some(i) = text[from..].find("www.").map(|i| i + from) {
        let word_start = !text[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_');
        if word_start && dotted_host(&text[i + 4..]) {
            return Some(i);
        }
        from = i + 4;
    }
    None
}

/// The text after "www." holds a dot with something on both sides: in its
/// host (up to a whitespace or `<`), the first dot comes after a character
/// and has a letter or a digit after it. Read only as far as needed, so the
/// "www." of a long word are not each read to its end.
fn dotted_host(after: &str) -> bool {
    let host_end = |c: char| c.is_whitespace() || c == '<';
    match after.char_indices().find(|&(_, c)| c == '.' || host_end(c)) {
        Some((d, '.')) if d > 0 => after[d + 1..].chars().take_while(|&c| !host_end(c)).any(char::is_alphanumeric),
        _ => false,
    }
}

/// What a link is, from its address.
fn link_seg(link: &str) -> Seg<'_> {
    if let Some(rest) = link.strip_prefix("secondlife:///app/agent/") {
        let (id, action) = rest.split_once('/').unwrap_or((rest, ""));
        match (uuid::Uuid::parse_str(id).ok(), action) {
            (Some(id), "mention") => Seg::Mention(id),
            (Some(id), "rlvanonym") => Seg::Anonym(id),
            (Some(id), "about" | "inspect" | "completename" | "displayname" | "username") => Seg::Agent(id),
            _ => crate::slapp::parse(link).map_or(Seg::Slurl(link), |app| Seg::App(link, app)),
        }
    } else if let Some(place) = crate::slurl::place_link(link) {
        Seg::Place(link, place)
    } else if let Some(app) = crate::slapp::parse(link) {
        Seg::App(link, app)
    } else if ["secondlife://", "hop://", "x-grid-location-info://"]
        .iter()
        .any(|prefix| link.starts_with(prefix))
    {
        Seg::Slurl(link)
    } else {
        Seg::Url(link)
    }
}

/// `%XX` escapes decoded (LLURI::unescape).
fn unescape(text: &str) -> Cow<'_, str> {
    if !text.contains('%') {
        return Cow::Borrowed(text);
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(v) = text.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Cow::Owned(String::from_utf8_lossy(&out).into_owned())
}

/// The address a web link opens: "www.example.org" gets its scheme
/// (LLUrlEntryHTTPNoProtocol::getUrl).
fn web_target(url: &str) -> Cow<'_, str> {
    if url.contains("://") {
        Cow::Borrowed(url)
    } else {
        Cow::Owned(format!("http://{url}"))
    }
}

/// Right click on the sender of a chat line: the name menu, its report on
/// the line.
fn line_name_menu(
    r: &egui::Response,
    p: &Palette,
    world: &World,
    id: uuid::Uuid,
    scope: NameScope,
    line: &crate::world::ChatLine,
    menu: Option<egui::Id>,
) {
    // the stand-in of a speaker hidden when the line arrived is plain text
    // (`super::context::name_has_menu`, decided then)
    if line.anonymous() {
        return;
    }
    if !matches!(line.kind, ChatKind::Object(_) | ChatKind::ObjectIm) {
        super::contacts::drag::person_source(r, id);
    }
    if let Some(menu) = menu {
        line_menu::sender(r, menu, id, line);
    } else {
        super::menu::context_menu(r, p, |ui| super::context::chat_sender_menu(ui, p, world, id, scope, line));
    }
}

/// Right click on an avatar name shown in `scope` (menu_url_agent.xml).
fn name_menu(r: &egui::Response, p: &Palette, world: &World, id: uuid::Uuid, scope: NameScope) {
    if !super::context::name_has_menu(world, scope, id) {
        return;
    }
    super::contacts::drag::person_source(r, id);
    super::menu::context_menu(r, p, |ui| super::context::avatar_name_menu(ui, p, world, id, scope));
    line_menu::inline(r);
}

/// Right click on a member of a conversation's members' panel: the name
/// menu, then a group chat's moderator options (`moderation`).
fn member_menu(r: &egui::Response, p: &Palette, world: &World, conversation: uuid::Uuid, id: uuid::Uuid) {
    super::contacts::drag::person_source(r, id);
    super::menu::context_menu(r, p, |ui| {
        // the members' panel names the people of a session
        super::context::avatar_name_menu(ui, p, world, id, NameScope::Roster);
        moderation::menu(ui, p, world, conversation, id);
    });
    line_menu::inline(r);
}

/// Right click on a place link: menu_url_slurl.xml (place details first)
/// or menu_url_teleport.xml (teleport first), in Firestorm's order.
fn place_menu(r: &egui::Response, p: &Palette, url: &str, place: &crate::slurl::PlaceLink) {
    super::menu::context_menu(r, p, |ui| {
        let l = &place.location;
        let teleport = |ui: &mut egui::Ui| {
            if super::menu::item(ui, p, "location-filled", aurora_i18n::tr!("ui-chat-teleport-to-this-location")) {
                super::context::request(ui.ctx(), CtxAction::TeleportToPlace(l.target(), l.pos));
            }
        };
        let map_label = if place.teleport {
            aurora_i18n::tr!("common-show-on-map")
        } else {
            aurora_i18n::tr!("common-show-on-map-2")
        };
        let map = |ui: &mut egui::Ui| {
            if super::menu::item(ui, p, "map", map_label) {
                super::context::request(ui.ctx(), CtxAction::ShowPlace(l.target(), l.pos));
            }
        };
        if place.teleport {
            teleport(ui);
            super::menu::separator(ui, p);
            map(ui);
        } else {
            if super::menu::item(
                ui,
                p,
                "info-circle-filled",
                aurora_i18n::tr!("ui-chat-show-information-about-this-place"),
            ) {
                super::context::request(ui.ctx(), CtxAction::ShowPlaceInfo(l.target(), l.pos));
            }
            super::menu::separator(ui, p);
            map(ui);
            teleport(ui);
        }
        super::menu::separator(ui, p);
        if super::menu::item(ui, p, "link-filled", aurora_i18n::tr!("common-copy-slurl")) {
            ui.ctx().copy_text(url.to_owned());
        }
    });
    line_menu::inline(r);
}

/// Message text with emoji, clickable links and highlighted mentions
/// (agent links and mentions open the profile).
#[allow(clippy::too_many_arguments)]
pub(crate) fn chat_text(
    ui: &mut egui::Ui,
    p: &Palette,
    emoji: &mut super::emoji::Emoji,
    world: &World,
    want_names: &mut HashSet<uuid::Uuid>,
    text: &str,
    size: f32,
    color: Color32,
    italics: bool,
) {
    chat_text_marked(
        ui,
        p,
        emoji,
        world,
        NameScope::World.into(),
        want_names,
        text,
        size,
        color,
        italics,
        None,
    );
}

/// A text searched for in the lines, and the wash its matches are drawn on.
#[derive(Clone, Copy)]
pub(crate) struct Mark<'a> {
    /// Lowercase.
    pub needle: &'a str,
    pub wash: Color32,
}

/// A run of plain text, the matches of the searched text on their wash.
fn marked_run(
    ui: &mut egui::Ui,
    emoji: &mut super::emoji::Emoji,
    text: &str,
    size: f32,
    color: Color32,
    emphasis: super::fonts::TextEmphasis,
    mark: Option<Mark>,
) {
    let Some(mark) = mark else {
        emoji.inline(ui, text, size, color, emphasis);
        return;
    };
    let mut at = 0;
    for m in view::find_ci(text, mark.needle) {
        emoji.inline(ui, &text[at..m.start], size, color, emphasis);
        emoji.inline_marked(ui, &text[m.clone()], size, color, emphasis, Some(mark.wash));
        at = m.end;
    }
    emoji.inline(ui, &text[at..], size, color, emphasis);
}

/// `chat_text` with the matches of a searched text highlighted, for a text
/// shown in `scope` (`conversation_names`, or `ChatKind::text_in` for the
/// text of a line).
#[allow(clippy::too_many_arguments)]
pub(crate) fn chat_text_marked(
    ui: &mut egui::Ui,
    p: &Palette,
    emoji: &mut super::emoji::Emoji,
    world: &World,
    scope: TextScope,
    want_names: &mut HashSet<uuid::Uuid>,
    text: &str,
    size: f32,
    color: Color32,
    emphasis: impl Into<super::fonts::TextEmphasis>,
    mark: Option<Mark>,
) {
    chat_text_all(
        ui,
        p,
        emoji,
        world,
        scope,
        want_names,
        None,
        text,
        size,
        color,
        emphasis.into(),
        mark,
        false,
    );
}

/// The sender's name an emote's action follows (`emote_text_marked`).
#[derive(Clone, Copy)]
pub(crate) struct EmoteName<'a> {
    /// The name as the line shows it.
    pub name: &'a str,
    pub line: &'a crate::world::ChatLine,
    /// The names the conversation shows (`LineEnv::names`).
    pub names: NameScope,
    /// The conversation's menu of a line (`LineEnv::menu`).
    pub menu: Option<egui::Id>,
    /// The name's own colour (a plain text line gives it the senders'
    /// colour, `plain.rs`); None: the action's.
    pub color: Option<Color32>,
    /// The name's own style, in place of the action's (a plain text line
    /// gives it a moderator's name style, FSModNameStyle, and the emote's
    /// italics); None: the action's.
    pub emphasis: Option<super::fonts::TextEmphasis>,
    /// Underlined under the pointer when it is a link, as a plain text
    /// line's names are (FSChatHistory's "UNDERLINE" hover style).
    pub underline: bool,
}

/// An emote's action with its sender's name before it, a link like the
/// name of the line's header (`name_label`). `appendMessage`
/// (indra/newview/llchathistory.cpp) writes that name as plain text, so the
/// Legacy Viewer links an emote's name only in its header; Aurora links the
/// name in the text too (#4757), to what the header's leads to and no more
/// (`emote_name`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn emote_text_marked(
    ui: &mut egui::Ui,
    p: &Palette,
    emoji: &mut super::emoji::Emoji,
    world: &World,
    scope: TextScope,
    want_names: &mut HashSet<uuid::Uuid>,
    sender: EmoteName,
    action: &str,
    size: f32,
    color: Color32,
    emphasis: impl Into<super::fonts::TextEmphasis>,
    mark: Option<Mark>,
) {
    chat_text_all(
        ui,
        p,
        emoji,
        world,
        scope,
        want_names,
        Some(sender),
        action,
        size,
        color,
        emphasis.into(),
        mark,
        false,
    );
}

/// The action of an emote ("/me smiles"), which follows the name the line
/// shows. None for another line.
pub(crate) fn emote_action(line: &crate::world::ChatLine) -> Option<&str> {
    line.text
        .strip_prefix("/me")
        .filter(|rest| rest.starts_with(' ') || rest.starts_with('\''))
}

/// The sender's name before an emote's action, leading where the name of
/// the line's header leads (`sender_link`): a resident's profile and menu
/// as the conversation names its people (`EmoteName::names`: `open_in`
/// refuses a resident `@shownames` hides in the nearby chat, as for the
/// header), an object's inspector and menu, and plain text for a speaker
/// hidden when the line arrived. The matches of a searched text are washed
/// as in the action.
#[allow(clippy::too_many_arguments)]
fn emote_name(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    emote: EmoteName,
    size: f32,
    color: Color32,
    emphasis: super::fonts::TextEmphasis,
    mark: Option<Mark>,
) {
    let target = sender_link(world, emote.line);
    let mut pieces = Vec::new();
    let mut at = 0;
    for m in mark.map(|mark| view::find_ci(emote.name, mark.needle)).unwrap_or_default() {
        pieces.push((at..m.start, None));
        at = m.end;
        pieces.push((m, mark.map(|mark| mark.wash)));
    }
    pieces.push((at..emote.name.len(), None));
    let emphasis = emote.emphasis.unwrap_or(emphasis);
    let color = emote.color.unwrap_or(color);
    let underline = |ui: &egui::Ui, r: &egui::Response| {
        if emote.underline && r.hovered() {
            ui.painter()
                .hline(r.rect.x_range(), r.rect.bottom() - 1.0, egui::Stroke::new(1.0, color));
        }
    };
    for (range, wash) in pieces {
        if range.is_empty() {
            continue;
        }
        let mut text = emphasis.rich_text(ui.ctx(), &emote.name[range], size, color);
        if let Some(wash) = wash {
            text = text.background_color(wash);
        }
        match target {
            None => {
                select::label(ui, text);
            }
            Some(SenderLink::Object(_)) => {
                let r = select::label_with_sense(ui, text.into(), egui::Sense::click());
                underline(ui, &r);
                line_object_sender(r, p, world, emote.line, emote.menu);
            }
            Some(SenderLink::Resident(id)) => {
                let r = select::label_with_sense(ui, text.into(), egui::Sense::click());
                underline(ui, &r);
                line_name_menu(&r, p, world, id, emote.names, emote.line, emote.menu);
                if r.on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(aurora_i18n::tr!("common-view-profile"))
                    .clicked()
                {
                    super::profile::request_open_in(ui.ctx(), emote.names, id);
                }
            }
        }
    }
}

/// `chat_text_marked` for a system line, in brackets around it when
/// `brackets`. The Legacy Viewer's chat appends them as their own runs
/// (FSChatHistory::appendMessage): written into the text, they read as a link
/// given its own text, `[secondlife:///app/agent/<id>/about entered the
/// region.]`, whose label takes the resident's name away.
#[allow(clippy::too_many_arguments)]
pub(crate) fn chat_text_bracketed(
    ui: &mut egui::Ui,
    p: &Palette,
    emoji: &mut super::emoji::Emoji,
    world: &World,
    scope: TextScope,
    want_names: &mut HashSet<uuid::Uuid>,
    text: &str,
    size: f32,
    color: Color32,
    emphasis: impl Into<super::fonts::TextEmphasis>,
    mark: Option<Mark>,
    brackets: bool,
) {
    chat_text_all(
        ui,
        p,
        emoji,
        world,
        scope,
        want_names,
        None,
        text,
        size,
        color,
        emphasis.into(),
        mark,
        brackets,
    );
}

/// The pair around a system line in `brackets`, in reading order. A line that
/// reads from the right takes the pair turned around: drawn as pieces of
/// their own, the brackets miss the mirroring the bidi pass gives the text.
fn bracket_pair(brackets: bool, rtl: bool) -> (&'static str, &'static str) {
    match (brackets, rtl) {
        (false, _) => ("", ""),
        (true, false) => ("[", "]"),
        (true, true) => ("]", "["),
    }
}

#[allow(clippy::too_many_arguments)]
fn chat_text_all(
    ui: &mut egui::Ui,
    p: &Palette,
    emoji: &mut super::emoji::Emoji,
    world: &World,
    scope: TextScope,
    want_names: &mut HashSet<uuid::Uuid>,
    emote: Option<EmoteName>,
    text: &str,
    size: f32,
    color: Color32,
    emphasis: super::fonts::TextEmphasis,
    mark: Option<Mark>,
    brackets: bool,
) {
    // `@shownames` and `@showloc` rewrite the text and the labels of what no
    // resident typed, those of an avatar link included (RlvUtil::filterNames
    // and filterLocation run on the raw text of an object's line; `wording`
    // is as written for a resident's). A bare avatar link shows the name of
    // its resident, as the Legacy Viewer's LLUrlEntryAgent does (no RLVa
    // test); a `/mention` link is rewritten where RlvUtil::filterMentions
    // runs (`TextScope::mentions`).
    let wording = scope;
    let hide = |t: &str| world.rlva_filter_text_in(wording, t).into_owned();
    let filtered = world.rlva_filter_text_in(wording, text);
    let segs = segments(text);
    let searched = mark;
    // only a text that has a match is cut into runs
    let mark = mark.filter(|m| !view::find_ci(filtered.as_ref(), m.needle).is_empty());
    if emote.is_none() && !brackets && mark.is_none() && segs.iter().all(|s| matches!(s, Seg::Text(_))) {
        emoji.rich_text(ui, filtered.as_ref(), size, color, emphasis);
        return;
    }
    let k = super::colors::get();
    let rtl = super::bidi::rtl_paragraph(text);
    let (open, close) = bracket_pair(brackets, rtl);
    super::emoji::text_rows_in(ui, size, rtl, |ui| {
        if !open.is_empty() {
            emoji.inline(ui, open, size, color, emphasis);
        }
        if let Some(emote) = emote {
            emote_name(ui, p, world, emote, size, color, emphasis, searched);
        }
        for s in segs {
            match s {
                Seg::Text(t) => marked_run(ui, emoji, &hide(t), size, color, emphasis, mark),
                Seg::Anonym(id) => marked_run(ui, emoji, &world.rlva_anonym_label(id), size, color, emphasis, mark),
                Seg::Url(u) => web_link(ui, p, u, u, size, emphasis),
                Seg::Slurl(u) => {
                    select::label(ui, emphasis.rich_text(ui.ctx(), u, size, super::colors::text(k.chat_slurl))).on_hover_text(u);
                }
                Seg::Labelled(label, inner) => match *inner {
                    Seg::Url(u) => web_link(ui, p, u, &hide(&label), size, emphasis),
                    Seg::Agent(id) => agent_link(ui, p, world, NameScope::Roster, id, &hide(&label), size, emphasis),
                    Seg::Mention(id) => agent_link(ui, p, world, wording.mentions, id, &hide(&label), size, emphasis),
                    Seg::Slurl(u) => {
                        select::label(
                            ui,
                            emphasis.rich_text(ui.ctx(), hide(&label), size, super::colors::text(k.chat_slurl)),
                        )
                        .on_hover_text(u);
                    }
                    Seg::App(u, link) => app_links::link_emphasized(ui, p, world, u, &link, &hide(&label), size, emphasis),
                    _ => marked_run(ui, emoji, &hide(&label), size, color, emphasis, mark),
                },
                Seg::App(u, link) => {
                    let label = app_links::label(world, wording, want_names, u, &link);
                    app_links::link_emphasized(ui, p, world, u, &link, &label, size, emphasis);
                }
                Seg::Place(u, place) => place_link(ui, p, &world.map.ratings, u, place, size, emphasis),
                Seg::Mention(id) => {
                    want_names.insert(id);
                    let me = id == world.agent_id;
                    let bg = if me { k.mention_me } else { k.mention_residents };
                    let scope = wording.mentions;
                    let label = format!(" @{} ", world.social.name_in(scope, &id));
                    let r = action_marker::link(
                        ui,
                        action_marker::Action::Profile,
                        &label,
                        size,
                        super::colors::c(k.mention_text),
                        Some(super::colors::c(bg)),
                        emphasis,
                        super::context::name_has_menu(world, scope, id),
                    );
                    name_menu(&r, p, world, id, scope);
                    if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        super::profile::request_open_in(ui.ctx(), scope, id);
                    }
                }
                Seg::Agent(id) => {
                    want_names.insert(id);
                    agent_link(
                        ui,
                        p,
                        world,
                        NameScope::Roster,
                        id,
                        &world.social.name_in(NameScope::Roster, &id),
                        size,
                        emphasis,
                    );
                }
            }
        }
        if !close.is_empty() {
            emoji.inline(ui, close, size, color, emphasis);
        }
    });
}

/// A web link of a text, its trust badge before it; `text` is the address
/// or the text it was written with.
fn web_link(ui: &mut egui::Ui, p: &Palette, url: &str, text: &str, size: f32, emphasis: super::fonts::TextEmphasis) {
    let k = super::colors::get();
    let says = (text != url).then(|| link_label::other_site(text, url)).flatten();
    let says = says.as_deref();
    link_badge(ui, p, url, says, size);
    let behind = select::atom_begin(ui);
    // `egui::Link` (widgets/hyperlink.rs, egui 0.37), laid out by
    // `select::wrapping_label`: a link that wraps is known row by row, for
    // its selection and for the clicks of what stands before it on its
    // first row (a compact row's name, #3137)
    let label = emphasis.rich_text(ui.ctx(), text, size, super::colors::text(k.chat_urls));
    let (origin, galley, r) = select::wrapping_label(ui, label.into(), ui.wrap_mode(), egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, ui.is_enabled(), text));
    if ui.is_rect_visible(r.rect) {
        let color = ui.visuals().hyperlink_color;
        let underline = if r.hovered() || r.has_focus() {
            egui::Stroke::new(ui.style().interact(&r).fg_stroke.width, color)
        } else {
            egui::Stroke::NONE
        };
        ui.painter()
            .add(egui::epaint::TextShape::new(origin, galley.clone(), color).with_underline(underline));
    }
    select::atom_end_rows(ui, behind, text, select::row_rects(&galley, origin));
    super::menu::context_menu(&r, p, |ui| {
        if super::menu::item(ui, p, "external-link-filled", aurora_i18n::tr!("ui-chat-preview-open")) {
            open_named_link(ui.ctx(), url, says);
        }
        if super::menu::item(ui, p, "copy-filled", aurora_i18n::tr!("ui-chat-preview-copy-link")) {
            ui.ctx().copy_text(web_target(url).into_owned());
        }
    });
    line_menu::inline(&r);
    let r = r.on_hover_cursor(egui::CursorIcon::PointingHand);
    if r.on_hover_text(url).clicked() {
        open_named_link(ui.ctx(), url, says);
    }
}

/// An avatar link of a text shown in `scope` (its name, or the text it was
/// written with): opens the profile, the name menu on a right click.
#[allow(clippy::too_many_arguments)]
fn agent_link(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    scope: NameScope,
    id: uuid::Uuid,
    text: &str,
    size: f32,
    emphasis: super::fonts::TextEmphasis,
) {
    let k = super::colors::get();
    let r = action_marker::link(
        ui,
        action_marker::Action::Profile,
        text,
        size,
        super::colors::text(k.chat_slurl),
        None,
        emphasis,
        super::context::name_has_menu(world, scope, id),
    );
    name_menu(&r, p, world, id, scope);
    if r.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(aurora_i18n::tr!("common-view-profile"))
        .clicked()
    {
        super::profile::request_open_in(ui.ctx(), scope, id);
    }
}

/// Height of the input row: the emoji button, the field and the send button
/// stand on one line, all as tall.
const INPUT_H: f32 = 28.0;

/// Icon button returning its response (the emoji button before the input).
fn tool_resp(ui: &mut egui::Ui, p: &Palette, icons: &super::icons::Icons, icon: &str, active: bool) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(INPUT_H), egui::Sense::hover());
    let resp = ui.interact(rect, classic_id(icon), egui::Sense::click());
    let radius = ui.visuals().window_corner_radius;
    if active {
        ui.painter().rect_filled(rect, radius, p.violet.gamma_multiply(0.3));
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, radius, p.raised);
    }
    if let Some(t) = icons.get(icon) {
        let tint = if resp.hovered() || active { p.ink } else { p.muted };
        let r = egui::Rect::from_center_size(rect.center(), egui::vec2(18.0, 18.0));
        ui.painter().image(
            t.id(),
            r,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            tint,
        );
    }
    resp
}

/// Width of the send button at the end of the input.
const SEND_BTN_W: f32 = 32.0;

/// The send button: the accent face of the window's main action, greyed
/// while there is nothing to send (Enter sends too).
fn send_button(ui: &mut egui::Ui, p: &Palette, icons: &super::icons::Icons, enabled: bool) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(SEND_BTN_W, INPUT_H), egui::Sense::hover());
    let resp = ui.interact(rect, classic_id("send"), egui::Sense::click());
    let face = match (enabled, resp.hovered()) {
        (false, _) => p.violet.gamma_multiply(0.35),
        (true, true) => p.violet_light,
        (true, false) => p.violet,
    };
    ui.painter().rect_filled(rect, ui.visuals().widgets.inactive.corner_radius, face);
    if let Some(t) = icons.get("send-filled") {
        ui.painter().image(
            t.id(),
            egui::Rect::from_center_size(rect.center(), egui::vec2(15.0, 15.0)),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            if enabled { p.on_accent } else { p.on_accent.gamma_multiply(0.6) },
        );
    }
    resp.on_hover_text(aurora_i18n::tr!("common-send"))
}

/// The time at the right of a message header, laid out before the names so
/// that they know the room it takes.
fn header_time(ui: &egui::Ui, p: &Palette, time: String) -> std::sync::Arc<egui::Galley> {
    let text = RichText::new(time).size(super::fonts::chat_size(ui.ctx(), 11.5)).color(p.muted);
    egui::WidgetText::from(text).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body)
}

/// Narrower than this, the "- username" of a header is left out (it then
/// shows on hover of the name) rather than reduced to an ellipsis.
const USERNAME_MIN_W: f32 = 36.0;

/// Sender of a message header: the display name, then " - username" in
/// small (FSChatHistoryHeader). Both are cut with an ellipsis so that
/// `reserve` pixels stay free at the right of the row for the time, as the
/// user_name text of panel_chat_header.xml is (use_ellipses="true", the time
/// box keeps its place); what was cut shows on hover. Returns the response
/// of the name, clickable. `emphasis`: a moderator's name style.
fn header_names(
    ui: &mut egui::Ui,
    p: &Palette,
    name: &str,
    username: Option<&str>,
    col: Color32,
    reserve: f32,
    emphasis: super::fonts::TextEmphasis,
) -> egui::Response {
    let room = ui.available_width() - reserve;
    let label = super::widgets::elided_label(
        ui,
        emphasis
            .rich_text(ui.ctx(), name, super::fonts::chat_size(ui.ctx(), 13.0), col)
            .strong(),
        room,
    );
    let r = ui.add(label.sense(egui::Sense::click()));
    let Some(u) = username else {
        return r;
    };
    let room = ui.available_width() - reserve;
    if room < USERNAME_MIN_W {
        return r.on_hover_text(u);
    }
    let text = RichText::new(format!("- {u}"))
        .size(super::fonts::chat_size(ui.ctx(), 11.5))
        .color(p.indigo_light);
    ui.add(super::widgets::elided_label(ui, text, room));
    r
}

/// The names a conversation shows under `@shownames`: the nearby chat hides
/// those of the residents around, an IM session, a group's or a
/// conference's hides none (FSFloaterIM and its transcript test no
/// restriction, fsfloaterim.cpp; FSChatHistory::appendMessage anonymises a
/// line only when it `is_local`, fschathistory.cpp).
pub(crate) fn conversation_names(session: Option<&uuid::Uuid>) -> NameScope {
    match session {
        None => NameScope::World,
        Some(_) => NameScope::Roster,
    }
}

/// `conversation_names` for a line shown outside its conversation (the
/// on-screen chat): an instant message and a teleport offer or request
/// name their sender (process_improved_im tests nothing for them,
/// llimprocessing.cpp), and so does a payment (money_balance_avatar_notify,
/// llviewermessage.cpp); an inventory offer names its giver when the offer
/// did as it arrived (`Offer::named`); every other line follows the nearby
/// chat.
pub(crate) fn line_names(world: &World, kind: &ChatKind) -> NameScope {
    match kind {
        ChatKind::Im | ChatKind::Invite(_) | ChatKind::Payment(_) => NameScope::Roster,
        ChatKind::InventoryOffer(id) if world.inventory_offers.get(*id).is_some_and(|offer| offer.named) => NameScope::Roster,
        _ => NameScope::World,
    }
}

/// A line read back whose sender's name is looked up each time it is drawn,
/// as a live line's (`cached_line_sender`): one of a private conversation's
/// history, in the conversation or in its History window
/// (`ChatLine::private_history`, decided when the history loads, where the
/// other resident is known: `World::private_peer`), the other resident's or
/// ours. Both sides resolve when drawn, so a name option changed while the
/// conversation is open renames them together. Every other history line
/// keeps the file's name: the nearby chat's, a group's or a conference's
/// (whose members' names may be cached too, so the line alone cannot
/// tell), in the conversation and in the History window.
pub(crate) fn log_names_resolve(line: &crate::world::ChatLine) -> bool {
    line.origin == Origin::Log && line.private_history
}

/// The name a line gives its sender
/// (FSChatHistoryHeader): the display name looked up, mine, else the name
/// the line came with. A line read back from a transcript keeps the name
/// the file gives it (but for a private conversation's, whose names are
/// looked up as the live lines': `cached_line_sender`), under RLVa's
/// `@shownames` and `@showloc` too:
/// FSChatHistory::appendMessage (indra/newview/fschathistory.cpp) writes
/// `mFromName` as it is for a `message_from_log`, and nothing sets
/// `mRlvNamesFiltered` on it (`ChatLine::wording`).
///
/// Under `@shownames`, who a line said during this session names was
/// decided when it arrived (`World::rlva_freeze_line`): a speaker hidden
/// then keeps the stand-in the line holds, one named then keeps their name,
/// and an object the name it was given then, whatever the restriction
/// became since (FSChatHistory::appendMessage writes `chat.mFromName` once).
pub(crate) fn sender_name(world: &World, own_name: &str, line: &crate::world::ChatLine) -> String {
    if line.anonymous() {
        return line.from.clone();
    }
    match cached_line_sender(world, line) {
        Some(n) => n.display(&world.social.avatar_names.options),
        // (one of our history lines: the file's name, as `draw_line`)
        None if line.kind.is_own() && line.origin == Origin::Live => own_name.to_owned(),
        None => line.from.clone(),
    }
}

/// The cached name of a line's sender, which its header and its text show
/// (`sender_name`, `draw_line`), in `NameScope::Roster`, which `@shownames`
/// never hides: a live line's, ours or the other resident's (#4675), and a
/// private conversation's history line's (`log_names_resolve`). None for an
/// object, a speaker `@shownames` hid and every other history line: they
/// keep the name they came with. A name not cached yet is queued by
/// `get_in`, and the line shows the name it came with until it arrives.
///
/// The other resident's history line takes the cached name only when the
/// name the file gives is theirs (`AvatarName::has_user_name` of its legacy
/// form, the test that finds a transcript's sender by name): a line whose
/// name was not recognised took the conversation's other resident as its
/// source, for its picture and its profile (`World::history_lines`,
/// `World::service_lines`), and one we wrote under an earlier account name
/// would show theirs. Ours were told by their name when they loaded
/// (`World::is_own_log_name`, which also knows "You" and our display name).
fn cached_line_sender<'a>(world: &'a World, line: &crate::world::ChatLine) -> Option<&'a crate::world::names::AvatarName> {
    let live = line.origin == Origin::Live;
    if (!live && !log_names_resolve(line)) || line.anonymous() || matches!(line.kind, ChatKind::Object(_) | ChatKind::ObjectIm) {
        return None;
    }
    let own = line.kind.is_own();
    let names = &world.social.avatar_names;
    let cached = names.get_in(NameScope::Roster, if own { &world.agent_id } else { &line.source })?;
    let written = || cached.has_user_name(&crate::world::names::build_legacy_name(&line.from, names.options.trim_resident));
    (live || own || written()).then_some(cached)
}

/// `cached_line_sender` for a live line only: the username a header adds
/// (`chat_header_name`), which a history line's leaves out (`draw_line`).
fn cached_chat_sender<'a>(world: &'a World, line: &crate::world::ChatLine) -> Option<&'a crate::world::names::AvatarName> {
    if line.origin != Origin::Live {
        return None;
    }
    cached_line_sender(world, line)
}

/// The sender's name a line over the world shows: a resident's complete
/// name without the username while Preferences › Chat hides it
/// (`World::chat_name`); an object's name as it came.
pub(super) fn overlay_name<'a>(world: &World, line: &'a crate::world::ChatLine) -> std::borrow::Cow<'a, str> {
    match line.kind {
        ChatKind::Object(_) | ChatKind::ObjectIm => std::borrow::Cow::Borrowed(&line.from),
        _ => world.chat_name(if line.kind.is_own() { &world.agent_id } else { &line.source }, &line.from),
    }
}

/// `AURORA_CHAT_USERNAMES=0|1`: Preferences › Chat's username switch for
/// this launch only, for captures; the settings file is never changed.
pub(crate) fn usernames_override() -> Option<bool> {
    static OVERRIDE: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *OVERRIDE.get_or_init(|| match std::env::var("AURORA_CHAT_USERNAMES").ok()?.trim() {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    })
}

/// Whether the message headers leave the username out
/// (`ChatUi::hide_usernames`), from Preferences › Chat's switch and the
/// launch's `AURORA_CHAT_USERNAMES`.
pub(crate) fn hides_usernames(show_setting: bool) -> bool {
    !usernames_override().unwrap_or(show_setting)
}

/// Visible header label in Aurora, Compact and Bubbles. Preserve the text
/// of emotes, saved transcripts and names frozen under RLVa. `usernames`
/// is Preferences › Chat's switch: off, the display name stands alone.
fn chat_header_name(world: &World, line: &crate::world::ChatLine, name: &str, usernames: bool) -> String {
    if let Some(alias) = conversation_options::you(&conversation_options::current(), line) {
        return alias.to_owned();
    }
    if let Some(username) = cached_chat_sender(world, line)
        .filter(|_| usernames)
        .and_then(|n| n.chat_username(&world.social.avatar_names.options))
        && !username.is_empty()
        && !username.eq_ignore_ascii_case(name)
    {
        return format!("{name} ({username})");
    }
    name.to_owned()
}

/// The text of a message and whether it is in italics: an emote is the
/// sender's name in italics, a shout or a whisper says so.
pub(crate) fn line_body(line: &crate::world::ChatLine, name: &str) -> (String, bool) {
    let emote = line.text.starts_with("/me ") || line.text.starts_with("/me'");
    if emote {
        (format!("{}{}", name, &line.text[3..]), true)
    } else {
        let prefix = match line.kind.volume() {
            Some(ChatType::Shout) => aurora_i18n::tr!("status-shouts-2"),
            Some(ChatType::Whisper) => aurora_i18n::tr!("status-whispers-2"),
            _ => "",
        };
        (format!("{prefix}{}", line.text), false)
    }
}

/// The text a line shows, as a copy of it gives it: links as written,
/// places, names and mentions as shown.
fn shown_text(world: &World, scope: NameScope, line: &crate::world::ChatLine, name: &str) -> String {
    let wording = line.wording(scope);
    let body = match line.kind {
        ChatKind::System | ChatKind::Invite(_) | ChatKind::InventoryOffer(_) | ChatKind::Payment(_) => line.text.clone(),
        _ => line_body(line, name).0,
    };
    // rewritten piece by piece, as it is drawn (`chat_text_marked`)
    let hide = |t: &str| world.rlva_filter_text_in(wording, t).into_owned();
    segments(&body)
        .into_iter()
        .map(|s| match s {
            Seg::Text(t) | Seg::Url(t) | Seg::Slurl(t) => hide(t),
            Seg::Labelled(label, _) => hide(&label),
            Seg::Place(_, place) => hide(&place.label),
            Seg::Mention(id) => format!(" @{} ", world.social.name_in(wording.mentions, &id)),
            // a bare avatar link names its resident, as it is drawn
            Seg::Agent(id) => world.social.name_in(NameScope::Roster, &id),
            Seg::Anonym(id) => world.rlva_anonym_label(id),
            Seg::App(u, link) => app_links::label(world, wording, &mut HashSet::new(), u, &link),
        })
        .collect()
}

/// What a line starts with in a transcript copy (Ctrl+A, or "Copy the
/// message" with nothing selected), as Firestorm's transcript lines:
/// "[12:34] Name: " ("[12:34] " for an emote or a notice, whose text says
/// who). A drag never takes it (#5416).
fn copy_prefix(line: &crate::world::ChatLine, name: &str) -> String {
    let time = if line.time == std::time::UNIX_EPOCH {
        String::new()
    } else {
        format!("[{}] ", hhmm(line.time))
    };
    let emote = line.text.starts_with("/me ") || line.text.starts_with("/me'");
    if line.kind.is_notice() || emote {
        time
    } else {
        format!("{time}{name}: ")
    }
}

/// What the keyboard given to the lines leaves for the conversation's field.
enum ToField {
    Nothing,
    /// Enter: the field takes the keyboard.
    Focus,
    /// Typed text: it goes on in the field.
    Text(String),
}

/// What a copy of the lines reads.
struct Copied<'a> {
    view: &'a view::View,
    lines: &'a std::collections::VecDeque<crate::world::ChatLine>,
    first: u64,
    world: &'a World,
    /// The names the conversation shows (`conversation_names`).
    names: NameScope,
    own_name: &'a str,
}

impl Copied<'_> {
    fn text(&self, sel: &select::Selection) -> String {
        let seqs = self.view.shown_lines().map(|i| self.first + i as u64);
        sel.copy_text(seqs, |seq| {
            let Some(line) = seq.checked_sub(self.first).and_then(|i| self.lines.get(i as usize)) else {
                return (String::new(), String::new());
            };
            let name = sender_name(self.world, self.own_name, line);
            (copy_prefix(line, &name), shown_text(self.world, self.names, line, &name))
        })
    }

    /// The first and last lines shown.
    fn ends(&self) -> Option<(u64, u64)> {
        let first = self.view.lines().next()?;
        let last = self.view.lines().last()?;
        Some((self.first + first as u64, self.first + last as u64))
    }
}

/// A press in a conversation's window that leaves no widget of its own with
/// the keyboard gives it to the conversation's field (#4628): the list, the
/// header, the title bar, the padding and the strip above the field too, so
/// that what is typed next never walks the avatar. Port of
/// LLFloater::handleMouseDown → bringToFront → LLFloater::setFocus →
/// focusFirstItem (indra/llui/llfloater.cpp), which FSFloaterIM::focusFirstItem
/// (indra/newview/fsfloaterim.cpp) points at its input editor. A widget
/// that took the keyboard while the window drew (a search field pressed,
/// the lines being selected, a find field's clear button) or one that keeps
/// it under the pointer stays focused; a press over a menu or another window
/// above is theirs. `before`: the focus when the window's body began
/// (`focus_before_body`); called at the end of that body, whose `ui` is in
/// the window's layer.
///
/// At the press, as the Legacy Viewer does, and again at its release when
/// it is a click. The second request is needed: egui takes the keyboard
/// from a widget clicked away from at the release
/// (`SurrenderFocusOn::Clicks`), and `click_away_focus.rs` applies that at
/// the end of the click's pass unless a focus was asked during it, so the
/// field given the keyboard at the press would lose it again. Like every
/// `Memory::request_focus`, each request interrupts an IME composition in
/// progress (a press already ends one in the field it leaves).
///
/// A deliberate difference: LLFloater::setFocus keeps the focus in a child
/// that has it and otherwise restores the last focused control; here a
/// press on what takes no keyboard always gives it to the message field,
/// as the report asks.
fn press_focuses_field(ui: &egui::Ui, before: Option<egui::Id>, field: egui::Id) {
    let ctx = ui.ctx();
    let lines = lines_focus(ui);
    let at = ui.input(|i| {
        if i.pointer.primary_pressed() {
            i.pointer.press_origin()
        } else if i.pointer.primary_clicked() {
            i.pointer.interact_pos()
        } else {
            None
        }
    });
    let Some(origin) = at else {
        return;
    };
    // a window outside the viewer's is its own viewport's background, with
    // no area under the pointer but a popup of its own
    if ctx.layer_id_at(origin).unwrap_or(egui::LayerId::background()) != ui.layer_id() || !ui.is_enabled() {
        return;
    }
    // (a widget takes the keyboard at once, `Memory::request_focus`; a
    // focus elsewhere is surrendered only at the end of the click's pass)
    let now = ctx.memory(|m| m.focused());
    // the lines keep the keyboard on a press in their scroll area, its bar
    // included: a drag of the bar must leave Ctrl+C to the selection, as
    // LLFloater::setFocus keeps a focused child
    let in_lines = lines.is_some_and(|(area, id)| now == Some(id) && area.contains(origin));
    let kept = now.is_some_and(|focused| in_lines || now != before || ctx.read_response(focused).is_some_and(|r| r.hovered()));
    if !kept {
        ctx.memory_mut(|m| m.request_focus(field));
    }
}

/// The id under which a window's conversation lines leave their scroll
/// area and their own id for `press_focuses_field`, by the window's layer.
fn lines_focus_id(layer: egui::LayerId) -> egui::Id {
    egui::Id::unique("conv_lines_focus").with(layer)
}

/// Leaves the lines' scroll area (`area`, its bar included) and their id
/// for this pass's `press_focuses_field` of the same window.
fn keep_lines_focus(ui: &egui::Ui, area: egui::Rect, id: egui::Id) {
    let pass = ui.ctx().cumulative_pass_nr_for(egui::ViewportId::ROOT);
    ui.ctx()
        .data_mut(|d| d.insert_temp(lines_focus_id(ui.layer_id()), (area, id, pass)));
}

/// The lines' scroll area and id left in this pass by `keep_lines_focus`
/// in the window of `ui`, never those of an earlier pass (the lines no
/// longer drawn: the Contacts tab, no conversation).
fn lines_focus(ui: &egui::Ui) -> Option<(egui::Rect, egui::Id)> {
    let pass = ui.ctx().cumulative_pass_nr_for(egui::ViewportId::ROOT);
    ui.ctx()
        .data(|d| d.get_temp::<(egui::Rect, egui::Id, u64)>(lines_focus_id(ui.layer_id())))
        .and_then(|(area, id, at)| (at == pass).then_some((area, id)))
}

/// The focus when a conversation window's body begins, for
/// `press_focuses_field`.
fn focus_before_body(ui: &egui::Ui) -> Option<egui::Id> {
    ui.ctx().memory(|m| m.focused())
}

/// The selection of the lines (`select.rs`), as in the Legacy Viewer's transcript:
/// a drag selects across them (never moving the window), a double click
/// selects a word, a triple click selects a paragraph, a click without a drag
/// clears it; a press gives them the keyboard, then Ctrl+A selects the
/// whole conversation, Ctrl+C (Ctrl+Insert) copies the selection, Escape
/// clears it, and what is typed goes to the conversation's field.
fn select_lines(
    ui: &mut egui::Ui,
    content: &egui::Response,
    drawn: &[select::Row],
    sel: &mut select::Selection,
    copied: &Copied,
) -> ToField {
    // the lines' own area: egui also hands them a pointer a few points off
    // (interact_radius), on the strip between them and the field, which
    // selects nothing (the window gives the keyboard to its field there,
    // `press_focuses_field`)
    let area = content.rect.intersect(ui.clip_rect());
    let pressed_in = ui.input(|i| i.pointer.press_origin()).is_some_and(|p| area.contains(p));
    let pressed = ui.input(|i| i.pointer.primary_pressed());
    if pressed && pressed_in && content.is_pointer_button_down_on() {
        content.request_focus();
    }
    if content.drag_started_by(egui::PointerButton::Primary)
        && pressed_in
        && let Some(origin) = ui.input(|i| i.pointer.press_origin())
        && let Some((p, text)) = select::hit(drawn, origin)
    {
        sel.start_at(p, text);
    }
    if content.dragged_by(egui::PointerButton::Primary)
        && pressed_in
        && let Some(pos) = content.interact_pointer_pos()
    {
        if let Some((p, text)) = select::hit(drawn, pos) {
            sel.extend_to(p, text);
        }
        // beyond the top or the bottom, the lines scroll under the pointer
        let clip = ui.clip_rect();
        let beyond = if pos.y < clip.top() {
            clip.top() - pos.y
        } else if pos.y > clip.bottom() {
            clip.bottom() - pos.y
        } else {
            0.0
        };
        if beyond != 0.0 {
            ui.scroll_with_delta(egui::vec2(0.0, (beyond * 0.5).clamp(-20.0, 20.0)));
            ui.ctx().request_repaint();
        }
    }
    if content.clicked() && content.interact_pointer_pos().is_some_and(|p| area.contains(p)) {
        sel.clear();
    }
    // a double click selects the word under the pointer (its second click
    // cleared the selection just above)
    if content.double_clicked()
        && let Some(pos) = content.interact_pointer_pos().filter(|p| area.contains(*p))
        && let Some((seq, range, text)) = select::word_at(drawn, pos)
    {
        sel.select_in_row(seq, range, text);
    }
    // a triple click selects the paragraph under the pointer, as the
    // triple-click block of LLTextBase::handleMouseDown
    // (indra/llui/lltextbase.cpp) selects the logical line in the Legacy
    // Viewer's transcript (FSChatHistory, an LLTextEditor); it is copied as a
    // drag over it: its text alone, never the "[time] Name: " prefix (#5416)
    if content.triple_clicked()
        && let Some(pos) = content.interact_pointer_pos().filter(|p| area.contains(*p))
        && let Some((seq, range, text)) = select::paragraph_at(drawn, pos)
    {
        sel.select_paragraph(seq, range, text);
    }
    // (no text cursor over the lines, though a drag selects them: the
    // arrow, the hand on links and names; the human's choice of 2026-10-16)
    if content.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        sel.clear();
    }
    if !content.has_focus() {
        return ToField::Nothing;
    }
    // the arrows stay here instead of moving the keyboard to another widget
    ui.memory_mut(|m| {
        m.set_focus_lock_filter(
            content.id,
            egui::EventFilter {
                horizontal_arrows: true,
                vertical_arrows: true,
                ..Default::default()
            },
        );
    });
    let mut to_field = ToField::Nothing;
    for event in ui.input(|i| i.events.clone()) {
        match event {
            egui::Event::Key {
                key: egui::Key::A,
                pressed: true,
                modifiers,
                ..
            } if modifiers.command && !modifiers.alt && !modifiers.shift => {
                if let Some((first, last)) = copied.ends() {
                    sel.select_all(first, last);
                }
            }
            egui::Event::Copy if !sel.is_empty() => ui.ctx().copy_text(copied.text(sel)),
            egui::Event::Key {
                key: egui::Key::Enter,
                pressed: true,
                ..
            } => to_field = ToField::Focus,
            egui::Event::Text(t) if !t.chars().any(char::is_control) => match &mut to_field {
                ToField::Text(s) => s.push_str(&t),
                _ => to_field = ToField::Text(t),
            },
            _ => {}
        }
    }
    to_field
}

/// `AURORA_DEMO_CONV_SELECT`: "all" as Ctrl+A, "part" from the middle of the
/// last line drawn but two to the middle of the last one.
fn demo_selection(sel: &mut select::Selection, mode: &str, drawn: &[select::Row], ends: Option<(u64, u64)>) {
    if mode == "part" {
        let middle = |r: &select::Row| select::Point::text(r.seq, r.text.chars().count() / 2);
        let (Some(a), Some(b)) = (drawn.get(drawn.len().saturating_sub(3)), drawn.last()) else {
            return;
        };
        sel.start_at(middle(a), &a.text);
        sel.extend_to(middle(b), &b.text);
    } else if let Some((first, last)) = ends {
        sel.select_all(first, last);
    }
}

/// The conversation shown is read: its unread count goes, and in the
/// workspace its first unread line is kept for the "New" line.
fn mark_read(world: &mut World, selected: Option<uuid::Uuid>) -> Option<(usize, usize)> {
    match selected {
        None => {
            let unread = world.nearby_read();
            Some((unread, world.chat.len()))
        }
        Some(id) => world
            .social
            .ims
            .iter_mut()
            .find(|s| s.other == id)
            .map(|s| (std::mem::take(&mut s.unread), s.lines.len())),
    }
}

/// What the lines of a conversation are drawn with.
struct Lines<'a> {
    icons: &'a super::icons::Icons,
    emoji: &'a mut super::emoji::Emoji,
    pics: &'a HashMap<uuid::Uuid, egui::TextureHandle>,
    world: &'a World,
    own_name: &'a str,
    /// The height they take.
    height: f32,
}

/// How they are drawn.
enum Rows<'t, 'a> {
    /// The classic lines, or the bubbles (`LineEnv::bubbles`).
    Classic(Option<bool>),
    /// The rows of Aurora's workspace (`thread.rs`).
    Thread(&'t mut thread::Thread<'a>),
}

/// The lines of the conversation shown, laid out by its view (only those in
/// sight are drawn), with the find bar's highlights and the selection.
fn conversation_lines(ui: &mut egui::Ui, p: &Palette, l: Lines, st: &mut ChatUi, mut rows: Rows) -> ToField {
    let Lines {
        icons,
        emoji,
        pics,
        world: w,
        own_name,
        height,
    } = l;
    let search = st.searches.entry(st.selected).or_default();
    let filter = search.filter.as_deref().unwrap_or("").to_lowercase();
    let needle = search.find.as_ref().map(|f| f.text.to_lowercase()).unwrap_or_default();
    let view = st.views.entry(st.selected).or_default();
    if st.selection.0 != st.selected {
        st.selection = (st.selected, select::Selection::default());
    }
    // the Lines (Legacy) style's plain text lines (PlainTextChatHistory),
    // with the times Preferences › Chat shows (FSShowTimestampsNearbyChat /
    // FSShowTimestampsIM, the `show_time` FSChatHistory::appendMessage reads)
    let plain = (st.plain_text && matches!(rows, Rows::Classic(None))).then_some(plain::Plain {
        times: if st.selected.is_none() {
            st.timestamps_nearby
        } else {
            st.timestamps_im
        },
    });
    let layout = match &rows {
        // (the times change where the lines wrap: heights kept for one
        // choice are not the other's)
        Rows::Classic(None) if plain.is_some() => view::Layout::Plain {
            times: plain.is_some_and(|p| p.times),
        },
        Rows::Classic(_) => view::Layout::Classic,
        Rows::Thread(th) if th.compact => view::Layout::Compact,
        Rows::Thread(_) => view::Layout::Aurora,
    };
    let mut to_field = ToField::Nothing;
    let (lines, clock) = match st.selected {
        None => (Some(&w.chat), w.chat_clock),
        Some(id) => match w.social.ims.iter().find(|s| s.other == id) {
            Some(s) => (Some(&s.lines), s.clock),
            None => (None, w.chat_clock),
        },
    };
    let menu = ui.layer_id().id.with(("chat_line_menu", st.selected));
    let paused = line_menu::is_open(ui.ctx(), menu);
    if paused && !view.is_paused() {
        st.new_lines.pause_at(st.selected, view.next());
    }
    let resume = view.pause(paused, line_menu::selected(ui.ctx(), menu));
    let first_unread = layout.workspace().then(|| st.new_lines.at(st.selected)).flatten();
    st.previews.place = match st.selected {
        None => crate::link_preview::Place::Nearby,
        Some(id) if w.is_group_session(&id) => crate::link_preview::Place::Group,
        Some(_) => crate::link_preview::Place::Im,
    };
    st.previews.update(ui.ctx());
    let mut env = LineEnv {
        p,
        icons,
        emoji,
        pics,
        world: w,
        names: conversation_names(st.selected.as_ref()),
        want_names: &mut st.wanted_names,
        wanted: &mut st.wanted_pics,
        own_name,
        plain_history: false,
        compact_automated: st.compact_automated,
        compact_notices: object_row::compact_notices(st.compact_automated, st.compact_im_notices, st.selected.is_none()),
        usernames: !st.hide_usernames,
        menu: Some(menu),
        plain,
        bubbles: match rows {
            Rows::Classic(style) => style,
            Rows::Thread(_) => None,
        },
        previews: Some(&mut st.previews),
        moderators: st.selected.and_then(|id| w.groups.sessions.get(&id)).map(|s| &s.moderators),
    };
    let wash = find::wash(p);
    let current = search.find.as_ref().and_then(|f| f.current_line(view));
    // the folded run of blocked lines whose Show was clicked, by its first line
    let mut opened_fold = None;
    // the lines' id, once they are drawn (`keep_lines_focus`)
    let mut lines_id = None;
    let area = super::widgets::scroll_offset::show(ui, crate::ui::scroll_area::ScrollArea::vertical(), ("conv", st.selected));
    // our own live line brings the end back; others stay put (#5590)
    let mut follow_own = false;
    let out = area
        .stick_to_bottom(!paused)
        // the view moves the offset before this frame's wheel (`View::show`)
        .animated(false)
        .auto_shrink([false, false])
        .max_height(height)
        .min_scrolled_height(height)
        .show_viewport(ui, |ui, viewport| {
            let Some(lines) = lines else {
                return;
            };
            follow_own = view.note_own_send(lines, clock, !ui.is_sizing_pass());
            let width = (ui.available_width() * 2.0).round() / 2.0;
            let clearing_filter = view.is_filtered() && filter.is_empty();
            view.set_group_emotes(st.group_emotes);
            let changed = view.sync(
                &view::Source {
                    lines,
                    clock,
                    filter: &filter,
                    find: &needle,
                    layout,
                    first_unread,
                    // (only the nearby chat has a blocked resident's lines)
                    blocked: match st.selected {
                        None => view::Blocked {
                            mode: w.blocked_chat,
                            opened: &st.blocked_opened,
                        },
                        Some(_) => view::Blocked::default(),
                    },
                },
                width,
            );
            if changed && let Some(f) = search.find.as_mut() {
                f.hits_changed(view);
            }
            // (not in the window's sizing pass, whose scroll area is another)
            if st.demo_scroll.is_some() && st.demo_scroll == st.selected && view.row(0).is_some() && !ui.is_sizing_pass() {
                if view.below() > 0.0 {
                    (st.demo_scroll, st.demo_scrolled) = (None, true);
                } else {
                    view.scroll_to(0);
                }
            }
            let mark = (!needle.is_empty()).then_some(Mark { needle: &needle, wash });
            let selection = &mut st.selection.1;
            if clearing_filter
                && !selection.is_empty()
                && let Some(head) = selection.head
            {
                let selected_row = view.lines().position(|index| clock.first + index as u64 == head.seq);
                if let Some(row) = selected_row {
                    view.scroll_to(row);
                }
            }
            let (content, correction) = view.show(ui, viewport, clock.first, &mut |ui, row, painted| {
                let Some(line) = lines.get(row.line) else {
                    return;
                };
                if row.folded > 0 {
                    if blocked::fold_row(ui, p, row.look, row.folded) {
                        opened_fold = Some(clock.first + row.line as u64);
                    }
                    return;
                }
                let mark = mark.filter(|_| row.hit);
                find::forget_message(ui.ctx());
                // a line from beyond the say range is drawn whole at the
                // factor of Preferences › Chat (LLViewerChat::getChatColor's
                // alpha, FSChatHistory::appendMessage), in every style
                let dim = super::colors::beyond_range_alpha(line);
                let mut draw = |ui: &mut egui::Ui| {
                    let opacity = ui.opacity();
                    ui.multiply_opacity(dim);
                    match &mut rows {
                        Rows::Classic(_) => draw_line(ui, &mut env, line, row.look, mark),
                        Rows::Thread(th) => thread::draw(ui, &mut env, th, line, row.look, mark, painted),
                    }
                    ui.set_opacity(opacity);
                };
                // a blocked resident's line, kept in the history: greyed
                let opacity = ui.opacity();
                ui.multiply_opacity(blocked::alpha(line));
                if line.kind.is_card() {
                    // a card: its own labels and buttons
                    draw(ui);
                } else {
                    let seq = clock.first + row.line as u64;
                    line_menu::highlight(ui, menu, seq, line, p, |ui| {
                        select::row_with_head(ui, seq, selection.of_row(seq), selection.covers_head(seq), painted, draw);
                    });
                }
                ui.set_opacity(opacity);
                if painted && current == Some(row.line) {
                    find::current_marker(ui, p);
                }
            });
            let drawn = select::take_drawn();
            let copied = Copied {
                view,
                lines,
                first: clock.first,
                world: w,
                names: conversation_names(st.selected.as_ref()),
                own_name,
            };
            if let Some(mode) = st.demo_select.take_if(|_| !drawn.is_empty()) {
                demo_selection(selection, &mode, &drawn, copied.ends());
            }
            lines_id = Some(content.id);
            let drafting = st.drafts.get(&st.selected).is_some_and(|draft| !draft.is_empty());
            // before `select_lines`: what it holds back is not typed yet
            navigate_transcript(ui, &content, st.selected, drafting, viewport.translate(egui::vec2(0.0, correction)));
            to_field = select_lines(ui, &content, &drawn, selection, &copied);
            if matches!(rows, Rows::Thread(_)) {
                line_menu::demo_mark(ui, &drawn);
                let first = clock.first;
                line_menu::message(
                    &content,
                    menu,
                    &drawn,
                    |seq| seq.checked_sub(first).and_then(|i| lines.get(i as usize)),
                    |seq| selection.of_row(seq).map(|_| copied.text(selection)),
                );
            }
        });
    if let Some(seq) = opened_fold {
        st.blocked_opened.insert(seq);
    }
    if let Some(id) = lines_id {
        // the scroll bar is beside the lines, never over them (theme)
        let bar = ui.spacing().scroll.allocated_width();
        keep_lines_focus(ui, out.inner_rect.with_max_x(out.inner_rect.max.x + bar), id);
    }
    let mut offset = out.state.unclamped_offset();
    let mut store = false;
    // what came in since the reader left the end: others' messages, not
    // ours nor the notices
    let arrived = lines.map_or(0, |lines| {
        view.arrived(clock.first, |i| {
            lines.get(i).is_some_and(|l| !l.kind.is_own() && !l.kind.is_notice() && !l.blocked)
        })
    });
    let latest_id = ui.scope_id().with(("latest", st.selected));
    if resume || follow_own || (!st.hide_latest && !ui.is_sizing_pass() && latest::show(ui, p, latest_id, out.inner_rect, arrived)) {
        // past the end: the scroll area stops there and sticks to it again
        offset.y = out.content_size.y;
        store = true;
    }
    if store {
        super::widgets::scroll_offset::set(ui.ctx(), out.id, offset);
    }
    line_menu::show(ui, menu, p, |ui, target| {
        if let Some(sender) = target.sender {
            sender_menu(ui, p, w, sender, env.names, &target.line);
        } else if let Rows::Thread(th) = &mut rows {
            thread::message_menu(ui, &env, th, target);
        }
    });
    to_field
}

/// Keyboard input `navigate_transcript` can hand to the message field in the
/// next pass. Not Escape and Tab: egui moves the focus for them as the pass
/// begins.
fn can_wait(event: &egui::Event) -> bool {
    use egui::{Event, Key};
    match event {
        Event::Key { key, .. } => !matches!(key, Key::Escape | Key::Tab),
        Event::Text(_) | Event::Paste(_) | Event::Copy | Event::Cut | Event::Ime(_) => true,
        _ => false,
    }
}

/// Puts what `navigate_transcript` held back ahead of this pass's events, if
/// it is from this frame's discarded pass and the field has the keyboard.
/// That pass gets no new input, so nothing can take the focus in between.
fn replay_held_keys(ui: &egui::Ui, composer: egui::Id, held_id: egui::Id) {
    let ctx = ui.ctx();
    let Some((at, held)) = ctx.data_mut(|d| d.remove_temp::<(u64, Vec<egui::Event>)>(held_id)) else {
        return;
    };
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    if frame == at && ui.memory(|m| m.has_focus(composer)) {
        ui.input_mut(|i| {
            i.events.splice(0..0, held);
        });
    }
}

/// Page Up / Down and Home / End from the lines or the message field. Home
/// and End go to the ends like LLScrollbar::handleKeyHere, reached from a
/// read-only LLTextEditor through LLScrollContainer (Firestorm,
/// indra/llui/llscrollbar.cpp); a page keeps the overlap of
/// LLTextBase::changePage (indra/llui/lltextbase.cpp). The
/// field keeps a key bound to one of its chat shortcuts, and Home and End
/// while it holds a draft (`drafting`), for its caret. A Home or End after
/// something the field has yet to do in this pass (an edit, or taking the
/// keyboard from the lines) waits for a second pass of this frame with the
/// keys behind it: only then is the draft known. Where egui gives no second
/// pass (a window outside), nothing waits, so that no input can be lost.
fn navigate_transcript(ui: &egui::Ui, transcript: &egui::Response, conversation: Option<uuid::Uuid>, drafting: bool, viewport: egui::Rect) {
    use crate::keybinds::Action;
    use egui::{Event, Key, Modifiers, PointerButton};

    let composer = egui::Id::unique(("conv_input", conversation));
    let ctx = ui.ctx();
    let held_id = composer.with("held_keys");
    if !ui.is_sizing_pass() {
        // before the test below, which looks for these keys
        replay_held_keys(ui, composer, held_id);
    }
    if !ui.is_enabled()
        || ui.is_sizing_pass()
        || !ui.input(|i| {
            i.focused
                && [Key::PageUp, Key::PageDown, Key::Home, Key::End]
                    .into_iter()
                    .any(|key| i.key_pressed(key))
        })
        || egui::Popup::is_any_open(ctx)
        || !ui.memory(|m| m.allows_interaction(ui.layer_id()))
    {
        return;
    }

    // A later widget can take focus after we draw the transcript. Route each
    // key relative to the presses that preceded it, including within one pass.
    let presses: Vec<_> = ui.input(|i| {
        i.events
            .iter()
            .filter_map(|event| match event {
                Event::PointerButton {
                    pos,
                    button,
                    pressed: true,
                    ..
                } => Some((*pos, *button)),
                _ => None,
            })
            .collect()
    });
    // `Some(true)`: the message field has the keyboard; `Some(false)`: the lines
    let mut focused = ui.memory(|m| {
        let has = |id| {
            if presses.is_empty() {
                m.has_focus(id)
            } else {
                m.had_focus_last_frame(id)
            }
        };
        if has(composer) {
            Some(true)
        } else {
            has(transcript.id).then_some(false)
        }
    });
    let composer_rect = ctx
        .read_response(composer)
        .map_or(egui::Rect::NOTHING, |response| response.interact_rect);
    let mut presses = presses
        .into_iter()
        .map(|(pos, button)| {
            if button != PointerButton::Primary || ctx.layer_id_at(pos).unwrap_or(egui::LayerId::background()) != ui.layer_id() {
                None
            } else if composer_rect.contains(pos) {
                Some(true)
            } else {
                transcript.interact_rect.contains(pos).then_some(false)
            }
        })
        .collect::<Vec<_>>()
        .into_iter();
    let keys = shortcuts::get(ctx);
    let height = viewport.height();
    // Keep a little context between pages, even when the pane is very short.
    let page = height - 10.0_f32.min(height * 0.5);
    let end = (transcript.rect.height() - height).max(0.0);
    let start = viewport.min.y.clamp(0.0, end);
    let mut offset = start;
    // the field has an earlier event of this pass still to process
    let mut pending = false;
    // that event may send and hand the keyboard back: nothing waits then,
    // or the input would be dropped with the focus
    let mut leaving = false;
    let second_pass = ctx.current_pass_index() + 1 < ctx.options(|o| o.max_passes.get());
    let mut held = Vec::new();
    ui.input_mut(|i| {
        i.events.retain(|event| {
            if !held.is_empty() {
                if !can_wait(event) {
                    return true;
                }
                held.push(event.clone());
                return false;
            }
            match event {
                Event::PointerButton { pressed: true, .. } => {
                    focused = presses.next().flatten();
                    return true;
                }
                // typed on the lines, it goes to the field (`select_lines`),
                // and the keys after it are the field's
                Event::Text(t) if focused == Some(false) && !t.chars().any(char::is_control) => {
                    focused = Some(true);
                    pending = true;
                    return true;
                }
                Event::Key {
                    key: Key::Enter,
                    pressed: true,
                    ..
                } if focused == Some(false) => {
                    focused = Some(true);
                    pending = true;
                    return true;
                }
                Event::Key {
                    key: Key::Home | Key::End,
                    pressed,
                    ..
                } if focused == Some(true) && (pending || drafting) => {
                    // a click still to come may take the keyboard away: the
                    // key stays the field's then, without waiting
                    if !(second_pass && pending && !leaving && *pressed && presses.len() == 0) {
                        return true;
                    }
                    held.push(event.clone());
                }
                // a send or a conversation change may take the field away; a line
                // break and history recall keep it
                _ if focused == Some(true)
                    && (keys.any_pressed(event)
                        || matches!(
                            event,
                            Event::Key {
                                key: Key::Enter,
                                pressed: true,
                                ..
                            }
                        )) =>
                {
                    leaving |= !keys.pressed(Action::ChatNewLine, event)
                        && (classify_send(event, &keys).is_some()
                            || keys.pressed(Action::ChatNextConversation, event)
                            || keys.pressed(Action::ChatPreviousConversation, event));
                    pending = true;
                    return true;
                }
                Event::Key {
                    key: key @ (Key::PageUp | Key::PageDown | Key::Home | Key::End),
                    pressed: true,
                    modifiers: Modifiers::NONE,
                    ..
                } if focused.is_some() => {
                    offset = match key {
                        Key::PageUp => (offset - page).max(0.0),
                        Key::PageDown => (offset + page).min(end),
                        Key::Home => 0.0,
                        _ => end,
                    };
                }
                // may change the draft
                Event::Text(_) | Event::Paste(_) | Event::Cut | Event::Ime(_) | Event::Key { pressed: true, .. }
                    if focused == Some(true) =>
                {
                    pending = true;
                    return true;
                }
                _ => return true,
            }
            false
        });
    });
    if !held.is_empty() {
        let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
        ctx.data_mut(|d| d.insert_temp(held_id, (frame, held)));
        ctx.request_discard("keys wait for the message field's draft");
    }
    if offset != start {
        ui.scroll_with_delta_animation(egui::vec2(0.0, viewport.min.y - offset), egui::style::ScrollAnimation::none());
        ctx.request_repaint();
    }
}

/// What drawing a line of a conversation needs.
pub(crate) struct LineEnv<'a> {
    pub p: &'a Palette,
    pub icons: &'a super::icons::Icons,
    pub emoji: &'a mut super::emoji::Emoji,
    pub pics: &'a HashMap<uuid::Uuid, egui::TextureHandle>,
    pub world: &'a World,
    /// The names the conversation shows under `@shownames`
    /// (`conversation_names`).
    pub names: NameScope,
    /// Names to resolve (mentions, agent links).
    pub want_names: &'a mut HashSet<uuid::Uuid>,
    /// Profile pictures to load.
    pub wanted: &'a mut HashSet<uuid::Uuid>,
    pub own_name: &'a str,
    /// History lines in the colors of new ones (the History window, where
    /// every line is history; Firestorm's is_conversation_log).
    pub plain_history: bool,
    /// Objects' lines on one small row like the notices (`compact_object`).
    pub compact_automated: bool,
    /// The viewer's notices on that row too, with their topic's icon
    /// (`object_row::compact_notices`).
    pub compact_notices: bool,
    /// The username beside the display name in the message headers
    /// (`chat_header_name`, Preferences › Chat).
    pub usernames: bool,
    /// A transcript-owned popup; None for nearby-chat toasts and fixtures.
    pub menu: Option<egui::Id>,
    /// The classic lines as plain text (`plain.rs`), each message one line
    /// "[12:34] Name: text", in place of the header strips; None elsewhere.
    pub plain: Option<plain::Plain>,
    /// The lines as bubbles (`bubbles.rs`), with the sender's name opening
    /// each group when `Some(true)` (several people write); `None`: the
    /// classic lines with their header strips.
    pub bubbles: Option<bool>,
    /// The cards under live links in all conversation styles; None in the
    /// History window and the on-screen chat.
    pub previews: Option<&'a mut previews::Previews>,
    /// The moderators of the conversation drawn (a group's, a
    /// conference's), whose lines take their style
    /// (`conversation_options::moderator`); None elsewhere.
    pub moderators: Option<&'a HashSet<uuid::Uuid>>,
}

/// One line of a conversation: the day when it changes, the sender's header
/// strip (picture, name, time) when `look` asks for it, then the text.
pub(crate) fn draw_line(ui: &mut egui::Ui, env: &mut LineEnv, line: &crate::world::ChatLine, look: view::Look, mark: Option<Mark>) {
    if let Some(names) = env.bubbles {
        bubbles::draw(ui, env, line, look, mark, names);
        return;
    }
    let (p, world) = (env.p, env.world);
    ui.spacing_mut().item_spacing.y = 2.0;
    let w = ui.available_width();
    // history lines: greyed, their name as written (message_from_log) but
    // in a private conversation, where it is the resident's
    // (`cached_line_sender`); their sender, when its name was cached or as
    // that conversation's other resident, gives the picture and the profile
    let logged = line.origin != Origin::Live;
    let tone = if env.plain_history { None } else { history_tone(p, line.origin) };
    if let Some((year, month, day)) = look.marker {
        date_marker(ui, p, year, month, day);
    }
    // (the current match's marker starts under the date)
    find::note_message(ui, ui.cursor().top(), None);
    if let ChatKind::Invite(invite) = line.kind {
        invite_card::draw_line(ui, env, line, invite);
        return;
    }
    if let ChatKind::InventoryOffer(offer) = line.kind {
        offer_card::draw_line(ui, env, line, offer);
        return;
    }
    if let ChatKind::Payment(payment) = line.kind {
        payment_card::draw_line(ui, env, line, payment);
        return;
    }
    if object_row::compact_in(line, env) {
        // the icon where the header strips have the picture, the text at
        // the lines' text
        let place = object_row::Place {
            icon_center: 14.0,
            text_left: 26.0,
            time_column: None,
        };
        // the header strips always show the time; the plain text lines
        // show it as the conversation's "Show time" says, theirs included
        let times = env.plain.is_none_or(|look| look.times);
        object_row::draw(ui, env, line, mark, place, times);
        return;
    }
    if let Some(look) = env.plain {
        // PlainTextChatHistory: "[12:34] Name: text" on one line
        plain::draw(ui, env, line, look, tone, mark);
        return;
    }
    if line.kind == ChatKind::System {
        // its time first, as the header strips show theirs
        // (FSChatHistory::appendMessage stamps the system's lines too, #1999)
        ui.horizontal_top(|ui| {
            let time = hhmm(line.time);
            if !time.is_empty() {
                let behind = select::head_begin(ui);
                let r = ui.label(header_time(ui, p, time));
                select::head_end(ui, behind, r.rect);
            }
            ui.vertical(|ui| {
                chat_text_bracketed(
                    ui,
                    p,
                    env.emoji,
                    world,
                    line.wording(env.names),
                    env.want_names,
                    &line.text,
                    super::fonts::chat_size(ui.ctx(), 12.5),
                    tone.unwrap_or_else(|| super::colors::chat_color(line, world)),
                    true,
                    mark,
                    system_brackets(world, line),
                );
            });
        });
        return;
    }
    let own = line.kind.is_own();
    let object = matches!(line.kind, ChatKind::Object(_) | ChatKind::ObjectIm);
    // FSChatHistoryHeader: the display name, then " - username" in small
    let names = &world.social.avatar_names;
    let cached = cached_line_sender(world, line);
    let name = match cached {
        Some(n) => n.display(&names.options),
        None if own && !logged => env.own_name.to_owned(),
        None => line.from.clone(),
    };
    if look.header {
        ui.add_space(6.0);
        // A history line's header names its sender without the " - username"
        // a live header adds, a private conversation's resolved name too:
        // history is a record, and the short form keeps it readable. The
        // Legacy Viewer's history header shows no user name either
        // (FSChatHistoryHeader::setup cuts " (username)" from a
        // CHAT_STYLE_HISTORY line's name, fschathistory.cpp).
        // Preferences › Chat can leave the username out of live headers too.
        let username = cached
            .filter(|_| !logged && env.usernames)
            .and_then(|n| n.chat_username(&names.options));
        egui::Frame::new()
            .fill(p.raised.gamma_multiply(0.55))
            .corner_radius(ui.visuals().window_corner_radius)
            .inner_margin(egui::Margin::symmetric(4, 3))
            .show(ui, |ui| {
                ui.set_width(w - 8.0);
                ui.horizontal(|ui| {
                    if object {
                        let (rect, cube) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::click());
                        line_object_sender(cube, p, world, line, env.menu);
                        let (glyph, tint) = object_row::object_glyph(line, p, super::colors::sender_color(line));
                        if let Some(t) = env.icons.get(glyph) {
                            ui.painter().image(
                                t.id(),
                                rect.shrink(2.0),
                                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                tint,
                            );
                        }
                    } else {
                        // (none for a speaker `@shownames` hid:
                        // FSChatHistoryHeader shows Unknown_Icon)
                        let pictured = if line.anonymous() { uuid::Uuid::nil() } else { line.source };
                        // (asked for once in sight: the view also lays out
                        // the rows out of sight, to learn their heights,
                        // and each resident asked for is a request)
                        if !pictured.is_nil() && ui.is_visible() {
                            env.wanted.insert(pictured);
                        }
                        avatar_pic(ui, p, env.pics.get(&pictured), &name, 20.0);
                    }
                    let col = super::colors::contact_sender_color(line, world)
                        .or(tone)
                        .unwrap_or_else(|| super::colors::sender_color(line));
                    let time = header_time(ui, p, hhmm(line.time));
                    let reserve = time.size().x + ui.spacing().item_spacing.x;
                    let emphasis = moderator_look(env, line).map(|(n, _)| n).unwrap_or_default();
                    let behind = select::head_begin(ui);
                    let r = header_names(ui, p, shown_name(line, &name), username.as_deref(), col, reserve, emphasis);
                    select::head_end(ui, behind, r.rect);
                    // the inspector in the Legacy Viewer; Aurora opens the
                    // profile (a history line's when its sender is known)
                    let avatar = match (logged, own) {
                        _ if line.anonymous() => uuid::Uuid::nil(),
                        (false, true) => world.agent_id,
                        _ => line.source,
                    };
                    if object {
                        line_object_sender(r.clone(), p, world, line, env.menu);
                    } else if !avatar.is_nil() {
                        line_name_menu(&r, p, world, avatar, env.names, line, env.menu);
                    }
                    if !object
                        && !avatar.is_nil()
                        && r.on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(aurora_i18n::tr!("common-view-profile"))
                            .clicked()
                    {
                        super::profile::request_open_in(ui.ctx(), env.names, avatar);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let behind = select::head_begin(ui);
                        let r = ui.label(time);
                        select::head_end(ui, behind, r.rect);
                    });
                });
            });
        ui.add_space(2.0);
    }
    // an emote of ours starts with "(You)" too, as the Legacy Viewer's plain
    // text history writes it (FSChatHistory::appendMessage)
    let (text, italics) = line_body(line, shown_name(line, &name));
    let visible = previews::text(env.previews.as_deref(), line, &text, ui.available_width() - 8.0);
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 6,
            right: 2,
            top: 0,
            bottom: 0,
        })
        .show(ui, |ui| {
            if !visible.is_empty() {
                let size = super::fonts::chat_size(ui.ctx(), 13.5);
                let color = tone.unwrap_or_else(|| super::colors::chat_color(line, world));
                let emphasis = line_emphasis(env, line, italics);
                if let Some(action) = emote_action(line) {
                    let action = previews::text(env.previews.as_deref(), line, action, ui.available_width() - 8.0);
                    emote_text_marked(
                        ui,
                        p,
                        env.emoji,
                        world,
                        line.wording(env.names),
                        env.want_names,
                        EmoteName {
                            name: shown_name(line, &name),
                            line,
                            names: env.names,
                            menu: env.menu,
                            color: None,
                            emphasis: None,
                            underline: false,
                        },
                        &action,
                        size,
                        color,
                        emphasis,
                        mark,
                    );
                } else {
                    chat_text_marked(
                        ui,
                        p,
                        env.emoji,
                        world,
                        line.wording(env.names),
                        env.want_names,
                        &visible,
                        size,
                        color,
                        emphasis,
                        mark,
                    );
                }
            }
            // Aurora also offers its previews in Lines (#976), extending
            // LLChatHistory::appendMessage (indra/newview/llchathistory.cpp).
            previews::cards(ui, env, line, &text);
        });
}

/// Width of the conversation list and of its entries (the vertical tabs of
/// FSFloaterIMContainer have a fixed width too: tab_width="115").
const LIST_W: f32 = 170.0;
const ENTRY_W: f32 = 166.0;
const LIST_ENTRY_H: f32 = 34.0;
/// Side of the picture of a list entry.
const LIST_PIC: f32 = 22.0;
/// Side of the slot every list entry has at its right edge, for its unread
/// dot or its close button: both are centered in it, on one vertical line
/// down the list.
const SLOT_SIDE: f32 = 18.0;

/// What the user did with an entry of the conversation list.
struct ListEntry {
    resp: egui::Response,
    /// Its close button was clicked.
    close: bool,
}

/// The slot at the right of an entry: its unread dot, replaced on an entry
/// that can be closed by the close button when it is selected or under the
/// pointer (a selected conversation is read: it has no dot to show).
fn trailing_slot(entry: egui::Rect) -> egui::Rect {
    let center = egui::pos2(entry.right() - 6.0 - SLOT_SIDE * 0.5, entry.center().y);
    egui::Rect::from_center_size(center, egui::Vec2::splat(SLOT_SIDE))
}

/// Tooltip of the close buttons of a conversation: closing a group or
/// conference session leaves it (LLIMMgr::leaveSession), which is worth
/// saying before the click.
fn close_tip(world: &World, session: &uuid::Uuid) -> &'static str {
    if world.is_group_session(session) {
        aurora_i18n::tr!("ui-chat-close-conversation-leave")
    } else {
        aurora_i18n::tr!("ui-chat-close-conversation")
    }
}

/// The snooze of a group chat, wherever it is offered.
const SNOOZE_ICON: &str = "alarm-snooze-filled";

/// A group chat, which can be snoozed (FSFloaterIM: setCanSnooze for
/// IM_SESSION_GROUP_START and the invitations of our groups).
fn can_snooze(world: &World, session: &uuid::Uuid) -> bool {
    world.groups.sessions.get(session).is_some_and(|s| s.group)
}

/// One entry of the conversation list: picture (or initials), name, unread
/// dot. The name is cut with an ellipsis before the dot and the edge of the
/// entry, as the tab labels of Firestorm's conversations window are
/// (use_ellipses="true" in floater_fs_im_container.xml), and the whole name
/// shows on hover when it was cut (LLTabContainer::addLabelToolTip).
///
/// `close` is the tooltip of the close button of an entry that can be closed
/// (the X of a tab of FSFloaterIMContainer; the nearby chat has none): the
/// button shows on the selected entry and under the pointer, in a slot the
/// name never enters, so nothing moves when it appears.
fn list_entry(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    pic: Option<(Option<&egui::TextureHandle>, &str)>,
    status: Option<presence::Status>,
    sel: bool,
    unread: usize,
    close: Option<&str>,
    // the violet wash of a conversation with news (`flash.rs`), 0 for none
    flash: f32,
    // it drags out of the window (the nearby chat's, #910); a closable
    // entry drags anyway, to its place too
    drags: bool,
    // drawn this far from its place, which keeps the pointer: it slides
    // while another is dragged and glides in once dropped (`reorder.rs`)
    offset: egui::Vec2,
) -> ListEntry {
    // narrower beside the list's scroll bar, when it shows
    let width = ENTRY_W.min(ui.available_width());
    let sense = if close.is_some() || drags {
        egui::Sense::click_and_drag()
    } else {
        egui::Sense::click()
    };
    let (place, resp) = ui.allocate_exact_size(egui::vec2(width, LIST_ENTRY_H), sense);
    // the close button stands over the entry and takes its hover: the entry
    // keeps its hovered face while the pointer is on the button
    let over = resp.hovered() || (close.is_some() && ui.rect_contains_pointer(place));
    let rect = place.translate(offset);
    let fill = if sel {
        p.violet.gamma_multiply(0.22)
    } else if over {
        p.field.gamma_multiply(1.4)
    } else {
        p.field
    };
    // square, like the rows of the Contacts tab next to it: the bar of the
    // selected entry runs flush along its left edge
    ui.painter().rect_filled(rect, 0.0, fill);
    if flash > 0.0 && !sel {
        ui.painter().rect_filled(rect, 0.0, p.violet.gamma_multiply(flash));
    }
    if sel {
        ui.painter()
            .rect_filled(egui::Rect::from_min_size(rect.min, egui::vec2(2.0, rect.height())), 0.0, p.violet);
    }
    let mut x = rect.left() + 8.0;
    if let Some((tex, name)) = pic {
        let r = egui::Rect::from_min_size(egui::pos2(x, rect.center().y - LIST_PIC * 0.5), egui::Vec2::splat(LIST_PIC));
        // a resident's picture is round (it has a status), a group's square
        if status.is_some() {
            super::widgets::avatar_disc(ui, p, r, tex, name, false);
        } else {
            super::widgets::avatar_picture(ui, p, r, tex, name, false);
        }
        if let Some(s) = status {
            // cut in the entry's face as it shows over the window (#744)
            presence::paint_dot(ui.painter(), p, r, s, p.panel.blend(fill));
        }
        x += LIST_PIC + 6.0;
    }
    let slot = trailing_slot(rect);
    let dot = slot.center();
    // the unread count, the interface's one counter ending on the slot's
    // right edge
    let count = (unread > 0).then(|| {
        super::widgets::UnreadCount::new(unread, super::widgets::CountSize::List).place(
            ui.ctx(),
            p,
            egui::pos2(slot.right() - 1.0, dot.y),
            egui::Align2::RIGHT_CENTER,
        )
    });
    // the name stops before the slot of an entry that can be closed (its
    // button comes and goes with the pointer), before the unread count of
    // another, else before the entry's edge
    let text_right = match (&count, close.is_some()) {
        (_, true) => slot.left() - 4.0,
        (Some(count), false) => count.rect.left() - 4.0,
        (None, false) => rect.right() - 6.0,
    };
    let cut = super::widgets::paint_elided(
        ui,
        label,
        egui::pos2(x, rect.center().y),
        text_right - x,
        egui::FontId::proportional(12.0),
        if sel { p.ink } else { p.muted },
    );
    let mut closed = false;
    match close {
        Some(tip) if sel || over => {
            let button = ui.interact(slot, resp.id.with("close"), egui::Sense::click());
            button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
            if button.hovered() {
                ui.painter()
                    .rect_filled(slot, ui.visuals().widgets.inactive.corner_radius, p.raised);
            }
            if let Some(t) = super::icons::global("x") {
                ui.painter().image(
                    t.id(),
                    egui::Rect::from_center_size(slot.center(), egui::Vec2::splat(12.0)),
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    // the color of the entry's name, lit under the pointer
                    if sel || button.hovered() { p.ink } else { p.muted },
                );
            }
            closed = button.on_hover_text(tip).clicked();
        }
        _ => {
            if let Some(count) = count {
                count.paint(ui.painter());
            }
        }
    }
    ListEntry {
        resp: if cut { resp.on_hover_text(label) } else { resp },
        close: closed,
    }
}

/// The part of the conversation list that scrolls, in the `height` left of
/// its column: with more conversations than fit, the wheel or the bar that
/// shows at its right edge reaches the others. An entry asked into view
/// (`scroll_to_me`) is there at once, the window may just have opened.
fn scrolling_list<R>(ui: &mut egui::Ui, height: f32, entries: impl FnOnce(&mut egui::Ui) -> R) -> R {
    crate::ui::scroll_area::ScrollArea::vertical()
        .id_salt("conversation_list")
        .max_height(height.max(LIST_ENTRY_H))
        .animated(false)
        .show(ui, entries)
        .inner
}

/// The entry of the tabs' list being dragged, under the pointer, as the
/// tab shown, with the mark of a window of its own while a drop pops it
/// out there (#910).
fn list_ghost(
    ctx: &egui::Context,
    p: &Palette,
    g: reorder::Ghost,
    label: &str,
    pic: Option<Option<&egui::TextureHandle>>,
    status: Option<presence::Status>,
) {
    super::widgets::drag_ghost(ctx, p, "conversation_drag_ghost", g.pos, |ui| {
        ui.set_width(g.size.x);
        // the list's colour under it, which the entry's own face washes
        let face = egui::Rect::from_min_size(ui.cursor().min, g.size);
        ui.painter().rect_filled(face, 0.0, p.bar);
        let entry = list_entry(
            ui,
            p,
            label,
            pic.map(|t| (t, label)),
            status,
            true,
            0,
            None,
            0.0,
            false,
            egui::Vec2::ZERO,
        );
        if g.out {
            popout::paint_mark(ui, p, trailing_slot(entry.resp.rect));
        }
    });
}

/// Size of the window before the user resizes it, where there is room.
const DEFAULT_SIZE: egui::Vec2 = egui::vec2(700.0, 440.0);
/// The least height it opens with, in a small viewer window.
const DEFAULT_MIN_H: f32 = 240.0;

/// The window before the user moves or resizes it: the bottom right corner
/// of the work area (`layout::work_area`), above the bottom bar and on the
/// right edge of the mini-map and Performance windows of a first launch. In
/// a viewer window too low for its whole height under Performance
/// (`perf::default_pos`), it opens lower rather than over it (284 px in a
/// 1280 x 720 window; FSFloaterIMContainer opens at 396 x 390).
pub(crate) fn default_rect(work: egui::Rect) -> egui::Rect {
    let gap = super::layout::GAP;
    let performance_bottom = super::perf::default_pos(work, super::perf::COMPACT_W).y + super::perf::COMPACT_H;
    let room = work.bottom() - gap - (performance_bottom + gap);
    let size = egui::vec2(DEFAULT_SIZE.x, room.clamp(DEFAULT_MIN_H, DEFAULT_SIZE.y));
    egui::Rect::from_min_size(work.right_bottom() - egui::Vec2::splat(gap) - size, size)
}

/// Conversations floater (FSFloaterIMContainer): the tabs on the left
/// (Contacts, nearby chat, sessions); on the right the contacts, or the
/// toolbar, grouped messages and input (with emoji picker).
#[allow(clippy::too_many_arguments)]
pub fn show(
    ctx: &egui::Context,
    p: &Palette,
    icons: &super::icons::Icons,
    emoji: &mut super::emoji::Emoji,
    pics: &HashMap<uuid::Uuid, egui::TextureHandle>,
    images: &HashMap<uuid::Uuid, egui::TextureHandle>,
    world: &mut World,
    gestures: &crate::gestures::Manager,
    st: &mut ChatUi,
    contacts: &mut super::contacts::ContactsUi,
    contacts_settings: &mut super::contacts::ContactsSettings,
    show_contacts_tab: bool,
    // People's friends tab, the workspace's Contacts tab in Aurora's look of
    // People (None: the contact list as it is)
    friends: Option<super::people::FriendsPane<'_, '_>>,
    open: &mut bool,
) -> Vec<ConvAction> {
    let enlarged = st.previews.enlarged();
    // outside, the window's own keys close the picture (in its body, below);
    // its Ctrl+W comes back here as the window's close key, for the picture
    // before the window
    if super::widgets::floater_outside(ctx, egui::Id::unique("conversations")) {
        st.previews.lightbox_close_key_outside(ctx);
    } else {
        st.previews.lightbox_keys(ctx);
    }
    // opened by the user as well: theirs wins, whatever the order
    let nearby_wanted = super::widgets::open_is_asked(ctx, "conversations");
    let asked = super::widgets::take_asked_open(ctx, "conversations");
    // (the nearby chat's own window put away since: `nearby_put_away`)
    let put_away = asked && !nearby_wanted;
    st.opened_unasked &= !asked;
    st.reorder.begin(ctx, world);
    // what the thumbnails' menus asked, drawn with the bars before
    let mut actions = std::mem::take(&mut st.thumbnails.actions);
    let mut friends = friends;
    let default = default_rect(super::layout::work_area(ctx));
    for (from, to) in world.social.conference_rekeys.drain(..) {
        st.rekey_conference(ctx, from, to);
    }
    let opening_conversation = world.social.focus_im.is_some();
    if let Some(f) = world.social.focus_im {
        let conversation = (!f.is_nil()).then_some(f);
        let own_window = popout::opens_in_own_window(&st.popped, conversation, st.own_windows);
        // a request for the Conversations window waits while it is closed:
        // the app may open it next (a new call opens it), and consuming the
        // request now would let the "window opened" rule below take the
        // keyboard for a conversation a call only asked to show
        if own_window || *open {
            // a conversation the user opened asks for the keyboard too
            // (World::focus_conversation; FSFloaterIM::show → setFocus(true)
            // → focusFirstItem); a call shows it alone
            let take_keyboard = std::mem::take(&mut world.social.focus_im_to_type);
            world.social.focus_im = None;
            if own_window {
                // the keyboard asked of the Conversations window goes to its own
                let focus = std::mem::take(&mut st.conv_focus_request) || take_keyboard;
                if take_keyboard {
                    // opened by the user, not by a call (`focus` may be
                    // another request's)
                    st.drop_waiting_close(ctx, conversation);
                }
                st.popped.pop_out(conversation, st.members_open, st.stage_mini, focus);
                // and the Conversations window, opened for it, stays closed
                // (unless the user opened it too: `select_main` answers)
                if !st.main_open && !asked {
                    *open = false;
                }
            } else {
                st.open(f);
                st.conv_focus_request |= take_keyboard;
            }
        }
    }
    let docked = !contacts_settings.torn_off;
    if !show_contacts_tab && st.contacts {
        st.selected = None;
    }
    if !docked || !show_contacts_tab {
        st.contacts = false;
    }
    let style = st.demo_style.unwrap_or(st.style);
    popout::pickers_follow_view(st);
    popout::one_picker(st);
    st.gifs.close_if_hidden(ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT));
    // every entry of the window, whatever the column's search: it never
    // shows a conversation that is in its own window (`popout.rs`)
    let entries: Vec<Option<uuid::Uuid>> = std::iter::once(None)
        .chain(st.reorder.sessions(world).into_iter().map(|(id, _)| Some(id)))
        .collect();
    let select_main = |st: &mut ChatUi, open: &mut bool| {
        if st.contacts {
            return;
        }
        match popout::main_selection(&st.popped, st.selected, &entries) {
            Some(conversation) => st.selected = conversation,
            None if show_contacts_tab && docked => st.contacts = true,
            None => {
                // Just opened (its button, its shortcut, its menu entry)
                // with every conversation detached, the nearby chat
                // included: that window comes instead, put away or not, so
                // that the button always answers (#6938). Not at the start
                // of a session (unless the user was as quick), nor when its
                // last conversation closes, nor when the viewer opened it
                // (`open_unasked`), nor when the user put the nearby chat
                // away since.
                if *open && !st.main_open && (st.drawn_once || asked) && !st.opened_unasked && !put_away {
                    st.raise_nearby(ctx);
                }
                // LLMultiFloater::tabClose (indra/llui/llmultifloater.cpp):
                // close an empty container without reattaching its last tab.
                *open = false;
            }
        }
    };
    select_main(st, open);
    let minimized = super::widgets::floater_minimized(ctx, "conversations");
    // Opening a specific session keeps its existing composer/call focus rules.
    if *open && !minimized && !st.contacts && !opening_conversation && (!st.main_open || st.main_was_minimized) {
        st.conv_focus_request = true;
    }
    // Alt + the arrows and Ctrl+W, before the field reads them (`keys.rs`),
    // over the entries without a window of their own
    let order = (*open && !enlarged).then(|| {
        let mut order = if style.workspace() {
            sidebar::tab_order(world, st)
        } else {
            keys::legacy_order(world, st)
        };
        order.retain(|c| !st.popped.contains(*c));
        order
    });
    if let Some(order) = &order {
        keys::handle(ctx, st, order, &mut actions);
    }
    let title = match st.selected {
        // the workspace's head names the conversation (the mockup's title)
        _ if style.workspace() => aurora_i18n::tr!("common-conversations").to_owned(),
        _ if st.contacts => aurora_i18n::tr!("ui-chat-conversations-contacts").to_owned(),
        None => aurora_i18n::tr!("ui-chat-conversations-nearby-chat").to_owned(),
        Some(id) => aurora_i18n::tr!("ui-chat-conversations", value0 = world.session_title(&id).to_string()),
    };
    let own_name = world.own_name();
    let mut tear_off = false;
    let mut detach = false;
    let mut floater = super::widgets::Floater::new("conversations", title, default.min, default.size())
        .chat()
        .attention(conversations_waiting(world))
        .attention_flash(st.button_flash.bar(ctx.input(|i| i.time)))
        .steady_size();
    if minimized {
        // Not on the minimized bar: nothing shows to detach, and the
        // window's name keeps room (the human's report of 2026-11-23 on
        // #4756: "Convers…").
    } else if st.contacts {
        // the tear-off button of the multi-floater, for the Contacts tab
        floater = floater.action("external-link", aurora_i18n::tr!("common-detach"), &mut tear_off);
    } else {
        // Nearby chat can detach even before any IM opens (#995), as
        // can_tear_off in floater_fs_nearby_chat.xml does.
        floater = floater.action("external-link", aurora_i18n::tr!("common-detach"), &mut detach);
    }
    popout::share(ctx, &st.popped);
    if style.workspace() {
        floater = floater.flush_body();
    }
    // about the least the window lays out without overflowing (the
    // workspace's rail, head, 60 points of messages and field; the Legacy
    // style's tabs and field): smaller, it grew back to its content during
    // a resize and the messages, laid out for the smaller size first,
    // hopped for a frame. During a call the workspace's column also keeps
    // two whole entries above the call's panel (`ChatUi::column_short`).
    let mut least = egui::vec2(if style.workspace() { 300.0 } else { 0.0 }, 240.0);
    // the column grows 1:1 with the window: its shortfall is how much the
    // least height must be above the window's own (the window's rect read
    // only then: nothing more per frame without a call)
    let short = st.column_short.take().filter(|_| style.workspace() && world.calls.active.is_some());
    if let Some(column) = short.and_then(|short| {
        ctx.memory(|m| m.area_rect(egui::Id::unique("conversations")))
            .map(|now| now.height() + short)
    }) {
        least.y = least.y.max(column);
    }
    floater.min_size = floater.min_size.max(least);
    let image_bounds = floater.show(ctx, p, open, |ui| {
        let focus_before = focus_before_body(ui);
        let bounds = ui.available_rect_before_wrap().intersect(ui.clip_rect());
        // In its window outside the viewer's, the enlarged picture is drawn
        // and closed there: drawn by the viewer's pass, it showed in the
        // viewer's window (behind a game in gaming mode) while the body
        // below stayed disabled, grey and deaf (#5034).
        let outside = ui.ctx().viewport_id() != egui::ViewportId::ROOT;
        if outside {
            st.previews.lightbox_keys(ui.ctx());
        }
        if enlarged {
            ui.disable();
        }
        if style.workspace() {
            let env = workspace::Env {
                p,
                icons,
                emoji: &mut *emoji,
                pics,
                images,
                gestures,
                contacts: &mut *contacts,
                contacts_settings: &mut *contacts_settings,
                show_contacts_tab,
                friends: friends.take(),
                docked,
                compact: style == crate::settings::ChatStyle::Compact,
            };
            workspace::show(ui, env, world, st, &mut actions);
            if !st.contacts && !minimized {
                press_focuses_field(ui, focus_before, egui::Id::unique(("conv_input", st.selected)));
            }
            if outside {
                st.previews.lightbox(ui.ctx(), p, Some(bounds));
            }
            return (bounds, outside);
        }
        let h = (ui.available_height() - 6.0).max(140.0);
        ui.horizontal_top(|ui| {
            // ---- contacts column
            ui.vertical(|ui| {
                ui.set_width(LIST_W);
                ui.spacing_mut().item_spacing.y = 2.0;
                let top = ui.cursor().top();
                // Detached tabs leave their host (LLMultiFloater::removeFloater).
                if show_contacts_tab
                    && docked
                    && list_entry(
                        ui,
                        p,
                        aurora_i18n::tr!("common-contacts"),
                        None,
                        None,
                        st.contacts,
                        0,
                        None,
                        0.0,
                        false,
                        egui::Vec2::ZERO,
                    )
                    .resp
                    .clicked()
                {
                    st.contacts = true;
                }
                if !st.popped.contains(None) {
                    let local_shown = st.selected.is_none() && !st.contacts;
                    let local = list_entry(
                        ui,
                        p,
                        aurora_i18n::tr!("common-nearby-chat"),
                        None,
                        None,
                        local_shown,
                        if local_shown { 0 } else { world.chat_badge },
                        None,
                        0.0,
                        true,
                        egui::Vec2::ZERO,
                    )
                    .resp;
                    conv_menu::demo_mark(ui.ctx(), world, st, None, local.rect);
                    conv_menu::attach(&local, p, world, &mut actions, None);
                    st.reorder.local_row(&local);
                    if st.reorder.dragging(None)
                        && let Some(g) = st.reorder.ghost(ui.ctx())
                    {
                        list_ghost(ui.ctx(), p, g, aurora_i18n::tr!("common-nearby-chat"), None, None);
                    }
                    if local.clicked() {
                        st.select_tab(None);
                    }
                }
                let sessions = st.reorder.sessions(world);
                // The conversations scroll under the pinned entries above, which
                // stay in reach (the vertical tabs of FSFloaterIMContainer
                // scroll with the arrows of LLTabContainer, all together).
                // (kept until its entry is there: the conversation may open
                // a frame before its first message lists it)
                let reveal = st.reveal;
                let left = h - (ui.cursor().top() - top);
                let now = ui.input(|i| i.time);
                st.flashes.begin(now);
                scrolling_list(ui, left, |ui| {
                    for (other, unread) in sessions {
                        if st.popped.contains(Some(other)) {
                            continue;
                        }
                        let shown = st.selected == Some(other) && !st.contacts;
                        let (flash, moving) = st.flashes.wash(other, if shown { 0 } else { unread }, now, st.flash_unread);
                        if moving {
                            ui.ctx().request_repaint();
                        }
                        // FSIMTabNameFormat for a resident's tab
                        let name = sidebar::tab_title(world, &other);
                        if !world.is_group_session(&other) {
                            st.wanted_pics.insert(other);
                        }
                        // FSFloaterIM::addTypingIndicator: the tab of a
                        // resident typing to us reads "Nova is typing…", by
                        // their display name alone, so that it shows in a
                        // narrow tab; "> " first with FSTypingChevronPrefix
                        let typing = (sidebar::kind(world, &other) == sidebar::Kind::Private && world.social.is_typing(&other))
                            .then(|| typing::text(&[world.social.display_name_in(NameScope::Roster, &other)]))
                            .flatten()
                            .map(|t| if st.typing_chevron { format!("> {t}") } else { t });
                        let status = (!world.is_group_session(&other)).then(|| presence::of(world, &other));
                        let offset = st.reorder.slide(ui, other);
                        let entry = st.reorder.draw(ui, p, other, offset, None, |ui| {
                            let entry = list_entry(
                                ui,
                                p,
                                typing.as_deref().unwrap_or(&name),
                                Some((pics.get(&other), &name)),
                                status,
                                shown,
                                unread,
                                Some(close_tip(world, &other)),
                                flash,
                                true,
                                offset,
                            );
                            let place = entry.resp.rect;
                            (entry, place)
                        });
                        if reveal == Some(other) {
                            entry.resp.scroll_to_me(None);
                            st.reveal = None;
                        }
                        conv_menu::demo_mark(ui.ctx(), world, st, Some(other), entry.resp.rect);
                        conv_menu::attach(&entry.resp, p, world, &mut actions, Some(other));
                        st.reorder.row(world, other, &entry.resp);
                        if st.reorder.dragging(Some(other))
                            && let Some(g) = st.reorder.ghost(ui.ctx())
                        {
                            list_ghost(ui.ctx(), p, g, &name, Some(pics.get(&other)), status);
                        }
                        if entry.close {
                            actions.push(ConvAction::Close(other));
                        } else if entry.resp.clicked() {
                            st.reveal = None;
                            st.select_tab(Some(other));
                        }
                    }
                    if let Some(out) = st.reorder.finish(ui, p, st.demo_reorder) {
                        actions.push(ConvAction::PopOutAt(out.conversation, out.pos));
                    }
                });
            });
            if st.contacts {
                ui.vertical(|ui| {
                    ui.set_min_height(h);
                    let pics = super::contacts::Pics { avatars: pics, images };
                    for a in super::contacts::panel(ui, p, world, contacts, contacts_settings, &pics) {
                        actions.push(ConvAction::Contacts(a));
                    }
                });
                return;
            }
            // ---- conversation pane
            ui.vertical(|ui| classic_pane(ui, p, icons, emoji, pics, gestures, world, st, &mut actions, h, &own_name));
        });
        if !st.contacts && !minimized {
            press_focuses_field(ui, focus_before, egui::Id::unique(("conv_input", st.selected)));
        }
        if outside {
            st.previews.lightbox(ui.ctx(), p, Some(bounds));
        }
        (bounds, outside)
    });
    docking::target(ctx, *open && !minimized && image_bounds.is_some());
    // (drawn outside above; closed when the window was not drawn)
    if !image_bounds.is_some_and(|(_, outside)| outside) {
        st.previews
            .lightbox(ctx, p, image_bounds.map(|(bounds, _)| bounds).filter(|_| *open));
    }
    if tear_off {
        actions.push(ConvAction::Contacts(super::contacts::ContactsAction::ToggleTornOff));
    }
    if detach {
        actions.push(ConvAction::PopOut(st.selected));
    }
    // popped out or docked back from the title bar and the entries' menus;
    // a window popped out now draws from the next frame, the window above
    // having drawn its conversation in this one
    actions.retain(|a| match a {
        ConvAction::PopOut(c) => {
            st.pop_out(*c);
            false
        }
        ConvAction::DockBack(c) => {
            st.dock_back(ctx, *c, open);
            false
        }
        ConvAction::PopOutAt(c, pos) => {
            st.pop_out(*c);
            super::widgets::move_floater(ctx, &popout::floater_id(*c), *pos);
            false
        }
        _ => true,
    });
    // the conversation shown closed with the mouse (its cross in the list,
    // its menu, its header): the one below it shows next, or the one above
    // at the end of the list, as Ctrl+W does (#4373)
    if let Some(order) = &order
        && !st.contacts
        && let Some(closed) = st.selected
        && order.contains(&Some(closed))
        && actions.iter().any(|a| matches!(a, ConvAction::Close(id) if *id == closed))
    {
        let next = keys::after_close(order, closed);
        st.select_after_close(next);
        st.reveal = next;
    }
    select_main(st, open);
    let env = popout::Env {
        p,
        icons,
        emoji,
        pics,
        images,
        gestures,
        style,
    };
    popout::show(ctx, env, world, st, &mut actions, open);
    st.main_open = *open;
    st.drawn_once = true;
    st.opened_unasked = false;
    st.main_was_minimized = minimized;
    // the column's "+" and search: one resident for an IM, several for a
    // conference (LLAvatarActions::startIM / startConference)
    if let Some(residents) = st.picker.show(ctx, p, world) {
        let residents = match st.start {
            Start::Im => residents.into_iter().take(1).collect(),
            Start::Conference => residents,
        };
        world.start_text_conference(residents);
        st.side_filter.clear();
    }
    // our typing notices to the resident written to (FSFloaterIM::setTyping)
    // (the field of the Conversations window or of a window of its own: only
    // a drawn one leaves its frame)
    let field = st.typing_field.take().filter(|_| st.send_typing).unwrap_or(typing::Field {
        to: None,
        typed: false,
        empty: true,
        sent: false,
    });
    for (to, typing) in st.me_typing.update(std::time::Instant::now(), field) {
        actions.push(ConvAction::Typing { to, typing });
    }
    actions
}

/// The conversation shown at the right of the tabs (the Bubbles and
/// Legacy styles), or alone in its own window (`popout.rs`): who it is
/// with and its actions, its call, the participants, its lines and its
/// field (FSFloaterIM, FSFloaterNearbyChat).
#[allow(clippy::too_many_arguments)]
fn classic_pane(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &super::icons::Icons,
    emoji: &mut super::emoji::Emoji,
    pics: &HashMap<uuid::Uuid, egui::TextureHandle>,
    gestures: &crate::gestures::Manager,
    world: &mut World,
    st: &mut ChatUi,
    actions: &mut Vec<ConvAction>,
    h: f32,
    own_name: &str,
) {
    // the conversation may have changed since the pass began (Ctrl+W, a tab)
    popout::pickers_follow_view(st);
    let pane = ui.available_rect_before_wrap();
    let kind = st.selected.map(|id| sidebar::kind(world, &id));
    workspace::drops(ui, p, pane, st, kind, actions);
    // who the conversation is with, and its actions
    header::show(ui, p, icons, pics, world, st, actions);
    ui.add_space(4.0);
    // the call of this conversation, while it is in progress
    if let Some(call) = st.selected.and_then(|s| world.call_of(&s)) {
        call::strip(ui, p, icons, pics, world, call, st, actions);
        ui.add_space(4.0);
    } else if let Some(invite) = st.selected.and_then(|s| world.calls.invite_for(&s)) {
        call::ringing(ui, p, world, invite, actions);
        ui.add_space(4.0);
    }
    // profile card
    if let (true, Some(Some(info))) = (st.show_profile, st.selected.map(|s| world.groups.sessions.get(&s))) {
        // participants of a group / conference session
        egui::Frame::new()
            .fill(p.field)
            .corner_radius(ui.visuals().window_corner_radius)
            .inner_margin(egui::Margin::same(6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let mut names: Vec<(uuid::Uuid, String, bool)> = info
                    .participants
                    .iter()
                    .map(|id| {
                        st.wanted_names.insert(*id);
                        (*id, world.social.name_in(NameScope::Roster, id), info.moderators.contains(id))
                    })
                    .collect();
                names.sort_by_key(|(_, n, _)| crate::natural_order::key(n));
                if names.is_empty() {
                    ui.label(
                        RichText::new(aurora_i18n::tr!("ui-chat-loading-participants"))
                            .size(11.5)
                            .color(p.muted),
                    );
                }
                crate::ui::scroll_area::ScrollArea::vertical().max_height(90.0).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (id, n, moderator) in names {
                            let t = RichText::new(n).size(12.0).color(if moderator { p.violet_light } else { p.ink });
                            let r = ui.add(egui::Label::new(t).sense(egui::Sense::click()));
                            name_menu(&r, p, world, id, NameScope::Roster);
                            let tip = if moderator {
                                aurora_i18n::tr!("ui-chat-moderator-click-profile")
                            } else {
                                aurora_i18n::tr!("ui-chat-click-profile")
                            };
                            if r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip).clicked() {
                                actions.push(ConvAction::Profile(id));
                            }
                            ui.add_space(8.0);
                        }
                    });
                });
            });
        ui.add_space(4.0);
    }
    let input_h = input::height(ui.ctx(), egui::Id::unique(("conv_input", st.selected)), INPUT_H) + st.recent_emojis.height();
    // Ctrl+F opens the find field of the conversation shown (in
    // the head's row), when the keyboard is in this window, or
    // nowhere with the pointer over it
    // each conversation's own field (cursor, undo), like its draft
    let conv_input = egui::Id::unique(("conv_input", st.selected));
    let search = st.searches.entry(st.selected).or_default();
    if find::wants_shortcut(ui, &[conv_input, find::field_id(st.selected), find::filter_id(st.selected)]) {
        search.open_find();
    }
    // exactly what the input row takes under them: the spacing after
    // the lines, the 4 points before the row and the row itself (a
    // row that overflows makes the resizable window grow every frame)
    let lines_h = (ui.available_height() - input_h - 4.0 - ui.spacing().item_spacing.y - 1.0).clamp(60.0, h);
    let mut to_field = ToField::Nothing;
    egui::Frame::new()
        .fill(p.field)
        .corner_radius(ui.visuals().window_corner_radius)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            mark_read(world, st.selected);
            let w: &World = world;
            let style = line_style(st.demo_style.unwrap_or(st.style), st.selected.map(|id| w.is_group_session(&id)));
            let lines = Lines {
                icons,
                emoji,
                pics,
                world: w,
                own_name,
                height: lines_h,
            };
            to_field = conversation_lines(ui, p, lines, st, Rows::Classic(style));
        });
    match to_field {
        ToField::Nothing => {}
        ToField::Focus => st.conv_focus_request = true,
        ToField::Text(t) => {
            st.drafts.entry(st.selected).or_default().push_str(&t);
            st.conv_focus_request = true;
        }
    }
    let strip_top = ui.min_rect().bottom();
    ui.add_space(4.0);
    // input + emoji
    let hint = match st.selected {
        None => aurora_i18n::tr!("ui-chat-to-local-chat").to_owned(),
        Some(id) => aurora_i18n::tr!("ui-chat-at", value0 = world.session_title(&id).to_string()),
    };
    let mut emoji_btn = None;
    let mut gif_btn = None;
    let mut send_clicked = false;
    let mut draft = std::mem::take(st.draft_mut(st.selected));
    // the recent emojis, over the field (under it with the Legacy chat style)
    let over = if st.recent_emojis.above {
        let w = ui.available_width();
        st.recent_emojis.strip(ui, p, emoji, w, conv_input, &mut draft)
    } else {
        None
    };
    let resp = ui
        .horizontal(|ui| {
            // the edges of the lines above, half the theme's spacing between
            ui.spacing_mut().item_spacing.x *= 0.5;
            // the recent emojis' arrow, before the emoji button
            // (`emoji::recent`): up shows the row, down hides it; none when
            // Preferences › Chat chooses the right click or neither
            if st.recent_emojis.arrow_shown() {
                let (arrow, tip) = st.recent_emojis.arrow();
                if tool_resp(ui, p, icons, arrow, false).on_hover_text(tip).clicked() {
                    st.recent_emojis.ask_toggle();
                    st.conv_focus_request = true;
                }
            }
            let b = tool_resp(ui, p, icons, "mood-smile-filled", st.emoji_open);
            emoji_btn = Some(b.rect);
            let b = b.on_hover_text(st.recent_emojis.emoji_tip());
            if b.clicked() {
                st.emoji_open = !st.emoji_open;
                st.gif_open = false;
            }
            // its right click turns the recent emojis' row when Preferences
            // › Chat chooses it over the arrow
            if b.secondary_clicked() && st.recent_emojis.right_click_toggles() {
                st.recent_emojis.ask_toggle();
                st.conv_focus_request = true;
            }
            // shown once a key is entered (Preferences › Chat › GIFs)
            if st.gifs.usable() {
                let b = tool_resp(ui, p, icons, "gif", st.gif_open).on_hover_text(aurora_i18n::tr!("ui-chat-gif"));
                gif_btn = Some(b.rect);
                gif_picker::button(&b, p, st);
            }
            // leave exactly the send button + spacing (else the row overflows
            // and the resizable window grows every frame)
            let show_channel = st.selected.is_none() && st.show_channel;
            let channel_w = if show_channel { channel::RESERVED_WIDTH } else { 0.0 };
            let field_w = (ui.available_width() - SEND_BTN_W - ui.spacing().item_spacing.x - channel_w)
                .floor()
                .max(40.0);
            let hint = input::hint(ui, conv_input, hint, field_w, true);
            input::prepare(ui, conv_input, st.selected.is_none());
            let recalled = st.input_history.entry(st.selected).or_default().recall(ui, conv_input, &mut draft);
            let nav = super::emoji::codes::keys(ui, conv_input);
            let suggest_nav = if nav.is_none() { suggest::keys(ui, conv_input) } else { None };
            let mut output = input::show(ui, Some(&mut *emoji), conv_input, &mut draft, field_w, INPUT_H, |edit| {
                edit.id(conv_input).hint_text(hint)
            });
            if recalled {
                output.response.mark_changed();
            }
            super::emoji::codes::after(ui, p, Some(&mut *emoji), &mut output, &mut draft, nav);
            super::spelling::field(ui, p, &mut output, &mut draft, true);
            let (w, selected): (&World, _) = (world, st.selected);
            let people = move || selected.map_or_else(Vec::new, |id| suggest::members(w, id));
            let scope = match selected {
                None => suggest::Scope::Nearby(gestures),
                Some(id) => suggest::Scope::Session(id, &people),
            };
            suggest::after(ui, p, &mut output, &mut draft, suggest_nav, &mut st.suggest, scope);
            if show_channel {
                channel::show(ui, p, &mut st.chat_channel, sidebar::control_id("box-channel"));
            }
            let has_text = !draft.trim().is_empty();
            send_clicked = send_button(ui, p, icons, has_text).clicked() && has_text;
            let local = st.selected.is_none();
            let field = output.response.response;
            // the hint of the keys hides the last line while typing (#3211)
            if !draft.is_empty() && field.has_focus() {
                field
            } else {
                field.on_hover_ui(|ui| {
                    ui.label(shortcuts::tip(&shortcuts::get(ui.ctx()), local, false));
                })
            }
        })
        .inner;
    if !st.recent_emojis.above {
        let w = ui.available_width();
        st.recent_emojis.strip(ui, p, emoji, w, conv_input, &mut draft);
    }
    // the row over the field is not part of the strip
    let field_top = over.map_or(resp.rect.top(), |row| row.top());
    // the strip between the lines and the field: egui reaches
    // both from it (interact_radius), it keeps the normal cursor
    // unless a drag goes through it
    if let Some(pos) = ui.input(|i| i.pointer.hover_pos())
        && pos.y > strip_top
        && pos.y < field_top
        && ui.min_rect().x_range().contains(pos.x)
        && !ui.input(|i| i.pointer.any_down())
    {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
    }
    let picker_buttons: Vec<egui::Rect> = emoji_btn.into_iter().chain(gif_btn).collect();
    if st.emoji_open && popout::claim_picker(ui.ctx()) {
        let anchor = emoji_btn.unwrap_or(resp.rect).left_top();
        let mut close = false;
        // one per conversation: one in each window (`popout.rs`)
        let shown = egui::Area::new(egui::Id::unique(("emoji_picker", st.selected)))
            .fade_in(false)
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::LEFT_BOTTOM)
            .fixed_pos(anchor - egui::vec2(0.0, 4.0))
            .show(ui.ctx(), |ui| {
                super::widgets::overlay(ui, p, egui::Margin::same(6), |ui| {
                    ui.set_width(300.0);
                    let picked = emoji.picker(ui, p, icons, st.recent_emojis.favorites());
                    if let Some(c) = picked.favorite {
                        st.recent_emojis.toggle_favorite(c);
                    }
                    if let Some(c) = picked.chosen {
                        // at the caret, which follows it, as a recent
                        // emoji's click: pushed at the end with the caret
                        // left where it was, what was typed next went
                        // before the emoji
                        super::emoji::recent::place(ui.ctx(), conv_input, &mut draft, c);
                        close = !ui.input(|i| i.modifiers.shift);
                    }
                    close |= picked.escape;
                });
            });
        if close {
            st.emoji_open = false;
            ui.ctx().memory_mut(|m| m.request_focus(conv_input));
        } else if popout::pressed_away(ui.ctx(), &shown.response, &picker_buttons) {
            // the click goes where it landed, the keyboard with it
            st.emoji_open = false;
        }
    }
    let anchor = emoji_btn.unwrap_or(resp.rect).left_top();
    gif_picker::popup(
        ui.ctx(),
        p,
        icons,
        st,
        anchor,
        4.0,
        &picker_buttons,
        conv_input,
        ChatType::Normal,
        actions,
    );
    // the Enter that asked for the keyboard (start_chat) is not one typed in
    // the field (compose.rs, Aurora's style, does the same)
    let focusing = std::mem::take(&mut st.conv_focus_request);
    if focusing {
        resp.request_focus();
        cursor_to_end(ui.ctx(), conv_input, &draft);
    }
    // clicked into, or given the keyboard: the field last used
    if resp.gained_focus() {
        st.used_conversation(st.selected);
    }
    let mut sent = false;
    let send = if send_clicked {
        Some(SendKey::Normal)
    } else if !focusing && (resp.has_focus() || resp.lost_focus()) {
        let keys = shortcuts::get(ui.ctx());
        ui.input(|i| send_enter(i, &keys))
    } else {
        None
    };
    if let Some(send) = send {
        let mut text = st.suggest.expand(st.selected, draft.trim());
        if send == SendKey::Ooc {
            text = ooc(&text);
        }
        if !text.is_empty() {
            sent = true;
            st.input_history.entry(st.selected).or_default().record(conv_input, &draft);
            match st.selected {
                None => {
                    let chat_type = send.chat_type(ChatType::Normal);
                    actions.push(ConvAction::Local(channel::resolve(&text, st.selector_channel(), chat_type)));
                }
                Some(to) => actions.push(ConvAction::Im { to, text }),
            }
            st.used_conversation(st.selected);
        }
        draft.clear();
        let local = st.selected.is_none();
        if compose::returns_to_world(local, st.enter_toggles_in(local), st.keep_focus, sent, send_clicked) {
            resp.surrender_focus();
        } else {
            resp.request_focus();
        }
    }
    st.typing_field = Some(typing::Field {
        to: st.selected.filter(|id| !world.is_group_session(id) && (resp.has_focus() || sent)),
        typed: resp.changed(),
        empty: draft.trim().is_empty(),
        sent,
    });
    if st.selected.is_none() {
        let said = typing::says_aloud(&draft, st.type_during_emote, st.colon_emote) && st.selector_channel().unwrap_or(0) == 0;
        st.local_field(&resp, said, sent);
    }
    if !draft.is_empty() {
        *st.draft_mut(st.selected) = draft;
    } else {
        st.drafts.remove(&st.selected);
    }
}

/// Where Nearby Chat stands when Control+H arrives
/// (LLFloaterReg::toggleInstanceOrBringToFront).
struct NearbyChatView {
    /// Torn off (ChatHistoryTornOff): its own window, not the Conversations host.
    apart: bool,
    /// That window is open. Detached: not put away. Docked: Conversations is open.
    shown: bool,
    minimized: bool,
    /// That window is the front one (LLFloater::isFrontmost).
    front: bool,
    /// The keyboard is inside it (LLFloater::hasFocus).
    focused: bool,
    /// Docked: the nearby tab is the one on screen.
    tab_visible: bool,
}

enum NearbyChatShortcut {
    /// Open or raise the detached window and focus its field.
    RaiseDetached,
    /// Put the detached window away. It stays torn off.
    HideDetached,
    /// Open Conversations on the nearby tab, in front, its field focused.
    ShowDocked,
    /// Close the Conversations window (closeHostedFloater on the host).
    CloseDocked,
}

/// Floater.ToggleOrBringToFront for `fs_nearby_chat`. A window that is
/// minimized, closed, behind another, or without the keyboard opens or
/// comes forward. Only the front window that already shows nearby chat
/// and holds the keyboard closes.
fn nearby_chat_shortcut(view: NearbyChatView) -> NearbyChatShortcut {
    let engaged = view.shown && !view.minimized && view.front && view.focused;
    if view.apart {
        if engaged {
            NearbyChatShortcut::HideDetached
        } else {
            NearbyChatShortcut::RaiseDetached
        }
    } else if engaged && view.tab_visible {
        NearbyChatShortcut::CloseDocked
    } else {
        NearbyChatShortcut::ShowDocked
    }
}

/// The violet outline of the Conversations floater (#293) waits for what the
/// pill of its bottom-bar button counts: IMs, group chats and conferences,
/// never the nearby chat alone (`World::conversations_badge`).
pub fn conversations_waiting(world: &World) -> bool {
    world.conversations_badge() > 0
}

/// The open Conversations floater shows the local chat: its tab is selected
/// and the floater is not minimized. Only then are the bubbles hidden, as
/// Firestorm's nearby chat toasts are while the nearby chat panel is visible
/// (LLFloaterIMNearbyChatHandler::processChat, nearby_chat->getVisible());
/// on the Contacts or an IM tab the bubbles come back.
pub fn local_chat_shown(ctx: &egui::Context, st: &ChatUi) -> bool {
    let minimized = ctx
        .data_mut(|d| d.get_persisted::<bool>(egui::Id::unique(("conversations", "minimized"))))
        .unwrap_or(false);
    (!st.contacts && st.selected.is_none() && !minimized) || popout::in_sight(ctx, &st.popped).any(|c| c.is_none())
}

/// The nearby history hides the overlay independently of its container
/// (#2546). Reuse the detached-window visibility check; a stale main-tab
/// selection must not hide lines while that detached window is hidden.
/// LLFloaterIMNearbyChatHandler::processChat likewise tests the history's
/// visibility before showing nearby chat toasts.
pub fn nearby_chat_shown(ctx: &egui::Context, st: &ChatUi, conversations_open: bool) -> bool {
    if st.nearby_apart() {
        return st.nearby_window_shown(ctx) && !super::widgets::chat_hidden_by_mouselook(ctx, &popout::floater_id(None));
    }
    conversations_open && local_chat_shown(ctx, st) && !super::widgets::chat_hidden_by_mouselook(ctx, "conversations")
}

/// A demo's window of its own for `conversation`, at `pos` (whatever the
/// cascade or a previous run would give it).
pub fn demo_place_window(ctx: &egui::Context, conversation: Option<uuid::Uuid>, pos: egui::Pos2, size: egui::Vec2) {
    super::widgets::place_floater(ctx, &popout::floater_id(conversation), pos, size);
}

/// The conversations in sight (None: the nearby chat): the one the
/// Conversations window shows while `main_open` and not minimized, and
/// those of the windows of their own not minimized (FSFloaterIM::getVisible:
/// a torn-off floater is visible on its own). None while the windows are not
/// `drawn` (`App::windows_drawn`): the photo mode, the Director's playback
/// and "UI off" leave them open behind the picture.
pub fn conversations_in_sight(ctx: &egui::Context, st: &ChatUi, main_open: bool, drawn: bool) -> Vec<Option<uuid::Uuid>> {
    if !drawn {
        return Vec::new();
    }
    let minimized = super::widgets::floater_minimized(ctx, "conversations");
    let main = (main_open && !minimized).then_some(st.selected);
    main.into_iter().chain(popout::in_sight(ctx, &st.popped)).collect()
}

/// The sender of a bubble line: the avatar's profile picture (initials while
/// it loads), or the tinted cube of an object, like the conversation window.
#[allow(clippy::too_many_arguments)]
fn bubble_sender(
    painter: &egui::Painter,
    p: &Palette,
    pics: &HashMap<uuid::Uuid, egui::TextureHandle>,
    wanted_pics: &mut HashSet<uuid::Uuid>,
    r: egui::Rect,
    who: &Sender,
    line: &crate::world::ChatLine,
    alpha: f32,
) {
    let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    match who {
        Sender::Object => {
            let (glyph, tint) = object_row::object_glyph(line, p, super::colors::sender_color(line));
            if let Some(t) = super::icons::global(glyph) {
                painter.image(t.id(), r.shrink(1.0), uv, tint.gamma_multiply(alpha));
            }
        }
        Sender::Avatar(id) => {
            wanted_pics.insert(*id);
            match pics.get(id) {
                Some(t) => {
                    painter.image(t.id(), r, uv, super::widgets::PICTURE_TINT.gamma_multiply(alpha));
                }
                None => {
                    let radius = painter.ctx().global_style().visuals.window_corner_radius;
                    painter.rect_filled(r, radius, p.raised.gamma_multiply(alpha));
                    painter.text(
                        r.center(),
                        egui::Align2::CENTER_CENTER,
                        initials(&line.from),
                        egui::FontId::proportional(r.height() * 0.45),
                        p.violet_pale.gamma_multiply(alpha),
                    );
                }
            }
        }
    }
}

/// A resident's line, ours included: with the bubbles above the heads it
/// may leave the lines above the chat bar, never the nearby chat
/// (CHAT_SOURCE_AGENT in LLFloaterIMNearbyChatHandler::processChat).
fn said_by_resident(line: &crate::world::ChatLine) -> bool {
    matches!(line.kind, ChatKind::Local(_) | ChatKind::Own(_))
}

/// Where the nearby chat lines were laid out from in their area, anchored
/// by its bottom: `held` before them, `settle` after keeps their bottom on
/// that anchor in the frame where their height changes.
///
/// An area anchored by its bottom places its content with the height it
/// had the frame before (egui's `AreaState::size`): the frame a line's fade
/// ends and it leaves, the others were laid out its height too high, and
/// the frame one arrives, too low; the next frame put them back. That is
/// the flicker of #2544. The Legacy Viewer stacks its lines from the
/// bottom in the frame it draws them (`LLConsole::draw`, `y_pos` from the
/// bottom, indra/llui/llconsole.cpp), so they never move but to make room.
/// Here the lines are laid out as before, then everything they painted
/// (text, cards, glass) is moved to where egui will put them the next
/// frame; in a frame where the height does not change, nothing moves.
///
/// Rather than `ctx.request_discard` (a second pass of the whole interface
/// when a line comes or goes, which egui drops when another discard has
/// already taken its last pass), the shapes of this one area are moved.
struct Held {
    /// The bottom of the room the area is anchored in, plus the anchor's
    /// offset: what egui places the area's top from.
    room: f32,
    lift: f32,
    /// The first shape the lines painted on the area's layer.
    start: usize,
}

impl Held {
    /// Before the lines, at the start of the area's `ui`; `lift` is the
    /// vertical offset of the area's anchor. The clip reaches a screen
    /// lower: in the frame a line arrives, the lines are laid out below the
    /// bar before they are moved up, and egui paints nothing of a card or a
    /// label laid out wholly outside the clip. It starts at `ceiling`: the
    /// oldest lines of a stack higher than its room are cut there, and
    /// never leave the screen nor go under the top bar.
    fn new(ui: &mut egui::Ui, lift: f32, ceiling: f32) -> Self {
        let clip = ui.clip_rect();
        ui.set_clip_rect(
            clip.with_min_y(clip.top().max(ceiling))
                .with_max_y(clip.bottom() + ui.ctx().content_rect().height()),
        );
        Self {
            room: ui.ctx().content_rect().bottom(),
            lift,
            start: painted(ui),
        }
    }

    /// After the lines: moves what they painted to the top egui gives the
    /// area at their new height (`Area::begin`: `Align2::LEFT_BOTTOM` in
    /// the room, the offset, then `round_area_position`), the same to the
    /// pixel as the frames after, and returns the move, for the click areas
    /// laid over them.
    fn settle(self, ui: &egui::Ui) -> egui::Vec2 {
        use egui::emath::GuiRounding as _;
        let top = (self.room - ui.min_rect().height() + self.lift)
            .round_to_pixels(ui.pixels_per_point())
            .round_ui();
        let shift = egui::vec2(0.0, top - ui.max_rect().top());
        // the shapes alone: the clip stays the area's, the screen's (moved
        // too, it could cut off a line that just arrived)
        move_painted(ui, self.start, shift);
        shift
    }

    /// After the area: the rect it keeps moves with what it painted, for
    /// what avoids the lines later in the frame (the friends' online
    /// toasts, `notification_center::chat_lines`).
    fn publish(ctx: &egui::Context, shift: egui::Vec2) {
        if shift.y == 0.0 {
            return;
        }
        // the area of the lines, one for both looks
        let layer = egui::LayerId::new(egui::Order::Background, egui::Id::unique("chat_toasts"));
        if let Some(mut state) = egui::AreaState::load(ctx, layer.id) {
            state.set_left_top_pos(state.left_top_pos() + shift);
            ctx.memory_mut(|m| m.areas_mut().set_state(layer, state));
        }
    }
}

/// The lines hung under the chat bar: their top stays under it, and when
/// they reach `limit` (the bottom bar) the oldest go under the chat bar's
/// edge, cut there, so that the newest stay in sight. No frame to make up
/// for as `Held` does: an area placed by its top lays its lines out from
/// there in the frame it draws them.
struct Hung {
    limit: f32,
    start: usize,
}

impl Hung {
    /// Before the lines; `top` is where they start. The clip starts there
    /// and reaches lower than the screen: the lines over `limit` are laid
    /// out there before they are moved up.
    fn new(ui: &mut egui::Ui, top: f32, limit: f32) -> Self {
        let clip = ui.clip_rect();
        let lower = clip.bottom() + ui.ctx().content_rect().height() * 2.0;
        ui.set_clip_rect(egui::Rect::from_min_max(
            egui::pos2(clip.left(), top),
            egui::pos2(clip.right(), lower),
        ));
        Self { limit, start: painted(ui) }
    }

    /// After the lines: moves what they painted up by what passes `limit`,
    /// and returns the move, for the click areas laid over them.
    fn settle(self, ui: &egui::Ui) -> egui::Vec2 {
        use egui::emath::GuiRounding as _;
        let over = (ui.min_rect().bottom() - self.limit)
            .max(0.0)
            .round_to_pixels(ui.pixels_per_point());
        let shift = egui::vec2(0.0, -over);
        move_painted(ui, self.start, shift);
        shift
    }
}

/// Where the nearby chat lines stand over the world: by the chat bar,
/// wherever the interface's edit mode put it, above it or hung under it.
/// Aurora's own: the Legacy Viewer's console stays at the bottom left
/// (`LLConsole`), where its chat bar is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinesPlace {
    /// Their left edge; None, the screen's with the usual 8 px.
    left: Option<f32>,
    /// The edge they end on instead, each line aligned on it, when there
    /// is no room from their left edge (a block at the right end of its
    /// bar, or of a bar of the right side).
    right: Option<f32>,
    /// Their bottom, or their top when they hang `down`.
    edge: f32,
    down: bool,
    /// How low lines hung down may go.
    limit: f32,
    /// How high lines going up may go.
    ceiling: f32,
}

impl LinesPlace {
    /// The room between the lines and what they stand by.
    const GAP: f32 = 6.0;
    /// Less room than this is no room for a line: a direction asked for
    /// that has less gives way to the other.
    const ROOM: f32 = 64.0;

    /// At the bottom left, over `bottom` (the top of the bottom bar): where
    /// they stand when no bar draws the chat block.
    pub fn above(bottom: f32) -> Self {
        Self {
            left: None,
            right: None,
            edge: bottom - Self::GAP,
            down: false,
            limit: bottom - Self::GAP,
            ceiling: f32::NEG_INFINITY,
        }
    }

    /// By the chat `block`, on `screen`; `room` is the top and the bottom
    /// of what the bars leave (`layout::bars_room`).
    ///
    /// - The lines are above the block or under it, on a side bar too,
    ///   never beside it (the human's choice, 2026-11-27). They start at
    ///   its left, or end on its right when there is no room from its left
    ///   (`column`).
    /// - Automatic: where there is more room, so under a bar moved to the
    ///   upper half of the screen. A direction asked for is kept unless it
    ///   has no room for a line and the other has more.
    pub fn by(
        block: crate::ui::bars::chrome::ChatPlace,
        direction: crate::settings::ChatLinesDirection,
        screen: egui::Rect,
        room: (f32, f32),
    ) -> Self {
        use crate::settings::ChatLinesDirection as Direction;
        use crate::ui::bars::islands::{MARGIN, PAD};
        use crate::ui::toolbar::Bar;
        let surface = block.rect.expand(PAD);
        let docked = !block.floating;
        let limit = room.1 - Self::GAP;
        let up = if docked && block.bar == Bar::Bottom {
            // what the bottom bar keeps free, its other rows included
            limit
        } else {
            surface.top() - MARGIN - Self::GAP
        };
        let under = surface.bottom() + MARGIN;
        let down = if docked && block.bar == Bar::Top {
            under.max(room.0)
        } else {
            under
        } + Self::GAP;
        // going up, the lines stop under the top bar; those of a block
        // that stands over it, at the top of the screen
        let ceiling = if up > room.0 { room.0 } else { screen.top() };
        let (above, below) = (up - ceiling, limit - down);
        let down_wanted = match direction {
            Direction::Auto => below > above,
            Direction::Up => above < Self::ROOM && below > above,
            Direction::Down => !(below < Self::ROOM && above > below),
        };
        Self {
            left: Some(surface.left()),
            right: Some(surface.right()),
            edge: if down_wanted { down } else { up },
            down: down_wanted,
            limit,
            ceiling,
        }
    }

    /// The left of a column `width` wide for the lines, kept on the
    /// screen, and whether they are aligned on its right.
    fn column(&self, screen: egui::Rect, width: f32) -> (f32, bool) {
        let least = screen.left() + 8.0;
        let most = (screen.right() - 8.0 - width).max(least);
        match (self.left, self.right) {
            (Some(left), _) if left <= most => (left.max(least), false),
            (_, Some(right)) => ((right - width).clamp(least, most), true),
            (Some(_), None) => (most, false),
            (None, None) => (least, false),
        }
    }
}

/// How many shapes `ui`'s layer holds: what is painted next starts there.
fn painted(ui: &egui::Ui) -> usize {
    let layer = ui.layer_id();
    ui.ctx().graphics(|g| g.get(layer).map_or(0, |l| l.next_idx().0))
}

/// Moves what was painted on `ui`'s layer since `start` (`painted`). The
/// shapes alone: their clip stays the area's.
fn move_painted(ui: &egui::Ui, start: usize, by: egui::Vec2) {
    if by == egui::Vec2::ZERO {
        return;
    }
    let moved = egui::emath::TSTransform::from_translation(by);
    let layer = ui.layer_id();
    ui.ctx().graphics_mut(|g| {
        let list = g.entry(layer);
        for i in start..list.next_idx().0 {
            list.mutate_shape(egui::layers::ShapeIdx(i), |s| s.shape.transform(moved));
        }
    });
}

/// A card or a line just laid out at `rect`, in lines aligned on `right`
/// (`LinesPlace::column`; None, on their left as laid out): moves what it
/// painted since `start` and the click areas it added, and returns where it
/// stands. A layout aligned on the right would align the content of the
/// card too.
fn align_line(
    ui: &egui::Ui,
    right: Option<f32>,
    start: usize,
    rect: egui::Rect,
    links: &mut [(egui::Rect, Link, Color32)],
    names: &mut [(egui::Rect, &crate::world::ChatLine)],
) -> egui::Rect {
    use egui::emath::GuiRounding as _;
    let Some(right) = right else {
        return rect;
    };
    let by = egui::vec2((right - rect.right()).round_to_pixels(ui.pixels_per_point()), 0.0);
    move_painted(ui, start, by);
    for (r, ..) in links.iter_mut() {
        *r = r.translate(by);
    }
    for (r, _) in names.iter_mut() {
        *r = r.translate(by);
    }
    rect.translate(by)
}

/// The area of the nearby chat lines at `place`, at most `width` wide:
/// `lines` draws them in it, and aligns each on the edge it is given
/// (`align_line`). Returns what they were moved by after their layout, for
/// the click areas laid over them.
fn lines_area(ctx: &egui::Context, place: LinesPlace, width: f32, lines: impl FnOnce(&mut egui::Ui, Option<f32>)) -> egui::Vec2 {
    let screen = ctx.content_rect();
    let (left, aligned) = place.column(screen, width);
    let right = aligned.then_some(left + width);
    let mut shift = egui::Vec2::ZERO;
    let area = egui::Area::new(egui::Id::unique("chat_toasts"))
        .interactable(false)
        .order(egui::Order::Background);
    if place.down {
        area.fixed_pos(egui::pos2(left, place.edge)).constrain(false).show(ctx, |ui| {
            let hung = Hung::new(ui, place.edge, place.limit);
            ui.set_max_width(width);
            lines(ui, right);
            shift = hung.settle(ui);
        });
    } else {
        let lift = place.edge - screen.bottom();
        area.anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(left - screen.left(), lift))
            .show(ctx, |ui| {
                // a line that leaves or arrives moves the others in this
                // frame only (#2544)
                let held = Held::new(ui, lift, place.ceiling);
                ui.set_max_width(width);
                lines(ui, right);
                shift = held.settle(ui);
            });
    }
    Held::publish(ctx, shift);
    shift
}

/// Recent chat lines floating above the chat bar (fade out after 20 s);
/// names of linked avatars and pictures of the senders are asked through
/// `want_names` / `wanted_pics`. `cards`: Aurora's cards grouped by sender
/// (`console.rs`), else the Legacy Viewer's one-line look (pills over the
/// islands when `pills`). Without `residents`, only the other lines.
#[allow(clippy::too_many_arguments)]
pub fn toasts(
    ctx: &egui::Context,
    p: &Palette,
    emoji: &mut super::emoji::Emoji,
    world: &World,
    pics: &HashMap<uuid::Uuid, egui::TextureHandle>,
    want_names: &mut HashSet<uuid::Uuid>,
    wanted_pics: &mut HashSet<uuid::Uuid>,
    place: LinesPlace,
    seconds: f32,
    max_lines: u32,
    times: bool,
    pills: bool,
    cards: bool,
    compact_automated: bool,
    residents: bool,
) {
    if cards {
        console::cards(
            ctx,
            p,
            emoji,
            world,
            pics,
            want_names,
            wanted_pics,
            place,
            seconds,
            max_lines,
            times,
            compact_automated,
            residents,
        );
        return;
    }
    let now = std::time::SystemTime::now();
    let size = super::fonts::chat_size(ctx, if pills { 12.0 } else { 13.0 });
    let family = pills.then(|| super::fonts::semibold(ctx));
    let recent = console::recent(world, now, seconds, max_lines, residents, |line| {
        console::rows(
            ctx,
            line,
            line_job(
                ctx,
                line,
                p,
                world,
                want_names,
                540.0,
                size,
                times,
                family.as_ref().map_or(JobLook::Line, JobLook::Pill),
            ),
        )
    });
    if recent.is_empty() {
        return;
    }
    let mut links: Vec<(egui::Rect, Link, Color32)> = Vec::new();
    let mut names: Vec<(egui::Rect, &crate::world::ChatLine)> = Vec::new();
    let shift = lines_area(ctx, place, 560.0, |ui, right| {
        // the islands' pills: the mockup's 12 px text, 9 × 4 margins and
        // 4 px between two lines
        let (size, margin, gap) = if pills {
            (super::fonts::chat_size(ui.ctx(), 12.0), egui::Margin::symmetric(9, 4), 4.0)
        } else {
            (super::fonts::chat_size(ui.ctx(), 13.0), egui::Margin::symmetric(6, 2), 2.0)
        };
        let family = pills.then(|| super::fonts::semibold(ui.ctx()));
        if pills {
            ui.spacing_mut().item_spacing.y = 0.0;
        }
        for line in recent {
            let age = now.duration_since(line.time).map(|d| d.as_secs_f32()).unwrap_or(0.0);
            let alpha = ((seconds - age) / 3.0).clamp(0.0, 1.0);
            // the line's own, dimmed from beyond the say range: its
            // text and picture, never its glass
            let shown = alpha * super::colors::beyond_range_alpha(line);
            let (console_tint, console_blur) =
                crate::ui::surface_opacity::relative(crate::ui::surface_opacity::console(), crate::ui::surface_opacity::CONSOLE);
            let tint = Color32::from_rgba_unmultiplied(p.bar.r(), p.bar.g(), p.bar.b(), (190.0 * console_tint * alpha).min(255.0) as u8);
            let radius = ui.visuals().window_corner_radius;
            let glass = p.panel_alpha < 255;
            let mut slot = None;
            let (start, link0, name0) = (painted(ui), links.len(), names.len());
            let bubble = egui::Frame::new()
                .fill(if glass { Color32::TRANSPARENT } else { tint })
                .corner_radius(radius)
                .inner_margin(margin)
                .show(ui, |ui| {
                    slot = Some(ui.painter().add(egui::Shape::Noop));
                    let BubbleJob {
                        mut job,
                        links: line_links,
                        badges,
                        sender,
                        name,
                    } = line_job(
                        ui.ctx(),
                        line,
                        p,
                        world,
                        want_names,
                        540.0,
                        size,
                        times,
                        family.as_ref().map_or(JobLook::Line, JobLook::Pill),
                    );
                    for s in job.sections.iter_mut() {
                        s.format.color = s.format.color.gamma_multiply(shown);
                    }
                    let base = bidi_base(&name, &line.from);
                    let visual = ui.ctx().fonts_mut(|f| super::bidi::layout(f, job, base));
                    let galley = visual.galley.clone();
                    let (rect, _) = ui.allocate_exact_size(galley.size(), egui::Sense::hover());
                    let painter = ui.painter();
                    emoji.paint_galley(painter, rect.min, galley.clone(), size, p.ink, shown);
                    // the sender's picture (or the object cube) in the room
                    // left before its name
                    if let Some((at, who)) = sender {
                        let side = pic_side(size);
                        // at the left of the name, whatever its direction
                        let c = visual.left_edge(name.clone().unwrap_or(at..at)).translate(rect.min.to_vec2());
                        let r = egui::Rect::from_center_size(egui::pos2(c.min.x - 2.0 - side * 0.5, c.center().y), egui::vec2(side, side));
                        bubble_sender(painter, p, pics, wanted_pics, r, &who, line, shown);
                    }
                    // the islands' pills: the sender's name acts like the
                    // conversations' (the Legacy Viewer's toast links it)
                    if pills
                        && let Some(range) = name
                        && let Some(r) = visual.range_rects(rect.min, range).first().copied()
                    {
                        names.push((r, line));
                    }
                    let col = color_for(line.kind, p).gamma_multiply(shown);
                    line_extras(ui, p, world, &visual, rect.min, size, shown, badges, line_links, col, &mut links);
                });
            let rect = align_line(ui, right, start, bubble.response.rect, &mut links[link0..], &mut names[name0..]);
            if glass && let Some(slot) = slot {
                ui.painter().set(
                    slot,
                    aurora_render::glass_panel_faded(rect, f32::from(radius.nw), tint, alpha * console_blur),
                );
            }
            ui.add_space(gap);
        }
    });
    for (k, (rect, link, col)) in links.iter().enumerate() {
        bubble_link(ctx, p, world, k, rect.translate(shift), link, *col);
    }
    for (k, (rect, line)) in names.into_iter().enumerate() {
        bubble_sender_link(ctx, p, world, k, rect.translate(shift), line);
    }
}

/// The direction of a chat line: from the left when it starts with its
/// sender's name `from` (the picture before it), the display name isolated
/// so that an Arabic message does not carry it to the right end, and the
/// username of a complete name ("ذئب بنفسجي (glyph1)") left after it; else
/// that of its first letter.
fn bidi_base(name: &Option<std::ops::Range<usize>>, from: &str) -> super::bidi::Base {
    let Some(range) = name else {
        return super::bidi::Base::Auto;
    };
    // a username is Latin: " (glyph1)" at the end is not the display name's
    let display = match from.strip_suffix(')').and_then(|f| f.rfind(" (").map(|i| (i, &f[i + 2..]))) {
        Some((i, username)) if username.is_ascii() => from[..i].chars().count(),
        _ => from.chars().count(),
    };
    super::bidi::Base::Sender(range.start..range.start + display.min(range.len()))
}

/// What a laid-out chat line carries besides its text: the badge of each
/// link painted over its invisible glyph, the regions of the places shown
/// asked when unknown, and each link's rects (`links`), for their click
/// areas (`bubble_link`). Shared by the pills and the cards (`console.rs`).
#[allow(clippy::too_many_arguments)]
fn line_extras(
    ui: &egui::Ui,
    p: &Palette,
    world: &World,
    visual: &super::bidi::Visual,
    origin: egui::Pos2,
    size: f32,
    alpha: f32,
    badges: Vec<(usize, LinkBadge)>,
    line_links: Vec<(std::ops::Range<usize>, Link)>,
    col: Color32,
    links: &mut Vec<(egui::Rect, Link, Color32)>,
) {
    let painter = ui.painter();
    for (at, badge) in badges {
        let Some(g) = visual.range_rects(origin, at..at + 1).first().copied() else {
            continue;
        };
        let b = egui::Rect::from_center_size(g.center(), egui::vec2(size, size));
        match badge {
            LinkBadge::Web(url, says) => paint_link_badge(painter, p, b, &url, says.as_deref(), alpha),
            LinkBadge::Rating(access) => {
                let mut faded = painter.clone();
                faded.multiply_opacity(alpha);
                let name = super::bars::maturity_name(access);
                let radius = super::widgets::inner_radius(ui.visuals());
                super::widgets::paint_maturity_badge(&faded, p, name, b.shrink(1.0), radius);
            }
            LinkBadge::Action(action) => {
                let k = super::colors::get();
                action.paint(painter, b, super::colors::text(k.chat_slurl).gamma_multiply(alpha));
            }
        }
    }
    for (_, link) in &line_links {
        if let Link::Place(_, place) = link
            && place.location.grid.is_none()
        {
            super::widgets::region_rating(ui.ctx(), &world.map.ratings, &place.location.region);
        }
    }
    for (range, link) in line_links {
        for r in visual.range_rects(origin, range) {
            links.push((r, link.clone(), col));
        }
    }
}

/// `AURORA_DEMO_BARS=chatname`: a click on a resident's name in the pills
/// at frame 700 (its profile opens); `AURORA_DEMO_CONV_MENU`'s right click
/// on a conversation of the list (`conv_menu`); `AURORA_DEMO_CONV_GIVE`'s
/// inventory carried to an IM (`workspace`); `AURORA_DEMO_GIFS=menu`'s
/// right click on the GIF button (`gif_picker`).
pub fn demo_events(ctx: &egui::Context, frame: u64) -> Vec<egui::Event> {
    let docking = docking::demo_events(ctx, frame);
    if !docking.is_empty() {
        return docking;
    }
    let line_menu = line_menu::demo_events(ctx, frame);
    if !line_menu.is_empty() {
        return line_menu;
    }
    let moderate = moderation::demo_events(ctx, frame);
    if !moderate.is_empty() {
        return moderate;
    }
    let preview = previews::demo_events(ctx, frame);
    if !preview.is_empty() {
        return preview;
    }
    let reorder = reorder::demo_events(ctx, frame);
    if !reorder.is_empty() {
        return reorder;
    }
    let give = workspace::give_demo_events(ctx, frame);
    if !give.is_empty() {
        return give;
    }
    let menu = conv_menu::demo_events(ctx, frame);
    if !menu.is_empty() {
        return menu;
    }
    let gif_menu = gif_picker::demo_events(ctx, frame);
    if !gif_menu.is_empty() {
        return gif_menu;
    }
    if !super::bars::demo::get().click_name || !(700..=701).contains(&frame) {
        return Vec::new();
    }
    let Some(r) = ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("chat_toast_demo_name"))) else {
        return Vec::new();
    };
    let pos = r.center();
    let mut events = vec![egui::Event::PointerMoved(pos)];
    events.push(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: frame == 700,
        modifiers: Default::default(),
    });
    events
}

/// Who a chat line's sender name leads to: a resident, an object, or no
/// one (a notice, a line without its source).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SenderLink {
    Resident(uuid::Uuid),
    Object(uuid::Uuid),
}

fn sender_link(world: &World, line: &crate::world::ChatLine) -> Option<SenderLink> {
    let id = if line.kind.is_own() { world.agent_id } else { line.source };
    match line.kind {
        // (the stand-in of a hidden speaker is plain text)
        _ if id.is_nil() || line.kind.is_notice() || line.anonymous() => None,
        ChatKind::Object(_) | ChatKind::ObjectIm => Some(SenderLink::Object(id)),
        _ => Some(SenderLink::Resident(id)),
    }
}

/// The sender's name of a pill: a click shows the resident's profile (the
/// one chosen in the preferences) or inspects the object, a right click
/// offers the conversations' sender menu, or the object's. Firestorm's
/// toast links the name the same way (LLViewerChat::getSenderSLURL: the
/// agent's `about`, an object's `objectim`). The hand over it says so,
/// nothing else changes (the human's choice).
fn bubble_sender_link(ctx: &egui::Context, p: &Palette, world: &World, k: usize, rect: egui::Rect, line: &crate::world::ChatLine) {
    let Some(target) = sender_link(world, line) else { return };
    // AURORA_DEMO_BARS=chatname: the newest resident's name is clicked
    if matches!(target, SenderLink::Resident(_)) && super::bars::demo::get().click_name {
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("chat_toast_demo_name"), rect));
    }
    let id = egui::Id::unique(("chat_toast_sender", k));
    // The toast's glass lets clicks through, but the name is a link of its
    // own: keep its press from also reaching the world behind the toast.
    super::widgets::solid_background(ctx, id);
    egui::Area::new(id)
        .fixed_pos(rect.min)
        .order(egui::Order::Background)
        .show(ctx, |ui| {
            let (_, resp) = ui.allocate_exact_size(rect.size(), egui::Sense::click());
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            match target {
                SenderLink::Resident(id) => {
                    line_name_menu(&resp, p, world, id, line_names(world, &line.kind), line, None);
                    if resp.clicked() {
                        super::profile::request_open_in(ui.ctx(), line_names(world, &line.kind), id);
                    }
                }
                SenderLink::Object(_) => object_sender(&resp, p, world, line),
            }
        });
}

/// The object a line can be inspected or blocked by: what it said, and its
/// IMs, which carry its id in their session id (IM_FROM_TASK).
pub(super) fn line_object(line: &crate::world::ChatLine) -> Option<uuid::Uuid> {
    (matches!(line.kind, ChatKind::Object(_) | ChatKind::ObjectIm) && !line.source.is_nil()).then_some(line.source)
}

/// The inspector of a line's object: the line's own origin, its name alone
/// when none was kept.
fn object_inspect(world: &World, line: &crate::world::ChatLine) -> CtxAction {
    CtxAction::AppLink(crate::slapp::AppLink::ObjectIm(world.chat_object(line).cloned().unwrap_or_else(
        || crate::slapp::RemoteObject {
            id: line.source,
            name: line.from.clone(),
            owner: uuid::Uuid::nil(),
            group_owned: false,
            owner_hidden: false,
            slurl: String::new(),
        },
    )))
}

/// The rows of an object's menu: inspect, ignore (the Block of
/// menu_object_icon.xml and menu_url_objectim.xml).
fn object_menu(ui: &mut egui::Ui, p: &Palette, world: &World, line: &crate::world::ChatLine) {
    let id = line.source;
    if super::menu::item(ui, p, "zoom-scan-filled", aurora_i18n::tr!("ui-context-inspect-2")) {
        super::context::request(ui.ctx(), object_inspect(world, line));
    }
    let (icon, label) = if world.object_block_entry(&id).is_some() {
        ("circle-check-filled", aurora_i18n::tr!("common-unblock"))
    } else {
        ("ban", aurora_i18n::tr!("common-block"))
    };
    if super::menu::item(ui, p, icon, label) {
        super::context::request(
            ui.ctx(),
            CtxAction::ToggleBlockObject {
                id,
                name: line.from.clone(),
            },
        );
    }
}

/// The menu of a line's sender, a resident's or an object's.
pub(super) fn sender_menu(ui: &mut egui::Ui, p: &Palette, world: &World, id: uuid::Uuid, scope: NameScope, line: &crate::world::ChatLine) {
    if line_object(line) == Some(id) {
        object_menu(ui, p, world, line);
    } else {
        super::context::chat_sender_menu(ui, p, world, id, scope, line);
    }
}

/// An object's name in a line: a click inspects it, a right click offers
/// to inspect or to ignore it (the Legacy Viewer's objectim link of the name,
/// LLViewerChat::getSenderSLURL).
fn object_sender(resp: &egui::Response, p: &Palette, world: &World, line: &crate::world::ChatLine) {
    super::menu::context_menu(resp, p, |ui| object_menu(ui, p, world, line));
    if resp.clicked() {
        super::context::request(&resp.ctx, object_inspect(world, line));
    }
}

/// The name or the cube of a full-size line from an object: `object_sender`,
/// in the transcript's own menu where it has one.
pub(super) fn line_object_sender(r: egui::Response, p: &Palette, world: &World, line: &crate::world::ChatLine, menu: Option<egui::Id>) {
    let Some(id) = line_object(line) else { return };
    line_menu::demo_mark_object(&r);
    let r = r.on_hover_cursor(egui::CursorIcon::PointingHand);
    if let Some(menu) = menu {
        line_menu::sender(&r, menu, id, line);
        if r.clicked() {
            super::context::request(&r.ctx, object_inspect(world, line));
        }
    } else {
        object_sender(&r, p, world, line);
    }
}

/// Screen rects of a char range of a laid-out text, one per row.
pub(crate) fn range_rects(galley: &egui::Galley, origin: egui::Pos2, range: std::ops::Range<usize>) -> Vec<egui::Rect> {
    use egui::text::CCursor;
    let mut out: Vec<egui::Rect> = Vec::new();
    for i in range {
        let mut a = galley.pos_from_cursor(CCursor::new(i));
        let b = galley.pos_from_cursor(CCursor::new(i + 1));
        // the first char of a wrapped row: a cursor at a row break reads as
        // the end of the previous row, the char starts its own row
        if (a.min.y - b.min.y).abs() > 0.5 {
            let Some(row) = galley.rows.iter().find(|r| r.rect().y_range().contains(b.center().y)) else {
                continue;
            };
            a = egui::Rect::from_min_max(egui::pos2(row.pos.x, b.min.y), b.max);
        }
        let r = egui::Rect::from_min_max(a.min, egui::pos2(b.min.x, a.max.y)).translate(origin.to_vec2());
        match out.last_mut() {
            Some(last) if (last.min.y - r.min.y).abs() < 0.5 => *last = last.union(r),
            _ => out.push(r),
        }
    }
    out
}

/// A link of a chat bubble. The bubbles let clicks through to the world
/// (Firestorm's console is read-only), so each link gets its own small
/// clickable area, as the links of Firestorm's chat toasts are
/// (LLFloaterIMNearbyChatToastPanel::handleMouseUp): same actions and
/// right-click menus as in the conversation window.
fn bubble_link(ctx: &egui::Context, p: &Palette, world: &World, k: usize, rect: egui::Rect, link: &Link, col: Color32) {
    let id = egui::Id::unique(("chat_toast_link", k));
    // As the sender's name above: the link is its own click target, not a
    // way for the same press to reach the world through the toast's glass.
    super::widgets::solid_background(ctx, id);
    egui::Area::new(id)
        .fixed_pos(rect.min)
        .order(egui::Order::Background)
        .show(ctx, |ui| {
            let (r, resp) = ui.allocate_exact_size(rect.size(), egui::Sense::click());
            if resp.hovered() {
                ui.painter().hline(r.x_range(), r.bottom() - 1.0, egui::Stroke::new(1.0, col));
            }
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            match link {
                Link::Url(u) => {
                    if resp.on_hover_text(format!("{}\n{u}", link_badge_look(p, u, None).2)).clicked() {
                        open_web_link(ui.ctx(), u);
                    }
                }
                Link::OtherSite { url, says } => {
                    let tip = format!("{}\n{url}", link_badge_look(p, url, Some(says)).2);
                    if resp.on_hover_text(tip).clicked() {
                        open_named_link(ui.ctx(), url, Some(says));
                    }
                }
                Link::Place(u, place) => {
                    place_menu(&resp, p, u, place);
                    let tip = if place.teleport {
                        aurora_i18n::tr!("ui-chat-click-to-teleport-to-this-place")
                    } else {
                        aurora_i18n::tr!("ui-chat-click-to-learn-more-about-this-place")
                    };
                    if resp.on_hover_text(format!("{tip}\n{u}")).clicked() {
                        let l = &place.location;
                        super::context::request(
                            ui.ctx(),
                            if place.teleport {
                                CtxAction::TeleportToPlace(l.target(), l.pos)
                            } else {
                                CtxAction::ShowPlaceInfo(l.target(), l.pos)
                            },
                        );
                    }
                }
                Link::Agent(id) => {
                    name_menu(&resp, p, world, *id, NameScope::World);
                    if resp.on_hover_text(aurora_i18n::tr!("common-view-profile")).clicked() {
                        super::profile::request_open(ui.ctx(), *id);
                    }
                }
                Link::App(u, app) => {
                    // the bubble's label is the menu's "copy name" (the text
                    // of the line was rewritten before its links were read,
                    // `line_job`: the address is taken as it stands)
                    let label = app_links::label(world, TextScope::verbatim(NameScope::World), &mut HashSet::new(), u, app);
                    app_links::menu(&resp, p, world, u, app, &label);
                    if resp.on_hover_text(app_links::tooltip(app)).clicked() {
                        super::context::request(ui.ctx(), CtxAction::AppLink(app.clone()));
                    }
                }
            }
        });
}

/// The "Nearby chat" input bar; returns a message to send.
pub fn bar(ui: &mut egui::Ui, p: &Palette, st: &mut ChatUi, gestures: &crate::gestures::Manager, width: f32) -> Option<OutgoingChat> {
    ui.label(RichText::new(aurora_i18n::tr!("common-nearby-chat")).size(12.0).color(p.muted));
    bar_input(ui, p, st, gestures, None, width, |edit| edit.desired_width(width))
}

/// `build`, then the chat field's id (the app gives it the keyboard).
fn identified(build: impl FnOnce(egui::TextEdit<'_>) -> egui::TextEdit<'_>) -> impl FnOnce(egui::TextEdit<'_>) -> egui::TextEdit<'_> {
    move |edit| build(edit.id(bar_input_id()))
}

/// The id of the local chat's field (`bar_input`).
pub(crate) fn bar_input_id() -> egui::Id {
    egui::Id::unique("nearby_chat_input")
}

/// The nearby chat bar's selector, separate from the workspace field.
pub(crate) fn bar_channel_id() -> egui::Id {
    bar_input_id().with("channel")
}

/// The text cursor of a field after the last character: the keyboard given
/// to a field that holds a draft, or the letter that started the chat.
pub(crate) fn cursor_to_end(ctx: &egui::Context, id: egui::Id, text: &str) {
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    let end = egui::text::CCursor::new(text.chars().count());
    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
    egui::TextEdit::store_state(ctx, id, state);
}

/// The local chat's field, the Legacy Viewer's chat bar (LLFloaterIMNearbyChat):
/// Enter says, the Shout and Whisper keys (`shortcuts.rs`, none by
/// default) shout and whisper, Alt+Enter sends ((OOC)), `/channel` and the
/// gestures' completion. With `keep_focus` (CloseChatOnReturn off,
/// FSNearbyChatControl::autohide), Enter on an empty field leaves the
/// keyboard there; without it, that Enter returns to movement. A second
/// Enter in the same pass takes the bar back. Shared by the full-width bar
/// and the chat island (`bars/dock.rs`), which draws its own frame (`build`
/// dresses the field) and shows emoji pictures.
pub(crate) fn bar_input(
    ui: &mut egui::Ui,
    p: &Palette,
    st: &mut ChatUi,
    gestures: &crate::gestures::Manager,
    emoji: Option<&mut super::emoji::Emoji>,
    width: f32,
    build: impl FnOnce(egui::TextEdit<'_>) -> egui::TextEdit<'_>,
) -> Option<OutgoingChat> {
    let mut out = None;
    let show_channel = st.show_channel;
    let channel_width = if show_channel { channel::RESERVED_WIDTH } else { 0.0 };
    let field_width = (width - channel_width).max(40.0);
    // the shortcuts (Enter, Ctrl / Shift + Enter, /channel) are a tooltip:
    // written in the empty field they crowded the bar (the human's request)
    let build = identified(|edit| build(edit).desired_width(field_width));
    let mut emoji = emoji;
    let mut send = BarSend::default();
    let output = ui
        .horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let deferred = std::mem::take(&mut st.deferred_bar_input);
            if !deferred.is_empty() && ui.memory(|m| m.has_focus(bar_input_id())) {
                ui.input_mut(|i| {
                    i.events.splice(0..0, deferred);
                });
            }
            input::prepare(ui, bar_input_id(), true);
            let recalled = st.input_history.entry(None).or_default().recall(ui, bar_input_id(), &mut st.input);
            let nav = super::emoji::codes::keys(ui, bar_input_id());
            let suggest_nav = if nav.is_none() { suggest::keys(ui, bar_input_id()) } else { None };
            if !st.focus_request && ui.memory(|m| m.has_focus(bar_input_id())) {
                send = bar_send(ui, st.keep_focus, &mut st.deferred_bar_input);
                if !st.deferred_bar_input.is_empty() {
                    ui.ctx().request_repaint();
                }
            }
            let minimum = ui.spacing().interact_size.y;
            let mut output = input::show(ui, emoji.as_deref_mut(), bar_input_id(), &mut st.input, field_width, minimum, build);
            if recalled {
                output.response.mark_changed();
            }
            super::emoji::codes::after(ui, p, emoji, &mut output, &mut st.input, nav);
            super::spelling::field(ui, p, &mut output, &mut st.input, true);
            suggest::after(
                ui,
                p,
                &mut output,
                &mut st.input,
                suggest_nav,
                &mut st.suggest,
                suggest::Scope::Nearby(gestures),
            );
            st.bar_channel_open = show_channel && channel::show(ui, p, &mut st.chat_channel, bar_channel_id());
            output
        })
        .inner;
    let resp = output.response.response.on_hover_ui(|ui| {
        ui.label(shortcuts::tip(&shortcuts::get(ui.ctx()), true, true));
    });
    // the Enter that asked for the keyboard (start_chat) is not one typed
    // in the field: taken as Enter on an empty bar, it handed the keyboard
    // straight back to the world
    let focusing = std::mem::take(&mut st.focus_request);
    if focusing {
        // Enter or a letter key shows a bar put away (showDefaultChatBar(true))
        st.bar_hidden = false;
        st.typing_dismissed = false;
        resp.request_focus();
        // FSNearbyChat::showDefaultChatBar only moves the caret after
        // inserting `/` into an empty field; a draft keeps its position.
        if !std::mem::take(&mut st.gesture_keep_cursor) {
            cursor_to_end(ui.ctx(), resp.id, &st.input);
        }
    }
    st.has_focus = resp.has_focus();
    // Completion lists have already handled their own Escape and restored focus.
    if resp.lost_focus()
        && ui.input(|i| {
            i.events.iter().any(
                |event| matches!(event, egui::Event::Key { key: egui::Key::Escape, pressed: true, modifiers, .. } if modifiers.is_none()),
            )
        })
    {
        st.dismiss_typing_bar(ui.ctx());
    }
    if resp.gained_focus() {
        st.last_field = ChatField::Bar;
    }
    let enter = send.first.is_some();
    // Enter, even on an empty bar, ends the typing (sendChat → stopTyping)
    let said = typing::says_aloud(&st.input, st.type_during_emote, st.colon_emote) && st.selector_channel().unwrap_or(0) == 0;
    st.local_field(&resp, said, enter);
    if let Some(key) = send.first {
        let body = std::mem::replace(&mut st.input, send.next_draft);
        cursor_to_end(ui.ctx(), resp.id, &st.input);
        if !body.trim().is_empty() {
            st.last_field = ChatField::Bar;
            st.input_history.entry(None).or_default().record(bar_input_id(), &body);
            let mut text = st.suggest.expand(None, body.trim());
            if key == SendKey::Ooc {
                text = ooc(&text);
            }
            out = Some(channel::resolve(&text, st.selector_channel(), key.chat_type(ChatType::Normal)));
            // CloseChatOnReturn off keeps the keyboard. A second Enter in
            // this pass is start-chat even when that preference is off
            // (the bar was let go by the first Enter).
            if st.keep_focus || send.another {
                if !resp.has_focus() {
                    st.focus_request = true;
                }
            } else {
                resp.surrender_focus();
            }
        } else if st.keep_focus {
            // FSNearbyChatControl::autohide(true) calls setFocus(false)
            // only when CloseChatOnReturn is on. Escape and a click in
            // the world still leave.
        } else {
            resp.surrender_focus();
            if send.another {
                st.focus_request = true;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn page_keys_scroll_only_the_focused_conversation() {
        use egui::{Id, Key, Modifiers, RawInput, ScrollArea, Sense};

        let ctx = egui::Context::default();
        let transcript = Id::unique("transcript");
        let composer = Id::unique(("conv_input", Option::<uuid::Uuid>::None));
        let elsewhere = Id::unique(("conv_input", Some(uuid::Uuid::from_u128(1))));
        let drafting = std::cell::Cell::new(false);
        let frame_with_events = |focus, events: Vec<egui::Event>, focused, correction: f32, height| {
            let mut offset = 0.0;
            let mut output = ctx.run_ui(
                RawInput {
                    events,
                    focused,
                    ..Default::default()
                },
                |ui| {
                    ui.memory_mut(|m| m.request_focus(focus));
                    let out = ScrollArea::vertical()
                        .stick_to_bottom(true)
                        .animated(false)
                        .max_height(height)
                        .min_scrolled_height(height)
                        .show_viewport(ui, |ui, viewport| {
                            let (_, rect) = ui.allocate_space(egui::vec2(50.0, 500.0));
                            let response = ui.interact(rect, transcript, Sense::click_and_drag());
                            ui.scroll_with_delta(egui::vec2(0.0, -correction));
                            super::navigate_transcript(
                                ui,
                                &response,
                                None,
                                drafting.get(),
                                viewport.translate(egui::vec2(0.0, correction)),
                            );
                        });
                    offset = out.state.unclamped_offset().y;
                },
            );
            output.textures_delta.clear();
            offset
        };
        let frame_with_correction = |focus, keys: &[Key], modifiers, focused, correction: f32, height| {
            let events = keys.iter().map(|&key| transcript_key(key, modifiers)).collect();
            frame_with_events(focus, events, focused, correction, height)
        };
        let frame = |focus, keys: &[Key], modifiers, focused| frame_with_correction(focus, keys, modifiers, focused, 0.0, 100.0);
        let end = frame(transcript, &[], Modifiers::NONE, true);
        assert!(end > 100.0);
        let older = frame(transcript, &[Key::PageDown, Key::PageUp], Modifiers::NONE, true);
        assert!((end - older - 90.0).abs() < 0.1);
        assert_eq!(frame(elsewhere, &[Key::PageUp, Key::Home], Modifiers::NONE, true), older);
        assert_eq!(frame(composer, &[Key::PageUp, Key::Home], Modifiers::SHIFT, true), older);
        assert_eq!(frame(composer, &[Key::PageUp, Key::Home], Modifiers::NONE, false), older);
        assert_eq!(frame(composer, &[Key::PageDown], Modifiers::NONE, true), end);
        assert_eq!(frame(composer, &[Key::Home], Modifiers::NONE, true), 0.0);
        assert_eq!(frame(transcript, &[Key::PageUp, Key::PageDown], Modifiers::NONE, true), 90.0);
        assert_eq!(frame(transcript, &[Key::End, Key::PageUp], Modifiers::NONE, true), older);
        assert_eq!(frame(composer, &[Key::End], Modifiers::NONE, true), end);
        // a draft keeps Home and End for the field's caret, not the page keys
        drafting.set(true);
        assert_eq!(frame(composer, &[Key::Home], Modifiers::NONE, true), end);
        assert_eq!(frame(composer, &[Key::PageUp], Modifiers::NONE, true), older);
        assert_eq!(frame(composer, &[Key::End], Modifiers::NONE, true), older);
        assert_eq!(frame(transcript, &[Key::Home], Modifiers::NONE, true), 0.0);
        assert_eq!(frame(composer, &[Key::PageDown], Modifiers::NONE, true), 90.0);
        // Enter on the lines hands the keyboard to the field, draft and all
        let key = |key| transcript_key(key, Modifiers::NONE);
        let entered = vec![key(Key::Enter), key(Key::Home)];
        let kept = frame(composer, &[], Modifiers::NONE, true);
        assert_eq!(frame_with_events(transcript, entered, true, 0.0, 100.0), kept);
        drafting.set(false);
        assert_eq!(frame(composer, &[Key::End], Modifiers::NONE, true), end);
        // so does text typed on them, which starts a draft
        let typed = vec![key(Key::PageUp), egui::Event::Text("x".into()), key(Key::Home)];
        assert_eq!(frame_with_events(transcript, typed, true, 0.0, 100.0), older);
        assert_eq!(frame(composer, &[Key::End], Modifiers::NONE, true), end);
        // Page Up bound to a chat shortcut stays the field's, and still
        // scrolls from the lines
        let mut bound = crate::keybinds::KeyBindings::default();
        let page_up = crate::keybinds::Input::key(winit::keyboard::KeyCode::PageUp);
        bound.set(
            crate::keybinds::Action::ChatHistoryPrevious,
            0,
            Some(crate::keybinds::Binding::captured(page_up, Default::default())),
        );
        super::shortcuts::publish(&ctx, &bound);
        assert_eq!(frame(composer, &[Key::PageUp], Modifiers::NONE, true), end);
        assert_eq!(frame(transcript, &[Key::PageUp], Modifiers::NONE, true), older);
        assert_eq!(
            frame_with_correction(composer, &[Key::Home], Modifiers::NONE, true, 30.0, 100.0),
            0.0
        );
        assert_eq!(
            frame_with_correction(composer, &[Key::End], Modifiers::NONE, true, -30.0, 100.0),
            end
        );
        assert_eq!(
            frame_with_correction(composer, &[Key::Home, Key::PageDown], Modifiers::NONE, true, 0.0, 12.0),
            6.0
        );
        // a click after them in the same frame: Home stays the field's
        assert_eq!(frame(composer, &[Key::End], Modifiers::NONE, true), end);
        let clicked = vec![
            egui::Event::Text("x".into()),
            key(Key::Home),
            egui::Event::PointerButton {
                pos: egui::pos2(500.0, 500.0),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ];
        assert_eq!(frame_with_events(composer, clicked, true, 0.0, 100.0), end);
    }

    fn transcript_key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            modifiers,
            physical_key: None,
            pressed: true,
            repeat: false,
        }
    }

    #[test]
    fn transcript_keys_follow_click_order() {
        use egui::{Context, Event, Id, Key, Modifiers, PointerButton, RawInput, ScrollArea, Sense, TextEdit};

        let ctx = Context::default();
        super::super::click_away_focus::install(&ctx);
        let composer = Id::unique(("conv_input", Option::<uuid::Uuid>::None));
        let other = Id::unique("other_editor");
        let mut draft = String::new();
        let mut outside = String::new();
        let mut frame = |events, seed_focus| {
            let mut offset = 0.0;
            let mut other_pos = egui::Pos2::ZERO;
            let mut output = ctx.run_ui(
                RawInput {
                    events,
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    let out = ScrollArea::vertical()
                        .stick_to_bottom(true)
                        .animated(false)
                        .max_height(100.0)
                        .show_viewport(ui, |ui, viewport| {
                            let (_, rect) = ui.allocate_space(egui::vec2(50.0, 500.0));
                            let response = ui.interact(rect, Id::unique("test_transcript"), Sense::click_and_drag());
                            super::navigate_transcript(ui, &response, None, false, viewport);
                        });
                    offset = out.state.unclamped_offset().y;
                    let input = ui.add(TextEdit::singleline(&mut draft).id(composer));
                    if seed_focus {
                        input.request_focus();
                    }
                    other_pos = ui.add(TextEdit::singleline(&mut outside).id(other)).rect.center();
                },
            );
            output.textures_delta.clear();
            (offset, other_pos)
        };
        frame(vec![], true);
        let (before, pos) = frame(vec![], false);
        let click = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let page_up = || transcript_key(Key::PageUp, Modifiers::NONE);
        assert_eq!(
            frame(vec![Event::PointerMoved(pos), click(true), click(false), page_up()], false).0,
            before
        );
        assert!(ctx.memory(|m| m.has_focus(other)));

        frame(vec![], true);
        let after = frame(vec![page_up(), click(true), click(false)], false).0;
        assert_eq!(after, before - 90.0);
        assert!(ctx.memory(|m| m.has_focus(other)));
    }

    #[test]
    fn alt_enter_alone_sends_ooc_before_the_channel_is_read() {
        let send_with = |keys: &super::shortcuts::ChatKeys, modifiers: egui::Modifiers| {
            let mut input = egui::InputState::default();
            input.events.push(egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            });
            super::send_enter(&input, keys)
        };
        let keys = super::shortcuts::ChatKeys::of(&crate::keybinds::KeyBindings::default());
        let send = |modifiers| send_with(&keys, modifiers);
        let alt = egui::Modifiers::ALT;
        assert_eq!(send(alt), Some(super::SendKey::Ooc));
        // AltGr (Ctrl+Alt) and other Alt chords stay unclaimed
        assert_eq!(send(alt | egui::Modifiers::CTRL), None);
        assert_eq!(send(alt | egui::Modifiers::SHIFT), None);
        // no Shout key by default: Ctrl+Enter sends at the volume chosen
        assert_eq!(send(egui::Modifiers::CTRL), Some(super::SendKey::Normal));
        let shout = super::shortcuts::ChatKeys::of(&super::shortcuts::ctrl_enter_shout());
        assert_eq!(send_with(&shout, egui::Modifiers::CTRL), Some(super::SendKey::Shout));
        assert_eq!(send_with(&shout, alt), Some(super::SendKey::Ooc));
        assert_eq!(send(egui::Modifiers::NONE), Some(super::SendKey::Normal));
        assert_eq!(super::ooc("brb"), "(( brb ))");
        assert_eq!(super::ooc(""), "");
        // like the Legacy Viewer, a channel typed after Alt+Enter stays text on channel 0
        assert_eq!(super::parse_channel(&super::ooc("/5 hi")), (0, "(( /5 hi ))".into()));
    }

    #[test]
    fn nearby_world_typing_targets_the_field_that_will_be_drawn() {
        assert_eq!(nearby_typing_target(true, false), NearbyTypingTarget::Detached);
        assert_eq!(nearby_typing_target(true, true), NearbyTypingTarget::Detached);
        assert_eq!(nearby_typing_target(false, true), NearbyTypingTarget::Main);
        assert_eq!(nearby_typing_target(false, false), NearbyTypingTarget::ChatBar);
    }

    #[test]
    fn world_typing_focuses_detached_nearby_without_changing_main_im() {
        let ctx = egui::Context::default();
        let mut chat = ChatUi::default();
        let im = uuid::Uuid::from_u128(0x2753);
        chat.selected = Some(im);
        chat.draft_mut(Some(im)).push_str("untouched");
        chat.popped.pop_out(None, false, false, false);
        chat.start_nearby_with(&ctx, true, "x");
        assert_eq!(chat.draft_mut(None), "x");
        assert_eq!(chat.draft_mut(Some(im)), "untouched");
        assert!(!chat.conv_focus_request, "main IM must not receive focus");
        assert!(chat.popped.focus_requested(None));
        chat.start_nearby_with(&ctx, false, "y");
        assert_eq!(chat.draft_mut(None), "xy", "later frame keeps typing in Nearby");
        assert_eq!(chat.draft_mut(Some(im)), "untouched");
    }

    use super::*;

    /// Enter from the world: the chat bar, unless "Enter returns to the
    /// last chat field used" sends it back to the conversation last talked
    /// in while its window is open and the conversation still exists.
    #[test]
    fn enter_returns_to_the_last_chat_field_used_only_when_asked_and_open() {
        let ctx = egui::Context::default();
        let group = uuid::Uuid::from_u128(7);
        let gone = uuid::Uuid::from_u128(8);
        let exists = |id: &uuid::Uuid| *id == group;
        let fresh = |last: ChatField, on: bool| ChatUi {
            last_field: last,
            enter_last_field: on,
            ..ChatUi::default()
        };
        // off: always the chat bar
        let mut st = fresh(ChatField::Conversation(Some(group)), false);
        st.start_chat(&ctx, true, exists);
        assert!(st.focus_request && !st.conv_focus_request);
        // on, last talked in the group, Conversations open: its tab
        let mut st = fresh(ChatField::Conversation(Some(group)), true);
        st.start_chat(&ctx, true, exists);
        assert!(!st.focus_request && st.conv_focus_request && st.selected == Some(group));
        // the nearby chat in Conversations
        let mut st = fresh(ChatField::Conversation(None), true);
        st.selected = Some(group);
        st.start_chat(&ctx, true, exists);
        assert!(st.conv_focus_request && st.selected.is_none());
        // Conversations closed, the conversation gone, or the bar last: the bar
        for (last, open) in [
            (ChatField::Conversation(Some(group)), false),
            (ChatField::Conversation(Some(gone)), true),
            (ChatField::Bar, true),
        ] {
            let mut st = fresh(last, true);
            st.start_chat(&ctx, open, exists);
            assert!(st.focus_request && !st.conv_focus_request, "{last:?} open {open}");
        }
        // a conversation in its own window: raised there while shown, the
        // bar once it is put away
        let mut st = fresh(ChatField::Conversation(Some(group)), true);
        st.popped.pop_out(Some(group), false, false, false);
        st.start_chat(&ctx, true, exists);
        assert!(!st.focus_request && !st.conv_focus_request && st.selected.is_none());
        let minimized = egui::Id::unique((popout::floater_id(Some(group)), "minimized"));
        ctx.data_mut(|d| d.insert_persisted(minimized, true));
        st.start_chat(&ctx, true, exists);
        assert!(
            st.focus_request && !st.conv_focus_request && st.selected.is_none(),
            "a minimized IM stays put"
        );
        st.focus_request = false;
        ctx.data_mut(|d| d.insert_persisted(minimized, false));
        st.popped.set_hidden(Some(group), true);
        st.start_chat(&ctx, true, exists);
        assert!(st.focus_request);
    }

    /// Sending from a conversation's field is remembered, the chat bar too.
    #[test]
    fn the_last_field_follows_where_a_message_was_sent() {
        let mut st = ChatUi::default();
        assert_eq!(st.last_field, ChatField::Bar);
        st.used_conversation(Some(uuid::Uuid::from_u128(3)));
        assert_eq!(st.last_field, ChatField::Conversation(Some(uuid::Uuid::from_u128(3))));
        st.used_conversation(None);
        assert_eq!(st.last_field, ChatField::Conversation(None));
    }

    /// Enter in a conversation's field. By default, like the Legacy
    /// Viewer's nearby chat window: an empty Enter keeps the keyboard, a
    /// message lets it go in the nearby chat only without "Keep the chat bar
    /// active". "Enter toggles typing" gives every conversation the chat
    /// bar's rule. The Send button always keeps it.
    #[test]
    fn enter_in_a_conversation_returns_to_the_world_by_its_rule() {
        use super::compose::returns_to_world;
        // (local, toggles, keep_focus, sent, send_clicked) -> back to the world
        for local in [true, false] {
            for keep in [true, false] {
                assert!(
                    !returns_to_world(local, false, keep, false, false),
                    "an empty Enter keeps it by default"
                );
                assert!(returns_to_world(local, true, keep, false, false), "an empty Enter toggles it back");
                assert!(!returns_to_world(local, true, keep, true, true), "the Send button keeps it");
            }
            assert!(!returns_to_world(local, true, true, true, false), "kept after sending");
            assert!(returns_to_world(local, true, false, true, false), "let go after sending");
        }
        assert!(returns_to_world(true, false, false, true, false), "nearby: CloseChatOnReturn");
        assert!(!returns_to_world(false, false, false, true, false), "an IM keeps it by default");
    }

    fn nearby(apart: bool, shown: bool, minimized: bool, front: bool, focused: bool, tab_visible: bool) -> NearbyChatView {
        NearbyChatView {
            apart,
            shown,
            minimized,
            front,
            focused,
            tab_visible,
        }
    }

    #[test]
    fn the_chat_bar_button_puts_the_bar_away_and_brings_it_back_with_the_keyboard() {
        use crate::settings::ChatBar;
        for bar_mode in [ChatBar::Always, ChatBar::WhenTyping] {
            let autohide = bar_mode.hides();
            let mut st = ChatUi {
                bar_mode,
                ..Default::default()
            };
            st.input = "draft".into();
            assert!(st.bar_shown(), "autohide {autohide}");
            st.toggle_bar();
            assert!(!st.bar_shown(), "autohide {autohide}: put away, even with a draft");
            assert_eq!(st.input, "draft", "the draft is kept");
            st.toggle_bar();
            assert!(st.bar_shown() && st.focus_request, "autohide {autohide}: back with the keyboard");
            assert!(!st.bar_hidden);
            // Enter or a letter key also brings a hidden bar back
            st.toggle_bar();
            st.focus_request = true;
            assert!(st.bar_shown(), "autohide {autohide}: Enter shows it");
        }
    }

    /// "Conversations window only" (#2696): the bar never shows, whatever
    /// asks for it, and the bars kept in mouselook do not count it in use.
    #[test]
    fn the_chat_bar_never_shows_in_conversations_window_only() {
        let mut st = ChatUi {
            bar_mode: crate::settings::ChatBar::ConversationsOnly,
            ..Default::default()
        };
        st.input = "draft".into();
        st.has_focus = true;
        st.focus_request = true;
        st.bar_hovered = true;
        st.bar_emoji_open = true;
        assert!(!st.bar_shown() && !st.in_use());
        st.toggle_bar();
        assert!(!st.bar_shown());
    }

    /// "Conversations window only": Enter, a letter key, the gesture key
    /// and the toolbar's Chat bar ask for the bar, and the nearby chat's
    /// field answers: the Conversations window opened (closed), expanded
    /// (minimized) or brought forward on the Nearby tab, or the nearby
    /// chat's own window when torn off. The other modes leave the request
    /// to the bar.
    #[test]
    fn enter_opens_the_nearby_tab_of_the_conversations_window_in_conversations_window_only() {
        use crate::settings::ChatBar;
        let group = uuid::Uuid::from_u128(7);
        let exists = |id: &uuid::Uuid| *id == group;
        let window_only = || ChatUi {
            bar_mode: ChatBar::ConversationsOnly,
            ..ChatUi::default()
        };
        let on_nearby = |st: &ChatUi, what: &str| {
            assert!(!st.focus_request, "{what}: not the bar");
            assert!(
                st.conv_focus_request && st.selected.is_none() && !st.contacts && !st.show_profile,
                "{what}"
            );
        };
        // closed, on another tab: opened on Nearby
        let ctx = egui::Context::default();
        let mut st = window_only();
        st.selected = Some(group);
        st.contacts = true;
        st.show_profile = true;
        let mut open = false;
        st.start_chat(&ctx, open, exists);
        st.follow_bar_mode(&ctx, &mut open);
        assert!(open, "closed: opened");
        on_nearby(&st, "closed");
        // minimized: expanded
        let ctx = egui::Context::default();
        let mut st = window_only();
        let mut open = true;
        super::super::widgets::minimize_floater(&ctx, "conversations");
        st.start_chat(&ctx, open, exists);
        st.follow_bar_mode(&ctx, &mut open);
        let expand = egui::Id::unique("conversations").with(super::super::widgets::EXPAND);
        assert!(
            open && ctx.data(|d| d.get_temp::<bool>(expand)) == Some(true),
            "minimized: expanded"
        );
        on_nearby(&st, "minimized");
        // a letter key and the gesture key: what was typed goes along
        let ctx = egui::Context::default();
        let mut st = window_only();
        st.draft_mut(None).push_str("Hi ");
        st.input.push('t');
        st.focus_request = true;
        let mut open = true;
        st.follow_bar_mode(&ctx, &mut open);
        assert_eq!(st.draft_mut(None).as_str(), "Hi t");
        assert!(st.input.is_empty());
        on_nearby(&st, "letter key");
        let mut st = window_only();
        let mods = crate::keybinds::Mods::default();
        let slash = winit::keyboard::Key::Character("/".into());
        let code = winit::keyboard::KeyCode::Slash;
        assert!(st.gesture_key(&ctx, &slash, code, true, mods));
        assert!(st.gesture_key(&ctx, &slash, code, false, mods));
        st.follow_bar_mode(&ctx, &mut open);
        assert_eq!(st.draft_mut(None).as_str(), "/");
        on_nearby(&st, "gesture key");
        // the toolbar's Chat bar
        let mut st = window_only();
        st.toggle_bar();
        st.follow_bar_mode(&ctx, &mut open);
        on_nearby(&st, "Chat bar button");
        // the nearby chat torn off: its own window, the Conversations
        // window left closed
        let mut st = window_only();
        st.popped.pop_out(None, false, false, false);
        st.popped.set_hidden(None, true);
        let mut open = false;
        st.start_chat(&ctx, open, exists);
        st.follow_bar_mode(&ctx, &mut open);
        assert!(!open && !st.focus_request && st.popped.shown(None), "torn off: its window");
        // "Enter returns to the last chat field used" still goes to the group
        let mut st = window_only();
        st.enter_last_field = true;
        st.last_field = ChatField::Conversation(Some(group));
        let mut open = true;
        st.start_chat(&ctx, open, exists);
        st.follow_bar_mode(&ctx, &mut open);
        assert_eq!(st.selected, Some(group), "the last field used");
        // ... but not in a minimized Conversations window (#2436's rule):
        // the window expands on Nearby chat
        let ctx = egui::Context::default();
        let mut st = window_only();
        st.enter_last_field = true;
        st.last_field = ChatField::Conversation(Some(group));
        st.selected = Some(group);
        let mut open = true;
        super::super::widgets::minimize_floater(&ctx, "conversations");
        st.start_chat(&ctx, open, exists);
        st.follow_bar_mode(&ctx, &mut open);
        on_nearby(&st, "last field used, window minimized");

        // A detached, minimized IM also leaves Enter to Nearby chat.
        let ctx = egui::Context::default();
        let mut st = window_only();
        let mut open = false;
        st.enter_last_field = true;
        st.selected = Some(group);
        st.popped.pop_out(Some(group), false, false, false);
        st.last_field = ChatField::Conversation(Some(group));
        let minimized = egui::Id::unique((popout::floater_id(Some(group)), "minimized"));
        ctx.data_mut(|d| d.insert_persisted(minimized, true));
        st.start_chat(&ctx, open, exists);
        st.follow_bar_mode(&ctx, &mut open);
        on_nearby(&st, "last field used, detached IM minimized");
        assert!(ctx.data_mut(|d| d.get_persisted::<bool>(minimized)).unwrap_or(false));
        // the other modes: the bar takes it
        for bar_mode in [ChatBar::Always, ChatBar::WhenTyping] {
            let mut st = ChatUi {
                bar_mode,
                ..ChatUi::default()
            };
            let mut open = false;
            st.start_chat(&ctx, open, exists);
            st.input.push('t');
            st.follow_bar_mode(&ctx, &mut open);
            assert!(
                st.focus_request && st.bar_shown() && !open && !st.conv_focus_request,
                "{bar_mode:?}"
            );
            assert_eq!(st.input, "t");
        }
    }

    /// An empty Enter gives the keyboard back in the nearby field with
    /// "Conversations window only", which takes the chat bar's place;
    /// elsewhere "Enter toggles typing in conversations" decides.
    #[test]
    fn the_nearby_field_toggles_like_the_chat_bar_in_conversations_window_only() {
        use crate::settings::ChatBar;
        for bar_mode in [ChatBar::Always, ChatBar::WhenTyping, ChatBar::ConversationsOnly] {
            for enter_toggles in [false, true] {
                let st = ChatUi {
                    bar_mode,
                    enter_toggles,
                    ..ChatUi::default()
                };
                let window_only = bar_mode == ChatBar::ConversationsOnly;
                assert_eq!(st.enter_toggles_in(true), enter_toggles || window_only, "{bar_mode:?} nearby");
                assert_eq!(st.enter_toggles_in(false), enter_toggles, "{bar_mode:?} IM");
            }
        }
    }

    #[test]
    fn a_click_on_the_chat_bar_button_hides_an_autohidden_bar_that_lost_the_keyboard_to_it() {
        let mut st = ChatUi {
            bar_mode: crate::settings::ChatBar::WhenTyping,
            ..Default::default()
        };
        st.has_focus = true;
        st.note_frame(false);
        // the press on the toolbar takes the keyboard: the bar hides
        st.has_focus = false;
        st.note_frame(true);
        assert!(!st.bar_shown());
        // the click lands on Chat bar: put away, not brought back
        st.toggle_bar();
        assert!(st.bar_hidden && !st.focus_request && !st.bar_shown());
        st.note_frame(false);
        // the next click brings it back with the keyboard
        st.toggle_bar();
        assert!(st.focus_request && st.bar_shown());
    }

    #[test]
    fn a_draft_put_away_does_not_keep_the_bars_in_mouselook() {
        let mut st = ChatUi {
            input: "draft".into(),
            ..Default::default()
        };
        assert!(st.in_use());
        st.toggle_bar();
        assert!(!st.in_use(), "put away with its draft");
        st.focus_request = true;
        assert!(st.in_use(), "Enter brings it back");
    }

    #[test]
    fn nearby_chat_opens_unless_it_is_already_in_front_with_the_keyboard() {
        assert!(matches!(
            nearby_chat_shortcut(nearby(false, false, false, false, false, false)),
            NearbyChatShortcut::ShowDocked
        ));
        assert!(matches!(
            nearby_chat_shortcut(nearby(false, true, true, true, true, true)),
            NearbyChatShortcut::ShowDocked
        ));
        assert!(matches!(
            nearby_chat_shortcut(nearby(false, true, false, false, true, true)),
            NearbyChatShortcut::ShowDocked
        ));
        assert!(matches!(
            nearby_chat_shortcut(nearby(false, true, false, true, false, true)),
            NearbyChatShortcut::ShowDocked
        ));
        assert!(matches!(
            nearby_chat_shortcut(nearby(false, true, false, true, true, false)),
            NearbyChatShortcut::ShowDocked
        ));
        assert!(matches!(
            nearby_chat_shortcut(nearby(false, true, false, true, true, true)),
            NearbyChatShortcut::CloseDocked
        ));
        assert!(matches!(
            nearby_chat_shortcut(nearby(true, false, false, false, false, false)),
            NearbyChatShortcut::RaiseDetached
        ));
        assert!(matches!(
            nearby_chat_shortcut(nearby(true, true, false, true, true, false)),
            NearbyChatShortcut::HideDetached
        ));
    }

    #[test]
    fn only_mouselook_hiding_nearby_history_restores_toasts() {
        use crate::ui::{interface::Interface, widgets::Floater};
        let palette = crate::theme::Theme::default().palette();
        for detached in [false, true] {
            let ctx = egui::Context::default();
            let mut interface = Interface::default();
            let mut st = ChatUi::default();
            let id = if detached {
                st.popped.pop_out(None, false, false, false);
                popout::floater_id(None)
            } else {
                "conversations".to_owned()
            };
            let frame = |visible, suppress_toasts| {
                let mut output = ctx.run_ui(Default::default(), |ui| {
                    // The overlay is decided before the chat window draws.
                    assert_eq!(nearby_chat_shown(ui.ctx(), &st, !detached), suppress_toasts);
                    let mut open = true;
                    let drawn = Floater::new(&id, "Chat", egui::pos2(10.0, 10.0), egui::vec2(320.0, 240.0))
                        .chat()
                        .show(ui.ctx(), &palette, &mut open, |_| ())
                        .is_some();
                    assert_eq!(drawn, visible);
                    assert!(open);
                });
                output.textures_delta.clear();
            };
            frame(true, true);
            let _ = interface.follow_mouselook(&ctx, true, false);
            frame(false, false);
            frame(false, false);
            let _ = interface.follow_mouselook(&ctx, false, false);
            frame(true, true);
            let _ = interface.follow_mouselook(&ctx, true, true);
            frame(true, true);
            let _ = interface.follow_mouselook(&ctx, false, true);
            // Hiding the interface manually preserves the old suppression,
            // even if we enter and leave mouselook while it stays hidden.
            interface.set_hidden(&ctx, true);
            frame(false, true);
            let _ = interface.follow_mouselook(&ctx, true, false);
            frame(false, true);
            let _ = interface.follow_mouselook(&ctx, false, false);
            frame(false, true);
            interface.set_hidden(&ctx, false);
            frame(true, true);
            interface.set_immersive(&ctx);
            frame(true, true);
            interface.set_hidden(&ctx, false);
            let window = egui::Id::unique(id.as_str());
            crate::outside::want(&ctx, window, true);
            crate::outside::set_native(&ctx, window, true);
            let _ = interface.follow_mouselook(&ctx, true, false);
            assert!(nearby_chat_shown(&ctx, &st, !detached), "outside chat remains visible");
        }
    }

    /// A detached nearby window hides the overlay independently of the
    /// container; hidden or minimized nearby windows never do (#2546).
    #[test]
    fn nearby_history_visibility_tracks_its_own_window() {
        for main_open in [false, true] {
            for main_minimized in [false, true] {
                for contacts in [false, true] {
                    for selected in [None, Some(uuid::Uuid::from_u128(42))] {
                        for detached in [None, Some((false, false)), Some((true, false)), Some((false, true))] {
                            let ctx = egui::Context::default();
                            let mut st = ChatUi {
                                contacts,
                                selected,
                                ..ChatUi::default()
                            };
                            if main_minimized {
                                super::super::widgets::minimize_floater(&ctx, "conversations");
                            }
                            let expected = if let Some((hidden, minimized)) = detached {
                                st.popped.pop_out(None, false, false, false);
                                st.popped.set_hidden(None, hidden);
                                if minimized {
                                    super::super::widgets::minimize_floater(&ctx, &popout::floater_id(None));
                                }
                                !hidden && !minimized
                            } else {
                                main_open && !main_minimized && !contacts && selected.is_none()
                            };
                            assert_eq!(
                                nearby_chat_shown(&ctx, &st, main_open),
                                expected,
                                "open={main_open}, minimized={main_minimized}, contacts={contacts}, selected={selected:?}, detached={detached:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_chat_line_isolates_its_sender_s_display_name() {
        use crate::ui::bidi::Base;
        // the username of a complete name stays after the display name
        assert_eq!(bidi_base(&Some(4..23), "ذئب بنفسجي (glyph1)"), Base::Sender(4..14));
        assert_eq!(bidi_base(&Some(0..10), "ذئب بنفسجي"), Base::Sender(0..10));
        // brackets of the display name itself are part of it
        assert_eq!(bidi_base(&Some(0..8), "ليلى (٢)"), Base::Sender(0..8));
        assert_eq!(bidi_base(&None, "ذئب"), Base::Auto);
    }
    #[test]
    fn gesture_chat_remembers_a_shifted_slash_until_its_own_release() {
        let ctx = egui::Context::default();
        let mut st = ChatUi::default();
        let slash = winit::keyboard::Key::Character("/".into());
        let period = winit::keyboard::Key::Character(".".into());
        let code = winit::keyboard::KeyCode::Period;
        let plain = crate::keybinds::Mods::default();
        let shifted = crate::keybinds::Mods { shift: true, ..plain };
        for _ in 0..3 {
            assert!(st.gesture_key(&ctx, &slash, code, true, shifted));
            assert!(st.input.is_empty());
            assert!(!st.focus_request);
        }
        assert!(!st.gesture_key(&ctx, &period, winit::keyboard::KeyCode::ShiftLeft, false, plain));
        assert!(st.gesture_key(&ctx, &period, code, false, plain));
        assert_eq!(st.input, "/");
        assert!(st.focus_request);

        st.input.clear();
        st.focus_request = false;
        assert!(st.gesture_key(&ctx, &slash, code, true, shifted));
        st.cancel_gesture_key();
        assert!(!st.gesture_key(&ctx, &period, code, false, plain));
        assert!(st.input.is_empty());
        assert!(!st.focus_request);
    }

    #[test]
    fn gesture_chat_respects_text_editors_and_popups_but_accepts_button_focus() {
        let mut frames = Frames::new();
        let mut st = ChatUi::default();
        let slash = winit::keyboard::Key::Character("/".into());
        let code = winit::keyboard::KeyCode::Slash;
        let mods = crate::keybinds::Mods::default();
        let mut search = "search".to_owned();
        frames.run(vec![], |ui| {
            egui::TextEdit::singleline(&mut search)
                .id_salt("search")
                .show(ui)
                .response
                .request_focus();
        });
        assert!(frames.ctx.text_edit_focused());
        for pressed in [true, false] {
            assert!(!st.gesture_key(&frames.ctx, &slash, code, pressed, mods));
        }
        frames.run(vec![egui::Event::Text("/".into())], |ui| {
            egui::TextEdit::singleline(&mut search).id_salt("search").show(ui);
        });
        assert_eq!(search, "search/");
        assert!(st.input.is_empty());
        assert!(!st.focus_request);

        frames.run(vec![], |ui| {
            ui.button("A button").request_focus();
        });
        assert!(frames.ctx.egui_wants_keyboard_input());
        assert!(!frames.ctx.text_edit_focused());
        assert!(st.gesture_key(&frames.ctx, &slash, code, true, mods));
        let popup = egui::Id::unique("gesture_popup");
        egui::Popup::open_id(&frames.ctx, popup);
        assert!(!st.gesture_key(&frames.ctx, &slash, code, false, mods));
        assert!(!st.focus_request);
        egui::Popup::close_all(&frames.ctx);
        assert!(!st.gesture_key(&frames.ctx, &slash, code, false, mods));
        assert!(st.gesture_key(&frames.ctx, &slash, code, true, mods));
        assert!(st.gesture_key(&frames.ctx, &slash, code, false, mods));
        assert_eq!(st.input, "/");
        assert!(st.focus_request);
    }

    #[test]
    fn focused_chat_function_gestures_keep_drafts_and_release_waits() {
        use crate::gestures::{Effect, Entry, Manager};
        use aurora_assets::gesture::{Gesture, Step, WAIT_RELEASE};
        use std::collections::BTreeSet;

        let mut frames = Frames::new();
        let docked = uuid::Uuid::from_u128(101);
        let detached = uuid::Uuid::from_u128(102);
        let mut st = ChatUi {
            selected: Some(docked),
            ..Default::default()
        };
        st.popped.pop_out(None, false, false, false);
        st.popped.pop_out(Some(detached), false, false, false);
        // All conversation styles use these same field ids, including
        // nearby chat and IM/group/conference windows torn off the tabs.
        let fields = [
            bar_input_id(),
            egui::Id::unique(("conv_input", None::<uuid::Uuid>)),
            egui::Id::unique(("conv_input", Some(docked))),
            egui::Id::unique(("conv_input", Some(detached))),
        ];
        for field in fields {
            let mut draft = "Unsent chat draft".to_owned();
            frames.run(vec![], |ui| {
                egui::TextEdit::multiline(&mut draft).id(field).show(ui).response.request_focus();
            });
            assert!(frames.ctx.egui_wants_keyboard_input());
            for key in 0xa1..=0xac {
                for mask in [0, 1, 4, 5] {
                    let mut manager = Manager::default();
                    let id = uuid::Uuid::from_u128(1);
                    let definition = Gesture {
                        key,
                        mask,
                        steps: vec![
                            Step::Wait {
                                seconds: 0.0,
                                flags: WAIT_RELEASE,
                            },
                            Step::Chat {
                                text: "Gesture played".into(),
                                flags: 0,
                            },
                        ],
                        ..Default::default()
                    };
                    manager.active.insert(id);
                    manager.entries.insert(
                        id,
                        Entry {
                            asset: uuid::Uuid::nil(),
                            definition: definition.clone(),
                        },
                    );
                    let triggered = st
                        .allows_gesture_key(&frames.ctx, Some(key))
                        .then(|| manager.key_trigger(key, mask))
                        .flatten();
                    assert_eq!(triggered, Some(id), "F{} mask={mask}, field={field:?}", key - 0xa0);
                    manager.play(id, definition, Some(key));
                    let now = std::time::Instant::now();
                    assert!(manager.tick(now, &BTreeSet::new()).is_empty());
                    manager.release(Some(key));
                    assert_eq!(manager.tick(now, &BTreeSet::new()), [Effect::Chat("Gesture played".into())]);
                    assert_eq!(frames.ctx.memory(|m| m.focused()), Some(field));
                }
            }
            assert_eq!(draft, "Unsent chat draft");
        }
    }

    #[test]
    fn focused_chat_function_gestures_preserve_other_keyboard_owners() {
        let mut frames = Frames::new();
        let st = ChatUi::default();
        assert!(st.allows_gesture_key(&frames.ctx, Some(b'G')), "world shortcuts still work");
        let mut draft = "Draft".to_owned();
        frames.run(vec![], |ui| {
            egui::TextEdit::multiline(&mut draft)
                .id(bar_input_id())
                .show(ui)
                .response
                .request_focus();
        });
        for key in [
            None,
            Some(b'A'),
            Some(b'6'),
            Some(32),
            Some(0x81),
            Some(0x82),
            Some(0x86),
            Some(0x89),
            Some(0x94),
        ] {
            assert!(
                !st.allows_gesture_key(&frames.ctx, key),
                "text, editing and modifier keys stay in chat: {key:?}"
            );
        }
        let popup = egui::Id::unique("function_gesture_popup");
        egui::Popup::open_id(&frames.ctx, popup);
        assert!(!st.allows_gesture_key(&frames.ctx, Some(0xa6)), "a menu keeps Ctrl+F6");
        egui::Popup::close_all(&frames.ctx);
        for field in [
            egui::Id::unique("search"),
            egui::Id::unique(("conv_input", Some(uuid::Uuid::from_u128(999)))),
        ] {
            frames.run(vec![], |ui| {
                egui::TextEdit::multiline(&mut draft).id(field).show(ui).response.request_focus();
            });
            assert!(
                !st.allows_gesture_key(&frames.ctx, Some(0xa6)),
                "other editors retain function keys"
            );
        }
    }

    /// One frame of a notification text with place links: the regions
    /// whose rating is not known are the ones asked, each once.
    #[test]
    fn place_links_ask_only_unknown_regions() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let p = crate::theme::Theme::default().palette();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.map.ratings.learn("Aurora Démo", aurora_net::search::SIM_ACCESS_PG);
        let text = "Ici http://maps.secondlife.com/secondlife/Aurora%20D%C3%A9mo/1/2/3, là secondlife:///app/region/Pin%C3%A8de/4/5/6 \
                    et secondlife://Pinède/7/8/9";
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))),
                ..Default::default()
            },
            |ui| text_with_links(ui, &p, &world, NameScope::World.into(), text, &[], 12.0, p.ink),
        );
        output.textures_delta.clear();
        assert_eq!(super::super::widgets::take_wanted_regions(&ctx), vec!["Pinède".to_owned()]);
        // taken: nothing left until the next frame draws them again
        assert!(super::super::widgets::take_wanted_regions(&ctx).is_empty());
    }

    /// #898 follow-up: a place link's maturity square stands on the
    /// capitals of the text beside it (and its letter in its middle), within
    /// half a pixel, for every rating, built-in font and scale, in a dialog's
    /// text and in a chat line.
    #[test]
    fn place_link_badge_is_centred_on_the_text_beside_it() {
        use egui::emath::GuiRounding as _;
        fn texts(shape: &egui::Shape, out: &mut Vec<(egui::Pos2, std::sync::Arc<egui::Galley>)>) {
            match shape {
                egui::Shape::Text(t) => out.push((t.pos, t.galley.clone())),
                egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
                _ => {}
            }
        }
        fn rects(shape: &egui::Shape, size: f32, out: &mut Vec<egui::Rect>) {
            match shape {
                egui::Shape::Rect(r) if (r.rect.width() - size).abs() < 1.01 && (r.rect.height() - size).abs() < 1.01 => out.push(r.rect),
                egui::Shape::Vec(v) => v.iter().for_each(|s| rects(s, size, out)),
                _ => {}
            }
        }
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.map.ratings.learn("Pinède", aurora_net::search::SIM_ACCESS_PG);
        world.map.ratings.learn("Lagune", aurora_net::search::SIM_ACCESS_MATURE);
        world.map.ratings.learn("Falaise", aurora_net::search::SIM_ACCESS_ADULT);
        for font in [
            crate::ui::fonts::INTER,
            crate::ui::fonts::NOTO,
            crate::ui::fonts::ROBOTO,
            crate::ui::fonts::OPEN_DYSLEXIC,
        ] {
            for pixels in [1.0, 1.25, 1.5] {
                let ctx = egui::Context::default();
                let theme = crate::theme::Theme::default();
                theme.apply(&ctx, 1.0);
                crate::ui::fonts::apply(&ctx, font);
                ctx.set_pixels_per_point(pixels);
                let p = theme.palette();
                let mut emoji = crate::ui::emoji::Emoji::load();
                for (region, letter) in [("Pin%C3%A8de", "G"), ("Lagune", "M"), ("Falaise", "A")] {
                    for chat in [false, true] {
                        let text = format!("AB secondlife:///app/region/{region}/1/2/3");
                        let size = 12.0;
                        let mut out = ctx.run_ui(
                            egui::RawInput {
                                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 200.0))),
                                ..Default::default()
                            },
                            |ui| {
                                if chat {
                                    chat_text(ui, &p, &mut emoji, &world, &mut HashSet::new(), &text, size, p.ink, false);
                                } else {
                                    text_with_links(ui, &p, &world, NameScope::World.into(), &text, &[], size, p.ink);
                                }
                            },
                        );
                        out.textures_delta.clear();
                        let mut shown = Vec::new();
                        let mut squares = Vec::new();
                        for s in &out.shapes {
                            texts(&s.shape, &mut shown);
                            rects(&s.shape, size, &mut squares);
                        }
                        let case = format!("font={font}, pixels={pixels}, letter={letter}, chat={chat}");
                        assert_eq!(squares.len(), 1, "{case}: one badge square, {squares:?}");
                        let square = squares[0];
                        // the neighbour's capitals and the badge's letter, as drawn
                        // (the link's label starts with its icon's slot, an
                        // "M": the letter is the text of its own alone)
                        let ink = |text: &str, whole: bool| {
                            let (pos, galley) = shown
                                .iter()
                                .find(|(_, g)| if whole { g.text() == text } else { g.text().starts_with(text) })
                                .unwrap_or_else(|| panic!("{case}: no {text}"));
                            let ink = crate::ui::widgets::ink_rect(galley);
                            ink.translate(pos.round_to_pixels(pixels).to_vec2())
                        };
                        let caps = ink("AB", false);
                        assert!(
                            (square.center().y - caps.center().y).abs() <= 0.5 + 1e-3,
                            "{case}: square {square:?} against the capitals {caps:?}"
                        );
                        let mark = ink(letter, true);
                        assert!(
                            (mark.center() - square.center()).abs().max_elem() <= 0.5 + 1e-3,
                            "{case}: letter {mark:?} in its square {square:?}"
                        );
                    }
                }
            }
        }
    }

    /// A web link after a text that names someone: its mark, then its address,
    /// on the row the text leaves off at, as after a text without a name.
    #[test]
    fn a_link_goes_on_after_a_text_that_names_someone() {
        use crate::world::notifications::{NameLink, NameTarget};
        let size = 12.0;
        let theme = crate::theme::Theme::default();
        let p = theme.palette();
        let world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let owner = NameLink {
            name: "Demo Resident".into(),
            target: NameTarget::Avatar(uuid::Uuid::from_u128(0x8981)),
        };
        // where the address is drawn, and the height of a row
        let address = |text: &str, names: &[NameLink]| {
            let ctx = egui::Context::default();
            theme.apply(&ctx, 1.0);
            let mut row = 0.0;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))),
                    ..Default::default()
                },
                |ui| {
                    row = ui.fonts_mut(|f| f.row_height(&egui::FontId::proportional(size)));
                    text_with_links(ui, &p, &world, NameScope::World.into(), text, names, size, p.ink);
                },
            );
            output.textures_delta.clear();
            let drawn = output.shapes.iter().find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(t) if t.galley.text().starts_with("https://") => {
                    let glyph = t
                        .galley
                        .rows
                        .iter()
                        .find_map(|r| r.glyphs.first().map(|g| r.pos + g.pos.to_vec2()))?;
                    Some(egui::pos2(t.pos.x + glyph.x, t.pos.y + glyph.y))
                }
                _ => None,
            });
            (drawn.unwrap_or_else(|| panic!("no address in {text:?}")), row)
        };
        for text in [
            "Owner: Demo Resident\nVisit our shop\nhttps://example.invalid/shop",
            "Owner: Demo Resident\nhttps://example.invalid/shop",
            "Demo Resident: https://example.invalid/shop",
        ] {
            let (plain, row) = address(text, &[]);
            let (named, _) = address(text, std::slice::from_ref(&owner));
            assert!(
                (named - plain).abs().max_elem() < row * 0.25,
                "{text:?}: {named:?} against {plain:?}"
            );
        }
        // the first row of the text above it, then a row for each line
        let (one, row) = address("Owner: Demo Resident\nhttps://example.invalid/shop", std::slice::from_ref(&owner));
        let (two, _) = address(
            "Owner: Demo Resident\nVisit our shop\nhttps://example.invalid/shop",
            std::slice::from_ref(&owner),
        );
        assert!((two.x - one.x).abs() < 0.5, "both addresses start their row: {one:?}, {two:?}");
        assert!(
            (two.y - one.y - row).abs() < row * 0.25,
            "one row lower: {one:?}, {two:?}, row {row}"
        );
    }

    /// #898: a script dialog's agent and group links show the names, not
    /// the addresses; an unknown avatar shows the placeholder until its
    /// name comes.
    #[test]
    fn dialog_text_shows_agent_and_group_names() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let p = crate::theme::Theme::default().palette();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let (known, unknown, group) = (
            uuid::Uuid::from_u128(0x8981),
            uuid::Uuid::from_u128(0x8982),
            uuid::Uuid::from_u128(0x8983),
        );
        world.social.names.insert(known, "Demo Resident".into());
        world.land.group_names.insert(group, "Demo Builders".into());
        let text = format!(
            "#1 secondlife:///app/agent/{known}/about\n#2 secondlife:///app/agent/{unknown}/about\n#3 secondlife:///app/group/{group}/about"
        );
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))),
                ..Default::default()
            },
            |ui| text_with_links(ui, &p, &world, NameScope::World.into(), &text, &[], 12.0, p.ink),
        );
        output.textures_delta.clear();
        let mut shown = String::new();
        for clipped in &output.shapes {
            if let egui::Shape::Text(t) = &clipped.shape {
                shown.push_str(t.galley.text());
                shown.push('|');
            }
        }
        assert!(shown.contains("Demo Resident"), "{shown}");
        assert!(shown.contains("Demo Builders"), "{shown}");
        assert!(shown.contains('…'), "{shown}");
        assert!(!shown.contains("secondlife:///app"), "{shown}");
    }

    #[test]
    fn hypergrid_links_are_native_places_in_chat_and_labelled_text() {
        for text in [
            "See hop://grid.example:8002/Region/12/34/56 here",
            "See [x-grid-location-info://grid.example:8002/region/Region/12/34/56 My place] here",
        ] {
            let parts = segments(text);
            let place = parts
                .iter()
                .find_map(|part| match part {
                    Seg::Place(_, place) => Some(place),
                    _ => None,
                })
                .expect("native place");
            assert_eq!(place.location.grid.as_deref(), Some("grid.example:8002"));
            assert_eq!(place.location.region, "Region");
            assert_eq!(place.location.pos, glam::Vec3::new(12.0, 34.0, 56.0));
            assert_eq!(place.location.target(), "hop://grid.example:8002/Region");
            assert!(
                !parts.iter().any(|part| matches!(part, Seg::Url(_))),
                "no external browser dispatch"
            );
        }
    }

    #[test]
    fn agent_links() {
        let id = uuid::Uuid::from_u128(5);
        let t = format!("voir secondlife:///app/agent/{id}/about, @ secondlife:///app/agent/{id}/mention");
        let segs = segments(&t);
        assert_eq!(segs[1], Seg::Agent(id));
        assert_eq!(segs[3], Seg::Mention(id));
        // not an agent link: the generic SLapp (LLUrlEntrySL), whose click
        // says the command is not supported
        let bad = segments("secondlife:///app/agent/nope/about");
        assert!(matches!(bad[0], Seg::App(_, crate::slapp::AppLink::Unsupported)));
        // another verb acts (LLAgentHandler) and shows the name
        let im = format!("secondlife:///app/agent/{id}/im");
        assert!(matches!(segments(&im)[0], Seg::App(_, crate::slapp::AppLink::Agent { .. })));
    }

    #[test]
    fn a_link_verb_ends_at_its_word() {
        // an object's "secondlife:///app/agent/<id>/about's follower" (LLUrlEntryAgent)
        let id = uuid::Uuid::from_u128(5);
        let t = format!("secondlife:///app/agent/{id}/about's follower");
        assert_eq!(segments(&t), vec![Seg::Agent(id), Seg::Text("'s follower")]);
        let t = format!("secondlife:///app/group/{id}/about’s notice");
        assert!(matches!(&segments(&t)[..], [Seg::App(_, crate::slapp::AppLink::Group(g)), Seg::Text("’s notice")] if *g == id));
        // arguments and queries stay in the link
        let t = format!("secondlife:///app/agent/{id}/block/Old%20Sign!");
        assert!(matches!(&segments(&t)[..], [Seg::App(l, _), Seg::Text("!")] if l.ends_with("Sign")));
        // other commands keep the whole address (LLUrlEntryChat: `\d+/\S+`)
        let t = "secondlife:///app/chat/42/it's";
        assert!(matches!(&segments(t)[..], [Seg::App(l, _)] if *l == t));
    }

    #[test]
    fn a_mention_of_the_agent_is_found_and_written_as_a_name() {
        let (me, jane) = (uuid::Uuid::from_u128(5), uuid::Uuid::from_u128(6));
        let t = format!("secondlife:///app/agent/{me}/mention see secondlife:///app/agent/{jane}/about at https://example.org");
        assert!(mentions(&t, &me));
        assert!(!mentions(&t, &jane), "an about link is not a mention");
        assert!(!mentions(&format!("secondlife:///app/agent/{me}/about"), &me));
        let name = |id: &uuid::Uuid, _: bool| (*id == me).then(|| "Aurora Demo".to_owned());
        let app = |_: &str, _: &crate::slapp::AppLink| "Demo Group".to_owned();
        let anonym = |_: uuid::Uuid| "A resident".to_owned();
        assert_eq!(
            plain_text(&t, name, anonym, app),
            format!("@Aurora Demo see {jane} at https://example.org"),
            "an unknown name keeps its id, a web link its address"
        );
        assert_eq!(plain_text("[https://example.org the site] now", name, anonym, app), "the site now");
        let g = uuid::Uuid::from_u128(7);
        assert_eq!(
            plain_text(&format!("join secondlife:///app/group/{g}/about!"), name, anonym, app),
            "join Demo Group!",
            "an app command shows its label (#947)"
        );
    }

    /// The previews read a message as the conversation shows it: names,
    /// groups and places by their labels, "…" while a name is asked (#947).
    #[test]
    fn a_preview_shows_the_labels_of_the_links() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let (lune, unknown, group) = (
            uuid::Uuid::from_u128(0x61),
            uuid::Uuid::from_u128(0x62),
            uuid::Uuid::from_u128(0x63),
        );
        world.social.names.insert(lune, "Lune Étoilée".into());
        world.land.group_names.insert(group, "Cercle des Brumes".into());
        let text = format!(
            "secondlife:///app/agent/{lune}/about, secondlife:///app/agent/{lune}/mention et \
             secondlife:///app/agent/{unknown}/about à secondlife:///app/group/{group}/about \
             http://maps.secondlife.com/secondlife/Pinède/1/2/3 [https://example.org le site] https://example.org/x"
        );
        assert_eq!(
            resolved_text_in(&world, NameScope::World, &text),
            "Lune Étoilée, @Lune Étoilée et … à Cercle des Brumes Pinède (1,2,3) le site https://example.org/x"
        );
        assert_eq!(resolved_text_in(&world, NameScope::World, "plain words"), "plain words");
    }

    #[test]
    fn links_written_with_their_own_text_show_the_text() {
        let segs = segments("My channel: [https://www.youtube.com/@me YouTube], come!");
        assert_eq!(segs[0], Seg::Text("My channel: "));
        assert_eq!(
            segs[1],
            Seg::Labelled("YouTube".into(), Box::new(Seg::Url("https://www.youtube.com/@me")))
        );
        assert_eq!(segs[2], Seg::Text(", come!"));
        // several words, a tab, an escape (getLabelFromWikiLink)
        let segs = segments("[http://example.org\tMy%20shop  is open]");
        assert_eq!(
            segs,
            vec![Seg::Labelled("My shop  is open".into(), Box::new(Seg::Url("http://example.org")))]
        );
        let id = uuid::Uuid::from_u128(5);
        let t = format!("[secondlife:///app/agent/{id}/about my friend]");
        assert_eq!(segments(&t), vec![Seg::Labelled("my friend".into(), Box::new(Seg::Agent(id)))]);
        let place = segments("[secondlife:///app/teleport/Ahern/1/2/3 the beach]");
        assert!(matches!(&place[0], Seg::Place(_, p) if p.label == "the beach"));
    }

    #[test]
    fn a_text_that_is_a_link_shows_the_real_address() {
        // LLUrlEntryHTTPLabel::getLabel: no "[https://evil.example https://bank.example]"
        let segs = segments("[https://evil.example https://bank.example]");
        assert_eq!(segs, vec![Seg::Url("https://evil.example")]);
        let segs = segments("[https://evil.example www.bank.example]");
        assert_eq!(segs, vec![Seg::Url("https://evil.example")]);
    }

    #[test]
    fn brackets_that_are_not_a_labelled_link_stay_text() {
        for t in [
            "[https://example.org]",
            "[https://example.org ]",
            "[note] text",
            "[https://example.org\nText]",
            "[ftp.example.org x]",
        ] {
            assert!(!segments(t).iter().any(|s| matches!(s, Seg::Labelled(..))), "{t}");
        }
        // the address alone is still a link, without the bracket
        assert_eq!(segments("[https://example.org]")[1], Seg::Url("https://example.org"));
    }

    /// #4386: a system line's brackets are drawn around it, not written into
    /// the text its links are found in. Written in, `[<link> entered the
    /// region.]` reads as a link given its own text and the resident's name
    /// is lost; the Legacy Viewer appends them as their own runs
    /// (FSChatHistory::appendMessage).
    #[test]
    fn a_system_line_keeps_the_name_of_the_link_it_starts_with() {
        use crate::ui::widgets::elide_tests::Frames;
        let p = crate::theme::Theme::default().palette();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let id = uuid::Uuid::from_u128(0x2A);
        world.social.names.insert(id, "Nova Example".to_owned());
        let text = format!("secondlife:///app/agent/{id}/about entered the region.");
        let mut emoji = crate::ui::emoji::Emoji::load();
        let mut frames = Frames::new();
        let texts = frames.run(Vec::new(), |ui| {
            let mut want = HashSet::new();
            chat_text_bracketed(
                ui,
                &p,
                &mut emoji,
                &world,
                NameScope::Roster.into(),
                &mut want,
                &text,
                13.0,
                p.ink,
                false,
                None,
                true,
            );
        });
        let drawn = |needle: &str| texts.iter().any(|t| t.source.contains(needle));
        assert!(drawn("Nova Example"), "the resident's name is a link of the line");
        assert!(drawn("entered the region."), "the rest of the line stays text");
        // the brackets stand on their own, outside the link
        assert!(texts.iter().any(|t| t.source == "["), "an opening bracket");
        assert!(texts.iter().any(|t| t.source == "]"), "a closing bracket");
        // the way it was, brackets written in: one link given its own text,
        // the resident's name taken by the rest of the line
        let wrapped = format!("[{text}]");
        assert!(
            matches!(segments(&wrapped).as_slice(), [Seg::Labelled(label, _)] if label == "entered the region."),
            "the line written in brackets is a link given its own text"
        );
    }

    #[test]
    fn brackets_around_a_line_that_reads_from_the_right_are_turned_around() {
        assert_eq!(bracket_pair(false, false), ("", ""));
        assert_eq!(bracket_pair(false, true), ("", ""));
        assert_eq!(bracket_pair(true, false), ("[", "]"));
        // (a piece of its own misses the mirroring the bidi pass gives a run)
        assert_eq!(bracket_pair(true, true), ("]", "["));
    }

    /// Long texts with many brackets or many link starts and few spaces are
    /// split into links in linear time: a profile's About is cut every
    /// frame it is shown.
    #[test]
    fn long_texts_with_many_brackets_are_split_quickly() {
        let id = uuid::Uuid::from_u128(5);
        let n = 65_000;
        let start = std::time::Instant::now();
        let whole = |t: &str| assert_eq!(segments(t), vec![Seg::Text(t)]);
        whole(&"[".repeat(n));
        whole(&format!("[{}", "a".repeat(n)));
        whole(&"awww.".repeat(n / 5));
        whole(&"www..".repeat(n / 5));
        // one address up to the first whitespace, its first `[` left out
        let t = "[https://".repeat(n / 9);
        assert_eq!(segments(&t), vec![Seg::Text("["), Seg::Url(&t[1..])]);
        for end in [" x", " \n\n]"] {
            let t = format!("{}{end}", "[https://a".repeat(n / 10));
            assert_eq!(
                segments(&t),
                vec![Seg::Text("["), Seg::Url(&t[1..t.len() - end.len()]), Seg::Text(end)]
            );
        }
        // links glued to each other: each ends at its verb
        let t = format!("secondlife:///app/agent/{id}/about'").repeat(n / 66);
        assert_eq!(segments(&t).iter().filter(|s| **s == Seg::Agent(id)).count(), n / 66);
        // a labelled link after many brackets is still found
        let t = format!("{}[https://example.org the site]", "[".repeat(n));
        assert_eq!(
            segments(&t)[1],
            Seg::Labelled("the site".into(), Box::new(Seg::Url("https://example.org")))
        );
        let took = start.elapsed();
        assert!(took < std::time::Duration::from_secs(5), "{took:?}");
    }

    /// A long text cut again comes from `SEGMENT_CACHE`, with the same
    /// segments.
    #[test]
    fn a_long_text_cut_again_keeps_its_segments() {
        let id = uuid::Uuid::from_u128(5);
        let t = format!(
            "see https://example.org/x, [https://a.org the site] secondlife:///app/agent/{id}/about's \
             [secondlife:///app/teleport/Ahern/1/2/3 the beach] www.example.org [note] "
        )
        .repeat(20);
        assert!(t.len() >= CACHED_TEXT);
        let fresh: Vec<_> = link_spans(&t).into_iter().map(|(_, _, s)| s).collect();
        let first = segments(&t);
        let again = segments(&t);
        assert_eq!(first, again);
        let links: Vec<_> = again.into_iter().filter(|s| !matches!(s, Seg::Text(_))).collect();
        assert_eq!(links, fresh);
        assert_eq!(links.len(), 5 * 20);
    }

    #[test]
    fn addresses_without_scheme_are_links() {
        let segs = segments("see www.youtube.com/watch, or [www.youtube.com YouTube]");
        assert_eq!(segs[1], Seg::Url("www.youtube.com/watch"));
        assert_eq!(segs[3], Seg::Url("www.youtube.com"));
        assert_eq!(web_target("www.youtube.com"), "http://www.youtube.com");
        for t in ["awww.example.com", "www.", "www.example", "www .example.com"] {
            assert!(segments(t).iter().all(|s| matches!(s, Seg::Text(_))), "{t}");
        }
    }

    #[test]
    fn toast_text_shows_link_labels() {
        let id = uuid::Uuid::from_u128(5);
        let t = format!(
            "Viens secondlife:///app/agent/{id}/about à http://maps.secondlife.com/secondlife/Ahern/1/2/3, merci secondlife:///app/agent/{id}/mention ! https://example.com/x"
        );
        let ps = pieces(&t, |_| "Loup Violet".into());
        let text: String = ps.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(
            text,
            "Viens Loup Violet à Ahern (1,2,3), merci @Loup Violet ! https://example.com/x"
        );
        let links: Vec<_> = ps.iter().filter_map(|(s, l)| l.as_ref().map(|l| (s.as_str(), l))).collect();
        assert_eq!(links.len(), 4);
        assert_eq!(links[0], ("Loup Violet", &Link::Agent(id)));
        assert!(matches!(links[1], ("Ahern (1,2,3)", Link::Place(..))));
        assert_eq!(links[2], ("@Loup Violet", &Link::Agent(id)));
        assert_eq!(links[3].1, &Link::Url("https://example.com/x".into()));
    }

    #[test]
    fn an_emoji_does_not_make_its_line_taller() {
        let mut emoji = crate::ui::emoji::Emoji::load();
        assert!(emoji.available());
        let mut frames = Frames::new();
        let (mut plain, mut with) = (0.0, 0.0);
        let p = crate::theme::Theme::default().palette();
        frames.run(Vec::new(), |ui| {
            plain = ui
                .scope(|ui| emoji.rich_text(ui, "On my way!", 13.5, p.ink, false))
                .response
                .rect
                .height();
            with = ui
                .scope(|ui| emoji.rich_text(ui, "On my way 😄", 13.5, p.ink, false))
                .response
                .rect
                .height();
        });
        assert!(plain > 0.0);
        assert!((with - plain).abs() < 0.5, "a line of text is {plain} tall, with an emoji {with}");
    }

    #[test]
    fn the_workspace_by_default_bubbles_and_legacy_lines_on_demand() {
        use crate::settings::ChatStyle;
        assert_eq!(crate::settings::Settings::default().chat_style, ChatStyle::Aurora);
        assert!(ChatStyle::Aurora.workspace() && ChatStyle::Compact.workspace());
        assert!(!ChatStyle::Bubbles.workspace() && !ChatStyle::Legacy.workspace());
        // the nearby chat and the groups name their senders, a 1:1 does not
        assert_eq!(line_style(ChatStyle::Bubbles, None), Some(true));
        assert_eq!(line_style(ChatStyle::Bubbles, Some(true)), Some(true));
        assert_eq!(line_style(ChatStyle::Bubbles, Some(false)), Some(false));
        for group in [None, Some(true), Some(false)] {
            assert_eq!(line_style(ChatStyle::Legacy, group), None);
        }
        // kept by the settings file
        let legacy: ChatStyle = serde_json::from_str("\"Legacy\"").unwrap();
        assert_eq!(legacy, ChatStyle::Legacy);
    }

    /// The islands' chat pills (the bars mockup): a resident's name in
    /// semi-bold, in the senders' colour (Emitter › Avatars), followed by
    /// the text without a colon, an object's name in its kind's colour, a system line in italics; the
    /// full-width bar's lines keep "Name: text" and their colours.
    #[test]
    fn chat_pills_name_residents_in_the_senders_colour_without_a_colon() {
        let p = crate::theme::Theme::default().palette();
        let world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let family = egui::FontFamily::Proportional;
        let line = |kind, from: &str, text: &str| crate::world::ChatLine {
            time: std::time::SystemTime::now(),
            from: from.into(),
            text: text.into(),
            kind,
            source: uuid::Uuid::from_u128(7),
            origin: Origin::Live,
            blocked: false,
            beyond_range: false,
            speaker: Default::default(),
            private_history: false,
        };
        let job = |l: &crate::world::ChatLine, pill: Option<&egui::FontFamily>| {
            line_job(
                &egui::Context::default(),
                l,
                &p,
                &world,
                &mut HashSet::new(),
                540.0,
                12.0,
                false,
                pill.map_or(JobLook::Line, JobLook::Pill),
            )
            .job
        };
        let said = line(ChatKind::Local(ChatType::Normal), "Orion Exemple", "Bienvenue");
        let pill = job(&said, Some(&family));
        assert_eq!(pill.text, "Orion ExempleBienvenue");
        let name = &pill.sections[0];
        assert_eq!(name.format.color, crate::ui::colors::sender_color(&said));
        assert_eq!(pill.sections.last().map(|s| s.leading_space), Some(4.0));
        assert_eq!(pill.sections.last().map(|s| s.format.color), Some(p.ink));
        let bar = job(&said, None);
        assert_eq!(bar.text, "Orion Exemple: Bienvenue");
        let object = line(ChatKind::Object(ChatType::Normal), "Panneau", "Bonjour");
        let pill = job(&object, Some(&family));
        assert_eq!(pill.sections[0].format.color, color_for(object.kind, &p));
        let online = line(ChatKind::System, "", "Nova est en ligne.");
        let pill = job(&online, Some(&family));
        assert!(pill.sections.iter().all(|s| s.format.italics));
        assert!(!job(&online, None).sections.iter().any(|s| s.format.italics));
    }

    /// #6124: our own lines took the interface accent, a red one making them
    /// look like script errors; they take "My messages", as the Classic style.
    #[test]
    fn our_lines_keep_my_messages_whatever_the_accent() {
        let skin = crate::theme::Theme::default().skin_palette();
        let (red, _) = crate::interface_colors::derive(
            skin,
            &crate::interface_colors::InterfaceColors {
                accent: Some([255, 6, 6, 255]),
                ..Default::default()
            },
        );
        assert_ne!(red.violet_pale, skin.violet_pale, "the accent family moved");
        let mine = crate::ui::colors::text(crate::ui::colors::get().chat_mine);
        assert_eq!(color_for(ChatKind::OWN, &red), mine);
        assert_eq!(color_for(ChatKind::OWN, &skin), mine);
    }

    /// An emote is in its sender's message colour, ours ("My messages") and
    /// another resident's ("Others") alike, as LLViewerChat::getChatColor.
    #[test]
    fn emotes_use_their_senders_message_colour_in_chat_cards() {
        let p = crate::theme::Theme::default().palette();
        let world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let mut line = crate::world::ChatLine {
            time: std::time::UNIX_EPOCH,
            from: "Resident".into(),
            text: String::new(),
            kind: ChatKind::OWN,
            source: uuid::Uuid::nil(),
            origin: Origin::Live,
            blocked: false,
            beyond_range: false,
            speaker: Default::default(),
            private_history: false,
        };
        let mine = message_color(&line, &p, &world);
        for text in ["/me waves", "/me's hat"] {
            line.text = text.into();
            assert_eq!(message_color(&line, &p, &world), mine);
        }
        line.origin = Origin::Log;
        assert_eq!(Some(message_color(&line, &p, &world)), history_tone(&p, Origin::Log));
        line.origin = Origin::Live;
        line.kind = ChatKind::Local(ChatType::Normal);
        line.source = uuid::Uuid::from_u128(7);
        line.text = "hello".into();
        let theirs = message_color(&line, &p, &world);
        assert_ne!(theirs, mine);
        for text in ["/me waves", "/me's hat"] {
            line.text = text.into();
            assert_eq!(message_color(&line, &p, &world), theirs);
        }
    }

    /// A whisper and a shout keep their sender's colour, an object's the
    /// Objects colour of Preferences (#6040), as FSChatHistory::appendMessage:
    /// only the font tells the volume (italic whisper, bold shout).
    #[test]
    fn whispers_and_shouts_keep_their_senders_colour() {
        let p = crate::theme::Theme::default().palette();
        let world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        type Kind = fn(ChatType) -> ChatKind;
        let senders: [(Kind, u128); 3] = [(ChatKind::Object, 9), (ChatKind::Local, 7), (ChatKind::Own, 0)];
        for (sender, source) in senders {
            let line = |volume| crate::world::ChatLine {
                time: std::time::UNIX_EPOCH,
                from: "Jane Doe".into(),
                text: "psst".into(),
                kind: sender(volume),
                source: uuid::Uuid::from_u128(source),
                origin: Origin::Live,
                blocked: false,
                beyond_range: false,
                speaker: Default::default(),
                private_history: false,
            };
            let said = message_color(&line(ChatType::Normal), &p, &world);
            assert_eq!(said, crate::ui::colors::chat_color(&line(ChatType::Normal), &world));
            if source == 9 {
                assert_eq!(said, crate::ui::colors::text(crate::ui::colors::get().chat_objects));
                assert_ne!(said, p.muted, "not the fixed grey of before");
            }
            for volume in [ChatType::Whisper, ChatType::Shout] {
                let line = line(volume);
                assert_eq!(message_color(&line, &p, &world), said, "{:?}", line.kind);
            }
            let whisper = message_emphasis(sender(ChatType::Whisper), false);
            assert!(whisper.italics && !whisper.strong);
            let shout = message_emphasis(sender(ChatType::Shout), false);
            assert!(shout.strong && !shout.italics);
        }
    }

    /// The thread's and the nearby cards' body colour of a contact set's
    /// member: a live keyword line takes the keyword colour, the same line
    /// without the keyword the set's, and the keyword line from the history
    /// the set's, not the keyword's (#3879).
    #[test]
    fn a_keyword_wins_over_a_set_in_the_thread_but_not_on_a_history_line() {
        use crate::ui::colors::{self, tests as fixture};
        let p = crate::theme::Theme::default().palette();
        let world = fixture::world();
        let keyword = colors::text(fixture::keyword_fixture());
        let mut line = fixture::rlva_line(ChatKind::Local(ChatType::Normal));
        let set = colors::contact_chat_color(&line, &world).expect("the set colours chat");
        assert_eq!(message_color(&line, &p, &world), set, "no keyword: the set's colour");
        line.text = "meet at the Zephyr3879 stage".into();
        assert_eq!(message_color(&line, &p, &world), keyword, "a live keyword line");
        line.origin = Origin::Log;
        assert_eq!(
            message_color(&line, &p, &world),
            set,
            "a history line: the set's, not the keyword's"
        );
    }

    /// The pills' sender names: a resident's profile (ours for our own
    /// lines), an object's inspection, nothing for a notice or a line
    /// without its source.
    #[test]
    fn a_pill_name_leads_to_its_resident_or_object() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = uuid::Uuid::from_u128(1);
        let line = |kind, source: u128| crate::world::ChatLine {
            time: std::time::SystemTime::now(),
            from: "Someone".into(),
            text: "Hello".into(),
            kind,
            source: uuid::Uuid::from_u128(source),
            origin: Origin::Live,
            blocked: false,
            beyond_range: false,
            speaker: Default::default(),
            private_history: false,
        };
        let id = uuid::Uuid::from_u128;
        assert_eq!(
            sender_link(&world, &line(ChatKind::Local(ChatType::Normal), 7)),
            Some(SenderLink::Resident(id(7)))
        );
        assert_eq!(sender_link(&world, &line(ChatKind::OWN, 0)), Some(SenderLink::Resident(id(1))));
        assert_eq!(
            sender_link(&world, &line(ChatKind::Object(ChatType::Normal), 9)),
            Some(SenderLink::Object(id(9)))
        );
        assert_eq!(sender_link(&world, &line(ChatKind::ObjectIm, 9)), Some(SenderLink::Object(id(9))));
        assert_eq!(sender_link(&world, &line(ChatKind::System, 7)), None);
        assert_eq!(sender_link(&world, &line(ChatKind::Local(ChatType::Normal), 0)), None);
    }

    /// A click on a resident's name in the pills opens the profile; the
    /// rest of the pill, and the room between the pills, let the click
    /// through to the world.
    #[test]
    fn a_click_on_a_pill_name_opens_the_profile_and_the_rest_reaches_the_world() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let orion = uuid::Uuid::from_u128(7);
        for (kind, from, source, text) in [
            (ChatKind::System, "", 0, "Nova est en ligne."),
            (ChatKind::Local(ChatType::Normal), "Orion Exemple", 7, "Bienvenue dans la démo"),
        ] {
            world.chat.push_back(crate::world::ChatLine {
                time: std::time::SystemTime::now(),
                from: from.into(),
                text: text.into(),
                kind,
                source: uuid::Uuid::from_u128(source),
                origin: Origin::Live,
                blocked: false,
                beyond_range: false,
                speaker: Default::default(),
                private_history: false,
            });
        }
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let p = crate::theme::Theme::default().palette();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1536.0, 864.0));
        let mut emoji = crate::ui::emoji::Emoji::load();
        let mut frame = |events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ui| {
                    toasts(
                        ui.ctx(),
                        &p,
                        &mut emoji,
                        &world,
                        &HashMap::new(),
                        &mut HashSet::new(),
                        &mut HashSet::new(),
                        crate::ui::chat::LinesPlace::above(800.0),
                        20.0,
                        40,
                        false,
                        true,
                        false,
                        false,
                        true,
                    )
                },
            );
            out.textures_delta.clear();
        };
        frame(Vec::new());
        frame(Vec::new());
        let name = ctx
            .memory(|m| m.area_rect(egui::Id::unique(("chat_toast_sender", 0usize))))
            .expect("the resident's name is clickable");
        // one name only: the notice has none
        assert!(
            ctx.memory(|m| m.area_rect(egui::Id::unique(("chat_toast_sender", 1usize))))
                .is_none()
        );
        let click = |at: egui::Pos2, pressed: bool| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let at = name.center();
        frame(vec![egui::Event::PointerMoved(at), click(at, true)]);
        frame(vec![click(at, false)]);
        assert_eq!(crate::ui::profile::take_open_request(&ctx), Some(orion));
        // the message after the name and the gap between pills: the world's
        let after = egui::pos2(name.right() + 40.0, name.center().y);
        frame(vec![egui::Event::PointerMoved(after)]);
        assert!(!ctx.is_pointer_over_egui(), "the message lets the pointer through");
        let between = egui::pos2(name.left() + 2.0, name.top() - 3.0);
        frame(vec![egui::Event::PointerMoved(between)]);
        assert!(!ctx.is_pointer_over_egui(), "between two pills");
    }

    #[test]
    fn channels() {
        assert_eq!(parse_channel("/5 hello"), (5, "hello".into()));
        assert_eq!(parse_channel("hello"), (0, "hello".into()));
        assert_eq!(parse_channel("/me waves"), (0, "/me waves".into()));
        assert_eq!(parse_channel("/-1 x"), (-1, "x".into()));
        // a gesture's commands to worn scripts (#952)
        assert_eq!(parse_channel("/-4242 ping"), (-4242, "ping".into()));
        assert_eq!(parse_channel("/5test"), (5, "test".into()));
        assert_eq!(parse_channel("/5-3"), (5, "-3".into()), "the sign only before the digits");
        assert_eq!(parse_channel("/-"), (0, "/-".into()));
        assert_eq!(parse_channel("/--5 x"), (0, "/--5 x".into()));
    }

    /// FIRE-24133: a conversation line opening with `/n` is said on channel
    /// n in nearby chat; any other line stays in the conversation.
    #[test]
    fn a_conversation_line_with_a_channel_goes_to_that_channel() {
        assert_eq!(im_channel_redirect("/1 example"), Some((1, "example".into())));
        assert_eq!(im_channel_redirect("/-42 ping"), Some((-42, "ping".into())));
        assert_eq!(im_channel_redirect("/7cmd"), Some((7, "cmd".into())));
        assert_eq!(im_channel_redirect("/0 hello"), Some((0, "hello".into())));
        // a bare channel says an empty line on it, as in nearby chat
        assert_eq!(im_channel_redirect("/5"), Some((5, String::new())));
        assert_eq!(im_channel_redirect("/2147483647 max"), Some((i32::MAX, "max".into())));
        assert_eq!(im_channel_redirect("/-2147483648 min"), Some((i32::MIN, "min".into())));
        // trimmed first, as sendMsgFromInputEditor does
        assert_eq!(im_channel_redirect(" /5 hi \n"), Some((5, "hi".into())));
        for stays in [
            "hello",
            "/me waves",
            "/sysinfo",
            "/-",
            "//5 again",
            "(( /5 hi ))",
            "/99999999999 too long",
            "/2147483648 too long",
            "/-2147483649 too long",
            "/--5 x",
        ] {
            assert_eq!(im_channel_redirect(stays), None, "{stays}");
        }
    }

    /// A line that is only a channel says an empty line on it, as the Legacy
    /// Viewer's chat bar does (#2095); a gesture trigger whose replacement is
    /// empty sends nothing.
    #[test]
    fn a_bare_channel_says_an_empty_line_on_it() {
        for line in ["/5", "/-1234", "/5 "] {
            let (channel, message) = parse_channel(line);
            assert!(message.is_empty() && sends_local_line(channel, &message), "{line}");
        }
        assert!(sends_local_line(0, "hello"));
        let mut manager = crate::gestures::Manager::default();
        let id = uuid::Uuid::from_u128(7);
        manager.entries.insert(
            id,
            crate::gestures::Entry {
                asset: uuid::Uuid::nil(),
                definition: aurora_assets::gesture::Gesture {
                    trigger: "/wave".into(),
                    ..Default::default()
                },
            },
        );
        manager.active.insert(id);
        let (channel, message, _, gesture) = prepare_local_line(&mut manager, "/wave", LineRewrite::default(), ChatType::Normal);
        assert_eq!((channel, message.as_str(), gesture), (0, "", Some(id)));
        assert!(!sends_local_line(channel, &message));
    }

    /// FSNearbyChat::sendChatFromViewer: talk, shout or whisper by the
    /// volume, on channel 0 only; the typing notices never animate.
    #[test]
    fn a_local_line_plays_the_animation_of_its_volume_on_channel_zero_only() {
        assert_eq!(chat_animation(0, ChatType::Normal), Some(ANIM_AGENT_TALK));
        assert_eq!(chat_animation(0, ChatType::Shout), Some(ANIM_AGENT_SHOUT));
        assert_eq!(chat_animation(0, ChatType::Whisper), Some(ANIM_AGENT_WHISPER));
        for channel in [5, -1, i32::MAX] {
            for kind in [ChatType::Normal, ChatType::Shout, ChatType::Whisper] {
                assert_eq!(chat_animation(channel, kind), None, "{channel} {kind:?}");
            }
        }
        for kind in [ChatType::StartTyping, ChatType::StopTyping, ChatType::OwnerSay] {
            assert_eq!(chat_animation(0, kind), None, "{kind:?}");
        }
        // the ids of llanimationstates.cpp, as the built-in gestures name them
        assert_eq!(ANIM_AGENT_TALK.to_string(), "5c682a95-6da4-a463-0bf6-0f5b7be129d1");
        assert_eq!(ANIM_AGENT_SHOUT.to_string(), "6bd01860-4ebd-127a-bb3d-d1427e8e0c42");
        assert_eq!(ANIM_AGENT_WHISPER.to_string(), "7693f268-06c7-ea71-fa21-2b30d6533f8f");
        assert!(crate::settings::Settings::default().play_chat_anim, "PlayChatAnim is on by default");
    }

    /// A gesture's replacement may itself open with a channel: the Legacy
    /// Viewer reads it from the revised line, so "/cap" replaced by
    /// "/1capture" speaks on channel 1 (#1916).
    #[test]
    fn gesture_replacement_channel_is_read_from_the_revised_line() {
        let mut manager = crate::gestures::Manager::default();
        let id = uuid::Uuid::from_u128(1);
        manager.entries.insert(
            id,
            crate::gestures::Entry {
                asset: uuid::Uuid::nil(),
                definition: aurora_assets::gesture::Gesture {
                    trigger: "/cap".into(),
                    replacement: "/1capture".into(),
                    ..Default::default()
                },
            },
        );
        manager.active.insert(id);
        assert_eq!(
            prepare_local_line(&mut manager, "/cap", LineRewrite::default(), ChatType::Normal),
            (1, "capture".into(), ChatType::Normal, Some(id))
        );
        // only a leading channel is read: further in the line it stays text
        assert_eq!(
            prepare_local_line(&mut manager, "say /cap", LineRewrite::default(), ChatType::Normal),
            (0, "say /1capture".into(), ChatType::Normal, Some(id))
        );
        // the same channel forms as parse_channel
        if let Some(entry) = manager.entries.get_mut(&id) {
            entry.definition.replacement = "/-4242 ping".into();
        }
        assert_eq!(
            prepare_local_line(&mut manager, "/cap", LineRewrite::default(), ChatType::Normal),
            (-4242, "ping".into(), ChatType::Normal, Some(id))
        );
        if let Some(entry) = manager.entries.get_mut(&id) {
            entry.definition.replacement = "/5 test".into();
        }
        assert_eq!(
            prepare_local_line(&mut manager, "/cap", LineRewrite::default(), ChatType::Normal),
            (5, "test".into(), ChatType::Normal, Some(id))
        );
        // no gesture: the MU* pose alone, and only when asked for
        assert_eq!(
            prepare_local_line(
                &mut manager,
                ":waves",
                LineRewrite {
                    colon_emote: true,
                    ..Default::default()
                },
                ChatType::Normal
            ),
            (0, "/me waves".into(), ChatType::Normal, None)
        );
        assert_eq!(
            prepare_local_line(&mut manager, ":waves", LineRewrite::default(), ChatType::Normal),
            (0, ":waves".into(), ChatType::Normal, None)
        );
        // disabled gestures leave the line untouched
        manager.enabled = false;
        assert_eq!(
            prepare_local_line(&mut manager, "/cap", LineRewrite::default(), ChatType::Normal),
            (0, "/cap".into(), ChatType::Normal, None)
        );
    }

    /// processChatTypeTriggers (Second Life viewer and Firestorm): the
    /// trigger and one space leave the line, which takes the trigger's
    /// volume only when it was going out at normal volume.
    #[test]
    fn whisper_and_shout_triggers_set_the_volume_of_a_normal_line() {
        let trigger = |text: &str, volume: ChatType| {
            let mut text = text.to_owned();
            let volume = chat_type_trigger(&mut text, volume);
            (text, volume)
        };
        assert_eq!(trigger("/shout hello", ChatType::Normal), ("hello".into(), ChatType::Shout));
        assert_eq!(trigger("/whisper psst", ChatType::Normal), ("psst".into(), ChatType::Whisper));
        // without case, one space taken, the trigger alone leaves nothing
        assert_eq!(trigger("/SHOUT hi", ChatType::Normal), ("hi".into(), ChatType::Shout));
        assert_eq!(trigger("/shout  two", ChatType::Normal), (" two".into(), ChatType::Shout));
        assert_eq!(trigger("/whisper", ChatType::Normal), (String::new(), ChatType::Whisper));
        // a plain prefix, as in the source
        assert_eq!(trigger("/shouted", ChatType::Normal), ("ed".into(), ChatType::Shout));
        // a volume chosen otherwise is kept, the trigger still leaves
        assert_eq!(trigger("/shout hi", ChatType::Whisper), ("hi".into(), ChatType::Whisper));
        assert_eq!(trigger("/whisper hi", ChatType::Shout), ("hi".into(), ChatType::Shout));
        // only at the start of the line
        assert_eq!(trigger("say /shout", ChatType::Normal), ("say /shout".into(), ChatType::Normal));
        assert_eq!(trigger("/sho", ChatType::Normal), ("/sho".into(), ChatType::Normal));
        assert_eq!(trigger("/é", ChatType::Normal), ("/é".into(), ChatType::Normal));

        // in the nearby chat line: after the gesture, before the channel
        let mut manager = crate::gestures::Manager::default();
        assert_eq!(
            prepare_local_line(&mut manager, "/shout /5 open", LineRewrite::default(), ChatType::Normal),
            (5, "open".into(), ChatType::Shout, None)
        );
        assert_eq!(
            prepare_local_line(&mut manager, "/5 /shout open", LineRewrite::default(), ChatType::Normal),
            (5, "/shout open".into(), ChatType::Normal, None)
        );
        let id = uuid::Uuid::from_u128(3);
        manager.entries.insert(
            id,
            crate::gestures::Entry {
                asset: uuid::Uuid::nil(),
                definition: aurora_assets::gesture::Gesture {
                    trigger: "/yell".into(),
                    replacement: "/shout HEY".into(),
                    ..Default::default()
                },
            },
        );
        manager.active.insert(id);
        assert_eq!(
            prepare_local_line(&mut manager, "/yell", LineRewrite::default(), ChatType::Normal),
            (0, "HEY".into(), ChatType::Shout, Some(id))
        );
    }

    #[test]
    fn chat_type_triggers_complete_from_two_letters() {
        assert_eq!(complete_chat_type_trigger("/s"), Some("/shout"));
        assert_eq!(complete_chat_type_trigger("/WH"), Some("/whisper"));
        assert_eq!(complete_chat_type_trigger("/shout"), Some("/shout"));
        assert_eq!(complete_chat_type_trigger("/"), None);
        assert_eq!(complete_chat_type_trigger("/shout "), None);
        assert_eq!(complete_chat_type_trigger("/x"), None);
        assert_eq!(complete_chat_type_trigger("/é"), None);
    }

    /// ":" as "/me" (FSCommon::applyMuPose): poses and possessives become
    /// emotes, smileys and short lines stay as they are.
    #[test]
    fn colon_emote_follows_the_mu_pose_rule() {
        let pose = |text: &str| {
            let mut text = text.to_owned();
            colon_emote(&mut text);
            text
        };
        assert_eq!(pose(":waves"), "/me waves");
        assert_eq!(pose(":'s here"), "/me's here");
        assert_eq!(pose(":été là"), "/me été là", "a letter beyond ASCII is a pose");
        for kept in [":)", ":-) hi", ":3 cute", ": spaced", ":D!", ":ab", "hello :waves", "/me waves", ""] {
            assert_eq!(pose(kept), kept);
        }
        // more than three bytes, as the Legacy Viewer counts them
        assert_eq!(pose(":abc"), "/me abc");
        assert_eq!(pose(":'s"), ":'s");
        assert_eq!(parse_channel("/hudping"), (0, "/hudping".into()));
    }

    /// "((" closed by "))" (FSCommon::applyAutoCloseOoc): spaced like the
    /// opening, a space before a closing parenthesis, one pair only, and the
    /// square brackets alike.
    #[test]
    fn auto_close_ooc_follows_the_legacy_rule() {
        let close = |text: &str| {
            let mut text = text.to_owned();
            auto_close_ooc(&mut text);
            text
        };
        assert_eq!(close("(( brb"), "(( brb ))");
        assert_eq!(close("((brb"), "((brb))");
        assert_eq!(close("((brb :)"), "((brb :) ))", "no triple parenthesis");
        assert_eq!(close("[[ afk"), "[[ afk ]]");
        assert_eq!(close("[[afk"), "[[afk]]");
        assert_eq!(close("[[afk [x]"), "[[afk [x] ]]");
        assert_eq!(close("((ooc)) and [[ more"), "((ooc)) and [[ more ]]", "the closed pair is skipped");
        assert_eq!(close("(( a [[ b"), "(( a [[ b ))", "one pair per line");
        for kept in ["hello", "(( done ))", "((x)) ((y", "))((", "( single", "", "été (( là ))"] {
            assert_eq!(close(kept), kept);
        }
        // the close runs before the pose, as in the conversations' send
        let mut line = ":waves ((brb".to_owned();
        LineRewrite {
            close_ooc: true,
            colon_emote: true,
        }
        .apply(&mut line);
        assert_eq!(line, "/me waves ((brb))");
        let mut line = "((brb".to_owned();
        LineRewrite::default().apply(&mut line);
        assert_eq!(line, "((brb", "off by default, like the Legacy Viewer");
    }

    use crate::ui::widgets::elide_tests::{Frames, LONG, SHORT, WIDE, painted, tooltip_shown};

    #[test]
    fn opening_conversations_focuses_the_selected_chat_without_taking_it_back() {
        for style in [
            crate::settings::ChatStyle::Aurora,
            crate::settings::ChatStyle::Compact,
            crate::settings::ChatStyle::Bubbles,
            crate::settings::ChatStyle::Legacy,
        ] {
            let mut frames = Frames::new();
            let ctx = frames.ctx.clone();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let p = theme.palette();
            let icons = crate::ui::icons::Icons::load(&ctx, None);
            let mut emoji = crate::ui::emoji::Emoji::load();
            let pics = HashMap::new();
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            let (a, b) = (uuid::Uuid::from_u128(0xA), uuid::Uuid::from_u128(0xB));
            world.social.session_mut(a);
            world.social.session_mut(b);
            let gestures = crate::gestures::Manager::default();
            let mut st = ChatUi {
                style,
                selected: Some(a),
                ..Default::default()
            };
            st.draft_mut(Some(a)).push_str("draft ");
            st.draft_mut(Some(b)).push_str("other draft");
            let mut contacts = super::super::contacts::ContactsUi::default();
            let mut contacts_settings = super::super::contacts::ContactsSettings::default();
            let other_id = egui::Id::unique("other_conversation_field");
            let mut other = String::new();
            let mut frame = |st: &mut ChatUi, mut open, events| {
                frames.run(events, |ui| {
                    ui.add(egui::TextEdit::singleline(&mut other).id(other_id));
                    show(
                        ui.ctx(),
                        &p,
                        &icons,
                        &mut emoji,
                        &pics,
                        &pics,
                        &mut world,
                        &gestures,
                        st,
                        &mut contacts,
                        &mut contacts_settings,
                        false,
                        None,
                        &mut open,
                    );
                });
            };
            super::super::widgets::minimize_floater(&ctx, "conversations");
            frame(&mut st, true, Vec::new());
            assert!(!st.conv_focus_request, "a minimized window does not queue keyboard focus");
            super::super::widgets::expand_floater(&ctx, "conversations");
            for _ in 0..3 {
                frame(&mut st, true, Vec::new());
            }
            let field = |chat| egui::Id::unique(("conv_input", chat));
            assert!(ctx.memory(|m| m.has_focus(field(Some(a)))), "{style:?}");
            frame(&mut st, true, vec![egui::Event::Text("hello".into())]);
            assert_eq!(st.draft_mut(Some(a)), "draft hello");
            assert_eq!(st.draft_mut(Some(b)), "other draft");
            assert!(st.side_filter.is_empty());
            let other_field = if style.workspace() { sidebar::search_id() } else { other_id };
            ctx.memory_mut(|m| m.request_focus(other_field));
            frame(&mut st, true, Vec::new());
            frame(&mut st, true, vec![egui::Event::Text("filter".into())]);
            assert!(ctx.memory(|m| m.has_focus(other_field)));
            assert_eq!(st.draft_mut(Some(a)), "draft hello");
            assert_eq!(st.side_filter, if style.workspace() { "filter" } else { "" });
            frame(&mut st, false, Vec::new());
            frame(&mut st, true, Vec::new());
            assert!(ctx.memory(|m| m.has_focus(field(Some(a)))));
            frame(&mut st, true, vec![egui::Event::Text("!".into())]);
            assert_eq!(st.draft_mut(Some(a)), "draft hello!");
            super::super::widgets::minimize_floater(&ctx, "conversations");
            frame(&mut st, true, Vec::new());
            frame(&mut st, true, Vec::new());
            super::super::widgets::expand_floater(&ctx, "conversations");
            for _ in 0..3 {
                frame(&mut st, true, Vec::new());
            }
            assert!(
                ctx.memory(|m| m.has_focus(field(Some(a)))),
                "expanding restores the selected chat's focus"
            );
            frame(&mut st, false, Vec::new());
            st.selected = Some(b);
            frame(&mut st, true, Vec::new());
            frame(&mut st, true, vec![egui::Event::Text("!".into())]);
            assert_eq!(st.draft_mut(Some(b)), "other draft!");
            assert_eq!(st.draft_mut(Some(a)), "draft hello!");
            frame(&mut st, false, Vec::new());
            st.selected = None;
            frame(&mut st, true, Vec::new());
            frame(&mut st, true, vec![egui::Event::Text("nearby".into())]);
            assert_eq!(st.draft_mut(None), "nearby");
            assert_eq!(other, if style.workspace() { "" } else { "filter" });
        }
    }

    /// #4628: a press anywhere in the Conversations window that focuses
    /// nothing of its own (its title bar here) gives the keyboard to the
    /// conversation's field, as focusFirstItem does (FSFloaterIM), so that
    /// what is typed next is not a key of the world; a field pressed keeps
    /// it, inside the window or outside it.
    #[test]
    fn a_press_in_the_conversations_window_gives_its_field_the_keyboard() {
        for style in [
            crate::settings::ChatStyle::Aurora,
            crate::settings::ChatStyle::Compact,
            crate::settings::ChatStyle::Bubbles,
            crate::settings::ChatStyle::Legacy,
        ] {
            let mut frames = Frames::new();
            let ctx = frames.ctx.clone();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let p = theme.palette();
            let icons = crate::ui::icons::Icons::load(&ctx, None);
            let mut emoji = crate::ui::emoji::Emoji::load();
            let pics = HashMap::new();
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            let a = uuid::Uuid::from_u128(0xA);
            world.social.session_mut(a);
            let gestures = crate::gestures::Manager::default();
            let mut st = ChatUi {
                style,
                selected: Some(a),
                ..Default::default()
            };
            let mut contacts = super::super::contacts::ContactsUi::default();
            let mut contacts_settings = super::super::contacts::ContactsSettings::default();
            // a field of the screen behind the window (the world's side)
            let other_id = egui::Id::unique("field_behind_conversations");
            let mut other = String::new();
            let mut frame = |st: &mut ChatUi, events: Vec<egui::Event>| {
                frames.run(events, |ui| {
                    ui.add(egui::TextEdit::singleline(&mut other).id(other_id));
                    let mut open = true;
                    show(
                        ui.ctx(),
                        &p,
                        &icons,
                        &mut emoji,
                        &pics,
                        &pics,
                        &mut world,
                        &gestures,
                        st,
                        &mut contacts,
                        &mut contacts_settings,
                        false,
                        None,
                        &mut open,
                    );
                })
            };
            /// A press and its release at `at`, the pointer brought there.
            fn click<R>(frame: &mut impl FnMut(&mut ChatUi, Vec<egui::Event>) -> R, st: &mut ChatUi, at: egui::Pos2) -> R {
                let press = |pressed| egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                frame(st, vec![egui::Event::PointerMoved(at), press(true)]);
                frame(st, vec![press(false)])
            }
            for _ in 0..2 {
                frame(&mut st, Vec::new());
            }
            let texts = frame(&mut st, Vec::new());
            let field = egui::Id::unique(("conv_input", Some(a)));
            let focused = |id| ctx.memory(|m| m.has_focus(id));
            assert!(focused(field), "{style:?}: the window opened");
            // the field behind takes the keyboard
            let behind = ctx.read_response(other_id).expect("the field behind").rect.center();
            click(&mut frame, &mut st, behind);
            assert!(focused(other_id), "{style:?}: a field outside the window keeps its press");
            let window = ctx
                .memory(|m| m.area_rect(egui::Id::unique("conversations")))
                .expect("the Conversations window");
            assert!(!window.contains(behind), "{style:?}: the field behind is in sight");
            // the places the report names, the keyboard behind the window
            // before each: the title bar, the list of conversations under
            // its entries, the strip between the lines and the field
            let nearby = texts
                .iter()
                .filter(|t| t.source == aurora_i18n::tr!("common-nearby-chat") && window.contains(t.rect.center()))
                .map(|t| t.rect)
                .min_by(|x, y| x.left().total_cmp(&y.left()))
                .expect("the list's Nearby chat entry");
            let input = ctx.read_response(field).expect("the conversation's field").rect;
            for (place, at) in [
                ("the title bar", egui::pos2(window.center().x, window.top() + 10.0)),
                ("the list", egui::pos2(nearby.center().x, nearby.bottom() + 120.0)),
                ("the strip above the field", egui::pos2(input.center().x, input.top() - 4.0)),
            ] {
                assert!(window.contains(at) && !input.contains(at), "{style:?}: {place} at {at:?}");
                click(&mut frame, &mut st, behind);
                assert!(focused(other_id), "{style:?}");
                click(&mut frame, &mut st, at);
                assert!(
                    focused(field),
                    "{style:?}: a press on {place} at {at:?} gives the field the keyboard"
                );
            }
            frame(&mut st, vec![egui::Event::Text("hi".into())]);
            assert_eq!(st.draft_mut(Some(a)), "hi", "{style:?}");
            // a field of the window pressed keeps the keyboard
            if style.workspace() {
                let search = ctx.read_response(sidebar::search_id()).expect("the column's search").rect.center();
                click(&mut frame, &mut st, search);
                assert!(focused(sidebar::search_id()), "{style:?}: the search keeps its press");
                assert!(!focused(field), "{style:?}");
            }
            // the conversation in a window of its own: its title bar
            st.demo_pop_out(&ctx, Some(a), egui::pos2(40.0, 120.0), egui::vec2(420.0, 300.0));
            for _ in 0..3 {
                frame(&mut st, Vec::new());
            }
            let own = ctx
                .memory(|m| m.area_rect(egui::Id::unique(popout::floater_id(Some(a)).as_str())))
                .expect("the conversation's own window");
            assert!(!own.contains(behind) && !own.intersects(window), "{style:?}: {own:?}");
            click(&mut frame, &mut st, behind);
            assert!(focused(other_id), "{style:?}");
            click(&mut frame, &mut st, egui::pos2(own.center().x, own.top() + 10.0));
            assert!(focused(field), "{style:?}: its own window's title bar gives its field the keyboard");
            frame(&mut st, vec![egui::Event::Text("!".into())]);
            assert_eq!(st.draft_mut(Some(a)), "hi!", "{style:?}");
            drop(frame);
            assert!(other.is_empty(), "{style:?}: nothing typed went behind the window");
        }
    }

    /// A tab chosen in the list gives its field the keyboard; what is typed
    /// stays with its conversation when another tab is shown, and goes when
    /// the conversation closes.
    #[test]
    fn each_tab_keeps_its_draft_and_takes_the_keyboard() {
        for style in [
            crate::settings::ChatStyle::Aurora,
            crate::settings::ChatStyle::Compact,
            crate::settings::ChatStyle::Bubbles,
            crate::settings::ChatStyle::Legacy,
        ] {
            each_tab_keeps_its_draft_and_takes_the_keyboard_in(style);
        }
    }

    fn each_tab_keeps_its_draft_and_takes_the_keyboard_in(style: crate::settings::ChatStyle) {
        let mut frames = Frames::new();
        let p = crate::theme::Theme::default().palette();
        let icons = crate::ui::icons::Icons::load(&frames.ctx, None);
        let mut emoji = crate::ui::emoji::Emoji::load();
        let pics = HashMap::new();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let (a, b) = (uuid::Uuid::from_u128(0xA), uuid::Uuid::from_u128(0xB));
        world.social.session_mut(a);
        world.social.session_mut(b);
        let gestures = crate::gestures::Manager::default();
        let mut st = ChatUi {
            style,
            ..ChatUi::default()
        };
        let mut contacts = crate::ui::contacts::ContactsUi::default();
        let mut contacts_settings = crate::ui::contacts::ContactsSettings::default();
        let mut open = true;
        let ctx = frames.ctx.clone();
        let mut frame = |st: &mut ChatUi, events: Vec<egui::Event>| {
            frames.run(events, |ui| {
                show(
                    ui.ctx(),
                    &p,
                    &icons,
                    &mut emoji,
                    &pics,
                    &pics,
                    &mut world,
                    &gestures,
                    st,
                    &mut contacts,
                    &mut contacts_settings,
                    false,
                    None,
                    &mut open,
                );
            });
        };
        let field = |c: Option<uuid::Uuid>| egui::Id::unique(("conv_input", c));
        for (tab, text) in [(Some(a), "to A"), (Some(b), "to B"), (None, "nearby")] {
            st.select_tab(tab);
            frame(&mut st, Vec::new());
            frame(&mut st, Vec::new());
            assert!(ctx.memory(|m| m.has_focus(field(tab))), "{tab:?} takes the keyboard");
            frame(&mut st, vec![egui::Event::Text(text.into())]);
        }
        assert_eq!(st.draft_mut(Some(a)), "to A");
        assert_eq!(st.draft_mut(Some(b)), "to B");
        assert_eq!(st.draft_mut(None), "nearby");
        // back on A: its own text, typed on after the cursor at its end
        st.select_tab(Some(a));
        frame(&mut st, Vec::new());
        frame(&mut st, Vec::new());
        frame(&mut st, vec![egui::Event::Text("!".into())]);
        assert_eq!(st.draft_mut(Some(a)), "to A!");
        assert_eq!(st.draft_mut(Some(b)), "to B");
        st.forget(b);
        assert_eq!(st.draft_mut(Some(b)), "");
    }

    /// A conversation opened by the user (a contact's double click, #405)
    /// shows up with its field taking the keyboard; one opened with
    /// `focus_im` alone (a call) leaves the keyboard where it was.
    #[test]
    fn a_conversation_opened_to_type_takes_the_keyboard() {
        for style in [
            crate::settings::ChatStyle::Aurora,
            crate::settings::ChatStyle::Compact,
            crate::settings::ChatStyle::Bubbles,
            crate::settings::ChatStyle::Legacy,
        ] {
            a_conversation_opened_to_type_takes_the_keyboard_in(style);
        }
    }

    fn a_conversation_opened_to_type_takes_the_keyboard_in(style: crate::settings::ChatStyle) {
        let mut frames = Frames::new();
        let p = crate::theme::Theme::default().palette();
        let icons = crate::ui::icons::Icons::load(&frames.ctx, None);
        let mut emoji = crate::ui::emoji::Emoji::load();
        let pics = HashMap::new();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let (a, b) = (uuid::Uuid::from_u128(0xA), uuid::Uuid::from_u128(0xB));
        world.social.session_mut(a);
        world.social.session_mut(b);
        let gestures = crate::gestures::Manager::default();
        let mut st = ChatUi {
            style,
            ..ChatUi::default()
        };
        let mut contacts = crate::ui::contacts::ContactsUi::default();
        let mut contacts_settings = crate::ui::contacts::ContactsSettings::default();
        let mut open = true;
        let ctx = frames.ctx.clone();
        let mut frame = |st: &mut ChatUi, world: &mut World, open: &mut bool| {
            frames.run(Vec::new(), |ui| {
                show(
                    ui.ctx(),
                    &p,
                    &icons,
                    &mut emoji,
                    &pics,
                    &pics,
                    world,
                    &gestures,
                    st,
                    &mut contacts,
                    &mut contacts_settings,
                    false,
                    None,
                    open,
                );
            });
        };
        let field = |c: uuid::Uuid| egui::Id::unique(("conv_input", Some(c)));
        // opened by a call: shown, the keyboard stays nowhere
        world.focus_conversation(a, false);
        frame(&mut st, &mut world, &mut open);
        frame(&mut st, &mut world, &mut open);
        assert_eq!(st.selected, Some(a));
        assert!(ctx.memory(|m| m.focused()).is_none());
        // opened by the user: shown and ready to type in
        world.focus_conversation(b, true);
        frame(&mut st, &mut world, &mut open);
        frame(&mut st, &mut world, &mut open);
        assert_eq!(st.selected, Some(b));
        assert!(ctx.memory(|m| m.has_focus(field(b))));
        // Send IM with the window minimized (#704, App::open_conversation_to_type):
        // it expands on the asked conversation, ready to type in
        crate::ui::widgets::minimize_floater(&ctx, "conversations");
        frame(&mut st, &mut world, &mut open);
        frame(&mut st, &mut world, &mut open);
        assert!(crate::ui::widgets::floater_minimized(&ctx, "conversations"));
        world.focus_conversation(a, true);
        crate::ui::notifications::open_conversations(&ctx, &mut open);
        for _ in 0..4 {
            frame(&mut st, &mut world, &mut open);
        }
        assert!(open && !crate::ui::widgets::floater_minimized(&ctx, "conversations"));
        assert_eq!(st.selected, Some(a));
        assert!(ctx.memory(|m| m.has_focus(field(a))));
    }

    /// A drag across the lines selects their text without moving the
    /// window; with the keyboard on them Ctrl+A selects the conversation,
    /// a copy gives it with the senders, and what is typed goes to the field.
    #[test]
    fn the_lines_select_and_copy_like_a_transcript() {
        select_and_copy_like_a_transcript(crate::settings::ChatStyle::Bubbles);
    }

    /// The same in Aurora's workspace, roomy and compact.
    #[test]
    fn the_workspace_lines_select_and_copy_like_a_transcript() {
        select_and_copy_like_a_transcript(crate::settings::ChatStyle::Aurora);
        select_and_copy_like_a_transcript(crate::settings::ChatStyle::Compact);
    }

    /// A drag of the lines' scroll bar leaves them the keyboard: the
    /// selection still copies after it, as LLFloater::setFocus keeps a
    /// focused child (the bar takes no keyboard of its own).
    #[test]
    fn a_drag_of_the_scroll_bar_leaves_the_selection_its_copy() {
        let mut frames = Frames::new();
        let p = crate::theme::Theme::default().palette();
        let icons = crate::ui::icons::Icons::load(&frames.ctx, None);
        let mut emoji = crate::ui::emoji::Emoji::load();
        let pics = HashMap::new();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        // more lines than the window holds: the bar shows
        for i in 0..80 {
            world.chat.push_back(crate::world::ChatLine {
                time: std::time::SystemTime::now(),
                from: "Jane".into(),
                text: format!("line {i}"),
                kind: ChatKind::Local(ChatType::Normal),
                source: uuid::Uuid::from_u128(0xA),
                origin: Origin::Live,
                blocked: false,
                beyond_range: false,
                speaker: Default::default(),
                private_history: false,
            });
            world.chat_clock.pushed_back();
        }
        let gestures = crate::gestures::Manager::default();
        let mut st = ChatUi {
            style: crate::settings::ChatStyle::Bubbles,
            ..ChatUi::default()
        };
        let mut contacts = crate::ui::contacts::ContactsUi::default();
        let mut contacts_settings = crate::ui::contacts::ContactsSettings::default();
        let mut open = true;
        let ctx = frames.ctx.clone();
        let mut frame = |st: &mut ChatUi, events: Vec<egui::Event>| {
            frames.run_with_output(events, |ui| {
                show(
                    ui.ctx(),
                    &p,
                    &icons,
                    &mut emoji,
                    &pics,
                    &pics,
                    &mut world,
                    &gestures,
                    st,
                    &mut contacts,
                    &mut contacts_settings,
                    false,
                    None,
                    &mut open,
                );
            })
        };
        let copied = |out: &egui::PlatformOutput| {
            out.commands.iter().find_map(|c| match c {
                egui::OutputCommand::CopyText(t) => Some(t.clone()),
                _ => None,
            })
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let mut texts = Vec::new();
        for _ in 0..3 {
            texts = frame(&mut st, Vec::new()).0;
        }
        // the keyboard on the lines (a click on one), then all of them selected
        let last = painted(&texts, "line 79").rect;
        let on = last.center();
        frame(&mut st, vec![egui::Event::PointerMoved(on), button(on, true)]);
        frame(&mut st, vec![button(on, false)]);
        let ctrl_a = egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        frame(&mut st, vec![ctrl_a]);
        let (_, out) = frame(&mut st, vec![egui::Event::Copy]);
        assert_eq!(copied(&out).expect("everything is copied").lines().count(), 80);
        // the bar's thumb, at the bottom of the lines' scroll area (the
        // conversation stays at its end), dragged up
        let layer = ctx.layer_id_at(on).expect("the window under the lines");
        let (area, lines, _) = ctx
            .data(|d| d.get_temp::<(egui::Rect, egui::Id, u64)>(lines_focus_id(layer)))
            .expect("the lines' scroll area");
        let scroll = ctx.global_style().spacing.scroll;
        let thumb = egui::pos2(
            area.right() - scroll.bar_outer_margin - scroll.bar_width / 2.0,
            area.bottom() - 12.0,
        );
        frame(&mut st, vec![egui::Event::PointerMoved(thumb), button(thumb, true)]);
        let up = thumb - egui::vec2(0.0, 60.0);
        frame(&mut st, vec![egui::Event::PointerMoved(up)]);
        frame(&mut st, vec![button(up, false)]);
        assert!(ctx.memory(|m| m.has_focus(lines)), "the lines keep the keyboard");
        let (_, out) = frame(&mut st, vec![egui::Event::Copy]);
        let text = copied(&out).expect("the selection is still copied after the drag");
        assert_eq!(text.lines().count(), 80, "{text:?}");
    }

    /// The same in the Lines (Legacy) style, its messages as plain text
    /// lines (PlainTextChatHistory, #6086) and under their header strips; a
    /// drag from a plain text line's time or name takes them too.
    #[test]
    fn the_plain_text_lines_select_and_copy_like_a_transcript() {
        select_and_copy_in(crate::settings::ChatStyle::Legacy, true);
        select_and_copy_in(crate::settings::ChatStyle::Legacy, false);
    }

    /// A plain text line is "[time] Name: text" on one row, the name a link
    /// to the profile; off, the name and the time stand on a header strip
    /// above the text.
    #[test]
    fn a_plain_text_line_is_its_time_name_and_text() {
        // one time for every line and the expected stamp: a minute that
        // turns between them would change the text
        let t = std::time::SystemTime::now();
        let lines = |plain: bool, times: bool| {
            let mut frames = Frames::new();
            let p = crate::theme::Theme::default().palette();
            let icons = crate::ui::icons::Icons::load(&frames.ctx, None);
            let mut emoji = crate::ui::emoji::Emoji::load();
            let pics = HashMap::new();
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            for (from, text, kind) in [
                ("Jane", "hello there", ChatKind::Local(ChatType::Normal)),
                ("Jane", "/me waves", ChatKind::Local(ChatType::Normal)),
                ("Jane", "Jane Doe is online.", ChatKind::System),
                ("", "nameless words", ChatKind::Local(ChatType::Normal)),
            ] {
                world.chat.push_back(crate::world::ChatLine {
                    time: t,
                    from: from.into(),
                    text: text.into(),
                    kind,
                    source: uuid::Uuid::from_u128(0xA),
                    origin: Origin::Live,
                    blocked: false,
                    beyond_range: false,
                    speaker: Default::default(),
                    private_history: false,
                });
                world.chat_clock.pushed_back();
            }
            let gestures = crate::gestures::Manager::default();
            let mut st = ChatUi {
                style: crate::settings::ChatStyle::Legacy,
                plain_text: plain,
                timestamps_nearby: times,
                ..ChatUi::default()
            };
            let mut contacts = crate::ui::contacts::ContactsUi::default();
            let mut contacts_settings = crate::ui::contacts::ContactsSettings::default();
            let mut open = true;
            let mut texts = Vec::new();
            for _ in 0..3 {
                texts = frames.run(Vec::new(), |ui| {
                    show(
                        ui.ctx(),
                        &p,
                        &icons,
                        &mut emoji,
                        &pics,
                        &pics,
                        &mut world,
                        &gestures,
                        &mut st,
                        &mut contacts,
                        &mut contacts_settings,
                        false,
                        None,
                        &mut open,
                    );
                });
            }
            texts
        };
        let sources = |texts: &[crate::ui::widgets::elide_tests::Text]| texts.iter().map(|t| t.source.clone()).collect::<Vec<_>>();
        let texts = lines(true, true);
        let stamp = format!("[{}] ", hhmm(t));
        let row = |source: &str| painted(&texts, source).rect.center().y;
        let text = row("hello there");
        // the time, the name and its colon on the text's row, before it
        assert!(
            texts.iter().filter(|t| t.source == stamp).count() >= 4,
            "a time on each line: {:?}",
            sources(&texts)
        );
        let name = painted(&texts, "Jane");
        assert!((name.rect.center().y - text).abs() < 2.0, "the name on the text's row");
        assert!(name.rect.right() < painted(&texts, "hello there").rect.left());
        assert!(texts.iter().any(|t| t.source == ":" && (t.rect.center().y - text).abs() < 2.0));
        // an emote: the name and its action, no colon; a notice: its text
        assert!(
            texts.iter().any(|t| t.source == "Jane" && t.rect.center().y > text + 4.0),
            "the emote's name"
        );
        assert!(row(" waves") > text && row("Jane Doe is online.") > row(" waves"));
        // no header strip: the next line follows right under the first one
        assert!(row(" waves") - text < 24.0, "{:?}", sources(&texts));
        // a line with no name has no colon before its text
        let nameless = row("nameless words");
        assert!(
            !texts.iter().any(|t| t.source == ":" && (t.rect.center().y - nameless).abs() < 2.0),
            "{:?}",
            sources(&texts)
        );
        // "Show time" off: the lines start with their names
        let texts = lines(true, false);
        assert!(!texts.iter().any(|t| t.source == stamp), "{:?}", sources(&texts));
        let name = painted(&texts, "Jane");
        assert!((name.rect.center().y - painted(&texts, "hello there").rect.center().y).abs() < 2.0);
        // the header strips: the name above its text
        let texts = lines(false, true);
        let name = painted(&texts, "Jane");
        assert!(
            name.rect.center().y < painted(&texts, "hello there").rect.top(),
            "{:?}",
            sources(&texts)
        );
    }

    fn select_and_copy_like_a_transcript(style: crate::settings::ChatStyle) {
        select_and_copy_in(style, false);
    }

    fn select_and_copy_in(style: crate::settings::ChatStyle, plain_text: bool) {
        let mut frames = Frames::new();
        let p = crate::theme::Theme::default().palette();
        let icons = crate::ui::icons::Icons::load(&frames.ctx, None);
        let mut emoji = crate::ui::emoji::Emoji::load();
        let pics = HashMap::new();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for (from, source, text) in [("Jane", 0xA, "hello there"), ("Bob", 0xB, "hi Jane"), ("Jane", 0xA, "bye now")] {
            world.chat.push_back(crate::world::ChatLine {
                time: std::time::SystemTime::now(),
                from: from.into(),
                text: text.into(),
                kind: ChatKind::Local(ChatType::Normal),
                source: uuid::Uuid::from_u128(source),
                origin: Origin::Live,
                blocked: false,
                beyond_range: false,
                speaker: Default::default(),
                private_history: false,
            });
            world.chat_clock.pushed_back();
        }
        let gestures = crate::gestures::Manager::default();
        let mut st = ChatUi {
            style,
            plain_text,
            // (the plain text lines with their times; the other styles as
            // before)
            timestamps_nearby: plain_text,
            ..ChatUi::default()
        };
        let mut contacts = crate::ui::contacts::ContactsUi::default();
        let mut contacts_settings = crate::ui::contacts::ContactsSettings::default();
        let mut open = true;
        let ctx = frames.ctx.clone();
        let mut frame = |st: &mut ChatUi, events: Vec<egui::Event>| {
            frames.run_with_output(events, |ui| {
                show(
                    ui.ctx(),
                    &p,
                    &icons,
                    &mut emoji,
                    &pics,
                    &pics,
                    &mut world,
                    &gestures,
                    st,
                    &mut contacts,
                    &mut contacts_settings,
                    false,
                    None,
                    &mut open,
                );
            })
        };
        let copied = |out: &egui::PlatformOutput| {
            out.commands.iter().find_map(|c| match c {
                egui::OutputCommand::CopyText(t) => Some(t.clone()),
                _ => None,
            })
        };
        let mut texts = Vec::new();
        for _ in 0..3 {
            texts = frame(&mut st, Vec::new()).0;
        }
        let first = painted(&texts, "hello there").rect;
        let second = painted(&texts, "hi Jane").rect;
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        // from the start of the first message to the end of the second
        let from = egui::pos2(first.left() + 1.0, first.center().y);
        let to = egui::pos2(second.right() + 2.0, second.center().y);
        frame(&mut st, vec![egui::Event::PointerMoved(from), button(from, true)]);
        for k in 1..=4 {
            let at = from + (to - from) * (k as f32 / 4.0);
            let (_, out) = frame(&mut st, vec![egui::Event::PointerMoved(at)]);
            assert_eq!(out.cursor_icon, egui::CursorIcon::Default, "the arrow while selecting");
        }
        let (texts, _) = frame(&mut st, vec![button(to, false)]);
        assert_eq!(painted(&texts, "hello there").rect, first, "the window stayed in place");
        let (_, out) = frame(&mut st, vec![egui::Event::Copy]);
        let text = copied(&out).expect("the selection is copied");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text:?}");
        // a drag from the first message's first letter copies its text
        // alone (#5416); the second one takes the time and name the drag
        // crosses to reach it, as in Firestorm's transcript
        assert_eq!(lines[0], "hello there", "{text:?}");
        assert!(lines[1].starts_with('[') && lines[1].ends_with("] Bob: hi Jane"), "{text:?}");
        // Ctrl+A: the whole conversation, as a transcript
        let ctrl_a = egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        frame(&mut st, vec![ctrl_a]);
        let (_, out) = frame(&mut st, vec![egui::Event::Copy]);
        let text = copied(&out).expect("everything is copied");
        assert_eq!(text.lines().count(), 3, "{text:?}");
        assert!(text.ends_with("] Jane: bye now"), "{text:?}");
        // typing goes on in the conversation's field
        frame(&mut st, vec![egui::Event::Text("ok".into())]);
        frame(&mut st, Vec::new());
        frame(&mut st, Vec::new());
        assert_eq!(st.draft_mut(None), "ok");
        assert!(ctx.memory(|m| m.has_focus(egui::Id::unique(("conv_input", None::<uuid::Uuid>)))));
        // a click without a drag clears the selection
        let at = egui::pos2(second.center().x, second.center().y);
        frame(&mut st, vec![egui::Event::PointerMoved(at), button(at, true)]);
        frame(&mut st, vec![button(at, false)]);
        assert!(st.selection.1.is_empty());
        // from the empty dark area of a short conversation (under it; above
        // it in the workspace, whose lines stand at the bottom) across its
        // lines: the window does not move, every line is taken
        let (texts, _) = frame(&mut st, Vec::new());
        let last = painted(&texts, "bye now").rect;
        let (empty, end) = if style.workspace() {
            (
                egui::pos2(first.center().x, first.top() - 60.0),
                egui::pos2(last.right() + 2.0, last.center().y),
            )
        } else {
            (egui::pos2(last.center().x, last.bottom() + 80.0), from)
        };
        frame(&mut st, vec![egui::Event::PointerMoved(empty), button(empty, true)]);
        for k in 1..=4 {
            let at = empty + (end - empty) * (k as f32 / 4.0);
            frame(&mut st, vec![egui::Event::PointerMoved(at)]);
        }
        let (texts, _) = frame(&mut st, vec![button(end, false)]);
        assert_eq!(painted(&texts, "hello there").rect, first, "the window stayed in place");
        let (_, out) = frame(&mut st, vec![egui::Event::Copy]);
        let text = copied(&out).expect("the selection from the empty area is copied");
        assert_eq!(text.lines().count(), 3, "{text:?}");
        // the strip between the lines and the field: a normal cursor, and a
        // drag from it selects nothing
        frame(&mut st, vec![egui::Event::PointerMoved(from), button(from, true)]);
        frame(&mut st, vec![button(from, false)]);
        assert!(st.selection.1.is_empty());
        let field = ctx
            .read_response(egui::Id::unique(("conv_input", None::<uuid::Uuid>)))
            .expect("the conversation's field")
            .rect;
        // (in the workspace: the line of who is typing, above the box)
        let strip = egui::pos2(field.center().x, field.top() - if style.workspace() { 10.0 } else { 2.0 });
        let (_, out) = frame(&mut st, vec![egui::Event::PointerMoved(strip)]);
        assert_eq!(out.cursor_icon, egui::CursorIcon::Default, "a normal cursor on the strip");
        let (_, out) = frame(&mut st, vec![egui::Event::PointerMoved(from)]);
        assert_eq!(out.cursor_icon, egui::CursorIcon::Default, "the arrow on the lines, no text cursor");
        frame(&mut st, vec![egui::Event::PointerMoved(strip), button(strip, true)]);
        for k in 1..=4 {
            let at = strip + (from - strip) * (k as f32 / 4.0);
            frame(&mut st, vec![egui::Event::PointerMoved(at)]);
        }
        frame(&mut st, vec![button(from, false)]);
        assert!(st.selection.1.is_empty(), "a drag from the strip selects nothing");
        if !plain_text {
            return;
        }
        // from the first line's time, then its name, into its text: the line
        // from its head, the name's profile not opened by the drag
        let (texts, _) = frame(&mut st, Vec::new());
        // (the drag from the strip moved the window)
        let first = painted(&texts, "hello there").rect;
        let on_row = |starts: &str| {
            texts
                .iter()
                .find(|t| t.source.starts_with(starts) && (t.rect.center().y - first.center().y).abs() < 3.0)
                .unwrap_or_else(|| {
                    let drawn: Vec<_> = texts.iter().map(|t| (&t.source, t.rect)).collect();
                    panic!("no {starts:?} on the first line, at {first:?}: {drawn:?}")
                })
                .rect
        };
        let end = egui::pos2(first.right() + 2.0, first.center().y);
        for start in [on_row("[").center(), on_row("Jane").center()] {
            frame(&mut st, vec![egui::Event::PointerMoved(start), button(start, true)]);
            for k in 1..=4 {
                let at = start + (end - start) * (k as f32 / 4.0);
                frame(&mut st, vec![egui::Event::PointerMoved(at)]);
            }
            frame(&mut st, vec![button(end, false)]);
            let (_, out) = frame(&mut st, vec![egui::Event::Copy]);
            let text = copied(&out).expect("the line is copied from its head");
            assert!(text.starts_with('[') && text.ends_with("] Jane: hello there"), "{text:?}");
        }
    }

    #[test]
    fn contacts_tab_visibility_updates_the_list_and_selected_pane() {
        for style in [
            crate::settings::ChatStyle::Aurora,
            crate::settings::ChatStyle::Compact,
            crate::settings::ChatStyle::Bubbles,
            crate::settings::ChatStyle::Legacy,
        ] {
            contacts_tab_visibility_updates_the_list_and_selected_pane_in(style);
        }
    }

    fn contacts_tab_visibility_updates_the_list_and_selected_pane_in(style: crate::settings::ChatStyle) {
        let mut frames = Frames::new();
        let p = crate::theme::Theme::default().palette();
        let icons = crate::ui::icons::Icons::load(&frames.ctx, None);
        let mut emoji = crate::ui::emoji::Emoji::load();
        let pics = HashMap::new();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let gestures = crate::gestures::Manager::default();
        let mut st = ChatUi {
            style,
            ..ChatUi::default()
        };
        let mut contacts = crate::ui::contacts::ContactsUi::default();
        let mut contacts_settings = crate::ui::contacts::ContactsSettings::default();
        let mut open = true;
        for visible in [false, true, false, true] {
            st.contacts = true;
            st.selected = Some(uuid::Uuid::from_u128(42));
            let mut texts = Vec::new();
            for _ in 0..2 {
                texts = frames.run(Vec::new(), |ui| {
                    show(
                        ui.ctx(),
                        &p,
                        &icons,
                        &mut emoji,
                        &pics,
                        &pics,
                        &mut world,
                        &gestures,
                        &mut st,
                        &mut contacts,
                        &mut contacts_settings,
                        visible,
                        None,
                        &mut open,
                    );
                });
            }
            assert_eq!(texts.iter().any(|t| t.source == aurora_i18n::tr!("common-contacts")), visible);
            assert_eq!(st.contacts, visible);
            if !visible {
                assert!(st.selected.is_none());
                assert!(local_chat_shown(&frames.ctx, &st));
            }
        }
    }

    const LONG_GROUP: &str = "The Honourable Society of Extremely Long Conference Names (Northern Chapter)";
    const USERNAME: &str = "maximilienne.wolfeschlegelsteinhausen";

    const CLOSE_TIP: &str = "Close this conversation";

    fn entry(ui: &mut egui::Ui, label: &str, pic: bool, sel: bool, unread: usize, closable: bool) -> ListEntry {
        let p = crate::theme::Theme::default().palette();
        let close = closable.then_some(CLOSE_TIP);
        list_entry(
            ui,
            &p,
            label,
            pic.then_some((None, label)),
            None,
            sel,
            unread,
            close,
            0.0,
            false,
            egui::Vec2::ZERO,
        )
    }

    #[test]
    fn list_entry_keeps_long_names_inside() {
        let mut frames = Frames::new();
        for name in [LONG, WIDE, LONG_GROUP] {
            for (pic, sel, unread, closable) in [
                (true, false, 0, false),
                (true, true, 0, false),
                (true, false, 3, false),
                (false, false, 1, false),
                (true, false, 0, true),
                (true, true, 0, true),
                (true, false, 3, true),
            ] {
                let mut rect = egui::Rect::NOTHING;
                let texts = frames.run(Vec::new(), |ui| rect = entry(ui, name, pic, sel, unread, closable).resp.rect);
                assert_eq!(rect.width(), ENTRY_W);
                let t = painted(&texts, name);
                assert!(t.cut && t.shown.ends_with('…'), "{name:?} shown as {:?}", t.shown);
                // before the close button of an entry that has one, before
                // the unread count when there is one, else inside the entry
                let limit = if closable {
                    trailing_slot(rect).left()
                } else if unread > 0 {
                    trailing_slot(rect).right() - SLOT_SIDE + 1.0
                } else {
                    rect.right()
                };
                assert!(t.rect.right() < limit, "{name:?} reaches {} (limit {limit})", t.rect.right());
                // after the picture
                assert!(t.rect.left() >= rect.left() + if pic { 24.0 } else { 8.0 });
                // and it still says something
                assert!(t.shown.chars().count() > 4, "{name:?} shown as {:?}", t.shown);
            }
        }
    }

    #[test]
    fn list_entry_shows_the_whole_name_on_hover_only_when_cut() {
        for (name, cut) in [(LONG, true), (LONG_GROUP, true), (SHORT, false)] {
            let mut frames = Frames::new();
            let mut rect = egui::Rect::NOTHING;
            let count = |texts: &[crate::ui::widgets::elide_tests::Text]| texts.iter().filter(|t| t.source == name).count();
            let texts = frames.run(Vec::new(), |ui| rect = entry(ui, name, false, false, 2, false).resp.rect);
            assert_eq!(painted(&texts, name).cut, cut);
            assert_eq!(count(&texts), 1);
            let texts = frames.hover(rect.center(), |ui| {
                entry(ui, name, false, false, 2, false);
            });
            assert_eq!(count(&texts), if cut { 2 } else { 1 }, "{name:?}");
            assert!(!cut || tooltip_shown(&texts, name), "{name:?}");
        }
    }

    /// More conversations than the list is high: the ones below are out of
    /// its view, the list scrolls to the one that is opened from elsewhere,
    /// and the wheel brings the first ones back.
    #[test]
    fn conversations_beyond_the_height_of_the_list_are_reached_by_scrolling() {
        const HEIGHT: f32 = 120.0;
        let names: Vec<String> = (1..=24).map(|i| format!("Resident{i:02}")).collect();
        let mut frames = Frames::new();
        let mut draw = |reveal: Option<usize>, events: Vec<egui::Event>| {
            let (mut view, mut rects) = (egui::Rect::NOTHING, Vec::new());
            frames.run(events, |ui| {
                scrolling_list(ui, HEIGHT, |ui| {
                    view = ui.clip_rect();
                    for (i, name) in names.iter().enumerate() {
                        let e = entry(ui, name, true, false, 0, true);
                        if reveal == Some(i) {
                            e.resp.scroll_to_me(None);
                        }
                        rects.push(e.resp.rect);
                    }
                });
            });
            (view, rects)
        };
        let (view, rects) = draw(None, Vec::new());
        assert!(view.height() <= HEIGHT + 1.0, "{view:?}");
        assert!(view.contains_rect(rects[0]) && !view.intersects(rects[23]));
        // opened from a notification: its entry comes into view
        draw(Some(23), Vec::new());
        let (view, rects) = draw(None, Vec::new());
        assert!(
            view.contains_rect(rects[23]) && !view.intersects(rects[0]),
            "{view:?} {:?}",
            rects[23]
        );
        // the wheel, pointer over the list, goes back to the first ones
        let over = egui::pos2(rects[23].center().x, view.center().y);
        draw(None, vec![egui::Event::PointerMoved(over)]);
        let wheel = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, 2000.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        };
        draw(None, vec![wheel]);
        // (the wheel's travel is spread over a few frames)
        for _ in 0..30 {
            draw(None, Vec::new());
        }
        let (view, rects) = draw(None, Vec::new());
        assert!(
            view.contains_rect(rects[0]) && !view.intersects(rects[23]),
            "{view:?} {:?}",
            rects[0]
        );
    }

    /// One click at `at` on an entry drawn the same way each frame:
    /// (the entry was clicked, its close button was clicked).
    fn click_entry(at: impl Fn(egui::Rect) -> egui::Pos2, sel: bool, closable: bool) -> (bool, bool) {
        let mut frames = Frames::new();
        let mut rect = egui::Rect::NOTHING;
        frames.run(Vec::new(), |ui| rect = entry(ui, SHORT, true, sel, 2, closable).resp.rect);
        let pos = at(rect);
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut out = (false, false);
        for events in [vec![egui::Event::PointerMoved(pos)], vec![button(true)], vec![button(false)]] {
            frames.run(events, |ui| {
                let e = entry(ui, SHORT, true, sel, 2, closable);
                out = (e.resp.clicked(), e.close);
            });
        }
        out
    }

    #[test]
    fn list_entry_close_button_closes_without_selecting() {
        let on_button = |r: egui::Rect| trailing_slot(r).center();
        let on_name = |r: egui::Rect| r.left_center() + egui::vec2(40.0, 0.0);
        for sel in [false, true] {
            assert_eq!(click_entry(on_button, sel, true), (false, true), "selected: {sel}");
            assert_eq!(click_entry(on_name, sel, true), (true, false), "selected: {sel}");
            // the nearby chat and the contacts have no button: the same
            // spot selects them
            assert_eq!(click_entry(on_button, sel, false), (true, false), "selected: {sel}");
        }
    }

    /// The close button of a closable entry: always on the selected entry,
    /// under the pointer on the others, which show their unread dot the
    /// rest of the time. Its tooltip tells it from the entry.
    #[test]
    fn list_entry_shows_its_close_button_when_selected_or_hovered() {
        let tip = |texts: &[crate::ui::widgets::elide_tests::Text]| texts.iter().any(|t| t.source == CLOSE_TIP);
        for sel in [false, true] {
            let mut frames = Frames::new();
            let mut rect = egui::Rect::NOTHING;
            frames.run(Vec::new(), |ui| rect = entry(ui, SHORT, true, sel, 0, true).resp.rect);
            let texts = frames.hover(trailing_slot(rect).center(), |ui| {
                entry(ui, SHORT, true, sel, 0, true);
            });
            assert!(tip(&texts), "selected: {sel}");
            // away from the entry, only the selected one keeps its button
            let away = rect.center_bottom() + egui::vec2(0.0, 200.0);
            frames.hover(away, |ui| {
                entry(ui, SHORT, true, sel, 0, true);
            });
            let mut shown = false;
            frames.run(Vec::new(), |ui| {
                let e = entry(ui, SHORT, true, sel, 0, true);
                shown = ui.ctx().read_response(e.resp.id.with("close")).is_some();
            });
            assert_eq!(shown, sel);
        }
    }

    /// The unread count of an entry ends where the close button of another
    /// does, whether the entry can be closed or not.
    #[test]
    fn unread_counts_and_close_buttons_are_aligned() {
        let p = crate::theme::Theme::default().palette();
        let mut frames = Frames::new();
        // (nearby chat with unread lines, unread IM, IM under the pointer)
        let hovered = std::cell::Cell::new(egui::Rect::NOTHING);
        let draw = |ui: &mut egui::Ui| {
            entry(ui, "Nearby chat", false, false, 2, false);
            entry(ui, SHORT, true, false, 2, true);
            hovered.set(entry(ui, LONG, true, false, 2, true).resp.rect);
        };
        frames.shapes(Vec::new(), draw);
        let on_button = trailing_slot(hovered.get()).center();
        frames.shapes(vec![egui::Event::PointerMoved(on_button)], draw);
        let shapes = frames.shapes(Vec::new(), draw);
        let counts: Vec<egui::Rect> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Rect(r) if r.fill == p.danger_dim => Some(r.rect),
                _ => None,
            })
            .collect();
        // the face of the hovered close button, the only square of the list
        let faces: Vec<egui::Rect> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Rect(r) if r.fill == p.raised && r.rect.width() == SLOT_SIDE => Some(r.rect),
                _ => None,
            })
            .collect();
        assert_eq!(counts.len(), 2, "the hovered entry shows its button instead of its count");
        assert_eq!(faces.len(), 1);
        assert_eq!(counts[0].right(), counts[1].right());
        assert_eq!(counts[0].right(), faces[0].right() - 1.0);
        assert_eq!(faces[0].center().y, hovered.get().center().y);
    }

    /// A message header `width` wide: (row, name, time) rects.
    fn header(ui: &mut egui::Ui, width: f32, name: &str, username: Option<&str>) -> (egui::Rect, egui::Rect, egui::Rect) {
        let p = crate::theme::Theme::default().palette();
        let mut rects = (egui::Rect::NOTHING, egui::Rect::NOTHING);
        let row = ui
            .allocate_ui_with_layout(egui::vec2(width, 22.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let time = header_time(ui, &p, "23:59".into());
                let reserve = time.size().x + ui.spacing().item_spacing.x;
                rects.0 = header_names(ui, &p, name, username, p.ink, reserve, Default::default()).rect;
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    rects.1 = ui.label(time).rect;
                });
            })
            .response
            .rect;
        (row, rects.0, rects.1)
    }

    #[test]
    fn header_names_stop_before_the_time() {
        let mut frames = Frames::new();
        let small = format!("- {USERNAME}");
        for name in [LONG, WIDE, SHORT] {
            for width in (90..=1200).step_by(11).map(|w| w as f32) {
                let mut rects = None;
                let texts = frames.run(Vec::new(), |ui| rects = Some(header(ui, width, name, Some(USERNAME))));
                let (row, name_rect, time) = rects.expect("the header is drawn");
                assert!(
                    row.width() <= width + 0.01,
                    "{name:?} widens the header to {} at {width} px",
                    row.width()
                );
                assert!(name_rect.right() <= time.left(), "{name:?} runs under the time at {width} px");
                // the username, when there is room for it, stops before the time too
                if let Some(u) = texts.iter().find(|t| t.source == small) {
                    assert!(u.rect.left() >= name_rect.right());
                    assert!(u.rect.right() <= time.left() + 0.01, "username under the time at {width} px");
                    assert!(u.rect.width() >= USERNAME_MIN_W || !u.cut);
                }
            }
        }
    }

    #[test]
    fn header_names_are_whole_when_there_is_room() {
        let mut frames = Frames::new();
        let small = format!("- {USERNAME}");
        let texts = frames.run(Vec::new(), |ui| {
            header(ui, 1200.0, LONG, Some(USERNAME));
        });
        assert!(!painted(&texts, LONG).cut);
        assert!(!painted(&texts, &small).cut);
        // no room left after the name: the username waits on hover of the name
        let mut name_rect = egui::Rect::NOTHING;
        let texts = frames.run(Vec::new(), |ui| name_rect = header(ui, 200.0, LONG, Some(USERNAME)).1);
        assert!(painted(&texts, LONG).cut);
        assert!(texts.iter().all(|t| t.source != small));
        let texts = frames.hover(name_rect.center(), |ui| {
            header(ui, 200.0, LONG, Some(USERNAME));
        });
        assert!(tooltip_shown(&texts, LONG));
        assert!(texts.iter().any(|t| t.source == USERNAME));
    }
    #[test]
    fn object_sender_names_open_the_message_origin_in_every_chat_style() {
        use crate::ui::widgets::elide_tests::Frames;
        use aurora_net::{ChatMessage, ChatSourceType, ChatType, NetEvent};
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let id = uuid::Uuid::from_u128(2009);
        let owner = uuid::Uuid::from_u128(2010);
        assert!(world.objects.index_of_uuid(&id).is_none());
        world.apply(NetEvent::Chat(ChatMessage {
            from_name: "Origin Vendor".into(),
            source_id: id,
            owner_id: owner,
            source_type: ChatSourceType::Object,
            chat_type: ChatType::Normal,
            region: world.main_region,
            position: glam::Vec3::new(32.0, 64.0, 128.0),
            message: "Hello from an unloaded object".into(),
        }));
        let line = world.chat.back().unwrap().clone();
        let expected = world.chat_object(&line).unwrap().clone();
        assert_eq!(expected.owner, owner);
        assert!(expected.slurl.ends_with("/32/64/128"));
        // an object's IM: its line belongs to the object (the IM's session id)
        let mailer = uuid::Uuid::from_u128(2011);
        world.apply(NetEvent::InstantMessage(aurora_net::InstantMessage {
            from_agent_id: owner,
            from_name: "Origin Mailer".into(),
            to_agent_id: world.agent_id,
            dialog: 19,
            session_id: mailer,
            message: "Hello from an object's IM".into(),
            offline: false,
            from_group: false,
            binary_bucket: b"Far Away/10/20/30\0".to_vec(),
            timestamp: 0,
        }));
        let im_line = world.chat.back().unwrap().clone();
        assert_eq!((im_line.kind, im_line.source), (ChatKind::ObjectIm, mailer));
        let im_expected = world.chat_object(&im_line).unwrap().clone();
        assert!(im_expected.slurl.ends_with("/10/20/30"));
        // The object's latest origin stays known when it leaves the scene
        // or the agent moves (one per object, not per line).
        world.agent.position = glam::Vec3::ZERO;
        let icons = crate::ui::icons::Icons::default();
        let pics = HashMap::new();
        for (line, expected, name) in [(&line, &expected, "Origin Vendor"), (&im_line, &im_expected, "Origin Mailer")] {
            for renderer in 0..5 {
                let mut frames = Frames::new();
                crate::theme::Theme::default().apply(&frames.ctx, 1.0);
                let p = crate::theme::Theme::default().palette();
                let mut emoji = crate::ui::emoji::Emoji::load();
                let (mut names, mut wanted) = (HashSet::new(), HashSet::new());
                let mut draw = |ui: &mut egui::Ui| {
                    let mut env = LineEnv {
                        p: &p,
                        icons: &icons,
                        emoji: &mut emoji,
                        pics: &pics,
                        world: &world,
                        names: NameScope::World,
                        want_names: &mut names,
                        wanted: &mut wanted,
                        own_name: "Self",
                        plain_history: false,
                        compact_automated: renderer == 4,
                        compact_notices: false,
                        usernames: true,
                        menu: None,
                        plain: None,
                        bubbles: (renderer == 2).then_some(true),
                        previews: None,
                        moderators: None,
                    };
                    let look = view::Look {
                        header: true,
                        first: true,
                        tail: true,
                        ..Default::default()
                    };
                    if matches!(renderer, 0 | 1 | 4) {
                        let mut out = Vec::new();
                        let mut thread = thread::Thread {
                            compact: renderer == 1,
                            times: false,
                            moderators: None,
                            me: &[],
                            out: &mut out,
                        };
                        thread::draw(ui, &mut env, &mut thread, line, look, None, true);
                    } else {
                        draw_line(ui, &mut env, line, look, None);
                    }
                };
                frames.run(vec![], &mut draw);
                let texts = frames.run(vec![], &mut draw);
                let at = texts.iter().find(|t| t.source == name).unwrap().rect.center();
                for pressed in [true, false] {
                    frames.run(
                        vec![
                            egui::Event::PointerMoved(at),
                            egui::Event::PointerButton {
                                pos: at,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: Default::default(),
                            },
                        ],
                        &mut draw,
                    );
                }
                let actions = crate::ui::context::take_requests(&frames.ctx);
                assert!(
                    matches!(&actions[..], [CtxAction::AppLink(crate::slapp::AppLink::ObjectIm(o))] if o == expected),
                    "{name}, renderer {renderer}: {actions:?}"
                );
            }
        }
        world.clear_nearby_chat();
        assert!(world.chat_objects.is_empty());
    }
}
