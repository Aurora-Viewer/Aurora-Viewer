// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fschathistory.cpp, newview/fschathistory.h,
//   newview/fsfloaterimcontainer.cpp, newview/fsfloaterimcontainer.h,
//   newview/llchathistory.cpp, newview/llchathistory.h, llui/llconsole.cpp,
//   llui/llconsole.h, newview/llfloaterpreference.cpp,
//   newview/llfloaterpreference.h, newview/lltranslate.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Holy Gavenkrantz (FS:HG, moderator name and text styles),
//     Kitty Barnett (RLVa:KB, @sendim busy reply lock), Ansariel Hiller
//     (FS:Ansariel, chat button flashing), Cinder Roxley (chat history format
//     options), Zi Ree (IM tabs grouped by type) and PanteraPolnocy (FS:PP,
//     restore open IMs)
//   newview/fsfloaternearbychat.cpp, newview/fsfloaternearbychat.h
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//     with changes by Cinder Roxley (timestamp options)
//   newview/skins/default/xui/en/panel_preferences_general.xml,
//   newview/skins/default/xui/en/floater_translation_settings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//     with changes by Arrehn Oberlander (sit when away)
//   newview/app_settings/settings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//     with changes by Selo Jacobus (FIRE-2434, unnamed objects marked), Tonya
//     Souther (online notices in chat) after a patch by Peyton Menges, Holy
//     Gavenkrantz (patch provided, optional gesture completion), Cinder
//     Roxley (FIRE-3192, name prediction, after Satomi Ahn), PanteraPolnocy
//     (FS:PP, mention autocomplete, ad-hoc session ignoring), Satomi Ahn
//     (patch provided, MU* poses and OOC), Kitty Barnett (Catznip viewer,
//     group chat snooze) and Ansariel Hiller (per-group snooze duration)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Preferences › Chat: nearby chat and conversations, the notifications
//! of messages (Legacy Viewer: Chat › Notifications, Notifications), the
//! keyword alerts (panel_preferences_chat.xml, "ChatKeywordAlerts"), the
//! transcripts (Privacy › Logs & Transcripts), away and the automatic
//! replies (Privacy › Autoresponse), groups and blocking; the spelling and
//! auto-replace tab is in `spelling.rs`.

use super::super::cx::{Cx, Nothing, field, fields};
use super::super::{COMBO_W, Folder, FolderChoice, parse_uuid_text, path_label, swatch, toggle, uuid_text};
use egui::{RichText, Vec2};

pub fn page(cx: &mut Cx, tab: usize) {
    use aurora_i18n::tr;
    match tab {
        0 => {
            cx.group(tr!("common-nearby-chat"), |cx| {
                // ChatFontSize (Chat › Visuals, Medium): the nearby chat's
                // and the conversations' text on its own, apart from
                // Appearance › Text size
                cx.slider(
                    tr!("ui-options-chat-text-size"),
                    tr!("ui-options-chat-text-size-hint"),
                    &field!(chat_font_scale),
                    crate::settings::FONT_SCALE_MIN..=crate::settings::FONT_SCALE_MAX,
                    "×",
                );
                // FSBeyondNearbyChatColorDiminishFactor (0.8, 0 to 1; on the
                // Legacy Viewer's Colors › Chat page): the lines said beyond
                // the say range, in every chat style
                cx.slider(
                    tr!("ui-options-chat-beyond-range"),
                    tr!("ui-options-chat-beyond-range-hint"),
                    &field!(colors.chat_beyond_range),
                    0.0..=1.0,
                    "",
                );
                // FSShowTimestampsNearbyChat (on): the lines and the cards
                // over the world
                cx.toggle(tr!("ui-options-show-time"), "", &field!(chat_timestamps_nearby));
                // the username beside the display name on the message lines
                // of the nearby chat and every conversation (off, the
                // human's decision). An Aurora option: Firestorm's chat header
                // follows the name tags' NameTagShowUsernames alone, so it
                // shows them (FSChatHistoryHeader). Greyed
                // while Avatars › Names shows no username anywhere.
                cx.greyed(!cx.s.use_display_names || !cx.s.show_usernames);
                cx.toggle(
                    tr!("ui-options-chat-usernames"),
                    tr!("ui-options-chat-usernames-hint"),
                    &field!(chat_show_usernames),
                );
                cx.greyed(false);
                // FSShowChatChannel: the "/0" chip of the field (off, as in
                // the Legacy Viewer)
                cx.toggle(
                    tr!("ui-options-show-chat-channel"),
                    tr!("ui-options-show-chat-channel-hint"),
                    &field!(show_chat_channel),
                );
                // the row of FSFloaterNearbyChat's recent emojis, the switch
                // its arrow turns (`emoji::recent`), off; the Legacy chat
                // style has its own, the one of the style in use shown
                let legacy = cx.s.chat_style == crate::settings::ChatStyle::Legacy;
                cx.conditional(!legacy, |cx| {
                    cx.toggle(
                        tr!("ui-options-show-recent-emojis"),
                        tr!("ui-options-show-recent-emojis-hint"),
                        &field!(show_recent_emojis),
                    );
                });
                cx.conditional(legacy, |cx| {
                    cx.toggle(
                        tr!("ui-options-show-recent-emojis-legacy"),
                        tr!("ui-options-show-recent-emojis-legacy-places-hint"),
                        &field!(show_recent_emojis_legacy),
                    );
                });
                // what turns the switch above from the fields: a right click
                // on the emoji button (the default, the human's choice of
                // 2026-12-03), the arrow before it (as the Legacy Viewer
                // always draws it), or neither; both chat styles
                use crate::settings::RecentEmojisToggle;
                cx.combo(
                    tr!("ui-options-recent-emojis-toggle"),
                    tr!("ui-options-recent-emojis-toggle-hint"),
                    &field!(recent_emojis_toggle),
                    &[
                        (RecentEmojisToggle::RightClick, tr!("ui-options-recent-emojis-toggle-right-click")),
                        (RecentEmojisToggle::Arrow, tr!("ui-options-recent-emojis-toggle-arrow")),
                        (RecentEmojisToggle::Off, tr!("ui-options-recent-emojis-toggle-off")),
                    ],
                );
                // #4942: the people's messages follow the Conversations
                // style (Preferences › Aurora › Windows, Compact for one row
                // per message), which the two compact rows below leave alone:
                // the row that sets it, reached from here
                cx.link_setting(
                    tr!("ui-options-chat-people-look"),
                    tr!("ui-options-chat-people-look-hint"),
                    super::super::Page::Aurora.name(),
                    "chat_style",
                );
                // #475: objects' lines like the notices, off (not in the
                // Legacy Viewer)
                cx.toggle(
                    tr!("ui-options-compact-automated-chat"),
                    tr!("ui-options-compact-automated-chat-quiet-hint"),
                    &field!(compact_automated_chat),
                );
                // the conversations' system lines too, off (greyed without
                // the option)
                let off = !cx.s.compact_automated_chat;
                cx.subs(off, |cx| {
                    cx.toggle(
                        tr!("ui-options-compact-im-system-lines"),
                        tr!("ui-options-compact-im-system-lines-hint"),
                        &field!(compact_im_system_lines),
                    );
                    // #6291: their keywords still alert, off (#741's quiet
                    // stays the default)
                    cx.toggle(
                        tr!("ui-options-compact-keyword-alerts"),
                        tr!("ui-options-compact-keyword-alerts-hint"),
                        &field!(compact_keyword_alerts),
                    );
                });
                // FSShowMutedChatHistory (off: Hidden); Folded is Aurora's
                // middle way
                use crate::settings::BlockedChat;
                cx.combo(
                    tr!("ui-options-blocked-chat"),
                    tr!("ui-options-blocked-chat-hint"),
                    &field!(blocked_chat),
                    &[
                        (BlockedChat::Hidden, tr!("ui-options-blocked-chat-hidden")),
                        (BlockedChat::Collapsed, tr!("ui-options-blocked-chat-collapsed")),
                        (BlockedChat::Greyed, tr!("ui-options-blocked-chat-greyed")),
                    ],
                );
                // FSMarkObjects (off)
                cx.toggle(
                    tr!("ui-options-mark-unnamed-objects"),
                    tr!("ui-options-mark-unnamed-objects-hint"),
                    &field!(mark_unnamed_objects),
                );
                // emotes in their sender's group in the Aurora style, off.
                // The Legacy Viewer groups them: a line from the same sender
                // within 60 s shares the header, emotes included
                // (LLChatHistory::appendMessage, FSChatHistory::appendMessage);
                // the Classic layout here groups them too, within 5 minutes.
                cx.conditional(cx.s.chat_style == crate::settings::ChatStyle::Aurora, |cx| {
                    cx.toggle(
                        tr!("ui-options-group-emotes"),
                        tr!("ui-options-group-emotes-hint"),
                        &field!(group_emotes),
                    );
                });
                cx.toggle(
                    tr!("ui-options-chat-keep-focus"),
                    tr!("ui-options-chat-keep-focus-hint"),
                    &field!(chat_keep_focus),
                );
                cx.toggle(
                    tr!("ui-options-chat-enter-toggles"),
                    tr!("ui-options-chat-enter-toggles-hint"),
                    &field!(chat_enter_toggles),
                );
                cx.toggle(
                    tr!("ui-options-chat-enter-last-field"),
                    tr!("ui-options-chat-enter-last-field-hint"),
                    &field!(chat_enter_last_field),
                );
                // #980: FSChatbarGestureAutoCompleteEnable (on),
                // FSChatbarNamePrediction (on, the human's choice; off in the Legacy
                // Viewer), FSUseChatMentionAutoComplete
                // (on, every chat field)
                cx.toggle(
                    tr!("ui-options-gesture-autocomplete"),
                    tr!("ui-options-gesture-autocomplete-hint"),
                    &field!(chat_gesture_autocomplete),
                );
                cx.toggle(
                    tr!("ui-options-name-prediction"),
                    tr!("ui-options-name-prediction-hint"),
                    &field!(chat_name_prediction),
                );
                // AllowMUpose (off), #1202
                cx.toggle(
                    tr!("ui-options-colon-emote"),
                    tr!("ui-options-colon-emote-hint"),
                    &field!(colon_emote),
                );
                // AutoCloseOOC (off)
                cx.toggle(
                    tr!("ui-options-auto-close-ooc"),
                    tr!("ui-options-auto-close-ooc-hint"),
                    &field!(auto_close_ooc),
                );
                cx.toggle(
                    tr!("ui-options-mention-autocomplete"),
                    tr!("ui-options-mention-autocomplete-hint"),
                    &field!(chat_mention_autocomplete),
                );
                // AutohideChatBar (Chat › Typing), off (#1009), and
                // Aurora's Conversations window only (#2696)
                use crate::settings::ChatBar;
                cx.combo(
                    tr!("ui-options-chat-bar"),
                    tr!("ui-options-chat-bar-hint"),
                    &field!(chat_bar),
                    &[
                        (ChatBar::Always, tr!("ui-options-chat-bar-always")),
                        (ChatBar::WhenTyping, tr!("ui-options-chat-bar-typing")),
                        (ChatBar::ConversationsOnly, tr!("ui-options-chat-bar-window")),
                    ],
                );
                cx.slider(
                    tr!("ui-options-chat-bubble-duration"),
                    tr!("ui-options-0-no-chat-bubbles-above-the-chat-bar"),
                    &field!(chat_toast_seconds),
                    0.0..=60.0,
                    " s",
                );
                // ConsoleMaxLines (panel_preferences_chat.xml): count the
                // wrapped text rows, as LLConsole::draw does.
                cx.slider(
                    tr!("ui-options-chat-console-max-lines"),
                    tr!("ui-options-chat-console-max-lines-hint"),
                    &field!(chat_console_max_lines),
                    0..=50,
                    "",
                );
                // the lines follow the chat bar wherever the interface's
                // edit mode put it (Aurora's own: the Legacy Viewer's
                // console and chat bar stay at the bottom left)
                use crate::settings::ChatLinesDirection;
                cx.combo(
                    tr!("ui-options-chat-lines-direction"),
                    tr!("ui-options-chat-lines-direction-hint"),
                    &field!(chat_lines_direction),
                    &[
                        (ChatLinesDirection::Auto, tr!("ui-options-chat-lines-direction-auto")),
                        (ChatLinesDirection::Up, tr!("ui-options-chat-lines-direction-up")),
                        (ChatLinesDirection::Down, tr!("ui-options-chat-lines-direction-down")),
                    ],
                );
                // the Legacy Viewer's Chat › Visuals (UseChatBubbles and what
                // depends on it; ChatBubbleOpacity is in Appearance › Skin,
                // as it is in its Colors), #673
                cx.toggle(
                    tr!("ui-options-chat-bubbles"),
                    tr!("ui-options-chat-bubbles-hint"),
                    &field!(chat_bubbles),
                );
                let off = !cx.s.chat_bubbles;
                cx.subs(off, |cx| {
                    cx.toggle(
                        tr!("ui-options-chat-bubbles-hide-console"),
                        tr!("ui-options-chat-bubbles-hide-console-hint"),
                        &field!(chat_bubbles_hide_console),
                    );
                    cx.toggle(
                        tr!("ui-options-typing-bubbles"),
                        tr!("ui-options-typing-bubbles-hint"),
                        &field!(typing_bubbles),
                    );
                });
                // an Aurora option, apart from the residents' bubbles: no
                // reference viewer draws one over an object
                cx.toggle(
                    tr!("ui-options-object-chat-bubbles"),
                    tr!("ui-options-object-chat-bubbles-hint"),
                    &field!(object_chat_bubbles),
                );
            });
            script_errors(cx);
            cx.group(tr!("ui-options-conversations"), |cx| {
                // FSShowTimestampsIM (on): private and group conversations
                cx.toggle(tr!("ui-options-show-time"), "", &field!(chat_timestamps_im));
                if cx.toggle(
                    tr!("ui-options-show-contacts-tab"),
                    tr!("ui-options-show-contacts-tab-hint"),
                    &field!(show_contacts_tab),
                ) && cx.s.show_contacts_tab
                {
                    // a torn-off Contacts goes back into Conversations
                    cx.r.show_contacts_tab_on = true;
                }
                // FSChatWindow: separate IM windows (0) or the tabbed one (1,
                // the default)
                cx.toggle(
                    tr!("ui-options-conversations-own-windows"),
                    tr!("ui-options-conversations-own-windows-hint"),
                    &field!(conversations_own_windows),
                );
                // FSSendTypingState: the IM_TYPING notices of a conversation
                // with one resident (LLIMModel::sendTypingState)
                cx.toggle(
                    tr!("ui-options-send-typing"),
                    tr!("ui-options-send-typing-hint"),
                    &field!(send_typing_state),
                );
                // whose direct payment opens a closed conversation on its
                // card (#1198), one choice per direction (#2638); the Legacy
                // Viewer never opens one (Never in both)
                use crate::world::payments::Opens;
                let opens = [
                    (Opens::Never, tr!("ui-options-payment-opens-never")),
                    (Opens::Friends, tr!("ui-options-payment-opens-friends")),
                    (Opens::Anyone, tr!("ui-options-payment-opens-anyone")),
                ];
                cx.combo(
                    tr!("ui-options-payment-opens-conversation"),
                    tr!("ui-options-payment-opens-conversation-hint"),
                    &field!(payment_received_opens),
                    &opens,
                );
                cx.combo(
                    tr!("ui-options-payment-sent-opens-conversation"),
                    tr!("ui-options-payment-sent-opens-conversation-hint"),
                    &field!(payment_sent_opens),
                    &opens,
                );
                // the tab of a conversation with news flashes
                // (FSFloaterIMContainer::startFlashingTab), in violet and softly
                cx.toggle(
                    tr!("ui-options-flash-unread"),
                    tr!("ui-options-flash-unread-hint"),
                    &field!(flash_unread_conversations),
                );
                // how the workspace's list of conversations (Aurora and
                // Compact styles) marks an unread one, wide or narrowed to
                // its rail; Firestorm's tabs keep their flash colour, the
                // other styles' too
                cx.conditional(cx.s.chat_style.workspace(), |cx| {
                    use crate::settings::UnreadMark;
                    cx.combo(
                        tr!("ui-options-unread-mark"),
                        tr!("ui-options-unread-mark-hint"),
                        &field!(conversation_unread_mark),
                        &[
                            (UnreadMark::Tick, tr!("ui-options-unread-mark-tick")),
                            (UnreadMark::Pulse, tr!("ui-options-unread-mark-pulse")),
                            (UnreadMark::Glow, tr!("ui-options-unread-mark-glow")),
                        ],
                    );
                });
                // Aurora's button back to the latest messages (#558); the
                // Legacy Viewer has none
                cx.toggle(
                    tr!("ui-options-chat-latest-button"),
                    tr!("ui-options-chat-latest-button-hint"),
                    &field!(chat_latest_button),
                );
                // "Flash chat toolbar button if a new IM arrives" (FSNotifyIMFlash)
                cx.toggle(
                    tr!("ui-options-flash-conversations-button"),
                    tr!("ui-options-flash-conversations-button-hint"),
                    &field!(flash_conversations_button),
                );
                // "Flash chat toolbar button if new nearby chat arrived"
                // (FSNotifyNearbyChatFlash), also in the button's right click
                let off = !cx.s.flash_conversations_button;
                cx.subs(off, |cx| {
                    cx.toggle(
                        tr!("ui-options-flash-conversations-nearby"),
                        tr!("ui-options-flash-conversations-nearby-hint"),
                        &field!(flash_conversations_nearby),
                    );
                });
                // "Show number of unread IMs in the window title"
                // (FSShowMessageCountInWindowTitle)
                cx.toggle(
                    tr!("ui-options-unread-ims-in-window-title"),
                    tr!("ui-options-unread-ims-in-window-title-hint"),
                    &field!(unread_ims_in_window_title),
                );
                // "Announce incoming IMs as soon as the sender starts typing"
                // (FSAnnounceIncomingIM)
                cx.toggle(
                    tr!("ui-options-announce-incoming-im"),
                    tr!("ui-options-announce-incoming-im-hint"),
                    &field!(announce_incoming_im),
                );
                // the Legacy Viewer's IM chiclets (FSDisableIMChiclets off):
                // beside the chat bar by default, the human's choice (#1134)
                use crate::settings::ChatThumbnails;
                cx.combo(
                    tr!("ui-options-chat-thumbnails"),
                    tr!("ui-options-chat-thumbnails-hint"),
                    &field!(chat_thumbnails),
                    &[
                        (ChatThumbnails::ChatBar, tr!("ui-options-chat-thumbnails-chat-bar")),
                        (ChatThumbnails::TopRight, tr!("ui-options-chat-thumbnails-top-right")),
                        (ChatThumbnails::Off, tr!("ui-options-chat-thumbnails-off")),
                    ],
                );
                let off = cx.s.chat_thumbnails == ChatThumbnails::Off;
                cx.subs(off, |cx| {
                    cx.toggle(
                        tr!("ui-options-chat-thumbnails-flash"),
                        tr!("ui-options-chat-thumbnails-flash-hint"),
                        &field!(chat_thumbnails_flash),
                    );
                });
                // #3552, off by default: arrows scroll the thumbnails that
                // do not fit and a screen-centred dock stays put; off, a
                // "+N" slot lists them and the strip moves the dock
                cx.subs(off, |cx| {
                    cx.toggle(
                        tr!("ui-options-chat-thumbnails-scroll"),
                        tr!("ui-options-chat-thumbnails-scroll-hint"),
                        &field!(chat_thumbnails_scroll),
                    );
                });
                conversation_rows(cx);
            });
            link_previews(cx);
            gifs(cx);
            #[cfg(feature = "translate")]
            translation(cx);
        }
        1 => notifications(cx),
        2 => keyword_alerts(cx),
        3 => history(cx),
        4 => away_and_replies(cx),
        6 => super::spelling::page(cx),
        _ => cx.group(tr!("ui-options-groups-and-blocking"), |cx| {
            cx.toggle(
                tr!("ui-options-no-group-chats"),
                tr!("extra-reject-all-group-chats-fsmuteallgroups"),
                &field!(mute_all_groups),
            );
            cx.toggle(
                tr!("ui-options-groups-without-notices"),
                tr!("ui-options-reject-chat-from-groups-whose-notices-you-do-not"),
                &field!(mute_groups_without_notices),
            );
            // Legacy Viewer › Chat › Notifications (FSGroupNoticesToIMLog,
            // FSBetterGroupNoticesToIMLog under it), both on
            cx.toggle(
                tr!("ui-options-group-notices-in-chat"),
                tr!("ui-options-group-notices-in-chat-hint"),
                &field!(group_notices_in_chat),
            );
            let off = !cx.s.group_notices_in_chat;
            cx.subs(off, |cx| {
                cx.toggle(
                    tr!("ui-options-group-notice-subjects-in-chat"),
                    tr!("ui-options-group-notice-subjects-in-chat-hint"),
                    &field!(group_notice_subjects_in_chat),
                );
            });
            // GroupSnoozeTime and FSEnablePerGroupSnoozeDuration: the
            // snooze button of a group chat, in minutes (#945)
            cx.row(
                tr!("ui-options-group-snooze-duration"),
                tr!("ui-options-group-snooze-duration-hint"),
                &field!(group_snooze_minutes),
                |ui, s| {
                    ui.add(
                        egui::DragValue::new(&mut s.group_snooze_minutes)
                            .custom_parser(aurora_i18n::parse_number)
                            .range(0..=crate::settings::GROUP_SNOOZE_MAX_MINUTES)
                            .speed(0.5)
                            .suffix(tr!("ui-options-group-snooze-suffix")),
                    )
                    .changed()
                },
            );
            cx.toggle(
                tr!("ui-options-group-snooze-ask"),
                tr!("ui-options-group-snooze-ask-hint"),
                &field!(group_snooze_ask),
            );
            // FSIgnoreAdHocSessions, FSReportIgnoredAdHocSession,
            // FSDontIgnoreAdHocFromFriends: the same switches as Online
            // status › Ad hoc conferences
            cx.toggle(
                tr!("ui-options-ignore-conferences"),
                tr!("ui-options-ignore-conferences-hint"),
                &field!(autoresponse.ignore_adhoc),
            );
            let off = !cx.s.autoresponse.ignore_adhoc;
            cx.subs(off, |cx| {
                cx.toggle(
                    tr!("ui-options-ignore-conferences-report"),
                    tr!("ui-options-ignore-conferences-report-hint"),
                    &field!(autoresponse.report_ignored_adhoc),
                );
                cx.toggle(
                    tr!("ui-options-ignore-conferences-friends"),
                    tr!("ui-options-ignore-conferences-friends-hint"),
                    &field!(autoresponse.adhoc_from_friends),
                );
            });
            cx.toggle(
                tr!("ui-options-report-in-chat"),
                tr!("ui-options-announce-additions-to-and-removals-from-the-block-list"),
                &field!(report_blocks),
            );
            // Legacy Viewer › Privacy (FSShowJoinedGroupInvitations)
            cx.toggle(
                tr!("ui-options-joined-group-invitations"),
                tr!("ui-options-joined-group-invitations-help"),
                &field!(show_joined_group_invitations),
            );
        }),
    }
}

/// The Legacy Viewer's conversation options of its Chat panel
/// (panel_preferences_chat.xml), `ui/chat/conversation_options.rs`: the
/// tabs' order and names, the moderators' lines, "(You)", the brackets.
fn conversation_rows(cx: &mut Cx) {
    use crate::ui::chat::conversation_options::{FontStyle, TabNames, TabOrder};
    use aurora_i18n::tr;
    // FSAutoOrderIMTabs, FSAutoOrderIMTabsPriorities, FSAutoOrderIMTabsAtTop
    cx.toggle(
        tr!("ui-options-im-tab-order"),
        tr!("ui-options-im-tab-order-hint"),
        &field!(conversation_options.auto_order),
    );
    let off = !cx.s.conversation_options.auto_order;
    cx.subs(off, |cx| {
        let orders = TabOrder::ALL.map(|o| (o, o.label()));
        cx.combo(
            tr!("ui-options-im-tab-order-kinds"),
            "",
            &field!(conversation_options.order),
            &orders,
        );
        cx.toggle(
            tr!("ui-options-im-tab-order-new-first"),
            tr!("ui-options-im-tab-order-new-first-hint"),
            &field!(conversation_options.new_first),
        );
    });
    // FSIMTabNameFormat
    cx.combo(
        tr!("ui-options-im-tab-names"),
        tr!("ui-options-im-tab-names-hint"),
        &field!(conversation_options.tab_names),
        &[
            (TabNames::DisplayName, tr!("ui-options-im-tab-names-display")),
            (TabNames::Username, tr!("ui-options-im-tab-names-username")),
            (TabNames::DisplayAndUsername, tr!("ui-options-im-tab-names-display-username")),
            (TabNames::UsernameAndDisplay, tr!("ui-options-im-tab-names-username-display")),
        ],
    );
    // FSHighlightGroupMods, FSModNameStyle, FSModTextStyle
    cx.toggle(
        tr!("ui-options-highlight-moderators"),
        tr!("ui-options-highlight-moderators-hint"),
        &field!(conversation_options.highlight_moderators),
    );
    let off = !cx.s.conversation_options.highlight_moderators;
    cx.subs(off, |cx| {
        let styles = [
            (FontStyle::Normal, tr!("ui-options-font-style-normal")),
            (FontStyle::Bold, tr!("ui-options-font-style-bold")),
            (FontStyle::Italic, tr!("ui-options-font-style-italic")),
            (FontStyle::BoldItalic, tr!("ui-options-font-style-bold-italic")),
        ];
        cx.combo(
            tr!("ui-options-moderator-name-style"),
            "",
            &field!(conversation_options.moderator_name),
            &styles,
        );
        cx.combo(
            tr!("ui-options-moderator-text-style"),
            "",
            &field!(conversation_options.moderator_text),
            &styles,
        );
    });
    // FSChatHistoryShowYou
    cx.toggle(
        tr!("ui-options-show-you"),
        tr!("ui-options-show-you-hint"),
        &field!(conversation_options.show_you),
    );
    // FSIMSystemMessageBrackets
    cx.toggle(
        tr!("ui-options-system-brackets"),
        tr!("ui-options-system-brackets-hint"),
        &field!(conversation_options.system_brackets),
    );
}

/// Our objects' script errors (#1263): in the nearby chat
/// (ShowScriptErrorsLocation 0, on in Aurora) rather than the Script debug
/// window, and also said on a channel of the user's choice (off, not in the
/// Legacy Viewer; any channel, 0 being the public chat, but DEBUG_CHANNEL).
fn script_errors(cx: &mut Cx) {
    use aurora_i18n::tr;
    cx.group(tr!("ui-options-script-errors"), |cx| {
        cx.toggle(
            tr!("ui-options-script-errors-in-chat"),
            tr!("ui-options-script-errors-in-chat-hint"),
            &field!(script_errors_in_chat),
        );
        cx.toggle(
            tr!("ui-options-script-errors-to-channel"),
            tr!("ui-options-script-errors-to-channel-hint"),
            &field!(script_errors_to_channel),
        );
        let off = !cx.s.script_errors_to_channel;
        cx.subs(off, |cx| {
            cx.row(
                tr!("ui-options-commands-channel"),
                tr!("ui-options-script-errors-channel-hint"),
                &field!(script_errors_channel),
                |ui, s| {
                    ui.add(
                        egui::DragValue::new(&mut s.script_errors_channel)
                            .custom_parser(aurora_i18n::parse_number)
                            .range(i32::MIN..=i32::MAX - 1),
                    )
                    .changed()
                },
            );
        });
    });
}

/// The pictures and videos shown under the links of the conversations
/// (`link_preview.rs`): when they load, where, how large, the sites hidden.
fn link_previews(cx: &mut Cx) {
    use crate::link_preview::{Load, Size};
    use aurora_i18n::tr;
    let p = cx.p;
    cx.group(tr!("ui-options-link-previews"), |cx| {
        cx.choice(
            tr!("ui-options-link-previews-load"),
            tr!("ui-options-link-previews-load-hint"),
            &field!(link_previews.load),
            &[
                (Load::Never, tr!("ui-options-link-previews-never"), true),
                (Load::Trusted, tr!("ui-options-link-previews-trusted"), true),
                (Load::All, tr!("ui-options-link-previews-all"), true),
            ],
        );
        cx.toggle(
            tr!("ui-options-link-previews-ims"),
            tr!("ui-options-link-previews-ims-hint"),
            &field!(link_previews.ims),
        );
        cx.toggle(tr!("ui-options-link-previews-groups"), "", &field!(link_previews.groups));
        let off = !cx.s.link_previews.groups;
        cx.subs(off, |cx| {
            cx.toggle(
                tr!("ui-options-link-previews-blur"),
                tr!("ui-options-link-previews-blur-hint"),
                &field!(link_previews.blur_groups),
            );
        });
        cx.toggle(
            tr!("ui-options-link-previews-nearby"),
            tr!("ui-options-link-previews-nearby-hint"),
            &field!(link_previews.nearby),
        );
        cx.choice(
            tr!("ui-options-link-previews-size"),
            "",
            &field!(link_previews.size),
            &[
                (Size::Small, tr!("ui-options-link-previews-small"), true),
                (Size::Medium, tr!("ui-options-link-previews-medium"), true),
                (Size::Large, tr!("ui-options-link-previews-large"), true),
            ],
        );
        if !cx.s.link_previews.hidden_sites.is_empty() {
            let sites = cx.s.link_previews.hidden_sites.join(" ");
            cx.below().keywords(&sites).row(
                tr!("ui-options-link-previews-hidden-sites"),
                tr!("ui-options-link-previews-hidden-sites-hint"),
                &field!(link_previews.hidden_sites),
                |ui, s| {
                    let mut removed = None;
                    ui.horizontal_wrapped(|ui| {
                        for (i, site) in s.link_previews.hidden_sites.iter().enumerate() {
                            ui.label(egui::RichText::new(site).size(12.0).color(p.ink));
                            let tip = tr!("ui-options-link-previews-unhide", site = site.as_str());
                            if crate::ui::widgets::icon_button(ui, &p, "x", &tip, true) {
                                removed = Some(i);
                            }
                        }
                    });
                    if let Some(i) = removed {
                        s.link_previews.hidden_sites.remove(i);
                    }
                    removed.is_some()
                },
            );
        } else {
            cx.track(&field!(link_previews.hidden_sites));
        }
        let sites = cx.s.link_previews.picture_sites.join(" ");
        cx.wide().below().keywords(&sites).row_with(
            tr!("ui-options-link-previews-picture-sites"),
            tr!("ui-options-link-previews-picture-sites-hint"),
            &field!(link_previews.picture_sites),
            |ui, s, st, _| picture_sites(ui, &p, &mut s.link_previews.picture_sites, &mut st.picture_site_typed),
        );
    });
    videos(cx);
}

/// The user's picture sites (#1063): each removable, then a field to add
/// one, normalized as a trusted site is. True on a change.
fn picture_sites(ui: &mut egui::Ui, p: &crate::theme::Palette, sites: &mut Vec<String>, typed: &mut String) -> bool {
    use crate::ui::widgets;
    use aurora_i18n::tr;
    let mut changed = false;
    ui.vertical(|ui| {
        if sites.is_empty() {
            ui.label(
                RichText::new(tr!("ui-options-link-previews-picture-sites-none"))
                    .size(12.0)
                    .color(p.muted),
            );
        }
        let mut removed = None;
        for (i, site) in sites.iter().enumerate() {
            ui.horizontal(|ui| {
                if widgets::icon_button(ui, p, "trash-filled", tr!("ui-options-link-previews-picture-sites-remove"), true) {
                    removed = Some(i);
                }
                ui.label(RichText::new(site).size(12.5).color(p.ink));
            });
        }
        if let Some(i) = removed {
            sites.remove(i);
            changed = true;
        }
        ui.add_space(4.0);
        let domain = crate::link_trust::normalize(typed);
        ui.horizontal(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(typed)
                    .desired_width(260.0)
                    .hint_text(tr!("ui-options-link-previews-picture-sites-add-hint")),
            );
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let add = ui
                .add_enabled_ui(domain.is_some(), |ui| {
                    widgets::action_button(
                        ui,
                        p,
                        "circle-plus-filled",
                        tr!("ui-options-trusted-sites-add"),
                        widgets::ActionKind::Flat,
                        Vec2::new(90.0, 26.0),
                    )
                })
                .inner
                .clicked();
            if let Some(domain) = domain
                && (add || entered)
            {
                if !sites.contains(&domain) {
                    sites.push(domain);
                    changed = true;
                }
                typed.clear();
            }
        });
        if crate::link_trust::normalize(typed).is_none() && !typed.trim().is_empty() {
            ui.label(RichText::new(tr!("ui-options-trusted-sites-invalid")).size(12.0).color(p.muted));
        }
    });
    changed
}

/// The YouTube player of the previews (#848): where it plays, its volume
/// kept from one video to the next, its subtitles. YouTube's player
/// offers no more through its address: the subtitles' font and size and
/// the quality stay in its own cog menu.
fn videos(cx: &mut Cx) {
    use crate::link_preview::Player;
    use aurora_i18n::tr;
    let p = cx.p;
    cx.group(tr!("ui-options-videos"), |cx| {
        cx.choice(
            tr!("ui-options-link-previews-player"),
            tr!("ui-options-link-previews-player-hint"),
            &field!(link_previews.player),
            &[
                (Player::InCard, tr!("ui-options-link-previews-in-card"), true),
                (Player::Window, tr!("ui-options-link-previews-in-window"), true),
            ],
        );
        cx.wide().row(
            tr!("ui-options-video-volume"),
            tr!("ui-options-video-volume-hint"),
            &field!(link_previews.video_volume),
            |ui, s| {
                let v = &mut s.link_previews.video_volume;
                ui.spacing_mut().slider_width = super::super::COMBO_W;
                let changed = ui
                    .add(
                        egui::Slider::new(v, 0.0..=1.0)
                            .custom_parser(aurora_i18n::parse_number)
                            .trailing_fill(true)
                            .show_value(false),
                    )
                    .changed();
                ui.label(RichText::new(format!("{:>3.0} %", *v * 100.0)).size(12.0).color(p.muted));
                changed
            },
        );
        cx.toggle(
            tr!("ui-options-video-subtitles"),
            tr!("ui-options-video-subtitles-hint"),
            &field!(link_previews.subtitles),
        );
        let off = !cx.s.link_previews.subtitles;
        cx.subs(off, |cx| {
            let languages: [(&'static str, &str); 8] = [
                ("", tr!("ui-options-video-subtitles-interface")),
                ("en", tr!("ui-options-video-language-en")),
                ("fr", tr!("ui-options-video-language-fr")),
                ("de", tr!("ui-options-video-language-de")),
                ("es", tr!("ui-options-video-language-es")),
                ("it", tr!("ui-options-video-language-it")),
                ("pt", tr!("ui-options-video-language-pt")),
                ("ja", tr!("ui-options-video-language-ja")),
            ];
            let words: Vec<&str> = languages.iter().map(|(_, l)| *l).collect();
            cx.keywords(&words.join(" ")).row(
                tr!("ui-options-video-subtitles-language"),
                "",
                &field!(link_previews.subtitle_language),
                |ui, s| {
                    let lang = &mut s.link_previews.subtitle_language;
                    let mut code = languages.iter().find(|(c, _)| *c == lang.as_str()).map_or("", |(c, _)| *c);
                    let changed = super::super::combo(ui, &mut code, &languages);
                    if changed {
                        *lang = code.to_owned();
                    }
                    changed
                },
            );
        });
    });
}

/// Where a key is made, for each service.
const GIPHY_KEYS: &str = "https://developers.giphy.com/dashboard/";
const KLIPY_KEYS: &str = "https://partner.klipy.com/";

/// The local translation of the chat (a POC, `translate.rs`): the Legacy
/// Viewer's TranslateChat and TranslateLanguage (Chat › Translation,
/// floater_translation_settings.xml) with a model file on this PC in place
/// of its web services and their keys, and Aurora's language of the fields'
/// translate button.
#[cfg(feature = "translate")]
fn translation(cx: &mut Cx) {
    use aurora_i18n::tr;
    use aurora_translate::Language;
    let p = cx.p;
    cx.group(tr!("ui-options-translation"), |cx| {
        cx.note(tr!("ui-options-translation-note-per-model"));
        // the Legacy Viewer's 16 languages, by their own names; "default",
        // the interface's (LLTranslate::getTranslateLanguage)
        let names: Vec<(&'static str, String)> = Language::ALL
            .iter()
            .map(|l| (l.code(), format!("{} ({})", l.native_name(), l.code())))
            .collect();
        let interface = crate::translate::target(crate::translate::DEFAULT_LANGUAGE, aurora_i18n::grid_language());
        let default = tr!("ui-options-translate-language-default", language = interface.native_name());
        let mut incoming: Vec<(&'static str, &str)> = vec![(crate::translate::DEFAULT_LANGUAGE, default.as_str())];
        incoming.extend(names.iter().map(|(code, name)| (*code, name.as_str())));
        let outgoing = &incoming[1..];
        let words: Vec<&str> = incoming.iter().map(|(_, n)| *n).collect();
        let words = words.join(" ");
        let skip_words: Vec<&str> = Language::ALL
            .iter()
            .flat_map(|l| [l.native_name(), l.english_name(), l.code()])
            .collect();
        let skip_words = skip_words.join(" ");
        cx.toggle(
            tr!("ui-options-translate-incoming"),
            tr!("ui-options-translate-incoming-hint"),
            &field!(translate.incoming),
        );
        cx.keywords(&words).row(
            tr!("ui-options-translate-language"),
            tr!("ui-options-translate-language-hint"),
            &field!(translate.language),
            |ui, s| {
                ui.add_enabled_ui(s.translate.incoming, |ui| {
                    if language_combo(ui, &mut s.translate.language, &incoming) {
                        let target = crate::translate::target(&s.translate.language, aurora_i18n::grid_language());
                        s.translate.skip_languages.retain(|c| c != target.code());
                        true
                    } else {
                        false
                    }
                })
                .inner
            },
        );
        cx.toggle(
            tr!("ui-options-translate-outgoing-on"),
            tr!("ui-options-translate-outgoing-on-hint"),
            &field!(translate.outgoing),
        );
        cx.keywords(&words).row(
            tr!("ui-options-translate-outgoing"),
            tr!("ui-options-translate-outgoing-hint"),
            &field!(translate.outgoing_language),
            |ui, s| {
                ui.add_enabled_ui(s.translate.outgoing, |ui| {
                    language_combo(ui, &mut s.translate.outgoing_language, outgoing)
                })
                .inner
            },
        );
        cx.keywords(&skip_words).row(
            tr!("ui-options-translate-skip-languages"),
            tr!("ui-options-translate-skip-languages-hint"),
            &field!(translate.skip_languages),
            |ui, s| {
                ui.add_enabled_ui(s.translate.incoming, |ui| skip_languages_combo(ui, &p, &mut s.translate))
                    .inner
            },
        );
        cx.keywords("gguf safetensors qwen gemma translategemma nllb download hugging face")
            .below()
            .row_with(
                tr!("ui-options-translate-model"),
                tr!("ui-options-translate-model-hint-families"),
                &field!(translate.model),
                |ui, s, st, r| {
                    use crate::ui::widgets::{ActionKind, action_button};
                    ui.vertical(|ui| {
                        let set = s.translate.model.trim();
                        if set.is_empty() {
                            ui.label(RichText::new(tr!("ui-options-translate-model-none")).size(11.5).color(p.muted));
                        } else {
                            path_label(ui, &p, std::path::Path::new(set), ui.available_width());
                        }
                        if let Some(path) = &st.translate_model_env {
                            let text = tr!("ui-options-translate-model-env", path = path.as_str());
                            ui.add(egui::Label::new(RichText::new(text).size(11.5).color(p.muted)).wrap());
                        } else if let Some(path) = &st.translate_model_session {
                            let text = tr!("ui-options-translate-model-session", path = path.as_str());
                            ui.add(egui::Label::new(RichText::new(text).size(11.5).color(p.muted)).wrap());
                        }
                        ui.horizontal(|ui| {
                            let size = Vec2::new(0.0, 24.0);
                            if action_button(
                                ui,
                                &p,
                                "folder-open-filled",
                                tr!("ui-options-translate-model-browse"),
                                ActionKind::Flat,
                                size,
                            )
                            .clicked()
                            {
                                r.folder = Some((Folder::TranslateModel, FolderChoice::Pick));
                            }
                            // a model of the catalogue (translate_download.rs)
                            if action_button(
                                ui,
                                &p,
                                "download-filled",
                                tr!("ui-options-translate-model-download"),
                                ActionKind::Flat,
                                size,
                            )
                            .clicked()
                            {
                                let dl = &mut st.translate_download;
                                dl.open = !dl.open;
                                if !dl.open {
                                    dl.ask = Some(crate::ui::options::translate_download::Ask::Close);
                                }
                            }
                            if !set.is_empty()
                                && action_button(ui, &p, "x", tr!("ui-options-translate-model-clear"), ActionKind::Flat, size).clicked()
                            {
                                r.folder = Some((Folder::TranslateModel, FolderChoice::Default));
                            }
                        });
                        crate::ui::options::translate_download::panel(ui, &p, &mut st.translate_download);
                        // off, not loaded, loading, ready or the error; a
                        // download's failure while it is the last word
                        let (text, error) = match st.translate_download.failure() {
                            Some(failure) => (failure.text(), !matches!(failure, crate::translate::download::Failure::Cancelled)),
                            None => (st.translate_status.text(), st.translate_status.is_error()),
                        };
                        let color = if error { p.warn } else { p.muted };
                        ui.add(egui::Label::new(RichText::new(text).size(11.5).color(color)).wrap());
                    });
                    false
                },
            );
        // the card that offers a model, answered once
        cx.track(&field!(translate.download_offered));
    });
}

/// A language among `choices` (codes and names) for a code setting.
#[cfg(feature = "translate")]
fn language_combo(ui: &mut egui::Ui, setting: &mut String, choices: &[(&'static str, &str)]) -> bool {
    let mut code = choices
        .iter()
        .find(|(c, _)| *c == setting.as_str())
        .map_or(choices[0].0, |(c, _)| *c);
    let changed = super::super::combo(ui, &mut code, choices);
    if changed {
        code.clone_into(setting);
    }
    changed
}

/// Incoming languages left untranslated in addition to the target language,
/// chosen from a multi-select dropdown.
#[cfg(feature = "translate")]
fn skip_languages_combo(ui: &mut egui::Ui, p: &crate::theme::Palette, s: &mut crate::translate::Settings) -> bool {
    use aurora_translate::Language;
    let target = crate::translate::target(&s.language, aurora_i18n::grid_language());
    let chosen: Vec<Language> = Language::ALL
        .into_iter()
        .filter(|&l| l != target && s.skip_languages.iter().any(|c| c == l.code()))
        .collect();
    let summary = match chosen.as_slice() {
        [] => aurora_i18n::tr!("ui-options-translate-skip-none").to_owned(),
        [a] => a.native_name().to_owned(),
        [a, b] => format!("{}, {}", a.native_name(), b.native_name()),
        [a, b, rest @ ..] => format!("{}, {} (+{})", a.native_name(), b.native_name(), rest.len()),
    };
    let mut changed = false;
    let resp = egui::ComboBox::from_id_salt(ui.scope_id().with("translate-skip-languages"))
        .width(COMBO_W)
        .selected_text(summary)
        .truncate()
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            for language in Language::ALL.into_iter().filter(|&l| l != target) {
                let code = language.code();
                let mut on = s.skip_languages.iter().any(|c| c == code);
                let label = format!("{} ({})", language.native_name(), code);
                if crate::ui::widgets::checkbox(ui, p, &mut on, label).changed() {
                    if on {
                        s.skip_languages.push(code.to_owned());
                    } else {
                        s.skip_languages.retain(|c| c != code);
                    }
                    changed = true;
                }
            }
        })
        .response;
    if chosen.len() > 2 {
        let all = chosen.iter().map(|l| l.native_name()).collect::<Vec<_>>().join(", ");
        resp.on_hover_text(all);
    }
    changed
}

/// The GIF button of the conversations' field and its picker (#932,
/// `gif_search.rs`): each user brings their own free key, so the group
/// says how to get one; the button shows once a key is entered, unless
/// the user hid it themselves.
fn gifs(cx: &mut Cx) {
    use crate::gif_search::{Provider, Rating};
    use crate::ui::widgets;
    use aurora_i18n::tr;
    let p = cx.p;
    cx.group(tr!("ui-options-gifs"), |cx| {
        cx.note(tr!("ui-options-gifs-intro"));
        cx.row(
            tr!("ui-options-gifs-show"),
            tr!("ui-options-gifs-show-hint"),
            &field!(gifs.show_button),
            |ui, s| {
                let changed = toggle(ui, &p, &mut s.gifs.show_button);
                if changed && !s.gifs.show_button {
                    s.gifs.hidden_by_user = true;
                }
                changed
            },
        );
        cx.track(&field!(gifs.hidden_by_user));
        cx.choice(
            tr!("ui-options-gifs-rating"),
            tr!("ui-options-gifs-rating-hint"),
            &field!(gifs.rating),
            &[
                (Rating::Strict, tr!("ui-options-gifs-rating-strict"), true),
                (Rating::Moderate, tr!("ui-options-gifs-rating-moderate"), true),
                (Rating::Relaxed, tr!("ui-options-gifs-rating-relaxed"), true),
            ],
        );
        for provider in Provider::ALL {
            let (steps, site) = match provider {
                Provider::Giphy => (tr!("ui-options-gifs-steps-giphy"), GIPHY_KEYS),
                Provider::Klipy => (tr!("ui-options-gifs-steps-klipy"), KLIPY_KEYS),
            };
            cx.note(steps);
            let label = tr!("ui-options-gifs-key", service = provider.name());
            let key_field = match provider {
                Provider::Giphy => field!(gifs.giphy_key),
                Provider::Klipy => field!(gifs.klipy_key),
            };
            cx.keywords("GIF").wide().row(&label, steps, &key_field, |ui, s| {
                let key = match provider {
                    Provider::Giphy => &mut s.gifs.giphy_key,
                    Provider::Klipy => &mut s.gifs.klipy_key,
                };
                let changed = ui
                    .add(
                        egui::TextEdit::singleline(key)
                            .password(true)
                            .desired_width(super::super::COMBO_W)
                            .hint_text(tr!("ui-options-gifs-key-placeholder")),
                    )
                    .changed();
                if widgets::action_button(
                    ui,
                    &p,
                    "external-link",
                    tr!("ui-options-gifs-get-key"),
                    widgets::ActionKind::Flat,
                    egui::Vec2::new(0.0, 24.0),
                )
                .on_hover_text(site)
                .clicked()
                {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(site));
                }
                // a key entered shows the button, unless it was hidden
                if changed {
                    s.gifs.key_changed();
                }
                changed
            });
        }
        cx.note(tr!("ui-options-gifs-storage"));
    });
}

/// The amount of a payment toast's limit, like the question's in
/// Confirmations: greyed out while the limit is off.
fn threshold(ui: &mut egui::Ui, on: bool, amount: &mut i32) -> bool {
    ui.add_enabled_ui(on, |ui| {
        ui.add(
            egui::DragValue::new(amount)
                .custom_parser(aurora_i18n::parse_number)
                .range(0..=i32::MAX)
                .speed(1.0)
                .suffix(format!(" {}", aurora_i18n::currency())),
        )
        .changed()
    })
    .inner
}

/// The Legacy Viewer's Chat › Notifications (EnableIMChatPopups,
/// EnableGroupChatPopups, ChatOnlineNotification), Notifications › People
/// / Objects & Scripts (FSFlashOnMessage, FSFlashOnObjectIM,
/// FSFlashOnScriptDialog) and World (FSEnableGrowl, FSGrowlWhenActive),
/// and User Interface › 2D Overlay (ScriptDialogLimitations).
fn notifications(cx: &mut Cx) {
    use aurora_i18n::tr;
    cx.group(tr!("ui-options-toasts"), |cx| {
        cx.toggle(
            tr!("ui-options-toast-friends-online"),
            tr!("ui-options-toast-friends-online-hint"),
            &field!(toast_friends_online),
        );
        // where they stand with Aurora's center; the Legacy toasts keep
        // them in their own stack (top right, like its notification channel)
        let center = cx.s.notifications_style == crate::settings::NotificationsStyle::Aurora;
        let off = !cx.s.toast_friends_online;
        cx.subs(off, |cx| {
            let hint = if center {
                tr!("ui-options-toast-friends-position-hint")
            } else {
                tr!("ui-options-toast-friends-position-legacy")
            };
            cx.row(
                tr!("ui-options-toast-friends-position"),
                hint,
                &field!(presence_position),
                |ui, s| {
                    let mut changed = false;
                    ui.add_enabled_ui(center, |ui| {
                        egui::ComboBox::from_id_salt(ui.scope_id().with("presence-position"))
                            .width(COMBO_W)
                            .selected_text(s.presence_position.label())
                            .show_ui(ui, |ui| {
                                for at in crate::settings::PresencePosition::ALL {
                                    changed |= ui.selectable_value(&mut s.presence_position, at, at.label()).changed();
                                }
                            });
                    });
                    changed
                },
            );
            // NotificationTipToastLifeTime (User Interface › 2D Overlay,
            // "Tip Toast life"): the Legacy toasts only
            let hint = if center {
                tr!("ui-options-toast-friends-seconds-aurora")
            } else {
                tr!("ui-options-toast-friends-seconds-hint")
            };
            cx.row(
                tr!("ui-options-toast-friends-seconds"),
                hint,
                &field!(tip_toast_seconds),
                |ui, s| {
                    ui.add_enabled_ui(!center, |ui| {
                        super::super::slider_whole(ui, &mut s.tip_toast_seconds, 1.0..=30.0, " s")
                    })
                    .inner
                },
            );
        });
        // ToastGap (User Interface › 2D Overlay, "Gap between Toasts"):
        // every stack, the Legacy toasts and Aurora's cards and friends'
        // toasts alike
        cx.slider_whole(
            tr!("ui-options-toast-gap"),
            tr!("ui-options-toast-gap-hint"),
            &field!(toast_gap),
            0.0..=crate::settings::TOAST_GAP_MAX,
            " px",
        );
        // OnlineOfflinetoNearbyChat, beside its toast as in the Legacy
        // Viewer's "Notify me when my friends log in or out"
        cx.toggle(
            tr!("ui-options-friends-online-in-chat"),
            tr!("ui-options-friends-online-in-chat-hint"),
            &field!(friends_online_in_chat),
        );
        // PaymentReceived's toast (NotifyMoneyReceived, #2675): a direct
        // payment on by default, the others off, each with its limit
        cx.toggle(
            tr!("ui-options-notify-direct-payment"),
            tr!("ui-options-notify-direct-payment-hint"),
            &field!(notify_direct_payment),
        );
        let off = !cx.s.notify_direct_payment;
        cx.subs(off, |cx| {
            cx.toggle(
                tr!("ui-options-notify-above"),
                tr!("ui-options-notify-above-hint"),
                &field!(notify_direct_above),
            );
            cx.row(
                tr!("ui-options-notify-threshold"),
                tr!("ui-options-notify-threshold-hint"),
                &field!(notify_direct_threshold),
                |ui, s| threshold(ui, s.notify_direct_above, &mut s.notify_direct_threshold),
            );
        });
        cx.toggle(
            tr!("ui-options-notify-money-received"),
            tr!("ui-options-notify-money-received-hint"),
            &field!(notify_money_received),
        );
        let off = !cx.s.notify_money_received;
        cx.subs(off, |cx| {
            cx.toggle(
                tr!("ui-options-notify-above"),
                tr!("ui-options-notify-above-hint"),
                &field!(notify_money_above),
            );
            cx.row(
                tr!("ui-options-notify-threshold"),
                tr!("ui-options-notify-threshold-hint"),
                &field!(notify_money_threshold),
                |ui, s| threshold(ui, s.notify_money_above, &mut s.notify_money_threshold),
            );
        });
        // #1404: a message to the whole region in the middle of the screen
        cx.toggle(
            tr!("ui-options-region-message-prompt"),
            tr!("ui-options-region-message-prompt-hint"),
            &field!(region_message_prompt),
        );
        cx.toggle(tr!("ui-options-toast-im"), tr!("ui-options-toast-im-hint"), &field!(toast_im));
        cx.toggle(tr!("ui-options-toast-group-im"), "", &field!(toast_group_im));
        // only what toasts can stay under the bell
        let any = cx.s.toast_im || cx.s.toast_group_im;
        let p = cx.p;
        cx.row(
            tr!("ui-options-ims-in-notification-center"),
            tr!("ui-options-ims-in-notification-center-hint"),
            &field!(ims_in_notification_center),
            |ui, s| ui.add_enabled_ui(any, |ui| toggle(ui, &p, &mut s.ims_in_notification_center)).inner,
        );
        cx.slider(tr!("ui-options-toast-duration"), "", &field!(im_toast_seconds), 3.0..=60.0, " s");
    });
    // what residents offer in the middle of the view (`ui::gift_moment`,
    // `ui::teleport_moment`, `ui::friend_moment`)
    cx.group(tr!("ui-options-prompts"), |cx| {
        use crate::settings::MomentsFrom;
        cx.toggle(
            tr!("ui-options-prompts-gifts"),
            tr!("ui-options-prompts-gifts-hint"),
            &field!(gift_moment),
        );
        let off = !cx.s.gift_moment;
        cx.subs(off, |cx| {
            cx.toggle(
                tr!("ui-options-prompts-colors"),
                tr!("ui-options-prompts-colors-hint"),
                &field!(gift_moment_colours),
            );
        });
        cx.toggle(
            tr!("ui-options-prompts-teleports"),
            tr!("ui-options-prompts-teleports-hint"),
            &field!(teleport_moment),
        );
        cx.toggle(
            tr!("ui-options-prompts-requests"),
            tr!("ui-options-prompts-requests-hint"),
            &field!(request_moment),
        );
        // #465: whoever it comes from: they are not friends yet
        cx.toggle(
            tr!("ui-options-prompts-friends"),
            tr!("ui-options-prompts-friends-hint"),
            &field!(friend_request_prompt),
        );
        cx.combo(
            tr!("ui-options-prompts-from"),
            tr!("ui-options-prompts-from-hint"),
            &field!(moments_from),
            &[
                (MomentsFrom::Everyone, tr!("common-everyone")),
                (MomentsFrom::Friends, tr!("common-friends")),
                (MomentsFrom::Partner, tr!("ui-profile-partner")),
            ],
        );
        cx.toggle(
            tr!("ui-options-prompts-sent"),
            tr!("ui-options-prompts-sent-hint"),
            &field!(moment_sent),
        );
        cx.toggle(
            tr!("ui-options-prompts-light"),
            tr!("ui-options-prompts-light-hint"),
            &field!(moment_light),
        );
    });
    // ScriptDialogLimitations, the Legacy Viewer's User Interface › 2D
    // Overlay › "Script Dialogs per Object" (panel_preferences_UI.xml)
    cx.group(tr!("ui-options-script-dialogs"), |cx| {
        use crate::world::script_dialog_limit::Limit;
        let choices = Limit::ALL.map(|limit| (limit, limit.label()));
        cx.combo(
            tr!("ui-options-script-dialog-limit"),
            tr!("ui-options-script-dialog-limit-hint"),
            &field!(script_dialog_limit),
            &choices,
        );
    });
    cx.group(tr!("ui-options-attention"), |cx| {
        cx.toggle(
            tr!("ui-options-flash-on-message"),
            tr!("ui-options-flash-on-message-hint"),
            &field!(flash_on_message),
        );
        let off = !cx.s.flash_on_message;
        cx.subs(off, |cx| {
            cx.toggle(tr!("ui-options-flash-on-object-im"), "", &field!(flash_on_object_im));
        });
        cx.toggle(
            tr!("ui-options-flash-on-script-dialog"),
            tr!("ui-options-flash-on-script-dialog-hint"),
            &field!(flash_on_script_dialog),
        );
        cx.toggle(
            tr!("ui-options-system-notifications"),
            tr!("ui-options-system-notifications-hint"),
            &field!(system_notifications),
        );
        let off = !cx.s.system_notifications;
        cx.subs(off, |cx| {
            cx.toggle(
                tr!("ui-options-system-notifications-when-active"),
                "",
                &field!(system_notifications_when_active),
            );
        });
    });
}

/// The rows greyed while the alerts are off, the sound's asset while its
/// switch is off, as the Legacy panel's enabled_control.
fn keyword_alerts(cx: &mut Cx) {
    use aurora_i18n::tr;
    cx.group(tr!("ui-options-keywords"), |cx| {
        cx.toggle(
            tr!("ui-options-keywords-on"),
            tr!("ui-options-keywords-on-hint"),
            &field!(keywords.on),
        );
        cx.greyed(!cx.s.keywords.on);
        cx.below().row(
            tr!("ui-options-keywords-words"),
            tr!("ui-options-keywords-words-hint"),
            &field!(keywords.words),
            |ui, s| {
                ui.add(
                    egui::TextEdit::singleline(&mut s.keywords.words)
                        .desired_width(f32::INFINITY)
                        .hint_text(tr!("ui-options-keywords-words-example")),
                )
                .changed()
            },
        );
        cx.toggle(tr!("ui-options-keywords-in-chat"), "", &field!(keywords.in_chat));
        cx.toggle(tr!("ui-options-keywords-in-im"), "", &field!(keywords.in_im));
        cx.toggle(
            tr!("ui-options-keywords-speakers-name"),
            tr!("ui-options-keywords-speakers-name-hint"),
            &field!(keywords.speakers_name),
        );
        cx.toggle(tr!("ui-options-keywords-case-sensitive"), "", &field!(keywords.case_sensitive));
        cx.toggle(
            tr!("ui-options-keywords-whole-words"),
            tr!("ui-options-keywords-whole-words-hint"),
            &field!(keywords.whole_words),
        );
        let p = cx.p;
        cx.row(
            tr!("ui-options-keywords-color"),
            "",
            &fields!(keywords.change_color, keywords.color),
            |ui, s| {
                let mut ch = toggle(ui, &p, &mut s.keywords.change_color);
                ui.add_enabled_ui(s.keywords.change_color, |ui| {
                    ch |= swatch(ui, &p, "keyword-color", &mut s.keywords.color);
                });
                ch
            },
        );
        cx.wide().row_with(
            tr!("ui-options-keywords-sound"),
            tr!("ui-options-keywords-sound-hint"),
            &fields!(keywords.play_sound, keywords.sound),
            |ui, s, st, _| {
                let k = &mut s.keywords;
                let mut ch = toggle(ui, &p, &mut k.play_sound);
                ui.add_enabled_ui(k.play_sound, |ui| {
                    // typed for this asset; a reset of the page starts it again
                    let (typed_for, text) = st.keyword_sound_text.get_or_insert_with(|| (k.sound, uuid_text(k.sound)));
                    if *typed_for != k.sound {
                        (*typed_for, *text) = (k.sound, uuid_text(k.sound));
                    }
                    let valid = parse_uuid_text(text).is_some();
                    let edit = ui.add(
                        egui::TextEdit::singleline(text)
                            .desired_width(290.0)
                            .font(egui::TextStyle::Monospace)
                            .text_color(if valid { p.ink } else { p.danger })
                            .hint_text(tr!("ui-options-no-sound")),
                    );
                    if edit.changed()
                        && let Some(id) = parse_uuid_text(text)
                    {
                        (k.sound, *typed_for) = (id, id);
                        ch = true;
                    }
                    // force_sound: heard even with the interface sounds off
                    if crate::ui::widgets::flat_button(ui, &p, tr!("ui-options-listen")).clicked() && !k.sound.is_nil() {
                        crate::ui::sound_cues::preview(ui.ctx(), k.sound);
                    }
                    let default = crate::keywords::DEFAULT_SOUND;
                    if k.sound != default && crate::ui::widgets::flat_button(ui, &p, tr!("common-default")).clicked() {
                        (k.sound, *typed_for, *text) = (default, default, uuid_text(default));
                        ch = true;
                    }
                });
                ch
            },
        );
    });
}

/// What is written to the account's transcripts and where they are
/// (Legacy Viewer: Preferences › Privacy, "Logs & Transcripts").
fn history(cx: &mut Cx) {
    use aurora_i18n::tr;
    cx.group(tr!("ui-options-recording"), |cx| {
        // KeepConversationLogTranscripts > 0 (Legacy Viewer › Privacy, Save:
        // Log only / Log and transcripts), apart from the transcripts here
        cx.toggle(
            tr!("ui-options-chat-logs-conversations"),
            tr!("ui-options-chat-logs-conversations-help"),
            &field!(log_conversations),
        );
        cx.toggle(tr!("ui-options-chat-logs-im"), tr!("ui-options-chat-logs-im-help"), &field!(log_im));
        cx.toggle(
            tr!("ui-options-chat-logs-nearby"),
            tr!("ui-options-chat-logs-nearby-help"),
            &field!(log_nearby),
        );
        cx.toggle(
            tr!("ui-options-chat-logs-show"),
            tr!("ui-options-chat-logs-show-help"),
            &field!(log_show_history),
        );
        // ChatServiceEnabled (LL viewer 26.5), beside the transcripts it
        // completes; read at login
        cx.toggle(
            tr!("ui-options-chat-service-history"),
            tr!("ui-options-chat-service-history-help"),
            &field!(chat_service_history),
        );
        // FSIMChatHistoryFade, adapted (`conversation_options::faded`)
        cx.slider(
            tr!("ui-options-history-fade"),
            tr!("ui-options-history-fade-hint"),
            &field!(conversation_options.history_fade),
            crate::ui::chat::conversation_options::FADE_MIN..=1.0,
            "",
        );
        // Legacy Viewer › Chat (FSRestoreOpenIMs)
        cx.toggle(tr!("ui-options-reopen-ims"), tr!("ui-options-reopen-ims-help"), &field!(reopen_ims));
        // FSOpenIMContainerOnOfflineMessage, just above it in the Legacy panel
        cx.toggle(
            tr!("ui-options-open-on-offline"),
            tr!("ui-options-open-on-offline-help"),
            &field!(conversation_options.open_on_offline),
        );
        // in a shared folder the Legacy Viewer's files decide, dated or not
        // (`names::shared_file_path`): greyed there, its value kept for
        // Aurora's own folder
        let shared = cx.st.chat_log_shared;
        cx.greyed(shared);
        cx.toggle(
            tr!("ui-options-chat-logs-dated"),
            if shared {
                tr!("ui-options-chat-logs-dated-shared")
            } else {
                tr!("ui-options-chat-logs-dated-help")
            },
            &field!(log_dated_names),
        );
        cx.greyed(false);
        cx.toggle(
            tr!("ui-options-chat-logs-import-login"),
            tr!("ui-options-chat-logs-import-login-help"),
            &field!(log_import_at_login),
        );
    });
    cx.group(tr!("ui-options-folder"), |cx| {
        cx.note(tr!("ui-options-chat-logs-note"));
        let p = cx.p;
        cx.link_as("chat.logs_folder").below().row_with(
            tr!("ui-options-chat-logs-folder"),
            tr!("ui-options-chat-logs-folder-help"),
            &Nothing,
            |ui, _, st, r| {
                let Some(dir) = st.chat_log_dir.clone() else {
                    ui.label(RichText::new(tr!("ui-options-chat-logs-no-account")).size(11.5).color(p.muted));
                    return false;
                };
                ui.vertical(|ui| {
                    path_label(ui, &p, &dir, ui.available_width());
                    ui.horizontal(|ui| {
                        use crate::ui::widgets::{ActionKind, action_button, action_button_if};
                        let size = Vec2::new(0.0, 24.0);
                        // the files stay where they are while they are merged
                        let idle = st.chat_log_importing.is_none();
                        if action_button(
                            ui,
                            &p,
                            "folder-open-filled",
                            tr!("ui-options-chat-logs-open"),
                            ActionKind::Flat,
                            size,
                        )
                        .clicked()
                        {
                            r.open_chat_logs = true;
                        }
                        // Legacy Viewer › Network & Files (InstantMessageLogPath):
                        // the files move with the folder
                        if action_button_if(
                            ui,
                            &p,
                            "folder-filled",
                            tr!("ui-options-change-folder"),
                            ActionKind::Flat,
                            size,
                            idle,
                        )
                        .clicked()
                        {
                            r.folder = Some((Folder::ChatLogs, FolderChoice::Pick));
                        }
                        if st.chat_log_custom
                            && action_button_if(ui, &p, "restore", tr!("ui-options-default-folder"), ActionKind::Flat, size, idle).clicked()
                        {
                            r.folder = Some((Folder::ChatLogs, FolderChoice::Default));
                        }
                        // the Legacy Viewer's files too, in its layout
                        if action_button_if(
                            ui,
                            &p,
                            "trash-filled",
                            tr!("ui-options-chat-logs-erase"),
                            ActionKind::FlatDanger,
                            size,
                            idle && !st.chat_log_shared,
                        )
                        .clicked()
                        {
                            st.confirm_erase_logs = true;
                        }
                        // Clear log… (Pref.ClearLog), enabled while the log
                        // has entries and not sharing the Legacy Viewer's
                        // folder: its conversation log is the Legacy Viewer's
                        if action_button_if(
                            ui,
                            &p,
                            "trash-filled",
                            tr!("ui-options-chat-logs-clear"),
                            ActionKind::FlatDanger,
                            size,
                            st.conversation_log_entries > 0 && !st.chat_log_shared,
                        )
                        .clicked()
                        {
                            st.confirm_clear_conversation_log = true;
                        }
                    });
                    if crate::ui::widgets::action_button_if(
                        ui,
                        &p,
                        "file-import",
                        tr!("ui-options-chat-logs-import"),
                        crate::ui::widgets::ActionKind::Flat,
                        Vec2::new(0.0, 24.0),
                        st.chat_log_importing.is_none() && !st.chat_log_shared,
                    )
                    .clicked()
                    {
                        r.find_legacy_logs = true;
                    }
                    if let Some((done, total)) = st.chat_log_importing {
                        let fraction = if total == 0 { 0.0 } else { done as f32 / total as f32 };
                        crate::ui::widgets::progress(
                            ui,
                            &p,
                            "chat_import",
                            fraction,
                            ui.available_width().min(360.0),
                            &tr!("ui-options-chat-logs-importing", done = done, total = total),
                            None,
                        );
                    }
                    chat_log_notices(ui, &p, st, r);
                });
                false
            },
        );
        // An Aurora addition: when a Legacy Viewer account folder is shared,
        // display the active folder and append-only rule below the row.
        if cx.st.chat_log_shared
            && let Some(folder) = cx
                .st
                .chat_log_dir
                .as_deref()
                .and_then(|d| d.file_name())
                .and_then(|n| n.to_str())
                .map(str::to_owned)
        {
            let line1 = tr!("ui-options-chat-logs-legacy-sharing", folder = folder);
            cx.status(&line1, tr!("ui-options-chat-logs-legacy-append-only"));
            // why Dated files is greyed above
            cx.note(tr!("ui-options-chat-logs-dated-shared"));
        }
    });
}

/// The notices under the folder row (shared notices of `ui/widgets.rs`):
/// whether to share a Legacy Viewer's folder just picked (Share or
/// Cancel; an Aurora addition), a refusal or an error (with the account's
/// own folder beside a refused one to switch to), or the line of a folder
/// action that went through.
fn chat_log_notices(ui: &mut egui::Ui, p: &crate::theme::Palette, st: &mut super::super::OptionsUi, r: &mut super::super::OptionsResult) {
    use crate::ui::widgets::{ActionKind, NoticeKind, action_button, action_button_if, glyph, notice};
    use aurora_i18n::tr;

    let size = Vec2::new(0.0, 24.0);
    let idle = st.chat_log_importing.is_none();
    if let Some(offer) = st.chat_log_share_offer.clone() {
        let question = if offer.count > 0 {
            tr!(
                "ui-options-chat-logs-legacy-found",
                folder = offer.folder.as_str(),
                count = offer.count
            )
        } else {
            tr!("ui-options-chat-logs-legacy-folder-found", folder = offer.folder.as_str())
        };
        ui.add_space(4.0);
        notice(ui, p, NoticeKind::Question, |ui| {
            ui.add(egui::Label::new(RichText::new(question).size(12.0).strong().color(p.ink)).wrap());
            ui.horizontal(|ui| {
                if action_button_if(ui, p, "link-filled", tr!("common-share"), ActionKind::Primary, size, idle).clicked() {
                    st.chat_log_share_offer = None;
                    r.share_chat_log = Some(offer.clone());
                }
                if action_button(ui, p, "x", tr!("common-cancel"), ActionKind::Flat, size).clicked() {
                    // nothing changes: the folder and sharing stay as they were
                    st.chat_log_share_offer = None;
                }
            });
        });
    }

    let offer = st.chat_log_switch_offer.as_ref().map(|(_, f)| f.clone());
    if st.chat_log_status.is_empty() && offer.is_none() {
        return;
    }
    ui.add_space(4.0);
    if st.chat_log_status_warn || offer.is_some() {
        notice(ui, p, NoticeKind::Warning, |ui| {
            if !st.chat_log_status.is_empty() {
                ui.add(egui::Label::new(RichText::new(&st.chat_log_status).size(12.0).strong().color(p.ink)).wrap());
            }
            if let Some(folder) = offer
                && action_button_if(
                    ui,
                    p,
                    "folder-filled",
                    &tr!("ui-options-chat-logs-switch-to", folder = folder),
                    ActionKind::Primary,
                    size,
                    idle,
                )
                .clicked()
            {
                r.accept_chat_log_offer = true;
            }
        });
    } else {
        ui.horizontal_top(|ui| {
            glyph(ui, "circle-check-filled", p.success, 14.0);
            ui.add(egui::Label::new(RichText::new(&st.chat_log_status).size(11.5).color(p.ink)).wrap());
        });
    }
}

/// Away (Legacy Viewer › General: AvatarSitOnAway, QuitAfterSecondsOfAFK)
/// and Preferences › Privacy › Autoresponse 1 and 2.
fn away_and_replies(cx: &mut Cx) {
    use aurora_i18n::tr;
    // AFKTimeout and QuitAfterSecondsOfAFK both use zero for "never"
    // (indra/newview/skins/default/xui/en/panel_preferences_general.xml).
    fn timeout(cx: &mut Cx, label: &str, hint: &str, f: &super::super::cx::F<u32>) {
        let get = f.get_mut;
        cx.row(label, hint, f, |ui, s| {
            ui.spacing_mut().slider_width = super::super::SLIDER_W;
            ui.add(
                egui::Slider::new(get(s), 0..=60)
                    .custom_formatter(|v, _| {
                        if v == 0.0 {
                            tr!("ui-options-away-disabled").to_owned()
                        } else {
                            format!("{v:.0} min")
                        }
                    })
                    .custom_parser(|text| {
                        let text = text.trim();
                        if text.eq_ignore_ascii_case(tr!("ui-options-away-disabled")) {
                            Some(0.0)
                        } else {
                            aurora_i18n::parse_number(text.trim_end_matches("min").trim())
                        }
                    })
                    .trailing_fill(true),
            )
            .changed()
        });
    }
    cx.group(tr!("ui-options-away"), |cx| {
        timeout(
            cx,
            tr!("ui-options-away-after"),
            tr!("ui-options-become-away-after-this-time-without-keyboard-or-mouse"),
            &field!(autoresponse.away_after_minutes),
        );
        cx.toggle(
            tr!("ui-options-sit-when-away"),
            tr!("ui-options-sit-when-away-help"),
            &field!(autoresponse.sit_when_away),
        );
        timeout(
            cx,
            tr!("ui-options-quit-after-away"),
            tr!("ui-options-quit-after-away-help"),
            &field!(autoresponse.quit_after_away_minutes),
        );
    });
    /// A label over a multi-line response.
    fn text(cx: &mut Cx, label: &str, f: &super::super::cx::F<String>) {
        let get = f.get_mut;
        cx.below().row(label, "", f, |ui, s| {
            crate::ui::widgets::text_edit(ui, egui::TextEdit::multiline(get(s)).desired_rows(2).desired_width(f32::INFINITY)).changed()
        });
    }
    cx.group(tr!("ui-options-auto-replies"), |cx| {
        cx.note(tr!("ui-options-enable-these-modes-in-communicate-online-status"));
        // LLFloaterPreference::refreshEnabledState greys do_not_disturb_response under
        // RLVa @sendim, and only that response.
        cx.greyed(cx.st.rlva_sendim_locked);
        text(cx, tr!("ui-options-in-do-not-disturb-mode"), &field!(autoresponse.dnd_text));
        cx.greyed(false);
        text(
            cx,
            tr!("ui-options-to-everyone-in-auto-reply-mode"),
            &field!(autoresponse.autorespond_text),
        );
        text(
            cx,
            tr!("ui-options-in-auto-respond-to-non-friends-mode"),
            &field!(autoresponse.nonfriends_text),
        );
        // each switch over the text it sends
        cx.wide().toggle(
            tr!("ui-options-reply-when-away"),
            tr!("ui-options-send-the-text-below-when-i-am-away"),
            &field!(autoresponse.send_away),
        );
        text(cx, tr!("ui-options-when-i-am-away"), &field!(autoresponse.away_text));
        cx.wide().toggle(
            tr!("ui-options-reply-to-blocked-residents"),
            tr!("ui-options-send-the-text-below-to-blocked-people-their-im"),
            &field!(autoresponse.send_muted),
        );
        text(cx, tr!("ui-options-to-blocked-people"), &field!(autoresponse.muted_text));
    });
    // the modes themselves, chosen in Communicate › Online status: the
    // page's reset turns them off as it did
    cx.track(&fields!(
        autoresponse.autorespond,
        autoresponse.autorespond_nonfriends,
        autoresponse.reject_teleports,
        autoresponse.reject_group_invites,
        autoresponse.reject_friendship,
    ));
    cx.group(tr!("ui-options-automatic-rejections"), |cx| {
        text(
            cx,
            tr!("ui-options-in-reject-teleports-mode"),
            &field!(autoresponse.reject_teleports_text),
        );
        cx.wide().toggle(
            tr!("ui-options-except-my-friends"),
            tr!("ui-options-do-not-reject-or-auto-respond-to-my-friends"),
            &field!(autoresponse.dont_reject_friends_teleports),
        );
        text(
            cx,
            tr!("ui-options-in-reject-friendship-requests-mode"),
            &field!(autoresponse.reject_friendship_text),
        );
    });
}
