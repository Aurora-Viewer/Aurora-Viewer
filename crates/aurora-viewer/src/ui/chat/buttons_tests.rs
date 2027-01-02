// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaterim.cpp, newview/fsfloaterim.h,
//   newview/llavataractions.cpp, newview/llavataractions.h
//     Copyright (C) 2010, Linden Research, Inc.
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

//! Every control of the Conversations window, pressed through real egui
//! frames in the four styles: what it asks of the app (`ConvAction`), what
//! it changes in the window, or the menu it opens.

use super::members::member_id;
use super::sidebar::{Pinned, control_id, entry_id, search_id};
use super::stage::person_id;
use super::{ChatUi, ConvAction, Start, classic_id, compose::Volume, show};
use crate::settings::ChatStyle;
use crate::ui::widgets::elide_tests::{Frames, Text};
use crate::world::calls::{CallMember, InviteAnswer, PendingInvite};
use crate::world::{ChatKind, ChatLine, Origin, World};
use std::collections::HashMap;
use uuid::Uuid;

const JANE: Uuid = Uuid::from_u128(0xA);
const BOB: Uuid = Uuid::from_u128(0xB);
const GROUP: Uuid = Uuid::from_u128(0x6E);
const MEETING: Uuid = Uuid::from_u128(0xC0);
const ALL: [ChatStyle; 4] = [ChatStyle::Aurora, ChatStyle::Compact, ChatStyle::Bubbles, ChatStyle::Legacy];

#[test]
fn chat_header_username_follows_preferences_and_saved_names_stay_frozen() {
    let mut h = H::new(ChatStyle::Aurora);
    let names = &mut h.world.social.avatar_names;
    names.options.legacy_format = false;
    names.options.use_display_names = true;
    names.options.show_usernames = true;
    names.on_display_names(
        &[aurora_net::AvatarNameData {
            id: JANE,
            username: "janedoe".into(),
            display_name: "Jane".into(),
            ..Default::default()
        }],
        &[],
        None,
    );
    let mut message = line("Jane", JANE, ChatKind::Im, "/me waves");
    assert_eq!(super::chat_header_name(&h.world, &message, "Jane", true), "Jane (janedoe)");
    assert_eq!(
        super::line_body(&message, &super::sender_name(&h.world, "", &message)).0,
        "Jane waves"
    );
    message.origin = Origin::Log;
    assert_eq!(super::chat_header_name(&h.world, &message, "Jane", true), "Jane");
    // a private conversation's history line: its name resolves, its header
    // keeps the short form
    message.private_history = true;
    assert!(super::cached_line_sender(&h.world, &message).is_some());
    assert_eq!(super::chat_header_name(&h.world, &message, "Jane", true), "Jane");
    message.private_history = false;
    message.origin = Origin::Live;
    // Preferences › Chat's switch off: the display name alone
    assert_eq!(super::chat_header_name(&h.world, &message, "Jane", false), "Jane");
    h.world.social.avatar_names.options.show_usernames = false;
    assert_eq!(super::chat_header_name(&h.world, &message, "Jane", true), "Jane");
}

/// Preferences › Chat's username switch, off: no message header of any
/// style names "bobdoe" (a conference's, where Bubbles names its senders
/// too), while Jane's 1:1 top bar still names "janedoe" in the workspace
/// styles, and the name options (name tags) are untouched.
#[test]
fn chat_switch_hides_usernames_from_message_headers_only() {
    for style in ALL {
        let mut h = H::new(style);
        usernames_on(&mut h.world);
        let count = |h: &H, user: &str| h.texts.iter().filter(|t| t.source.contains(user)).count();
        h.open(Some(MEETING));
        h.settle();
        let shown = count(&h, "bobdoe");
        h.st.hide_usernames = true;
        h.settle();
        let hidden = count(&h, "bobdoe");
        assert!(shown >= 1, "{style:?}: the switch on names the username in a header");
        assert_eq!(hidden, 0, "{style:?}: a message header still names the username");
        if style != ChatStyle::Legacy {
            h.open(Some(JANE));
            h.settle();
            assert!(count(&h, "janedoe") >= 1, "{style:?}: the top bar lost the username");
        }
        let jane = h.world.social.avatar_names.get(&JANE).expect("Jane's name");
        let options = h.world.social.avatar_names.options;
        assert_eq!(
            jane.tag_lines(&options).1.as_deref(),
            Some("janedoe"),
            "{style:?}: name tags keep it"
        );
    }
}

/// Jane and Bob with display names, and the name options that show
/// their usernames (Avatars › Names › … with username).
fn usernames_on(world: &mut World) {
    let names = &mut world.social.avatar_names;
    names.options.legacy_format = false;
    names.options.use_display_names = true;
    names.options.show_usernames = true;
    names.on_display_names(
        &[
            aurora_net::AvatarNameData {
                id: JANE,
                username: "janedoe".into(),
                display_name: "Jane".into(),
                ..Default::default()
            },
            aurora_net::AvatarNameData {
                id: BOB,
                username: "bobdoe".into(),
                display_name: "Bob".into(),
                ..Default::default()
            },
        ],
        &[],
        None,
    );
}

/// The names chat paints outside the message headers follow the switch
/// too: the lines and cards over the world (`overlay_name`), and the
/// cards and alerts of a conversation (`World::chat_name`). Only a
/// resident's exact complete name loses its username: an RLVa stand-in,
/// an object named like a resident and a name without a username stay.
#[test]
fn chat_switch_drops_usernames_outside_the_headers() {
    let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
    usernames_on(&mut world);
    let say = aurora_net::ChatType::Normal;
    let nearby = line("Jane (janedoe)", JANE, ChatKind::Local(say), "hi");
    let im = line("Jane (janedoe)", JANE, ChatKind::Im, "hi");
    let stand_in = line("Someone", JANE, ChatKind::Local(say), "hi");
    let object = line("Jane (janedoe)", JANE, ChatKind::Object(say), "hi");
    assert_eq!(super::overlay_name(&world, &nearby), "Jane (janedoe)", "the switch on keeps it");
    assert_eq!(world.chat_name(&JANE, "Jane (janedoe)"), "Jane (janedoe)");
    world.chat_hide_usernames = true;
    assert_eq!(super::overlay_name(&world, &nearby), "Jane");
    assert_eq!(super::overlay_name(&world, &im), "Jane");
    // the lines and pills over the world lay their names out with it
    let p = crate::theme::Theme::default().palette();
    let ctx = egui::Context::default();
    for (l, look) in [
        (&nearby, super::JobLook::Line),
        (&im, super::JobLook::Line),
        (&nearby, super::JobLook::Compact),
    ] {
        let job = super::line_job(&ctx, l, &p, &world, &mut std::collections::HashSet::new(), 800.0, 14.0, false, look);
        assert!(
            job.job.text.contains("Jane") && !job.job.text.contains("janedoe"),
            "{}",
            job.job.text
        );
    }
    assert_eq!(world.chat_name(&JANE, "Jane (janedoe)"), "Jane", "a card's or an alert's name");
    assert_eq!(super::overlay_name(&world, &stand_in), "Someone", "a stand-in is never resolved");
    assert_eq!(
        world.chat_name(&BOB, "Jane (janedoe)"),
        "Jane (janedoe)",
        "another resident's name stays"
    );
    assert_eq!(super::overlay_name(&world, &object), "Jane (janedoe)", "an object's name stays");
    world.social.avatar_names.options.show_usernames = false;
    assert_eq!(world.chat_name(&JANE, "Jane"), "Jane", "no username to drop");
}

/// The switch is off by default (the human's decision of 2026-12-03),
/// for a new settings file and for an older one without the key, through
/// the copy the app makes into `ChatUi` every frame.
#[test]
fn usernames_hidden_by_default_and_for_an_older_settings_file() {
    let fresh = crate::settings::Settings::default();
    assert!(super::hides_usernames(fresh.chat_show_usernames), "a new settings file shows them");
    let older: crate::settings::Settings = serde_json::from_str("{}").expect("an empty settings file");
    assert!(
        super::hides_usernames(older.chat_show_usernames),
        "an older settings file shows them"
    );
    assert!(!super::hides_usernames(true), "the switch turned on hides them");
}

#[test]
fn teleport_invitation_paints_one_destination_in_every_style() {
    use crate::world::teleport_invites::{Answer, Invite, InviteKind, Place, Rating};
    for style in ALL {
        let mut h = H::new(style);
        let message = "Join me\r\nhttp://maps.secondlife.com/secondlife/Aurora%20Demo/135/88/24";
        h.world.teleport_invites.list.push(Invite {
            id: 1,
            from: JANE,
            kind: InviteKind::Offer {
                lure: Uuid::from_u128(1),
                place: Some(Place {
                    grid: (1000, 1000),
                    pos: glam::Vec3::new(133.0, 88.0, 25.0),
                    region: Some("Aurora Demo".into()),
                }),
                godlike: false,
            },
            message: message.into(),
            rating: Rating::Allowed,
            answer: Answer::Pending,
            notification: 0,
            presented: None,
        });
        h.world.conversation_line(JANE, line("Jane", JANE, ChatKind::Invite(1), message));
        h.open(Some(JANE));
        h.settle();
        let occurrences: usize = h.texts.iter().map(|t| t.source.matches("Aurora Demo (").count()).sum();
        assert_eq!(occurrences, 1, "{style:?}: the destination is painted once");
        assert!(
            h.texts.iter().any(|t| t.source.contains("Join me")),
            "{style:?}: the sender's text stays"
        );
        assert_eq!(h.world.teleport_invites.get(1).unwrap().message, message);
    }
}

fn line(from: &str, source: Uuid, kind: ChatKind, text: &str) -> ChatLine {
    ChatLine {
        time: std::time::SystemTime::now(),
        from: from.into(),
        text: text.into(),
        kind,
        source,
        origin: Origin::Live,
        blocked: false,
        beyond_range: false,
        speaker: Default::default(),
        private_history: false,
    }
}

struct H {
    frames: Frames,
    world: World,
    st: ChatUi,
    icons: crate::ui::icons::Icons,
    emoji: crate::ui::emoji::Emoji,
    contacts: crate::ui::contacts::ContactsUi,
    contacts_settings: crate::ui::contacts::ContactsSettings,
    gestures: crate::gestures::Manager,
    actions: Vec<ConvAction>,
    texts: Vec<Text>,
}

impl H {
    /// Jane's and Bob's conversations, a role group's and a conference's,
    /// in a 960 × 580 window.
    fn new(style: ChatStyle) -> H {
        let frames = Frames::new();
        let icons = crate::ui::icons::Icons::load(&frames.ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.social.names.insert(JANE, "Jane Doe".into());
        world.social.names.insert(BOB, "Bob Doe".into());
        world.conversation_line(JANE, line("Jane", JANE, ChatKind::Im, "hello from Jane"));
        world.conversation_line(BOB, line("Bob", BOB, ChatKind::Im, "hello from Bob"));
        world.groups.groups.push(aurora_net::GroupMembership {
            id: GROUP,
            name: "Builders".into(),
            insignia: Uuid::nil(),
            powers: 0,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        });
        world.conversation_line(GROUP, line("Jane", JANE, ChatKind::Im, "hi builders"));
        let mut meeting = crate::world::groups::SessionInfo::default();
        meeting.name = "Meeting".into();
        meeting.participants = [JANE, BOB].into_iter().collect();
        world.groups.sessions.insert(MEETING, meeting);
        world.conversation_line(MEETING, line("Bob", BOB, ChatKind::Im, "hi meeting"));
        crate::ui::widgets::place_floater(&frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(960.0, 580.0));
        H {
            frames,
            world,
            st: ChatUi {
                style,
                voice_on: true,
                ..ChatUi::default()
            },
            icons,
            emoji: crate::ui::emoji::Emoji::load(),
            contacts: Default::default(),
            contacts_settings: Default::default(),
            gestures: Default::default(),
            actions: Vec::new(),
            texts: Vec::new(),
        }
    }

    fn frame(&mut self, events: Vec<egui::Event>) {
        let p = crate::theme::Theme::default().palette();
        let pics = HashMap::new();
        let H {
            frames,
            world,
            st,
            icons,
            emoji,
            contacts,
            contacts_settings,
            gestures,
            actions,
            texts,
        } = self;
        let mut open = true;
        *texts = frames.run(events, |ui| {
            actions.extend(show(
                ui.ctx(),
                &p,
                icons,
                emoji,
                &pics,
                &pics,
                world,
                gestures,
                st,
                contacts,
                contacts_settings,
                false,
                None,
                &mut open,
            ));
        });
    }

    /// A frame, and what it asks of the platform (a copy).
    fn frame_out(&mut self, events: Vec<egui::Event>) -> egui::PlatformOutput {
        let p = crate::theme::Theme::default().palette();
        let pics = HashMap::new();
        let H {
            frames,
            world,
            st,
            icons,
            emoji,
            contacts,
            contacts_settings,
            gestures,
            actions,
            texts,
        } = self;
        let mut open = true;
        let (t, out) = frames.run_with_output(events, |ui| {
            actions.extend(show(
                ui.ctx(),
                &p,
                icons,
                emoji,
                &pics,
                &pics,
                world,
                gestures,
                st,
                contacts,
                contacts_settings,
                false,
                None,
                &mut open,
            ));
        });
        *texts = t;
        out
    }

    fn settle(&mut self) {
        for _ in 0..3 {
            self.frame(Vec::new());
        }
    }

    fn shown(&self, id: egui::Id) -> Option<egui::Rect> {
        self.frames.ctx.read_response(id).map(|r| r.rect)
    }

    fn at(&mut self, pos: egui::Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        self.frame(vec![egui::Event::PointerMoved(pos)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]);
        self.settle();
    }

    /// Press the control `id`.
    fn press(&mut self, id: egui::Id) {
        let rect = self.shown(id).unwrap_or_else(|| panic!("{id:?} is not shown"));
        self.at(rect.center());
    }

    /// Press the last text `source` painted (a menu row, a word button).
    fn press_text(&mut self, source: &str) {
        let rect = self.text_rect(source);
        self.at(rect.center());
    }

    /// Where the last text `source` is painted.
    fn text_rect(&self, source: &str) -> egui::Rect {
        self.texts
            .iter()
            .rev()
            .find(|t| t.source == source)
            .unwrap_or_else(|| panic!("{source:?} is not painted"))
            .rect
    }

    /// A right click at `pos`.
    fn right_click(&mut self, pos: egui::Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Default::default(),
        };
        self.frame(vec![egui::Event::PointerMoved(pos)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]);
        self.settle();
    }

    fn painted(&self, source: &str) -> bool {
        self.texts.iter().any(|t| t.source == source)
    }

    fn type_text(&mut self, text: &str) {
        self.frame(vec![egui::Event::Text(text.into())]);
        self.settle();
    }

    fn enter(&mut self, modifiers: egui::Modifiers) {
        self.frame(vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }]);
        self.settle();
    }

    fn history_key(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
        self.frame(history_events(key, modifiers));
        self.settle();
    }

    fn bar_frame(&mut self, events: Vec<egui::Event>) -> Option<super::OutgoingChat> {
        let mut sent = None;
        let texts = self.frames.run(events, |ui| {
            sent = super::bar(ui, &crate::theme::Theme::default().palette(), &mut self.st, &self.gestures, 400.0);
        });
        self.texts = texts;
        sent
    }

    fn bar_at(&mut self, pos: egui::Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        self.bar_frame(vec![egui::Event::PointerMoved(pos)]);
        self.bar_frame(vec![button(true)]);
        self.bar_frame(vec![button(false)]);
        for _ in 0..3 {
            self.bar_frame(Vec::new());
        }
    }

    fn take(&mut self) -> Vec<ConvAction> {
        std::mem::take(&mut self.actions)
    }

    /// Show a conversation, its field with the keyboard.
    fn open(&mut self, conversation: Option<Uuid>) {
        self.st.selected = conversation;
        self.st.conv_focus_request = true;
        self.settle();
        self.take();
    }

    /// A call in progress in `conversation`, Jane in it with us.
    fn call(&mut self, conversation: Uuid) {
        self.world.start_call(conversation);
        let me = self.world.agent_id;
        if let Some(call) = self.world.calls.active.as_mut() {
            for id in [me, JANE] {
                call.members.push(CallMember {
                    id,
                    level: 0.0,
                    speaking: id == JANE,
                    muted: false,
                });
            }
        }
        self.st.mic = Some(true);
        self.settle();
        self.take();
    }

    /// Someone calls us: Jane herself, or Jane in the role group.
    fn invite(&mut self, p2p: bool) {
        let session = if p2p { Uuid::from_u128(0x5E) } else { GROUP };
        self.world.calls.invites.push(PendingInvite {
            invite: aurora_net::VoiceInvite {
                session,
                session_name: "Builders".into(),
                from: JANE,
                from_name: "Jane".into(),
                p2p,
                voice: Default::default(),
            },
            notification: 0,
            since: std::time::Instant::now(),
        });
        self.settle();
    }
}

fn history_events(key: egui::Key, modifiers: egui::Modifiers) -> Vec<egui::Event> {
    vec![
        egui::Event::ModifiersChanged(modifiers),
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        },
    ]
}

#[test]
fn input_history_is_separate_for_local_private_group_and_conference_in_every_style() {
    for style in ALL {
        let mut h = H::new(style);
        // the settings' default: the nearby field keeps the keyboard after
        // Enter, as the chat bar does
        h.st.keep_focus = true;
        let conversations = [None, Some(JANE), Some(BOB), Some(GROUP), Some(MEETING)];
        for (n, conversation) in conversations.into_iter().enumerate() {
            h.open(conversation);
            h.type_text(&format!("first {n}"));
            h.enter(egui::Modifiers::NONE);
            h.type_text(&format!("latest {n}"));
            let send = if style.workspace() {
                control_id("box-send")
            } else {
                classic_id("send")
            };
            h.press(send);
            assert!(h.st.draft_mut(conversation).is_empty(), "{style:?} {conversation:?}");
        }
        for (n, conversation) in conversations.into_iter().enumerate() {
            h.open(conversation);
            h.type_text(&format!("draft {n}"));
            h.history_key(egui::Key::ArrowUp, egui::Modifiers::CTRL);
            assert_eq!(h.st.draft_mut(conversation), &format!("latest {n}"), "{style:?}");
            h.history_key(egui::Key::ArrowUp, egui::Modifiers::CTRL);
            assert_eq!(h.st.draft_mut(conversation), &format!("first {n}"), "{style:?}");
            h.history_key(egui::Key::ArrowUp, egui::Modifiers::CTRL);
            assert_eq!(h.st.draft_mut(conversation), &format!("first {n}"), "{style:?}");
            h.history_key(egui::Key::ArrowDown, egui::Modifiers::CTRL);
            h.history_key(egui::Key::ArrowDown, egui::Modifiers::CTRL);
            assert_eq!(h.st.draft_mut(conversation), &format!("draft {n}"), "{style:?}");
        }
        // Closing one conversation discards only its recall, as its editor
        // is destroyed in the Legacy Viewer; opening it starts afresh.
        h.st.forget(JANE);
        h.open(Some(JANE));
        h.history_key(egui::Key::ArrowUp, egui::Modifiers::CTRL);
        assert!(h.st.draft_mut(Some(JANE)).is_empty());
        h.open(Some(GROUP));
        h.history_key(egui::Key::ArrowUp, egui::Modifiers::CTRL);
        assert_eq!(h.st.draft_mut(Some(GROUP)), "latest 3");
    }
}

#[test]
fn input_history_is_shared_both_ways_between_local_fields_in_every_style() {
    for style in ALL {
        let mut h = H::new(style);
        h.st.focus_request = true;
        for _ in 0..3 {
            h.bar_frame(Vec::new());
        }
        h.bar_frame(vec![egui::Event::Text("/42 café 🙂".into())]);
        let sent = h
            .bar_frame(history_events(egui::Key::Enter, egui::Modifiers::NONE))
            .expect("bar sends");
        assert_eq!(sent.channel, 42);
        assert_eq!(sent.message, "café 🙂");
        assert_eq!(sent.chat_type, aurora_net::ChatType::Normal);
        h.open(None);
        h.history_key(egui::Key::ArrowUp, egui::Modifiers::CTRL);
        assert_eq!(h.st.draft_mut(None), "/42 café 🙂", "{style:?}");
        h.history_key(egui::Key::ArrowDown, egui::Modifiers::CTRL);
        h.type_text("from the window");
        h.enter(egui::Modifiers::NONE);
        h.st.focus_request = true;
        for _ in 0..3 {
            h.bar_frame(Vec::new());
        }
        h.bar_frame(vec![egui::Event::Text("bar draft".into())]);
        for modifiers in [
            egui::Modifiers::NONE,
            egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
            egui::Modifiers::ALT,
        ] {
            h.bar_frame(history_events(egui::Key::ArrowUp, modifiers));
            assert_eq!(h.st.input, "bar draft", "{style:?}");
        }
        h.bar_frame(history_events(egui::Key::ArrowUp, egui::Modifiers::CTRL));
        assert_eq!(h.st.input, "from the window", "{style:?}");
        let range = egui::TextEdit::load_state(&h.frames.ctx, super::bar_input_id())
            .and_then(|s| s.cursor.char_range())
            .expect("recalled cursor");
        assert!(range.is_empty());
        assert_eq!(range.primary.index.0, h.st.input.chars().count());
        h.bar_frame(history_events(egui::Key::ArrowUp, egui::Modifiers::CTRL));
        assert_eq!(h.st.input, "/42 café 🙂", "{style:?}");
        h.bar_frame(history_events(egui::Key::ArrowDown, egui::Modifiers::CTRL));
        h.bar_frame(history_events(egui::Key::ArrowDown, egui::Modifiers::CTRL));
        assert_eq!(h.st.input, "bar draft", "{style:?}");
    }
}

fn has(actions: &[ConvAction], f: impl Fn(&ConvAction) -> bool) -> bool {
    actions.iter().any(f)
}

/// Column (Aurora, Compact): the search filters and finds a resident; the
/// "new conversation" button beside it starts each kind of conversation;
/// the entries show theirs.
#[test]
fn the_column_searches_and_starts_conversations() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        let mut h = H::new(style);
        h.settle();
        h.press(search_id());
        h.type_text("bob");
        assert!(h.shown(entry_id(Pinned::Conversation(BOB))).is_some(), "{style:?}");
        assert!(
            h.shown(entry_id(Pinned::Conversation(JANE))).is_none(),
            "{style:?}: Jane filtered out"
        );
        h.press(egui::Id::unique("conversation_find"));
        assert!(h.st.picker.open && h.st.start == Start::Im, "{style:?}: the resident search");
        h.st.picker.open = false;
        h.st.side_filter.clear();
        h.settle();
        h.press(control_id("new-conversation"));
        h.press_text(aurora_i18n::tr!("ui-chat-start-private"));
        assert!(h.st.picker.open && h.st.start == Start::Im, "{style:?}: a private message");
        h.st.picker.open = false;
        h.settle();
        h.press(control_id("new-conversation"));
        h.press_text(aurora_i18n::tr!("ui-chat-start-conference"));
        assert!(h.st.picker.open && h.st.start == Start::Conference, "{style:?}: a conference");
        h.st.picker.open = false;
        h.settle();
        h.press(control_id("new-conversation"));
        h.press_text(aurora_i18n::tr!("ui-chat-start-group"));
        h.press_text("Builders");
        assert!(
            has(&h.take(), |a| matches!(a, ConvAction::StartGroupChat(g) if *g == GROUP)),
            "{style:?}: a group's chat"
        );
        for section in ["Private", "Group", "Conference"] {
            assert!(
                h.shown(control_id(&format!("section-add-{section}"))).is_none(),
                "{style:?}: no + on the {section} section"
            );
        }
        h.press(entry_id(Pinned::Conversation(MEETING)));
        assert_eq!(h.st.selected, Some(MEETING), "{style:?}");
        h.press(entry_id(Pinned::Local));
        assert_eq!(h.st.selected, None, "{style:?}");
    }
}

/// Narrow, the rail's pictures show their conversations.
#[test]
fn the_rail_shows_conversations() {
    let mut h = H::new(ChatStyle::Aurora);
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(460.0, 580.0));
    h.settle();
    h.press(entry_id(Pinned::Conversation(BOB)));
    assert_eq!(h.st.selected, Some(BOB));
    h.press(entry_id(Pinned::Local));
    assert_eq!(h.st.selected, None);
}

/// The head (Aurora, Compact) of a resident's conversation, a role group's
/// and a conference's: call, add people, profile, add friend, teleport,
/// close, members, find, and the rows of its "…".
#[test]
fn the_head_acts() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        let mut h = H::new(style);
        h.open(Some(BOB));
        h.press(control_id("head-phone-filled"));
        assert!(
            has(&h.take(), |a| matches!(a, ConvAction::Call(id) if *id == BOB)),
            "{style:?}: call"
        );
        h.press(control_id("head-message-circle-plus"));
        assert!(
            has(&h.take(), |a| matches!(a, ConvAction::PickPeople(id) if *id == BOB)),
            "{style:?}: add"
        );
        h.press(control_id("head-user-filled"));
        assert!(
            has(&h.take(), |a| matches!(a, ConvAction::Profile(id) if *id == BOB)),
            "{style:?}: profile"
        );
        h.press(control_id("head-send-filled"));
        assert!(
            has(&h.take(), |a| matches!(a, ConvAction::OfferTeleport(id) if *id == BOB)),
            "{style:?}: teleport"
        );
        h.press(control_id(&format!("head-{}", super::head::REQUEST_TELEPORT_ICON)));
        assert!(
            crate::ui::context::take_requests(&h.frames.ctx)
                .iter()
                .any(|a| matches!(a, crate::ui::context::CtxAction::RequestTeleport(id) if *id == BOB)),
            "{style:?}: request a teleport"
        );
        h.press(control_id("head-x"));
        assert!(
            has(&h.take(), |a| matches!(a, ConvAction::Close(id) if *id == BOB)),
            "{style:?}: close"
        );
        // its neighbour in the list shows next (#4373)
        let order = if style.workspace() {
            super::sidebar::tab_order(&h.world, &h.st)
        } else {
            super::keys::legacy_order(&h.world, &h.st)
        };
        let next = super::keys::after_close(&order, BOB);
        assert!(next.is_some() && next != Some(BOB), "{style:?}: a conversation beside Bob");
        assert_eq!(h.st.selected, next, "{style:?}: the neighbour shown");
        // the harness keeps the closed conversation: back to Bob's
        h.st.selected = Some(BOB);
        h.settle();
        h.press(control_id("head-search-filled"));
        assert!(h.st.searches.get(&Some(BOB)).is_some_and(|s| s.find.is_some()), "{style:?}: find");
        h.press(control_id("head-search-filled"));
        assert!(
            h.st.searches.get(&Some(BOB)).is_some_and(|s| s.find.is_none()),
            "{style:?}: find closed"
        );
        for (row, wanted) in [
            (aurora_i18n::tr!("common-offer-teleport"), "teleport"),
            (aurora_i18n::tr!("ui-chat-give-from-inventory"), "give"),
            (aurora_i18n::tr!("ui-call-add-people"), "add"),
            (aurora_i18n::tr!("common-block"), "block"),
            (aurora_i18n::tr!("ui-chat-send-system-info"), "sysinfo"),
        ] {
            h.press(control_id("head-dots-filled"));
            h.press_text(row);
            let actions = h.take();
            let ok = match wanted {
                "teleport" => has(&actions, |a| matches!(a, ConvAction::OfferTeleport(id) if *id == BOB)),
                "sysinfo" => has(&actions, |a| matches!(a, ConvAction::SendSysinfo(id) if *id == BOB)),
                "give" => has(&actions, |a| matches!(a, ConvAction::OpenInventory(id) if *id == BOB)),
                "add" => has(&actions, |a| matches!(a, ConvAction::PickPeople(id) if *id == BOB)),
                _ => has(&actions, |a| matches!(a, ConvAction::ToggleBlock(id) if *id == BOB)),
            };
            assert!(ok, "{style:?}: … › {row}");
        }
        h.press(control_id("head-dots-filled"));
        h.press_text(aurora_i18n::tr!("common-request-teleport"));
        assert!(
            crate::ui::context::take_requests(&h.frames.ctx)
                .iter()
                .any(|a| matches!(a, crate::ui::context::CtxAction::RequestTeleport(id) if *id == BOB)),
            "{style:?}: … › request a teleport"
        );
        h.press(control_id("head-dots-filled"));
        h.press_text(aurora_i18n::tr!("common-become-friends"));
        assert!(
            crate::ui::context::take_requests(&h.frames.ctx)
                .iter()
                .any(|a| matches!(a, crate::ui::context::CtxAction::AddFriend(id) if *id == BOB)),
            "{style:?}: … › become friends"
        );
        // the friendship offer of the head, only to a stranger
        h.press(control_id("head-user-plus"));
        assert!(
            crate::ui::context::take_requests(&h.frames.ctx)
                .iter()
                .any(|a| matches!(a, crate::ui::context::CtxAction::AddFriend(id) if *id == BOB)),
            "{style:?}: add friend"
        );
        h.world.social.friends.push(crate::world::social::Friend {
            id: BOB,
            online: true,
            rights_given: 1,
            rights_has: 1,
        });
        h.settle();
        assert!(
            h.shown(control_id("head-user-plus")).is_none(),
            "{style:?}: a friend is not offered friendship"
        );
        // LLAvatarActions::canRequestTeleport: not from a friend known to be
        // offline, greyed where the offer stays
        h.world.social.friends[0].online = false;
        h.settle();
        h.press(control_id(&format!("head-{}", super::head::REQUEST_TELEPORT_ICON)));
        assert!(
            crate::ui::context::take_requests(&h.frames.ctx).is_empty(),
            "{style:?}: no request to an offline friend"
        );
        h.press(control_id("head-dots-filled"));
        h.press_text(aurora_i18n::tr!("common-request-teleport"));
        assert!(
            crate::ui::context::take_requests(&h.frames.ctx).is_empty(),
            "{style:?}: … › no request to an offline friend"
        );
        h.press(control_id("head-dots-filled"));
        h.world.social.friends.clear();
        // a role group: members, no adding (like Firestorm)
        h.open(Some(GROUP));
        assert!(
            h.shown(control_id("head-message-circle-plus")).is_none(),
            "{style:?}: a role group adds nobody"
        );
        let open = h.st.members_open;
        h.press(control_id("head-users"));
        assert_ne!(h.st.members_open, open, "{style:?}: members");
        // a conference: adding, and its members' panel
        h.open(Some(MEETING));
        h.st.members_open = true;
        h.press(control_id("head-message-circle-plus"));
        assert!(
            has(&h.take(), |a| matches!(a, ConvAction::PickPeople(id) if *id == MEETING)),
            "{style:?}"
        );
        h.press(member_id(BOB));
        assert!(
            has(&h.take(), |a| matches!(a, ConvAction::Profile(id) if *id == BOB)),
            "{style:?}: member"
        );
        h.press_text(aurora_i18n::tr!("ui-call-add"));
        assert!(
            has(&h.take(), |a| matches!(a, ConvAction::PickPeople(id) if *id == MEETING)),
            "{style:?}: panel's add"
        );
        // the nearby chat: the people around
        h.open(None);
        h.press(control_id("head-users"));
        assert!(
            has(&h.take(), |a| matches!(a, ConvAction::OpenPeople(0))),
            "{style:?}: nearby people"
        );
    }
}

/// Clicking a group chat's name or picture at the top of the conversation opens
/// its group profile in every chat style (docked or detached), while
/// conferences, nearby chat, and 1:1 IMs keep their own behavior.
#[test]
fn group_head_opens_group_profile_in_every_style() {
    for style in ALL {
        for detached in [false, true] {
            let mut h = H::new(style);
            let session = h.world.groups.sessions.entry(GROUP).or_default();
            session.group = true;
            session.name = "Builders".to_owned();
            if detached {
                crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(620.0, 520.0));
                h.st.pop_out(Some(GROUP));
                crate::ui::widgets::place_floater(
                    &h.frames.ctx,
                    &super::popout::floater_id(Some(GROUP)),
                    egui::pos2(680.0, 40.0),
                    egui::vec2(480.0, 460.0),
                );
                h.settle();
            } else {
                h.open(Some(GROUP));
            }
            let what = format!("{style:?}, detached={detached}");
            let pic_id = match (style.workspace(), detached) {
                (true, false) => control_id("head-pic"),
                (false, false) => classic_id("head-pic"),
                (true, true) => egui::Id::unique(("conv_control", "head-pic", Some(Some(GROUP)))),
                (false, true) => egui::Id::unique(("conv_classic", "head-pic", Some(Some(GROUP)))),
            };
            // Clicking the group name opens the group profile and shows a link cursor.
            let name_pos = h.text_rect("Builders").center();
            let out = h.frame_out(vec![egui::Event::PointerMoved(name_pos)]);
            assert_eq!(out.cursor_icon, egui::CursorIcon::PointingHand, "{what}: group name cursor");
            h.at(name_pos);
            assert_eq!(
                crate::ui::group_profile::take_open_request(&h.frames.ctx),
                Some(GROUP),
                "{what}: clicking group name opens group profile"
            );
            // Clicking the group picture / insignia opens the group profile as well.
            let pic_pos = h.shown(pic_id).expect("head pic shown").center();
            let out = h.frame_out(vec![egui::Event::PointerMoved(pic_pos)]);
            assert_eq!(out.cursor_icon, egui::CursorIcon::PointingHand, "{what}: group pic cursor");
            h.at(pic_pos);
            assert_eq!(
                crate::ui::group_profile::take_open_request(&h.frames.ctx),
                Some(GROUP),
                "{what}: clicking group pic opens group profile"
            );
            if !detached {
                // Conferences and nearby chat have no group profile.
                for (conv, label) in [(Some(MEETING), "Meeting"), (None, aurora_i18n::tr!("common-nearby-chat"))] {
                    h.open(conv);
                    let pos = h.text_rect(label).center();
                    let out = h.frame_out(vec![egui::Event::PointerMoved(pos)]);
                    assert_ne!(out.cursor_icon, egui::CursorIcon::PointingHand, "{style:?}: {label} name cursor");
                    h.at(pos);
                    assert_eq!(
                        crate::ui::group_profile::take_open_request(&h.frames.ctx),
                        None,
                        "{style:?}: clicking {label} opens no group profile"
                    );
                    if style.workspace() {
                        assert!(h.shown(pic_id).is_none(), "{style:?}: {label} pic has no click target");
                    } else {
                        let pic_pos = h.shown(pic_id).expect("classic head pic shown").center();
                        let out = h.frame_out(vec![egui::Event::PointerMoved(pic_pos)]);
                        assert_ne!(out.cursor_icon, egui::CursorIcon::PointingHand, "{style:?}: {label} pic cursor");
                        h.at(pic_pos);
                        assert_eq!(
                            crate::ui::group_profile::take_open_request(&h.frames.ctx),
                            None,
                            "{style:?}: clicking {label} pic opens no group profile"
                        );
                    }
                }
                // A 1:1 IM still opens the resident profile on click, not a group profile.
                h.open(Some(BOB));
                let pos = h.text_rect("Bob Doe").center();
                h.at(pos);
                assert!(
                    has(&h.take(), |a| matches!(a, ConvAction::Profile(id) if *id == BOB)),
                    "{style:?}: 1:1 IM opens resident profile"
                );
                assert_eq!(crate::ui::group_profile::take_open_request(&h.frames.ctx), None);
            }
        }
    }
}

/// A message under the pointer: no buttons, the arrow (no text cursor); its
/// right click copies it, quotes it in the field, and holds its author's
/// menu (the profile among them).
#[test]
fn the_message_menu_acts() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        let mut h = H::new(style);
        h.open(Some(JANE));
        let text = h.texts.iter().rev().find(|t| t.source == "hello from Jane").expect("the line").rect;
        h.frame(vec![egui::Event::PointerMoved(text.center())]);
        let out = h.frame_out(Vec::new());
        assert_eq!(out.cursor_icon, egui::CursorIcon::Default, "{style:?}: the arrow over a message");
        let jane = h.world.social.ims.iter().find(|s| s.other == JANE).expect("Jane").lines[0].clone();
        for salt in ["copy", "quote", "profile", "more"] {
            let id = egui::Id::unique(("thread_tool", salt, jane.time, jane.source, jane.text.as_str()));
            assert!(h.shown(id).is_none(), "{style:?}: no {salt} button");
        }
        // copy
        h.right_click(text.center());
        h.world
            .conversation_line(JANE, line("Bob", BOB, ChatKind::Im, "arriving while copying"));
        h.settle();
        let row = h.text_rect(aurora_i18n::tr!("ui-chat-copy-message"));
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        h.frame(vec![egui::Event::PointerMoved(row.center())]);
        h.frame(vec![button(row.center(), true)]);
        let out = h.frame_out(vec![button(row.center(), false)]);
        assert!(
            out.commands
                .iter()
                .any(|c| matches!(c, egui::OutputCommand::CopyText(t) if t.ends_with("hello from Jane"))),
            "{style:?}: copy"
        );
        h.settle();
        // quote
        let text = h.text_rect("hello from Jane");
        h.right_click(text.center());
        h.world
            .conversation_line(JANE, line("Bob", BOB, ChatKind::Im, "arriving while quoting"));
        h.settle();
        h.press_text(aurora_i18n::tr!("ui-chat-quote-message"));
        assert_eq!(h.st.draft_mut(Some(JANE)), "> hello from Jane\n", "{style:?}: quote");
        // the author's menu
        let text = h.text_rect("hello from Jane");
        h.right_click(text.center());
        assert!(h.painted(aurora_i18n::tr!("common-view-profile")), "{style:?}: the author's menu");
    }
}

/// A full-size line of an object: its name, and in the workspace styles its
/// message, offer to inspect and to ignore it, like Firestorm's object menu.
#[test]
fn an_objects_full_size_line_offers_to_ignore_it_in_every_style() {
    const THING: Uuid = Uuid::from_u128(0x0b1ec7);
    for style in ALL {
        for on_name in [true, false] {
            if !style.workspace() && !on_name {
                continue;
            }
            let mut h = H::new(style);
            h.world.chat.push_back(line(
                "Worn Thing",
                THING,
                ChatKind::Object(aurora_net::ChatType::Normal),
                "a word from an object",
            ));
            h.open(None);
            let at = h.text_rect(if on_name { "Worn Thing" } else { "a word from an object" }).center();
            h.right_click(at);
            assert!(h.painted(aurora_i18n::tr!("ui-context-inspect-2")), "{style:?} {on_name}: inspect");
            h.press_text(aurora_i18n::tr!("common-block"));
            let asked = crate::ui::context::take_requests(&h.frames.ctx);
            assert!(
                asked.iter().any(
                    |a| matches!(a, crate::ui::context::CtxAction::ToggleBlockObject { id, name } if *id == THING && name == "Worn Thing")
                ),
                "{style:?} {on_name}: ignore"
            );
        }
    }
}

/// The sender's name keeps its own input when the message's text wraps under
/// it (#3137: in Compact the text starts after the name on the same row and
/// comes back under it): the pointing hand over the name, its click opening
/// the profile, its right click the author's menu; and a drag across the text
/// copies the message as the transcript writes it, nothing of the name's
/// widgets added. Aurora, whose text sits under its head, for comparison.
#[test]
fn the_name_keeps_its_input_when_the_text_wraps_under_it() {
    let said = "this message is long enough to wrap onto several rows of the thread, \
                so that its text goes on under the sender's name and past it, \
                in the Compact layout as in the Aurora one, for every row it takes";
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        for conversation in [None, Some(JANE)] {
            let fresh = || {
                let mut h = H::new(style);
                let message = line("Jane", JANE, ChatKind::Im, said);
                if let Some(id) = conversation {
                    h.world.social.session_mut(id).lines = [message].into();
                } else {
                    h.world.chat = [message].into();
                }
                h.open(conversation);
                h
            };
            let case = format!("{style:?}, {conversation:?}");
            let mut h = fresh();
            let text = h.text_rect(said);
            assert!(text.height() > 30.0, "{case}: the message wraps ({text:?})");
            let name = h
                .texts
                .iter()
                .rev()
                .find(|t| t.source == "Jane")
                .unwrap_or_else(|| panic!("{case}: the name is painted"))
                .rect;
            if style == ChatStyle::Compact {
                assert!(
                    (name.center().y - text.top()).abs() < 12.0,
                    "{case}: the name leads the text's first row"
                );
                assert!(name.right() <= text.left(), "{case}: the text starts after the name");
            }
            // the pointing hand, then a click to the profile
            h.frame(vec![egui::Event::PointerMoved(name.center())]);
            let out = h.frame_out(Vec::new());
            assert_eq!(out.cursor_icon, egui::CursorIcon::PointingHand, "{case}: the hand over the name");
            h.at(name.center());
            assert_eq!(
                crate::ui::profile::take_open_request(&h.frames.ctx),
                Some(JANE),
                "{case}: the name's click opens the profile"
            );
            // the author's menu
            let mut h = fresh();
            h.right_click(name.center());
            assert!(h.painted(aurora_i18n::tr!("common-view-profile")), "{case}: the name's menu");
            // a drag across the whole text: the text, never the time and
            // name (#5416)
            let mut h = fresh();
            let expected = said.to_owned();
            let (from, to) = (
                egui::pos2(text.left() + 1.0, text.top() + 6.0),
                egui::pos2(text.right() + 2.0, text.bottom() - 4.0),
            );
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            h.frame(vec![egui::Event::PointerMoved(from), button(from, true)]);
            for k in 1..=4 {
                h.frame(vec![egui::Event::PointerMoved(from + (to - from) * (k as f32 / 4.0))]);
            }
            h.frame(vec![button(to, false)]);
            let copied = h.frame_out(vec![egui::Event::Copy]).commands.into_iter().find_map(|c| match c {
                egui::OutputCommand::CopyText(t) => Some(t),
                _ => None,
            });
            assert_eq!(copied, Some(expected), "{case}: the drag copies the message");
        }
    }
}

/// A double click on the first or the last word of a message, then Ctrl+C,
/// copies that word alone: not the line's "[time] Name: " prefix, nor the
/// whole message. A third click copies the message as a drag does: its text
/// alone, never its time and sender (#5416).
#[test]
fn a_double_clicked_word_is_copied_alone() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        for conversation in [None, Some(JANE)] {
            // the first and last words of a message, and a message of one word
            for (said, at, word) in [
                ("hello from Jane", 2.5 / 15.0, "hello"),
                ("hello from Jane", 13.0 / 15.0, "Jane"),
                ("hello", 0.5, "hello"),
            ] {
                let mut h = H::new(style);
                let message = line("Jane", JANE, ChatKind::Im, said);
                if let Some(id) = conversation {
                    h.world.social.session_mut(id).lines = [message].into();
                } else {
                    h.world.chat = [message].into();
                }
                h.open(conversation);
                let text = h.text_rect(said);
                let pos = egui::pos2(text.left() + text.width() * at, text.center().y);
                let button = |pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                h.frame(vec![egui::Event::PointerMoved(pos)]);
                for _ in 0..2 {
                    h.frame(vec![button(true)]);
                    h.frame(vec![button(false)]);
                }
                h.settle();
                let copied = h.frame_out(vec![egui::Event::Copy]).commands.into_iter().find_map(|c| match c {
                    egui::OutputCommand::CopyText(t) => Some(t),
                    _ => None,
                });
                assert_eq!(copied.as_deref(), Some(word), "{style:?}, {conversation:?}, {said:?}");
                // a third click selects the whole paragraph, copied as a drag
                // over it: the text alone
                h.frame(vec![button(true)]);
                h.frame(vec![button(false)]);
                h.settle();
                let copied = h.frame_out(vec![egui::Event::Copy]).commands.into_iter().find_map(|c| match c {
                    egui::OutputCommand::CopyText(t) => Some(t),
                    _ => None,
                });
                assert_eq!(copied.as_deref(), Some(said), "{style:?}, {conversation:?}, {said:?}");
            }
        }
    }
}

/// A triple click on a message of two paragraphs, then Ctrl+C: each
/// paragraph alone, never the line's "[time] Name: " prefix (#5416).
#[test]
fn a_triple_clicked_paragraph_is_copied_without_the_prefix() {
    let said = "first paragraph\nsecond one";
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        for conversation in [None, Some(JANE)] {
            let message = line("Jane", JANE, ChatKind::Im, said);
            // the upper and the lower row of the message
            for (row, expected) in [(0.25, "first paragraph".to_owned()), (0.75, "second one".into())] {
                let mut h = H::new(style);
                if let Some(id) = conversation {
                    h.world.social.session_mut(id).lines = [message.clone()].into();
                } else {
                    h.world.chat = [message.clone()].into();
                }
                h.open(conversation);
                let text = h.text_rect(said);
                let pos = egui::pos2(text.left() + 20.0, text.top() + text.height() * row);
                let button = |pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                h.frame(vec![egui::Event::PointerMoved(pos)]);
                for _ in 0..3 {
                    h.frame(vec![button(true)]);
                    h.frame(vec![button(false)]);
                }
                h.settle();
                let copied = h.frame_out(vec![egui::Event::Copy]).commands.into_iter().find_map(|c| match c {
                    egui::OutputCommand::CopyText(t) => Some(t),
                    _ => None,
                });
                assert_eq!(copied, Some(expected), "{style:?}, {conversation:?}, row {row}");
            }
        }
    }
}

#[test]
fn selected_messages_copy_from_the_menu_even_after_eviction() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        for conversation in [None, Some(JANE)] {
            for reverse in [false, true] {
                let mut h = H::new(style);
                let messages = [
                    line("Jane", JANE, ChatKind::Im, "first selected message"),
                    line("Bob", BOB, ChatKind::Im, "second selected message"),
                ];
                // a drag from the first message's first letter: its text
                // alone; the second one with the time and name the drag
                // crosses to reach it, as Firestorm's transcript copies them
                let second = &messages[1];
                let name = super::sender_name(&h.world, "", second);
                let expected = format!("{}\n{}{}", messages[0].text, super::copy_prefix(second, &name), second.text);
                if let Some(id) = conversation {
                    h.world.social.session_mut(id).lines = messages.into();
                } else {
                    h.world.chat = messages.into();
                }
                h.open(conversation);
                let first = h.text_rect("first selected message");
                let last = h.text_rect("second selected message");
                let (a, b) = (
                    egui::pos2(first.left() + 1.0, first.center().y),
                    egui::pos2(last.right() + 2.0, last.center().y),
                );
                let (from, to) = if reverse { (b, a) } else { (a, b) };
                let button = |pos, pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                h.frame(vec![egui::Event::PointerMoved(from), button(from, true)]);
                for k in 1..=4 {
                    h.frame(vec![egui::Event::PointerMoved(from + (to - from) * (k as f32 / 4.0))]);
                }
                h.frame(vec![button(to, false)]);
                let copied = |output: egui::PlatformOutput| {
                    output.commands.into_iter().find_map(|c| match c {
                        egui::OutputCommand::CopyText(t) => Some(t),
                        _ => None,
                    })
                };
                assert_eq!(
                    copied(h.frame_out(vec![egui::Event::Copy])),
                    Some(expected.clone()),
                    "{style:?}, {conversation:?}"
                );
                h.right_click(last.center());
                // The menu keeps the selection that was actually clicked,
                // even if incoming traffic evicts both selected messages.
                let (lines, clock) = if let Some(id) = conversation {
                    let session = h.world.social.session_mut(id);
                    (&mut session.lines, &mut session.clock)
                } else {
                    (&mut h.world.chat, &mut h.world.chat_clock)
                };
                for _ in 0..2 {
                    lines.pop_front();
                    clock.popped_front();
                }
                lines.push_back(line("Bob", BOB, ChatKind::Im, "new arrival"));
                clock.pushed_back();
                h.settle();
                let pos = h.text_rect(aurora_i18n::tr!("ui-chat-copy-message")).center();
                h.frame(vec![egui::Event::PointerMoved(pos), button(pos, true)]);
                assert_eq!(
                    copied(h.frame_out(vec![button(pos, false)])),
                    Some(expected),
                    "{style:?}, {conversation:?}, reverse={reverse}"
                );
            }
        }
    }
}

#[test]
fn pasted_transcripts_keep_paragraphs_when_sent_in_every_style() {
    for style in ALL {
        for conversation in [None, Some(JANE)] {
            for text in ["Jane: first\nBob: second", "Jane: café 🙂\r\nBob: 猫\rthird"] {
                let mut h = H::new(style);
                h.open(conversation);
                let expected = text.replace("\r\n", "\n").replace('\r', "\n");
                let field = egui::Id::unique(("conv_input", conversation));
                let before = h.shown(field).expect("chat field");
                h.type_text("replace me");
                // egui creates an undo checkpoint after one stable second.
                for _ in 0..65 {
                    h.frame(Vec::new());
                }
                h.frame(history_events(egui::Key::A, egui::Modifiers::CTRL | egui::Modifiers::COMMAND));
                h.frame(vec![egui::Event::Paste(text.into())]);
                h.settle();
                assert_eq!(h.st.draft_mut(conversation), &expected, "{style:?}, {conversation:?}");
                let after = h.shown(field).expect("chat field");
                assert!(
                    after.height() > before.height() && after.height() < before.height() * 4.0,
                    "a pasted transcript expands the editor within its row limit: {before:?} -> {after:?}"
                );
                h.frame(history_events(egui::Key::Z, egui::Modifiers::CTRL | egui::Modifiers::COMMAND));
                assert_eq!(h.st.draft_mut(conversation), "replace me", "undo restores the replaced draft");
                h.frame(history_events(egui::Key::A, egui::Modifiers::CTRL | egui::Modifiers::COMMAND));
                h.frame(vec![egui::Event::Paste(text.into())]);
                h.frame(history_events(egui::Key::A, egui::Modifiers::CTRL | egui::Modifiers::COMMAND));
                let output = h.frame_out(vec![egui::Event::Copy]);
                assert!(
                    output
                        .commands
                        .iter()
                        .any(|c| matches!(c, egui::OutputCommand::CopyText(t) if *t == expected)),
                    "copying the pasted draft retains its paragraphs"
                );
                h.enter(Default::default());
                let actions = h.take();
                assert!(
                    actions.iter().any(|action| match action {
                        ConvAction::Local(out) => conversation.is_none() && out.message == expected,
                        ConvAction::Im { to, text } => Some(*to) == conversation && *text == expected,
                        _ => false,
                    }),
                    "{style:?}, {conversation:?}: the outgoing message retains its paragraphs"
                );
            }
        }
    }
}

#[test]
fn pasted_transcripts_keep_paragraphs_in_the_nearby_chat_bar() {
    let mut h = H::new(ChatStyle::Aurora);
    h.st.focus_request = true;
    h.bar_frame(Vec::new());
    h.bar_frame(Vec::new());
    let text = "Jane: café\nBob: second line";
    h.bar_frame(vec![egui::Event::Paste(text.into())]);
    assert_eq!(h.st.input, text);
    let sent = h
        .bar_frame(history_events(egui::Key::Enter, egui::Modifiers::NONE))
        .expect("send the transcript");
    assert_eq!(sent.message, text);
}

/// The New line keys (Shift+Enter, and the Legacy Viewer's Ctrl+Shift+Enter)
/// win over completion and sending in every conversation, the nearby chat
/// included, including in the narrower detached panes (human request of
/// 2026-11-15: Shift+Enter whispered in nearby chat and did nothing
/// elsewhere).
#[test]
fn paragraph_chord_edits_without_sending_in_every_conversation_style() {
    for style in ALL {
        for conversation in [None, Some(JANE), Some(GROUP), Some(MEETING)] {
            for detached in [false, true] {
                let mut h = H::new(style);
                h.open(conversation);
                if detached {
                    h.st.pop_out(conversation);
                    crate::ui::widgets::place_floater(
                        &h.frames.ctx,
                        &super::popout::floater_id(conversation),
                        egui::pos2(100.0, 100.0),
                        egui::vec2(500.0, 500.0),
                    );
                    h.st.conv_focus_request = true;
                    h.settle();
                }
                h.type_text("first :hea");
                h.history_key(egui::Key::Enter, egui::Modifiers::SHIFT);
                assert_eq!(
                    h.st.draft_mut(conversation),
                    "first :hea\n",
                    "{style:?}, {conversation:?}, detached={detached}: Shift+Enter breaks the line, completion left alone"
                );
                assert!(!h.take().iter().any(|a| matches!(a, ConvAction::Local(_) | ConvAction::Im { .. })));
                h.type_text("second 🙂");
                h.history_key(egui::Key::Enter, egui::Modifiers::CTRL | egui::Modifiers::SHIFT);
                assert_eq!(h.st.draft_mut(conversation), "first :hea\nsecond 🙂\n", "the Legacy chord too");
                assert!(!h.take().iter().any(|a| matches!(a, ConvAction::Local(_) | ConvAction::Im { .. })));
                let field = egui::Id::unique(("conv_input", conversation));
                assert!(h.frames.ctx.memory(|m| m.has_focus(field)), "a line break keeps the focus");
                h.type_text("third");
                h.history_key(egui::Key::Enter, egui::Modifiers::NONE);
                let text = "first :hea\nsecond 🙂\nthird";
                assert!(
                    h.take().iter().any(|a| match a {
                        ConvAction::Local(out) => out.message == text && out.chat_type == aurora_net::ChatType::Normal,
                        ConvAction::Im { to, text: sent } => Some(*to) == conversation && sent == text,
                        _ => false,
                    }),
                    "{style:?}, {conversation:?}, detached={detached}: Enter sends the paragraphs"
                );
            }
        }
    }
}

#[test]
fn paragraph_chord_replaces_selection_and_undoes_without_sending() {
    for style in ALL {
        let mut h = H::new(style);
        h.open(None);
        h.type_text("replace me");
        for _ in 0..65 {
            h.frame(Vec::new());
        }
        h.history_key(egui::Key::A, egui::Modifiers::CTRL | egui::Modifiers::COMMAND);
        h.history_key(egui::Key::Enter, egui::Modifiers::CTRL | egui::Modifiers::SHIFT);
        assert_eq!(h.st.draft_mut(None), "\n");
        assert!(!h.take().iter().any(|a| matches!(a, ConvAction::Local(_))));
        h.history_key(egui::Key::Z, egui::Modifiers::CTRL | egui::Modifiers::COMMAND);
        assert_eq!(h.st.draft_mut(None), "replace me");
    }
}

#[test]
fn paragraph_editor_wraps_scrolls_and_collapses_in_every_style() {
    for style in ALL {
        let mut h = H::new(style);
        h.open(Some(JANE));
        let field = egui::Id::unique(("conv_input", Some(JANE)));
        let rect = |h: &H| h.frames.ctx.read_response(field).unwrap().interact_rect;
        let before = rect(&h);
        let text = "A wrapping sentence with café and an emoji 🙂. ".repeat(100);
        h.frame(vec![egui::Event::Paste(text.clone())]);
        h.settle();
        let expanded = rect(&h);
        assert!(expanded.height() > before.height() + 10.0, "{style:?}: wraps");
        // four rows, or in Aurora's workspace up to thirty, within what the
        // window has room for (`compose::field_cap`)
        let bound = if style.workspace() { 30.0 * 20.0 } else { 100.0 };
        assert!(expanded.height() <= bound, "{style:?}: bounded viewport {expanded:?}");
        if style.workspace() {
            assert!(expanded.height() > 100.0, "{style:?}: past four rows {expanded:?}");
        }
        for _ in 0..30 {
            h.frame(Vec::new());
        }
        assert_eq!(rect(&h), expanded, "{style:?}: neither field nor window keeps growing");
        assert_eq!(h.st.draft_mut(Some(JANE)), &text);
        h.enter(egui::Modifiers::NONE);
        assert!(
            h.take()
                .iter()
                .any(|a| matches!(a, ConvAction::Im { text: sent, .. } if sent == text.trim()))
        );
        assert!(
            (rect(&h).height() - before.height()).abs() < 0.5,
            "{style:?}: collapses after sending"
        );
    }
}

/// Enter on an empty conversation field keeps the keyboard, like the Legacy
/// Viewer's nearby chat window, unless "Enter toggles typing in
/// conversations" gives it back to the world, in every conversation. The
/// field that takes the keyboard becomes the last one used.
#[test]
fn enter_on_an_empty_conversation_field_returns_to_the_world_by_its_rule() {
    for style in ALL {
        for (conversation, toggles, leaves) in [
            (None, false, false),
            (None, true, true),
            (Some(JANE), false, false),
            (Some(JANE), true, true),
            (Some(GROUP), false, false),
            (Some(GROUP), true, true),
        ] {
            let mut h = H::new(style);
            h.st.keep_focus = true;
            h.st.enter_toggles = toggles;
            h.open(conversation);
            let field = egui::Id::unique(("conv_input", conversation));
            assert!(
                h.frames.ctx.memory(|m| m.has_focus(field)),
                "{style:?} {conversation:?}: opened with the keyboard"
            );
            assert_eq!(
                h.st.last_field,
                super::ChatField::Conversation(conversation),
                "{style:?}: the field used"
            );
            h.enter(egui::Modifiers::NONE);
            assert_eq!(
                !h.frames.ctx.memory(|m| m.has_focus(field)),
                leaves,
                "{style:?} {conversation:?} toggles {toggles}"
            );
            assert!(h.take().is_empty(), "an empty Enter sends nothing");
        }
    }
}

/// "Conversations window only" (#2696): the nearby field takes the chat
/// bar's rule in every style. An empty Enter and Escape give the keyboard
/// back to the world; after a message it follows "Keep the chat bar active
/// after sending". The IMs keep their own rule.
#[test]
fn the_nearby_field_takes_the_chat_bars_rule_in_conversations_window_only() {
    let escape = || {
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]
    };
    for style in ALL {
        let field = egui::Id::unique(("conv_input", None::<Uuid>));
        let focused = |h: &H| h.frames.ctx.memory(|m| m.has_focus(field));
        let fresh = |keep: bool| {
            let mut h = H::new(style);
            h.st.bar_mode = crate::settings::ChatBar::ConversationsOnly;
            h.st.keep_focus = keep;
            h.open(None);
            assert!(focused(&h), "{style:?}: opened with the keyboard");
            h
        };
        // an empty Enter: back to the world, nothing sent
        let mut h = fresh(true);
        h.enter(egui::Modifiers::NONE);
        assert!(!focused(&h), "{style:?}: an empty Enter gives the keyboard back");
        assert!(h.take().is_empty());
        // a message: kept, or let go, as the setting says
        for keep in [true, false] {
            let mut h = fresh(keep);
            h.type_text("hello");
            h.enter(egui::Modifiers::NONE);
            assert!(!h.take().is_empty(), "{style:?}: sent");
            assert_eq!(focused(&h), keep, "{style:?} keep {keep}");
        }
        // Escape: back to the world, the draft kept
        let mut h = fresh(true);
        h.type_text("draft");
        h.frame(escape());
        h.settle();
        assert!(!focused(&h), "{style:?}: Escape gives the keyboard back");
        assert!(!h.frames.ctx.text_edit_focused(), "{style:?}: no field holds the keyboard");
        assert_eq!(h.st.draft_mut(None).as_str(), "draft");
        // an IM is not the chat bar: its empty Enter keeps the keyboard
        let mut h = H::new(style);
        h.st.bar_mode = crate::settings::ChatBar::ConversationsOnly;
        h.open(Some(JANE));
        h.enter(egui::Modifiers::NONE);
        let im = egui::Id::unique(("conv_input", Some(JANE)));
        assert!(h.frames.ctx.memory(|m| m.has_focus(im)), "{style:?}: the IM keeps it");
    }
}

/// The Enter that asked for the keyboard (Enter from the world, "Enter
/// returns to the last chat field used") is not taken as an empty Enter in
/// the field it focused: the field keeps the keyboard and sends nothing.
#[test]
fn the_enter_that_focuses_a_conversation_is_not_typed_in_it() {
    for style in ALL {
        for conversation in [None, Some(JANE)] {
            let mut h = H::new(style);
            h.st.enter_toggles = true;
            h.open(conversation);
            h.enter(egui::Modifiers::NONE);
            let field = egui::Id::unique(("conv_input", conversation));
            assert!(
                !h.frames.ctx.memory(|m| m.has_focus(field)),
                "{style:?} {conversation:?}: given back"
            );
            h.st.conv_focus_request = true;
            h.enter(egui::Modifiers::NONE);
            assert!(
                h.frames.ctx.memory(|m| m.has_focus(field)),
                "{style:?} {conversation:?}: focused again"
            );
            assert!(h.take().is_empty());
        }
    }
}

#[test]
fn nearby_bar_paragraph_chord_keeps_focus_and_volume_shortcuts() {
    let mut h = H::new(ChatStyle::Aurora);
    h.st.keep_focus = true;
    h.st.focus_request = true;
    // a Shout key set (none by default): the Legacy Viewer's Ctrl+Enter
    super::shortcuts::publish(&h.frames.ctx, &super::shortcuts::ctrl_enter_shout());
    h.bar_frame(Vec::new());
    h.bar_frame(Vec::new());
    h.bar_frame(vec![egui::Event::Paste("first\r\nsecond\rthird".into())]);
    assert!(
        h.bar_frame(history_events(egui::Key::Enter, egui::Modifiers::CTRL | egui::Modifiers::SHIFT))
            .is_none()
    );
    h.bar_frame(vec![egui::Event::Paste("\nlast 🙂".into())]);
    assert_eq!(h.st.input, "first\nsecond\nthird\n\nlast 🙂");
    assert!(h.frames.ctx.memory(|m| m.has_focus(super::bar_input_id())));
    let sent = h.bar_frame(history_events(egui::Key::Enter, egui::Modifiers::CTRL)).unwrap();
    assert_eq!(sent.message, "first\nsecond\nthird\n\nlast 🙂");
    assert_eq!(sent.chat_type, aurora_net::ChatType::Shout);
    h.bar_frame(Vec::new());
    h.bar_frame(vec![egui::Event::Text("whisper".into())]);
    // Shift+Enter is the line break: whisper has no key until one is set
    assert!(h.bar_frame(history_events(egui::Key::Enter, egui::Modifiers::SHIFT)).is_none());
    assert_eq!(h.st.input, "whisper\n");
    // Preferences › Shortcuts › Chat: Whisper on F5, New line taken off
    let mut kb = crate::keybinds::KeyBindings::default();
    let f5 = crate::keybinds::Binding::captured(
        crate::keybinds::Input::key(winit::keyboard::KeyCode::F5),
        crate::keybinds::Mods::default(),
    );
    kb.set(crate::keybinds::Action::ChatWhisper, 0, Some(f5));
    kb.set(crate::keybinds::Action::ChatNewLine, 0, None);
    kb.set(crate::keybinds::Action::ChatNewLine, 1, None);
    super::shortcuts::publish(&h.frames.ctx, &kb);
    let sent = h.bar_frame(history_events(egui::Key::F5, egui::Modifiers::NONE)).unwrap();
    assert_eq!(sent.chat_type, aurora_net::ChatType::Whisper);
    assert_eq!(sent.message, "whisper");
    h.bar_frame(Vec::new());
    h.bar_frame(vec![egui::Event::Text("plain".into())]);
    // with no New line key, Shift+Enter sends at the selected volume
    let sent = h.bar_frame(history_events(egui::Key::Enter, egui::Modifiers::SHIFT)).unwrap();
    assert_eq!(sent.chat_type, aurora_net::ChatType::Normal);
}

/// A long conversation just opened still measures the rows above the end,
/// a few per frame, and their estimates were too tall: the content shrank
/// under a wheel turned at the end, and the scroll area, held against the
/// end, swallowed it (5 of 250 points left, on a Mac mini). However many
/// rows a frame measures, the wheel scrolls its whole distance.
#[test]
fn a_wheel_while_rows_are_measured_scrolls_its_whole_distance() {
    struct Budget;
    impl Drop for Budget {
        fn drop(&mut self) {
            super::view::measure_rows_per_frame(None);
        }
    }
    let _budget = Budget;
    let mut missed = Vec::new();
    for rows in [1, 3, 8] {
        super::view::measure_rows_per_frame(Some(rows));
        for style in ALL {
            let mut h = H::new(style);
            for i in 0..80 {
                h.world
                    .conversation_line(JANE, line("Jane", JANE, ChatKind::Im, &format!("earlier message {i}")));
                h.world
                    .conversation_line(JANE, line("Bob", BOB, ChatKind::Im, &format!("another message {i}")));
            }
            h.open(Some(JANE));
            for _ in 0..30 {
                h.frame(Vec::new());
            }
            assert!(h.st.views[&Some(JANE)].below() < 1.0, "{style:?}, {rows} rows: at the end");
            let at = h.text_rect("another message 79").center();
            h.frame(vec![
                egui::Event::PointerMoved(at),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, 250.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers: Default::default(),
                },
            ]);
            for _ in 0..60 {
                h.frame(Vec::new());
            }
            let below = h.st.views[&Some(JANE)].below();
            if (below - 250.0).abs() >= 1.0 {
                missed.push(format!("{style:?}, {rows} rows a frame: {below} of 250 points"));
            }
        }
    }
    assert!(missed.is_empty(), "{missed:#?}");
}

/// Incoming group messages must leave the original sender available to
/// block, both at the live end and while reading older messages (#557).
#[test]
fn incoming_messages_keep_chat_context_menus_open() {
    for style in ALL {
        for older in [false, true] {
            for sender in [false, true] {
                if !style.workspace() && !sender {
                    continue;
                }
                let mut h = H::new(style);
                h.world.groups.sessions.entry(GROUP).or_default().group = true;
                for i in 0..80 {
                    h.world
                        .conversation_line(GROUP, line("Jane", JANE, ChatKind::Im, &format!("earlier message {i}")));
                    h.world
                        .conversation_line(GROUP, line("Bob", BOB, ChatKind::Im, &format!("another message {i}")));
                }
                h.open(Some(GROUP));
                for _ in 0..30 {
                    h.frame(Vec::new());
                }
                if older {
                    // This tests menu retention away from the live end. Set
                    // that precondition through the view's navigation rather
                    // than aiming a wheel event at the last, possibly clipped row.
                    h.st.views
                        .get_mut(&Some(GROUP))
                        .expect("the conversation is laid out")
                        .scroll_to(80);
                    for _ in 0..30 {
                        h.frame(Vec::new());
                    }
                    assert!(!h.painted("another message 79"), "{style:?}: reading older messages");
                }
                let bodies: Vec<_> = h.texts.iter().filter(|t| t.source.starts_with("earlier message ")).collect();
                let body = bodies[bodies.len() / 2];
                let original = body.source.clone();
                let at = if sender {
                    h.texts
                        .iter()
                        .filter(|t| t.source == "Jane")
                        .min_by(|a, b| {
                            (a.rect.center().y - body.rect.center().y)
                                .abs()
                                .total_cmp(&(b.rect.center().y - body.rect.center().y).abs())
                        })
                        .unwrap_or_else(|| panic!("{style:?}: Jane's name is painted"))
                        .rect
                        .center()
                } else {
                    body.rect.center()
                };
                h.right_click(at);
                let block = aurora_i18n::tr!("common-block");
                assert!(h.painted(block), "{style:?}, older={older}, sender={sender}: menu opened");
                let position = h.text_rect(&original);
                for i in 0..20 {
                    h.world
                        .conversation_line(GROUP, line("Bob", BOB, ChatKind::Im, &format!("incoming message {i}")));
                    h.frame(Vec::new());
                    assert!(
                        h.painted(block),
                        "{style:?}, older={older}, sender={sender}: menu survives message {i}"
                    );
                }
                h.settle();
                assert!(
                    !h.painted("incoming message 19"),
                    "{style:?}: new messages stay below the paused viewport"
                );
                assert_eq!(
                    h.text_rect(&original),
                    position,
                    "{style:?}: the menu holds the original message in place"
                );
                h.press_text(block);
                assert!(
                    crate::ui::context::take_requests(&h.frames.ctx)
                        .iter()
                        .any(|a| matches!(a, crate::ui::context::CtxAction::ToggleBlock(id) if *id == JANE)),
                    "{style:?}: block the original sender, not the arriving messages' sender"
                );
                assert!(
                    !egui::Popup::is_any_open(&h.frames.ctx),
                    "{style:?}: choosing an action closes the menu"
                );
                let received = h.world.social.ims.iter().find(|s| s.other == GROUP).expect("group conversation");
                assert_eq!(received.lines.len(), 181, "{style:?}: every incoming message was received");
                assert_eq!(
                    h.st.views[&Some(GROUP)].lines().count(),
                    received.lines.len(),
                    "{style:?}: the live view contains every received message"
                );
                assert_eq!(
                    h.painted("incoming message 19"),
                    !older,
                    "{style:?}: retain live-end or manual-scroll behavior"
                );
            }
        }
    }
}

/// A short conversation keeps receiving messages while its menu is open.
/// Its bottom alignment must not pull the original message upward (#591).
#[test]
fn incoming_messages_keep_short_chat_context_menus_open() {
    for style in ALL {
        let mut h = H::new(style);
        h.world.groups.sessions.entry(GROUP).or_default().group = true;
        h.open(Some(GROUP));
        h.right_click(h.text_rect("Jane").center());
        let original = h.text_rect("hi builders");
        for i in 0..3 {
            h.world
                .conversation_line(GROUP, line("Jane", JANE, ChatKind::Im, &format!("short incoming {i}")));
            h.frame(Vec::new());
            assert!(h.painted(aurora_i18n::tr!("common-block")), "{style:?}: sender menu stays open");
            assert_eq!(
                h.text_rect("hi builders"),
                original,
                "{style:?}: keep the original message in place"
            );
            if !style.workspace() {
                assert!(
                    h.painted(&format!("short incoming {i}")),
                    "{style:?}: new messages fit below the original"
                );
            }
        }
        h.history_key(egui::Key::Escape, egui::Modifiers::NONE);
        assert!(!egui::Popup::is_any_open(&h.frames.ctx), "{style:?}: Escape closes the menu");
        assert!(h.painted("short incoming 2"), "{style:?}: new messages appear after closing");
    }
}

/// A fresh menu moves an existing New marker below the messages already
/// received, then leaves it before the first arrival throughout that menu.
#[test]
fn chat_context_menu_moves_the_new_marker_below_existing_messages() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        let mut h = H::new(style);
        for i in 0..6 {
            h.world
                .conversation_line(GROUP, line("Bob", BOB, ChatKind::Im, &format!("before menu {i}")));
        }
        h.open(Some(GROUP));
        let session = h.world.social.ims.iter().find(|s| s.other == GROUP).unwrap();
        let boundary = session.clock.first + session.lines.len() as u64;
        h.st.new_lines.pause_at(Some(GROUP), boundary - 2);
        h.settle();
        let before = h.text_rect("before menu 5");
        h.right_click(h.text_rect("before menu 5").center());
        assert_eq!(
            h.text_rect("before menu 5"),
            before,
            "{style:?}: moving the older marker keeps the target in place"
        );
        assert_eq!(
            h.st.new_lines.at(Some(GROUP)),
            Some(boundary),
            "{style:?}: move the older boundary below the current messages"
        );
        let original = h.text_rect("before menu 5");
        for i in 0..3 {
            h.world
                .conversation_line(GROUP, line("Jane", JANE, ChatKind::Im, &format!("after menu {i}")));
            h.settle();
            assert_eq!(
                h.st.new_lines.at(Some(GROUP)),
                Some(boundary),
                "{style:?}: the first new arrival keeps the marker"
            );
            assert!(
                h.text_rect("before menu 5").min.distance(original.min) < 0.5,
                "{style:?}: the marker must not move the target by a pixel"
            );
        }
        h.history_key(egui::Key::Escape, egui::Modifiers::NONE);
        assert!(h.painted("after menu 2"), "{style:?}: Escape resumes following");
        assert_eq!(h.st.new_lines.at(Some(GROUP)), Some(boundary));
    }
}

/// A web link of a group conversation has its own right-click menu (Open and
/// Copy link), copying the destination in every style, a scheme-less one with
/// its scheme (LLUrlEntryHTTPNoProtocol::getUrl), and a labeled one with its
/// underlying address rather than its label (#6231).
#[test]
fn a_web_link_in_a_group_chat_copies_its_address() {
    for (message, shown, url) in [
        (
            "https://example.org/aurora-link-test",
            "https://example.org/aurora-link-test",
            "https://example.org/aurora-link-test",
        ),
        (
            "www.example.org/aurora-link-test",
            "www.example.org/aurora-link-test",
            "http://www.example.org/aurora-link-test",
        ),
        (
            "[https://example.org/aurora-link-test Example]",
            "Example",
            "https://example.org/aurora-link-test",
        ),
    ] {
        for style in ALL {
            let mut h = H::new(style);
            h.world
                .conversation_line(GROUP, line("Jane", JANE, ChatKind::Im, &format!("See {message}")));
            h.open(Some(GROUP));
            let link = h
                .texts
                .iter()
                .find(|t| t.source == shown)
                .expect("the link is drawn")
                .source
                .clone();
            h.right_click(h.text_rect(&link).center());
            let open = aurora_i18n::tr!("ui-chat-preview-open");
            let copy = aurora_i18n::tr!("ui-chat-preview-copy-link");
            assert!(h.painted(open), "{style:?} {shown}: Open is available");
            assert!(h.painted(copy), "{style:?} {shown}: the link's own menu opens");
            let pos = h.text_rect(copy).center();
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            h.frame(vec![egui::Event::PointerMoved(pos)]);
            h.frame(vec![button(true)]);
            let out = h.frame_out(vec![button(false)]);
            assert!(
                out.commands
                    .iter()
                    .any(|c| matches!(c, egui::OutputCommand::CopyText(t) if t == url)),
                "{style:?} {shown}: Copy link copies the address"
            );
        }
    }
}

/// A link's own context menu holds and highlights its containing message,
/// while retaining its original native actions.
#[test]
fn an_inline_place_menu_holds_its_containing_message() {
    let url = "http://maps.secondlife.com/secondlife/Aurora%20Demo/128/130/24";
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        let mut h = H::new(style);
        h.world
            .conversation_line(GROUP, line("Jane", JANE, ChatKind::Im, &format!("Look here: {url}")));
        h.open(Some(GROUP));
        // the link in the thread, not the column's preview of the line,
        // which reads its label too (#947)
        let link = h
            .texts
            .iter()
            .find(|t| t.source.contains("Aurora Demo (") && !t.source.contains("Look here"))
            .expect("place badge")
            .source
            .clone();
        h.right_click(h.text_rect(&link).center());
        let original = h.text_rect(&link);
        let copy = aurora_i18n::tr!("common-copy-slurl");
        assert!(h.painted(copy), "{style:?}: the place's own menu opens");
        assert!(h.st.views[&Some(GROUP)].is_paused(), "{style:?}: its message holds the viewport");
        for i in 0..20 {
            h.world
                .conversation_line(GROUP, line("Bob", BOB, ChatKind::Im, &format!("after the place {i}")));
        }
        h.settle();
        assert!(h.painted(copy), "{style:?}: the place menu survives arrivals");
        assert!(
            h.text_rect(&link).min.distance(original.min) < 0.5,
            "{style:?}: the linked message stays fixed"
        );
        assert!(
            h.st.views[&Some(GROUP)].below() > 0.0,
            "{style:?}: arrivals stay below the viewport"
        );
        let pos = h.text_rect(copy).center();
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        h.frame(vec![egui::Event::PointerMoved(pos)]);
        h.frame(vec![button(true)]);
        let out = h.frame_out(vec![button(false)]);
        assert!(
            out.commands
                .iter()
                .any(|c| matches!(c, egui::OutputCommand::CopyText(t) if t == url)),
            "{style:?}: keep the link's Copy action"
        );
        h.settle();
        assert!(!egui::Popup::is_any_open(&h.frames.ctx));
        assert!(!h.st.views[&Some(GROUP)].is_paused());
        assert!(h.st.views[&Some(GROUP)].below() <= 1.0, "{style:?}: closing resumes following");
        h.world
            .conversation_line(GROUP, line("Jane", JANE, ChatKind::Im, &format!("A fresh place: {url}")));
        h.settle();
        h.right_click(h.text_rect(&link).center());
        assert!(h.painted(copy));
        for i in 0..2100 {
            h.world
                .conversation_line(GROUP, line("Bob", BOB, ChatKind::Im, &format!("evict the place {i}")));
        }
        h.settle();
        assert!(
            !egui::Popup::is_any_open(&h.frames.ctx),
            "{style:?}: eviction dismisses the inline menu"
        );
        assert!(
            !h.st.views[&Some(GROUP)].is_paused(),
            "{style:?}: no invisible menu keeps the viewport paused"
        );
    }
}

/// A busy conversation may evict even the clicked message from its
/// bounded live buffer; its menu must still act on the original sender.
#[test]
fn incoming_messages_keep_evicted_chat_context_menu_targets() {
    for style in ALL {
        for sender in [false, true] {
            if !style.workspace() && !sender {
                continue;
            }
            let mut h = H::new(style);
            h.world.groups.sessions.entry(GROUP).or_default().group = true;
            h.open(Some(GROUP));
            let original = h.text_rect("hi builders");
            let at = if sender { h.text_rect("Jane").center() } else { original.center() };
            h.right_click(at);
            for i in 0..2100 {
                h.world
                    .conversation_line(GROUP, line("Bob", BOB, ChatKind::Im, &format!("busy incoming {i}")));
            }
            let received = h.world.social.ims.iter().find(|s| s.other == GROUP).expect("group conversation");
            assert!(
                received.lines.iter().all(|line| line.text != "hi builders"),
                "the live buffer evicted the target"
            );
            h.settle();
            assert!(
                h.painted(aurora_i18n::tr!("common-block")),
                "{style:?}, sender={sender}: menu survives eviction"
            );
            assert!(
                !h.painted("hi builders"),
                "{style:?}: the transcript no longer draws the evicted row"
            );
            assert!(
                !h.painted("busy incoming 2099"),
                "{style:?}: eviction does not resume automatic following"
            );
            h.press_text(aurora_i18n::tr!("common-block"));
            assert!(
                crate::ui::context::take_requests(&h.frames.ctx)
                    .iter()
                    .any(|a| matches!(a, crate::ui::context::CtxAction::ToggleBlock(id) if *id == JANE)),
                "{style:?}: the retained menu still ignores Jane"
            );
            assert!(!egui::Popup::is_any_open(&h.frames.ctx), "{style:?}: the menu closes");
            assert!(h.painted("busy incoming 2099"), "{style:?}: resume at the live end");
        }
    }
}

/// A menu is detached from its message's layout, but closes as soon as
/// its conversation window is dragged, before the mouse is released.
#[test]
fn dragging_the_conversation_closes_its_context_menu() {
    for style in ALL {
        for sender in [false, true] {
            if !style.workspace() && !sender {
                continue;
            }
            let mut h = H::new(style);
            h.world.groups.sessions.entry(GROUP).or_default().group = true;
            h.open(Some(GROUP));
            let at = h.text_rect(if sender { "Jane" } else { "hi builders" }).center();
            h.right_click(at);
            assert!(h.painted(aurora_i18n::tr!("common-block")), "{style:?}: menu opened");
            let window = h.frames.ctx.memory(|m| m.area_rect(egui::Id::unique("conversations")).unwrap());
            let grab = h
                .shown(egui::Id::unique("conversations").with("title_double_click"))
                .expect("window title")
                .center();
            h.frame(vec![egui::Event::PointerMoved(grab)]);
            h.frame(vec![egui::Event::PointerButton {
                pos: grab,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            }]);
            for step in 1..=3 {
                h.frame(vec![egui::Event::PointerMoved(grab + egui::vec2(25.0, 15.0) * step as f32)]);
            }
            let moved = h.frames.ctx.memory(|m| m.area_rect(egui::Id::unique("conversations")).unwrap());
            assert!(
                moved.min.distance(window.min) > 10.0,
                "{style:?}: the real window moved: {window:?} -> {moved:?}, grab={grab:?}, dragged={:?}",
                h.frames.ctx.dragged_id()
            );
            assert!(
                !egui::Popup::is_any_open(&h.frames.ctx),
                "{style:?}: dragging dismisses the menu before release"
            );
            assert!(!h.painted(aurora_i18n::tr!("common-block")), "{style:?}: no menu is left behind");
        }
    }
}

/// A resize is a drag, so egui's outside-click dismissal does not run until
/// release. Every edge/corner must dismiss the transcript menu immediately (#589).
#[test]
fn resizing_the_conversation_closes_its_context_menu() {
    type Grab = fn(egui::Rect) -> egui::Pos2;
    let cases: [(&str, Grab, egui::Vec2); 8] = [
        ("left", |r| r.left_center(), egui::vec2(45.0, 0.0)),
        ("right", |r| r.right_center(), egui::vec2(-45.0, 0.0)),
        ("top", |r| r.center_top(), egui::vec2(0.0, 35.0)),
        ("bottom", |r| egui::pos2(r.right() - 40.0, r.bottom()), egui::vec2(0.0, -35.0)),
        ("top-left", |r| r.left_top(), egui::vec2(45.0, 35.0)),
        ("bottom-left", |r| r.left_bottom(), egui::vec2(45.0, -35.0)),
        ("top-right", |r| r.right_top(), egui::vec2(-45.0, 35.0)),
        ("bottom-right", |r| r.right_bottom(), egui::vec2(-45.0, -35.0)),
    ];
    for style in ALL {
        for sender in [false, true] {
            if !style.workspace() && !sender {
                continue;
            }
            for (edge, grab_of, delta) in cases {
                let mut h = H::new(style);
                h.world.groups.sessions.entry(GROUP).or_default().group = true;
                crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(150.0, 100.0), egui::vec2(960.0, 580.0));
                h.open(Some(GROUP));
                let at = h.text_rect(if sender { "Jane" } else { "hi builders" }).center();
                h.right_click(at);
                let menu_label = aurora_i18n::tr!("common-block");
                assert!(h.painted(menu_label), "{style:?}, sender={sender}, {edge}: menu opened");
                let window = || {
                    h.frames
                        .ctx
                        .memory(|m| m.area_rect(egui::Id::unique("conversations")).expect("window"))
                };
                let before = window();
                let grab = grab_of(before);
                h.frame(vec![egui::Event::PointerMoved(grab)]);
                assert!(h.painted(menu_label), "{style:?}, sender={sender}, {edge}: hovering keeps the menu");
                let button = |pos, pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                h.frame(vec![button(grab, true)]);
                h.frame(vec![egui::Event::PointerMoved(grab + delta)]);
                let resized = h
                    .frames
                    .ctx
                    .memory(|m| m.area_rect(egui::Id::unique("conversations")).expect("window"));
                assert!(
                    (resized.size() - before.size()).length() > 10.0,
                    "{style:?}, sender={sender}, {edge}: the real window resized: {before:?} -> {resized:?}"
                );
                assert!(h.frames.ctx.input(|i| i.pointer.primary_down()), "the button is still held");
                assert!(
                    !egui::Popup::is_any_open(&h.frames.ctx),
                    "{style:?}, sender={sender}, {edge}: resizing dismisses the menu before release"
                );
                assert!(!h.painted(menu_label), "{style:?}, sender={sender}, {edge}: no menu is left behind");
                h.frame(vec![button(grab + delta, false)]);
                h.settle();
                let at = h.text_rect(if sender { "Jane" } else { "hi builders" }).center();
                h.right_click(at);
                assert!(h.painted(menu_label), "{style:?}, sender={sender}, {edge}: the menu can reopen");
            }
        }
    }
}

/// The styles a message is drawn in, the plain text lines of the Legacy
/// style included.
fn every_look() -> impl Iterator<Item = (ChatStyle, bool)> {
    ALL.into_iter().map(|style| (style, false)).chain([(ChatStyle::Legacy, true)])
}

/// Quote, an answer, Enter: the answer goes on the line under the quote,
/// in the text everyone receives.
#[test]
fn an_answer_goes_under_the_message_it_quotes() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        let mut h = H::new(style);
        h.open(Some(JANE));
        h.right_click(h.text_rect("hello from Jane").center());
        h.press_text(aurora_i18n::tr!("ui-chat-quote-message"));
        h.type_text("my answer");
        h.take();
        h.enter(egui::Modifiers::NONE);
        let sent = h.take().into_iter().find_map(|a| match a {
            ConvAction::Im { to: JANE, text } => Some(text),
            _ => None,
        });
        assert_eq!(sent.as_deref(), Some("> hello from Jane\nmy answer"), "{style:?}");
    }
}

/// A resident's "> " lines are drawn as a quote in every style: without the
/// sign, set in from the answer under them, one under the other.
#[test]
fn quoted_lines_are_drawn_as_a_quote_over_the_answer() {
    for (style, plain) in every_look() {
        for (from, kind) in [("Jane", ChatKind::Im), ("Me", ChatKind::OWN)] {
            let case = format!("{style:?}, plain text {plain}, {kind:?}");
            let mut h = H::new(style);
            h.st.plain_text = plain;
            h.world
                .conversation_line(JANE, line(from, JANE, kind, "> first thing\n> second thing\nmy answer"));
            h.open(Some(JANE));
            assert!(!h.texts.iter().any(|t| t.source.contains("> ")), "{case}: the sign is not drawn");
            let (first, second, answer) = (h.text_rect("first thing"), h.text_rect("second thing"), h.text_rect("my answer"));
            assert!(first.bottom() <= second.top() + 1.0, "{case}: {first:?} over {second:?}");
            assert!(second.bottom() <= answer.top() + 1.0, "{case}: {second:?} over {answer:?}");
            assert!((first.left() - second.left()).abs() < 0.5, "{case}: one quote");
            assert!(first.left() > answer.left() + 4.0, "{case}: set in: {first:?}, {answer:?}");
        }
    }
}

/// The text before a quote keeps its place after the name, and the texts
/// that only look like a quote are drawn as they are written.
#[test]
fn only_a_residents_quoted_lines_are_drawn_as_a_quote() {
    for (style, plain) in every_look() {
        let case = format!("{style:?}, plain text {plain}");
        let mut h = H::new(style);
        h.st.plain_text = plain;
        for (kind, text) in [
            (ChatKind::Im, "you said\n> that thing\nagreed"),
            (ChatKind::Im, ">_< oh no"),
            (ChatKind::Im, "5 > 4 indeed"),
            (ChatKind::ObjectIm, "> Option A"),
        ] {
            h.world.conversation_line(JANE, line("Jane", JANE, kind, text));
        }
        h.open(Some(JANE));
        let (before, quoted, after) = (h.text_rect("you said"), h.text_rect("that thing"), h.text_rect("agreed"));
        assert!(
            before.bottom() <= quoted.top() + 1.0 && quoted.bottom() <= after.top() + 1.0,
            "{case}: {before:?}, {quoted:?}, {after:?}"
        );
        for written in [">_< oh no", "5 > 4 indeed", "> Option A"] {
            assert!(h.painted(written), "{case}: {written:?}");
        }
    }
}

/// The signs and the line breaks that a quote does not draw are still part
/// of the message: a copy that goes over them has them.
#[test]
fn a_copied_quote_keeps_the_text_that_was_sent() {
    let said = "> first thing\n> second thing\nmy answer";
    for (style, plain) in every_look() {
        let case = format!("{style:?}, plain text {plain}");
        let mut h = H::new(style);
        h.st.plain_text = plain;
        h.world.social.session_mut(JANE).lines = [line("Jane", JANE, ChatKind::Im, said)].into();
        h.open(Some(JANE));
        let drag = |h: &mut H, from: egui::Pos2, to: egui::Pos2| {
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            h.frame(vec![egui::Event::PointerMoved(from), button(from, true)]);
            for k in 1..=4 {
                h.frame(vec![egui::Event::PointerMoved(from + (to - from) * (k as f32 / 4.0))]);
            }
            h.frame(vec![button(to, false)]);
            h.frame_out(vec![egui::Event::Copy]).commands.into_iter().find_map(|c| match c {
                egui::OutputCommand::CopyText(t) => Some(t),
                _ => None,
            })
        };
        let (first, answer) = (h.text_rect("first thing"), h.text_rect("my answer"));
        let start = |r: egui::Rect| egui::pos2(r.left() + 1.0, r.center().y);
        let end = |r: egui::Rect| egui::pos2(r.right() + 2.0, r.center().y);
        // from the quote's first letter to the answer's last
        let copied = drag(&mut h, start(first), end(answer));
        assert_eq!(copied.as_deref(), Some("first thing\n> second thing\nmy answer"), "{case}");
        // one quoted line: its words, neither its sign nor a line break
        let copied = drag(&mut h, start(first), end(first));
        assert_eq!(copied.as_deref(), Some("first thing"), "{case}");
    }
}

/// A shouted or whispered message quotes like any other: the volume the
/// Bubbles and Legacy styles write before it stands over the quote, and the
/// list of conversations leaves the quote out too.
#[test]
fn a_shouted_quote_is_drawn_as_a_quote() {
    use aurora_net::ChatType;
    for (style, plain) in every_look() {
        for (volume, label) in [
            (ChatType::Shout, aurora_i18n::tr!("status-shouts-2")),
            (ChatType::Whisper, aurora_i18n::tr!("status-whispers-2")),
        ] {
            let case = format!("{style:?}, plain text {plain}, {volume:?}");
            let mut h = H::new(style);
            h.st.plain_text = plain;
            h.world.chat = [line("Jane", JANE, ChatKind::Local(volume), "> the question\nmy answer")].into();
            h.open(None);
            let signs: Vec<_> = h.texts.iter().map(|t| &t.source).filter(|s| s.contains("> ")).collect();
            assert!(signs.is_empty(), "{case}: {signs:?}");
            let (quoted, answer) = (h.text_rect("the question"), h.text_rect("my answer"));
            assert!(quoted.bottom() <= answer.top() + 1.0, "{case}: {quoted:?} over {answer:?}");
            assert!(quoted.left() > answer.left() + 4.0, "{case}: set in: {quoted:?}, {answer:?}");
            if !style.workspace() {
                let label = h.text_rect(label.trim_end());
                assert!(label.bottom() <= quoted.top() + 1.0, "{case}: {label:?} over {quoted:?}");
            }
        }
    }
}

/// An object does not quote: its "> " lines are its own, all of them quoted.
#[test]
fn an_objects_message_is_quoted_whole() {
    let said = "> Option A\nChoose one";
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        let mut h = H::new(style);
        h.world
            .conversation_line(JANE, line("Worn Thing", Uuid::from_u128(0x0b1ec7), ChatKind::ObjectIm, said));
        h.open(Some(JANE));
        h.right_click(h.text_rect(said).center());
        h.press_text(aurora_i18n::tr!("ui-chat-quote-message"));
        assert_eq!(h.st.draft_mut(Some(JANE)), "> > Option A\n> Choose one\n", "{style:?}");
    }
}

/// A blank line typed before a quote, or after it, is drawn: the space
/// between the texts grows by a row, in every style.
#[test]
fn a_blank_line_around_a_quote_is_kept() {
    for (style, plain) in every_look() {
        let case = format!("{style:?}, plain text {plain}");
        // how far the quote is under the text before it, and the text after
        // it under the quote
        let gaps = |said: &str| {
            let mut h = H::new(style);
            h.st.plain_text = plain;
            h.world.social.session_mut(JANE).lines = [line("Jane", JANE, ChatKind::Im, said)].into();
            h.open(Some(JANE));
            let quoted = h.text_rect("that thing");
            // (the piece that holds the words: a blank line is part of it)
            let piece = |words: &str| h.texts.iter().rev().find(|t| t.source.trim() == words).expect("painted").rect;
            (quoted.top() - piece("you said").top(), piece("agreed").bottom() - quoted.bottom())
        };
        let row = 12.0;
        let (before, after) = gaps("you said\n> that thing\nagreed");
        let (blank_before, _) = gaps("you said\n\n> that thing\nagreed");
        let (_, blank_after) = gaps("you said\n> that thing\n\nagreed");
        assert!(blank_before > before + row, "{case}: {blank_before} over {before}");
        assert!(blank_after > after + row, "{case}: {blank_after} over {after}");
    }
}

/// The list says what a message answers, not what it quotes.
#[test]
fn the_list_previews_the_answer_rather_than_the_quote() {
    let mut h = H::new(ChatStyle::Aurora);
    h.world
        .conversation_line(BOB, line("Bob", BOB, ChatKind::Im, "> hello from Jane\nsee you there"));
    h.open(Some(JANE));
    assert!(
        h.painted("see you there"),
        "{:?}",
        h.texts.iter().map(|t| &t.source).collect::<Vec<_>>()
    );
}

/// Copy and Quote use the original message even when incoming traffic has
/// removed it from both the viewport and the bounded live transcript.
#[test]
fn the_message_menu_retains_copy_and_quote_after_eviction() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        for quote in [false, true] {
            let mut h = H::new(style);
            h.open(Some(JANE));
            h.right_click(h.text_rect("hello from Jane").center());
            assert!(
                egui::Popup::is_any_open(&h.frames.ctx),
                "{style:?}, quote={quote}: original menu opened"
            );
            assert!(
                h.st.views[&Some(JANE)].is_paused(),
                "{style:?}, quote={quote}: original viewport paused"
            );
            for i in 0..2100 {
                h.world
                    .conversation_line(JANE, line("Bob", BOB, ChatKind::Im, &format!("later message {i}")));
            }
            h.settle();
            assert!(!h.painted("hello from Jane"), "{style:?}: the original message left the transcript");
            assert!(
                h.st.views[&Some(JANE)].below() > 1000.0,
                "{style:?}, quote={quote}: the live end remains below the paused transcript (the sidebar still previews the latest message)"
            );
            if quote {
                h.press_text(aurora_i18n::tr!("ui-chat-quote-message"));
                assert_eq!(
                    h.st.draft_mut(Some(JANE)),
                    "> hello from Jane\n",
                    "{style:?}: quote the original message"
                );
            } else {
                let pos = h.text_rect(aurora_i18n::tr!("ui-chat-copy-message")).center();
                let button = |pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                h.frame(vec![egui::Event::PointerMoved(pos)]);
                h.frame(vec![button(true)]);
                let out = h.frame_out(vec![button(false)]);
                assert!(
                    out.commands
                        .iter()
                        .any(|c| matches!(c, egui::OutputCommand::CopyText(text) if text.ends_with("hello from Jane"))),
                    "{style:?}: copy the original message"
                );
            }
            assert!(
                !egui::Popup::is_any_open(&h.frames.ctx),
                "{style:?}: the chosen action dismisses the menu"
            );
        }
    }
}

/// The field's emoji and GIF pickers (#4867), in every style: a click in a
/// picker keeps it, the GIF button swaps the emoji picker for its own, and
/// a click away from the picker closes it, as the chat bar's does.
#[test]
fn a_click_away_closes_the_pickers() {
    let away = egui::pos2(1150.0, 750.0);
    for style in ALL {
        let mut h = H::new(style);
        h.st.gifs.demo = true;
        h.open(Some(JANE));
        let (emoji_button, gif_button) = if style.workspace() {
            (control_id("box-mood-smile-filled"), control_id("box-gif"))
        } else {
            (classic_id("mood-smile-filled"), classic_id("gif"))
        };
        let picker = |h: &H, name: &str| {
            h.frames
                .ctx
                .memory(|m| m.area_rect(egui::Id::unique((name, Some(JANE)))))
                .unwrap_or_else(|| panic!("{style:?}: {name} is not shown"))
        };
        h.press(emoji_button);
        assert!(h.st.emoji_open, "{style:?}: the emoji picker opens");
        // its margin: no emoji under the click
        let inside = picker(&h, "emoji_picker").left_top() + egui::vec2(3.0, 3.0);
        assert!(!h.shown(emoji_button).unwrap().contains(away), "{style:?}");
        h.at(inside);
        assert!(h.st.emoji_open, "{style:?}: a click in the picker keeps it");
        h.at(away);
        assert!(!h.st.emoji_open, "{style:?}: a click away closes the emoji picker");
        h.press(emoji_button);
        h.press(gif_button);
        assert!(h.st.gif_open && !h.st.emoji_open, "{style:?}: the GIF button swaps the pickers");
        let inside = picker(&h, "gif_picker").left_top() + egui::vec2(3.0, 3.0);
        h.at(inside);
        assert!(h.st.gif_open, "{style:?}: a click in the GIF picker keeps it");
        h.at(away);
        assert!(!h.st.gif_open, "{style:?}: a click away closes the GIF picker");
    }
}

/// What turns the recent emojis' row from the field, in every style
/// (Preferences › Chat): the right click on the emoji button by default,
/// with no arrow; the arrow before the emoji button; or neither. The emoji
/// button's left click opens its picker whatever the choice, and its right
/// click never does.
#[test]
fn the_emoji_buttons_right_click_or_the_arrow_turns_the_recent_emojis() {
    use crate::settings::RecentEmojisToggle;
    for style in ALL {
        for control in [RecentEmojisToggle::RightClick, RecentEmojisToggle::Arrow, RecentEmojisToggle::Off] {
            let mut h = H::new(style);
            h.st.recent_emojis.control = control;
            h.open(Some(JANE));
            let (emoji_button, arrow) = if style.workspace() {
                (control_id("box-mood-smile-filled"), control_id("box-chevron-up"))
            } else {
                (classic_id("mood-smile-filled"), classic_id("chevron-up"))
            };
            assert_eq!(
                h.shown(arrow).is_some(),
                control == RecentEmojisToggle::Arrow,
                "{style:?}, {control:?}: the arrow is drawn with its choice alone"
            );
            let pos = h
                .shown(emoji_button)
                .unwrap_or_else(|| panic!("{style:?}: the emoji button"))
                .center();
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: Default::default(),
            };
            h.frame(vec![egui::Event::PointerMoved(pos)]);
            h.frame(vec![button(true)]);
            h.frame(vec![button(false)]);
            h.settle();
            assert_eq!(
                h.st.recent_emojis.take_toggle(),
                control == RecentEmojisToggle::RightClick,
                "{style:?}, {control:?}: the right click turns the row"
            );
            assert!(!h.st.emoji_open, "{style:?}, {control:?}: the right click opens no picker");
            h.press(emoji_button);
            assert!(h.st.emoji_open, "{style:?}, {control:?}: the left click opens the picker");
            assert!(!h.st.recent_emojis.take_toggle(), "{style:?}, {control:?}: and leaves the row");
        }
    }
}

/// The field's pickers in every style (#4867): a press away closes one
/// before its release, the press that starts a drag included; a click on
/// its own button closes it, and does not open it again; another
/// conversation shown, however it came, closes it.
#[test]
fn a_press_away_or_another_conversation_closes_the_pickers() {
    let away = egui::pos2(1150.0, 750.0);
    for style in ALL {
        let mut h = H::new(style);
        h.st.gifs.demo = true;
        h.open(Some(JANE));
        let (emoji_button, gif_button) = if style.workspace() {
            (control_id("box-mood-smile-filled"), control_id("box-gif"))
        } else {
            (classic_id("mood-smile-filled"), classic_id("gif"))
        };
        h.press(emoji_button);
        assert!(h.st.emoji_open, "{style:?}: the emoji picker opens");
        h.press(emoji_button);
        assert!(!h.st.emoji_open, "{style:?}: its button closes it");
        h.press(emoji_button);
        h.frame(vec![egui::Event::PointerMoved(away)]);
        h.frame(vec![egui::Event::PointerButton {
            pos: away,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        }]);
        assert!(!h.st.emoji_open, "{style:?}: a press away closes it, before its release");
        h.frame(vec![egui::Event::PointerMoved(away + egui::vec2(-40.0, 0.0))]);
        h.frame(vec![egui::Event::PointerButton {
            pos: away + egui::vec2(-40.0, 0.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        }]);
        h.settle();
        for gif in [false, true] {
            h.press(if gif { gif_button } else { emoji_button });
            assert!(h.st.emoji_open != gif && h.st.gif_open == gif, "{style:?}: a picker opens");
            // as a name's menu or a conversation asking for the front does
            h.st.selected = Some(BOB);
            h.settle();
            assert!(!h.st.emoji_open && !h.st.gif_open, "{style:?}: Bob's conversation closes it");
            h.open(Some(JANE));
            assert!(!h.st.emoji_open && !h.st.gif_open, "{style:?}: back on Jane's, it stays closed");
        }
    }
}

/// A press on the world closes a picker without leaving it the keyboard
/// (#4867): the world gives the keyboard up before the frame, the picker's
/// search takes it back as it draws, and lets it go as the picker closes.
#[test]
fn a_press_on_the_world_leaves_the_closed_picker_no_keyboard() {
    let away = egui::pos2(1150.0, 750.0);
    for style in ALL {
        for gif in [false, true] {
            let mut h = H::new(style);
            h.st.gifs.demo = true;
            h.open(Some(JANE));
            let button = match (style.workspace(), gif) {
                (true, false) => control_id("box-mood-smile-filled"),
                (true, true) => control_id("box-gif"),
                (false, false) => classic_id("mood-smile-filled"),
                (false, true) => classic_id("gif"),
            };
            h.press(button);
            h.frame(Vec::new());
            assert!(h.st.emoji_open || h.st.gif_open, "{style:?} gif {gif}: the picker opens");
            assert!(
                h.frames.ctx.memory(|m| m.focused()).is_some(),
                "{style:?} gif {gif}: its search has the keyboard"
            );
            // what the world does with the press, before the frame
            h.frames.ctx.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
            h.frame(vec![
                egui::Event::PointerMoved(away),
                egui::Event::PointerButton {
                    pos: away,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ]);
            assert!(
                !h.st.emoji_open && !h.st.gif_open,
                "{style:?} gif {gif}: a press on the world closes it"
            );
            assert!(
                h.frames.ctx.memory(|m| m.focused()).is_none(),
                "{style:?} gif {gif}: the closed picker keeps no keyboard"
            );
        }
    }
}

/// A quick right click (press and release in one frame, a touchpad tap) on
/// the GIF button opens its menu in the frame the emoji picker checks the
/// press: the picker still closes, as a menu egui opens takes no pointer in
/// its first frame (`egui::Popup` lays it out first), so the press is the
/// button's (#4867).
#[test]
fn a_quick_right_click_on_the_gif_button_closes_the_emoji_picker() {
    for style in ALL {
        let mut h = H::new(style);
        h.st.gifs.demo = true;
        h.open(Some(JANE));
        let (emoji_button, gif_button) = if style.workspace() {
            (control_id("box-mood-smile-filled"), control_id("box-gif"))
        } else {
            (classic_id("mood-smile-filled"), classic_id("gif"))
        };
        h.press(emoji_button);
        assert!(h.st.emoji_open, "{style:?}: the emoji picker opens");
        let pos = h.shown(gif_button).unwrap().center();
        h.frame(vec![egui::Event::PointerMoved(pos)]);
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Default::default(),
        };
        h.frame(vec![button(true), button(false)]);
        assert!(egui::Popup::is_any_open(&h.frames.ctx), "{style:?}: the GIF button's menu opens");
        assert!(!h.st.emoji_open, "{style:?}: a quick right click on the GIF button closes it");
    }
}

/// A picker open before the window first draws, as the startup demos open
/// one (`AURORA_DEMO_EMOJI_PICKER`, `AURORA_DEMO_GIFS`), stays open: no
/// conversation was shown before, so none changed (#4867).
#[test]
fn a_picker_open_before_the_first_frame_stays_open() {
    for style in ALL {
        for gif in [false, true] {
            let mut h = H::new(style);
            h.st.gifs.demo = true;
            assert!(h.st.picker_view.is_none(), "{style:?}: not drawn yet");
            h.st.selected = Some(JANE);
            h.st.emoji_open = !gif;
            h.st.gif_open = gif;
            h.settle();
            assert!(h.st.emoji_open != gif && h.st.gif_open == gif, "{style:?}: the picker stays open");
            h.st.selected = Some(BOB);
            h.settle();
            assert!(!h.st.emoji_open && !h.st.gif_open, "{style:?}: another conversation closes it");
        }
    }
}

/// The field (Aurora, Compact): emoji, the volume's menu, inventory,
/// channel, send.
#[test]
fn the_field_acts() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        let mut h = H::new(style);
        h.open(None);
        h.press(control_id("box-mood-smile-filled"));
        assert!(h.st.emoji_open, "{style:?}: emoji");
        h.press(control_id("box-mood-smile-filled"));
        assert!(!h.st.emoji_open, "{style:?}: emoji closed");
        // no gestures button: their window, their keys, their trigger
        assert!(h.shown(control_id("box-hand-finger")).is_none(), "{style:?}: no gestures");
        // the channel: hidden by default, "/5" before the text still sends
        // on 5
        h.open(None);
        h.type_text("/5 hidden");
        assert!(h.shown(control_id("box-channel")).is_none(), "{style:?}: no chip by default");
        h.enter(Default::default());
        assert!(
            has(
                &h.take(),
                |a| matches!(a, ConvAction::Local(c) if c.channel == 5 && c.message == "hidden")
            ),
            "{style:?}: /5 without the chip"
        );
        // shown by the preferences: its own channel, back to 0 from its menu,
        // the draft untouched
        h.st.show_channel = true;
        h.st.chat_channel = 5;
        h.open(None);
        h.type_text("secret");
        assert!(
            h.shown(control_id("box-channel")).is_some(),
            "{style:?}: the chip shows the channel"
        );
        h.press(control_id("box-channel"));
        h.press_text(aurora_i18n::tr!("ui-chat-channel-reset"));
        assert_eq!(h.st.chat_channel, 0, "{style:?}: channel reset");
        assert_eq!(h.st.draft_mut(None), "secret", "{style:?}: the draft stays");
        // shout from the volume's menu, then say what was typed
        assert!(h.painted(aurora_i18n::tr!("ui-chat-volume-say")), "{style:?}: the volume named");
        h.press(control_id("box-volume"));
        h.press_text(aurora_i18n::tr!("ui-chat-volume-shout"));
        assert_eq!(h.st.volume, Volume::Shout, "{style:?}");
        assert!(
            h.painted(aurora_i18n::tr!("ui-chat-volume-shout")),
            "{style:?}: the button names it"
        );
        h.st.conv_focus_request = true;
        h.settle();
        h.enter(Default::default());
        assert!(
            has(
                &h.take(),
                |a| matches!(a, ConvAction::Local(c) if c.message == "secret" && c.chat_type == aurora_net::ChatType::Shout)
            ),
            "{style:?}: shouted"
        );
        h.press(control_id("box-volume"));
        h.press_text(aurora_i18n::tr!("ui-chat-volume-say"));
        assert_eq!(h.st.volume, Volume::Say, "{style:?}");
        // narrow, the volume stays (its icon), its menu still acts
        crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(460.0, 580.0));
        // (the column eases to the rail)
        for _ in 0..20 {
            h.settle();
        }
        assert!(
            h.shown(control_id("box-channel")).is_some(),
            "{style:?}: the channel chip stays in a narrow field"
        );
        h.press(control_id("box-volume"));
        h.press_text(aurora_i18n::tr!("ui-chat-volume-whisper"));
        assert_eq!(h.st.volume, Volume::Whisper, "{style:?}: narrow");
        crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(960.0, 580.0));
        for _ in 0..20 {
            h.settle();
        }
        // a resident: no volume, no attach button (#627), and the send button
        h.open(Some(JANE));
        assert!(h.shown(control_id("box-volume")).is_none(), "{style:?}: no volume in an IM");
        assert!(
            h.shown(control_id("box-paperclip")).is_none(),
            "{style:?}: no attach button in an IM"
        );
        h.st.conv_focus_request = true;
        h.settle();
        h.type_text("hi Jane");
        h.press(control_id("box-send"));
        assert!(
            has(
                &h.take(),
                |a| matches!(a, ConvAction::Im { to, text } if *to == JANE && text == "hi Jane")
            ),
            "{style:?}: send"
        );
    }
}

#[test]
fn the_channel_selector_works_in_every_conversation_style() {
    for style in ALL {
        let mut h = H::new(style);
        h.open(None);
        assert!(h.shown(control_id("box-channel")).is_none(), "{style:?}: hidden by default");

        h.st.show_channel = true;
        h.st.chat_channel = 5;
        h.open(None);
        assert!(h.shown(control_id("box-channel")).is_some(), "{style:?}: shown when enabled");
        // the selector's channel, kept for the next message (the Legacy spinner)
        for line in ["secret", "again"] {
            h.st.conv_focus_request = true;
            h.settle();
            h.type_text(line);
            h.enter(Default::default());
            assert!(
                has(
                    &h.take(),
                    |a| matches!(a, ConvAction::Local(c) if c.channel == 5 && c.message == line)
                ),
                "{style:?}: {line} sent on the selected channel"
            );
        }
        // a typed "/n" wins over the selector
        h.st.conv_focus_request = true;
        h.settle();
        h.type_text("/7 typed");
        h.enter(Default::default());
        assert!(
            has(
                &h.take(),
                |a| matches!(a, ConvAction::Local(c) if c.channel == 7 && c.message == "typed")
            ),
            "{style:?}: the typed channel"
        );
        // Alt+Enter wraps the text first, then the selector's channel applies
        h.st.conv_focus_request = true;
        h.settle();
        h.type_text("brb");
        h.enter(egui::Modifiers::ALT);
        assert!(
            has(
                &h.take(),
                |a| matches!(a, ConvAction::Local(c) if c.channel == 5 && c.message == "(( brb ))")
            ),
            "{style:?}: OOC on the selected channel"
        );
        // the chip's menu sets it back to 0
        h.press(control_id("box-channel"));
        h.press_text(aurora_i18n::tr!("ui-chat-channel-reset"));
        assert_eq!(h.st.chat_channel, 0, "{style:?}: reset from the chip");
        // hidden, the selector's channel no longer applies
        h.st.chat_channel = 5;
        h.st.show_channel = false;
        h.st.conv_focus_request = true;
        h.settle();
        h.type_text("plain");
        h.enter(Default::default());
        assert!(
            has(
                &h.take(),
                |a| matches!(a, ConvAction::Local(c) if c.channel == 0 && c.message == "plain")
            ),
            "{style:?}: hidden selector, channel 0"
        );
    }
}

#[test]
fn the_chat_bar_channel_selector_is_visible_and_keeps_the_channel_on_send() {
    let mut h = H::new(ChatStyle::Aurora);
    h.st.show_channel = true;
    h.st.input = "hello".into();
    h.st.focus_request = true;
    h.bar_frame(Vec::new());
    let chip = h.shown(super::bar_channel_id()).expect("the nearby chat bar shows the selector");
    h.bar_at(chip.center());
    let value = h.text_rect("0").center();
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    h.bar_frame(vec![egui::Event::PointerMoved(value)]);
    h.bar_frame(vec![button(value, true)]);
    h.bar_frame(vec![egui::Event::PointerMoved(value + egui::vec2(25.0, 0.0))]);
    h.bar_frame(vec![button(value + egui::vec2(25.0, 0.0), false)]);
    assert_eq!(h.st.chat_channel, 5, "the selector chooses channel 5");
    assert_eq!(h.st.input, "hello", "the draft is not rewritten");
    let input = h.shown(super::bar_input_id()).expect("the local chat input is visible");
    h.bar_at(input.center());

    let sent = h.bar_frame(vec![egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Default::default(),
    }]);
    assert!(
        sent.is_some_and(|chat| chat.channel == 5 && chat.message == "hello"),
        "the selected channel and text are sent from the chat bar"
    );
    assert_eq!(h.st.chat_channel, 5, "the channel is kept for the next message");
}

/// Typing for the selector's channel off 0 starts no typing animation, as
/// FSNearbyChat::handleChatBarKeystroke given the spinner's channel; on 0,
/// or with the selector hidden, it does.
#[test]
fn typing_for_another_channel_is_not_typing_aloud() {
    for (shown, channel, aloud) in [(true, 5, false), (true, 0, true), (false, 5, true)] {
        let mut h = H::new(ChatStyle::Aurora);
        h.st.show_channel = shown;
        h.st.chat_channel = channel;
        h.st.focus_request = true;
        h.bar_frame(Vec::new());
        h.bar_frame(Vec::new());
        h.bar_frame(vec![egui::Event::Text("hello".into())]);
        assert_eq!(h.st.input, "hello", "typed in the bar");
        assert_eq!(
            h.st.local_typing_update(std::time::Instant::now()),
            aloud.then_some(true),
            "selector shown {shown}, channel {channel}"
        );
    }
}

/// With "Autohide the chat bar" on and an empty bar, the channel's menu keeps
/// the bar shown once the pointer leaves the bar for the menu.
#[test]
fn an_autohidden_bar_stays_while_its_channel_menu_is_open() {
    let mut h = H::new(ChatStyle::Aurora);
    h.st.show_channel = true;
    h.st.bar_mode = crate::settings::ChatBar::WhenTyping;
    h.st.focus_request = true;
    h.bar_frame(Vec::new());
    let chip = h.shown(super::bar_channel_id()).expect("the nearby chat bar shows the selector");
    h.bar_at(chip.center());
    assert!(h.st.bar_channel_open, "the chip's menu is open");
    // the click on the chip took the keyboard from the empty field, and the
    // pointer is in the menu, off the bar
    h.st.has_focus = false;
    h.st.bar_hovered = false;
    assert!(h.st.bar_shown(), "the open menu keeps the bar");
}

/// Inventory dragged with an IM shown (#627): its messages fade behind
/// "Drop here to give to Jane" from the start of the drag, wherever the
/// pointer is; a drop on the conversation gives what is carried; a group's
/// conversation, which takes no inventory, shows no hint.
#[test]
fn an_inventory_drag_says_where_to_drop_it() {
    const ITEM: Uuid = Uuid::from_u128(0x17E);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        let mut h = H::new(style);
        let hint = aurora_i18n::tr!("ui-chat-drop-to-give", name = h.world.session_title(&JANE));
        h.open(Some(JANE));
        assert!(!h.painted(&hint), "{style:?}: no hint without a drag");
        // the drag starts outside the window (from the inventory's)
        let away = egui::pos2(4.0, 4.0);
        h.frame(vec![egui::Event::PointerMoved(away), button(away, true)]);
        egui::DragAndDrop::set_payload(&h.frames.ctx, crate::ui::inventory::InvDrag(ITEM));
        for _ in 0..20 {
            h.frame(Vec::new());
        }
        assert!(h.painted(&hint), "{style:?}: the hint shows before the pointer reaches the IM");
        let over = h.text_rect(&hint).center();
        h.frame(vec![egui::Event::PointerMoved(over)]);
        h.frame(vec![button(over, false)]);
        assert!(
            has(
                &h.take(),
                |a| matches!(a, ConvAction::GiveItems { to, items } if *to == JANE && items[..] == [ITEM])
            ),
            "{style:?}: the drop gives"
        );
        for _ in 0..20 {
            h.frame(Vec::new());
        }
        assert!(!h.painted(&hint), "{style:?}: the hint goes with the drag");
        // a group's conversation: no hint, nothing given
        h.open(Some(GROUP));
        let group_hint = aurora_i18n::tr!("ui-chat-drop-to-give", name = h.world.session_title(&GROUP));
        h.frame(vec![egui::Event::PointerMoved(away), button(away, true)]);
        egui::DragAndDrop::set_payload(&h.frames.ctx, crate::ui::inventory::InvDrag(ITEM));
        for _ in 0..20 {
            h.frame(Vec::new());
        }
        assert!(!h.painted(&group_hint), "{style:?}: no hint in a group");
        h.frame(vec![button(away, false)]);
        assert!(
            !has(&h.take(), |a| matches!(a, ConvAction::GiveItems { .. })),
            "{style:?}: nothing given in a group"
        );
        // a resident dropped on the conference still joins it
        const NEW: Uuid = Uuid::from_u128(0xD0);
        h.open(Some(MEETING));
        h.frame(vec![egui::Event::PointerMoved(away), button(away, true)]);
        egui::DragAndDrop::set_payload(&h.frames.ctx, crate::ui::call_invite::PersonDrag(NEW));
        let over = h.text_rect("hi meeting").center();
        h.frame(vec![egui::Event::PointerMoved(over)]);
        h.frame(vec![button(over, false)]);
        assert!(
            has(
                &h.take(),
                |a| matches!(a, ConvAction::AddPeople(c, people) if *c == MEETING && people[..] == [NEW])
            ),
            "{style:?}: a resident joins"
        );
    }
}

/// Exercise the actual pane in every style, including its detached version:
/// the resident drop handler must preserve all three inventory cargo types.
#[test]
fn inventory_drops_give_to_the_resident_in_every_conversation_style() {
    const ITEM: Uuid = Uuid::from_u128(0x17E);
    const FOLDER: Uuid = Uuid::from_u128(0xF01D);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    for style in ALL {
        for detached in [false, true] {
            let mut h = H::new(style);
            h.open(Some(JANE));
            if detached {
                h.st.pop_out(Some(JANE));
                crate::ui::widgets::place_floater(
                    &h.frames.ctx,
                    &super::popout::floater_id(Some(JANE)),
                    egui::pos2(100.0, 100.0),
                    egui::vec2(500.0, 500.0),
                );
                h.settle();
            }
            let draft = "keep this unsent draft";
            h.st.drafts.insert(Some(JANE), draft.into());
            for ids in [vec![ITEM], vec![FOLDER], vec![ITEM, FOLDER]] {
                let over = h.text_rect("hello from Jane").center();
                let away = egui::pos2(4.0, 4.0);
                h.take();
                h.frame(vec![egui::Event::PointerMoved(away), button(away, true)]);
                if ids == [FOLDER] {
                    egui::DragAndDrop::set_payload(&h.frames.ctx, crate::ui::inventory::FolderDrag(FOLDER));
                } else {
                    crate::ui::inventory::drag::demo_carry(&h.frames.ctx, ids.clone());
                }
                h.frame(vec![egui::Event::PointerMoved(over)]);
                assert_eq!(
                    crate::ui::inventory::drag::carried_count(&h.frames.ctx),
                    Some(ids.len()),
                    "{style:?}, detached={detached}: hovering keeps the complete cargo"
                );
                h.frame(vec![button(over, false)]);
                h.settle();
                let actions = h.take();
                assert_eq!(
                    actions.iter().filter(|a| matches!(a, ConvAction::GiveItems { .. })).count(),
                    1,
                    "{style:?}, detached={detached}: exactly one confirmation"
                );
                assert!(
                    has(
                        &actions,
                        |a| matches!(a, ConvAction::GiveItems { to, items } if *to == JANE && *items == ids)
                    ),
                    "{style:?}, detached={detached}: the complete cargo goes to Jane"
                );
                assert!(!has(&actions, |a| matches!(a, ConvAction::AddPeople(..))));
                assert!(!egui::DragAndDrop::has_any_payload(&h.frames.ctx));
                assert_eq!(h.st.drafts[&Some(JANE)], draft);
            }
        }
    }
}

/// A landmark dragged from Places (or a favorite) is the inventory item of
/// that landmark: dropped on a resident's conversation it is given, as in the
/// Legacy Viewer (#4241). A place with no item (history, parcel) is not.
#[test]
fn a_landmark_dragged_from_places_gives_to_the_resident() {
    use crate::ui::places::drag::{PlaceDrag, Target};
    const ITEM: Uuid = Uuid::from_u128(0x1A4);
    let place = |target| PlaceDrag {
        target,
        favorite: None,
        name: "A place".into(),
        thumbnail: None,
    };
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    for style in ALL {
        let mut h = H::new(style);
        h.open(Some(JANE));
        let over = h.text_rect("hello from Jane").center();
        let away = egui::pos2(4.0, 4.0);
        for (target, gives) in [(Target::Landmark(ITEM), true), (Target::Parcel(ITEM), false)] {
            h.take();
            h.frame(vec![egui::Event::PointerMoved(away), button(away, true)]);
            egui::DragAndDrop::set_payload(&h.frames.ctx, place(target));
            assert_eq!(crate::ui::inventory::drag::give_count(&h.frames.ctx), gives.then_some(1));
            assert_eq!(crate::ui::inventory::drag::carried_count(&h.frames.ctx), None);
            h.frame(vec![egui::Event::PointerMoved(over)]);
            h.frame(vec![button(over, false)]);
            h.settle();
            let actions = h.take();
            assert_eq!(
                has(
                    &actions,
                    |a| matches!(a, ConvAction::GiveItems { to, items } if *to == JANE && *items == [ITEM])
                ),
                gives,
                "{style:?}: {target:?}"
            );
            egui::DragAndDrop::clear_payload(&h.frames.ctx);
        }
    }
}

#[test]
fn inventory_drops_do_not_give_to_nearby_groups_or_conferences() {
    const ITEM: Uuid = Uuid::from_u128(0x17E);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    for style in ALL {
        let mut h = H::new(style);
        h.world
            .chat
            .push_back(line("Bob", BOB, ChatKind::Local(aurora_net::ChatType::Normal), "hello nearby"));
        for (conversation, text) in [(None, "hello nearby"), (Some(GROUP), "hi builders"), (Some(MEETING), "hi meeting")] {
            h.open(conversation);
            let over = h.text_rect(text).center();
            let away = egui::pos2(4.0, 4.0);
            h.frame(vec![egui::Event::PointerMoved(away), button(away, true)]);
            egui::DragAndDrop::set_payload(&h.frames.ctx, crate::ui::inventory::InvDrag(ITEM));
            h.frame(vec![egui::Event::PointerMoved(over)]);
            h.frame(vec![button(over, false)]);
            assert!(!has(&h.take(), |a| matches!(a, ConvAction::GiveItems { .. })));
        }
        // Person cargo still follows the invitation path in classic panes.
        const NEW: Uuid = Uuid::from_u128(0xD0);
        h.open(Some(MEETING));
        let over = h.text_rect("hi meeting").center();
        h.frame(vec![egui::Event::PointerMoved(over), button(over, true)]);
        egui::DragAndDrop::set_payload(&h.frames.ctx, crate::ui::call_invite::PersonDrag(NEW));
        h.frame(Vec::new());
        h.frame(vec![button(over, false)]);
        assert!(has(
            &h.take(),
            |a| matches!(a, ConvAction::AddPeople(c, people) if *c == MEETING && people[..] == [NEW])
        ));
    }
}

/// A call in progress (Aurora, Compact): its stage, its strip, the column's
/// panel while another conversation is shown, a participant's menu.
#[test]
fn the_call_controls_act() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        for conversation in [BOB, MEETING] {
            let mut h = H::new(style);
            h.open(Some(conversation));
            h.call(conversation);
            let what = format!("{style:?} {conversation}");
            h.press(control_id("call-mic"));
            assert!(has(&h.take(), |a| matches!(a, ConvAction::ToggleMic)), "{what}: mic");
            h.press(control_id("call-output"));
            assert!(
                has(&h.take(), |a| matches!(a, ConvAction::ListOutputDevices)),
                "{what}: outputs listed"
            );
            h.press_text(aurora_i18n::tr!("ui-options-system-default"));
            assert!(
                has(&h.take(), |a| matches!(a, ConvAction::SetOutputDevice(d) if d.is_empty())),
                "{what}: output"
            );
            h.press(control_id("call-add"));
            assert!(
                has(&h.take(), |a| matches!(a, ConvAction::PickPeople(id) if *id == conversation)),
                "{what}: add"
            );
            h.press(person_id(JANE));
            h.press_text(aurora_i18n::tr!("ui-chat-call-mute-for-me"));
            assert!(
                has(&h.take(), |a| matches!(a, ConvAction::SetVolume(id, v) if *id == JANE && *v == 0.0)),
                "{what}"
            );
            h.press(person_id(JANE));
            h.press_text(aurora_i18n::tr!("common-profile"));
            assert!(
                has(&h.take(), |a| matches!(a, ConvAction::Profile(id) if *id == JANE)),
                "{what}: profile"
            );
            h.press(control_id("call-reduce"));
            assert!(h.st.stage_mini, "{what}: reduced");
            h.press(control_id("strip-mic"));
            assert!(has(&h.take(), |a| matches!(a, ConvAction::ToggleMic)), "{what}: strip mic");
            h.press(control_id("strip-expand"));
            assert!(!h.st.stage_mini, "{what}: expanded");
            h.press(control_id("call-hang-up"));
            assert!(has(&h.take(), |a| matches!(a, ConvAction::HangUp)), "{what}: hang up");
            h.st.stage_mini = true;
            h.settle();
            h.press(control_id("strip-hang-up"));
            assert!(has(&h.take(), |a| matches!(a, ConvAction::HangUp)), "{what}: strip hang up");
            // the head's green phone hangs up too
            h.press(control_id("head-phone-filled"));
            assert!(has(&h.take(), |a| matches!(a, ConvAction::HangUp)), "{what}: head hang up");
            // the column's panel, from the nearby chat
            h.open(None);
            h.press(control_id("panel-mic"));
            assert!(has(&h.take(), |a| matches!(a, ConvAction::ToggleMic)), "{what}: panel mic");
            h.press(control_id("panel-hang-up"));
            assert!(has(&h.take(), |a| matches!(a, ConvAction::HangUp)), "{what}: panel hang up");
            h.press(control_id("panel-back"));
            assert_eq!(h.st.selected, Some(conversation), "{what}: back to the call");
        }
    }
}

/// A role group's call adds nobody, from its stage either.
#[test]
fn a_role_group_call_adds_nobody() {
    let mut h = H::new(ChatStyle::Aurora);
    h.open(Some(GROUP));
    h.call(GROUP);
    assert!(h.shown(control_id("call-hang-up")).is_some());
    assert!(h.shown(control_id("call-add")).is_none());
}

/// Invitations (Aurora, Compact): a resident's call is answered or
/// declined, a group's joined or ignored; a group call going on without
/// us is joined.
#[test]
fn invitations_are_answered() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        for (p2p, answer) in [
            (true, InviteAnswer::Accept),
            (true, InviteAnswer::Decline),
            (false, InviteAnswer::Accept),
            (false, InviteAnswer::Decline),
        ] {
            let mut h = H::new(style);
            h.open(Some(if p2p { JANE } else { GROUP }));
            h.invite(p2p);
            let what = format!("{style:?} p2p {p2p} {answer:?}");
            if !p2p {
                assert!(h.painted(aurora_i18n::tr!("ui-chat-call-ignore")), "{what}: Ignore");
            }
            h.press(control_id(if answer == InviteAnswer::Accept {
                "call-answer"
            } else {
                "call-decline"
            }));
            assert!(
                has(
                    &h.take(),
                    |a| matches!(a, ConvAction::AnswerCall { answer: got, .. } if *got == answer)
                ),
                "{what}"
            );
        }
        let mut h = H::new(style);
        h.world.calls.launched.insert(GROUP, (JANE, std::time::Instant::now()));
        h.open(Some(GROUP));
        h.press(control_id("call-join"));
        assert!(
            has(&h.take(), |a| matches!(a, ConvAction::Call(id) if *id == GROUP)),
            "{style:?}: join"
        );
    }
}

/// A group chat's Snooze, in every style: the head's button beside the
/// close one and the entry's right-click menu; none for an IM or a
/// conference (FSFloaterIM::setCanSnooze).
#[test]
fn a_group_chat_snoozes_from_its_head_and_its_menu() {
    for style in ALL {
        let mut h = H::new(style);
        let session = h.world.groups.sessions.entry(GROUP).or_default();
        session.group = true;
        // A name of its own: the unnamed fallback (Japanese 会話) is also the
        // window's title and a section head.
        session.name = "Builders".to_owned();
        let button = if style.workspace() {
            control_id("head-alarm-snooze-filled")
        } else {
            classic_id("alarm-snooze-filled")
        };
        h.open(Some(GROUP));
        h.press(button);
        assert!(
            has(&h.take(), |a| matches!(a, ConvAction::Snooze(id) if *id == GROUP)),
            "{style:?}: the head's snooze"
        );
        for other in [BOB, MEETING] {
            h.open(Some(other));
            assert!(h.shown(button).is_none(), "{style:?}: no snooze for {other}");
        }
        // the group's entry (Bob's conversation shown)
        h.open(Some(BOB));
        let name = h.world.session_title(&GROUP);
        let at = h.text_rect(&name).center();
        h.right_click(at);
        h.press_text(aurora_i18n::tr!("ui-chat-snooze"));
        assert!(
            has(&h.take(), |a| matches!(a, ConvAction::Snooze(id) if *id == GROUP)),
            "{style:?}: the entry's snooze"
        );
    }
}

/// Open the "…" of the conversation shown: the workspace's button, or the
/// one beside the older head's close button.
fn more(h: &mut H, style: ChatStyle) {
    if style.workspace() {
        h.press(control_id("head-dots-filled"));
    } else {
        let close = h.shown(classic_id("x")).expect("the close button");
        h.at(egui::pos2(close.left() - 12.0, close.center().y));
    }
}

/// Add people, the friendship offer and the inventory to give from, in the
/// "…" menu of every style: adding for a resident or a conference and never
/// for a role group, the offer only to someone who is not a friend.
#[test]
fn the_more_menu_adds_people_befriends_and_gives_in_every_style() {
    let (add, befriend, give) = (
        aurora_i18n::tr!("ui-call-add-people"),
        aurora_i18n::tr!("common-become-friends"),
        aurora_i18n::tr!("ui-chat-give-from-inventory"),
    );
    for style in ALL {
        let mut h = H::new(style);
        h.open(Some(BOB));
        more(&mut h, style);
        h.press_text(add);
        assert!(
            has(&h.take(), |a| matches!(a, ConvAction::PickPeople(id) if *id == BOB)),
            "{style:?}: add people to a resident's conversation"
        );
        more(&mut h, style);
        h.press_text(give);
        assert!(
            has(&h.take(), |a| matches!(a, ConvAction::OpenInventory(id) if *id == BOB)),
            "{style:?}: give from the inventory"
        );
        more(&mut h, style);
        h.press_text(befriend);
        assert!(
            crate::ui::context::take_requests(&h.frames.ctx)
                .iter()
                .any(|a| matches!(a, crate::ui::context::CtxAction::AddFriend(id) if *id == BOB)),
            "{style:?}: add friend"
        );
        // already a friend: no offer, the other rows stay
        h.world.social.friends.push(crate::world::social::Friend {
            id: BOB,
            online: true,
            rights_given: 1,
            rights_has: 1,
        });
        h.settle();
        more(&mut h, style);
        assert!(h.painted(add) && h.painted(give), "{style:?}: a friend's menu");
        assert!(!h.painted(befriend), "{style:?}: a friend is not offered friendship");
        more(&mut h, style);

        h.open(Some(MEETING));
        more(&mut h, style);
        assert!(
            !h.painted(befriend) && !h.painted(give),
            "{style:?}: a conference is nobody to befriend"
        );
        h.press_text(add);
        assert!(
            has(&h.take(), |a| matches!(a, ConvAction::PickPeople(id) if *id == MEETING)),
            "{style:?}: add people to a conference"
        );
        h.open(Some(GROUP));
        more(&mut h, style);
        assert!(
            h.painted(aurora_i18n::tr!("common-stop-receiving-this-group-s-chat")),
            "{style:?}: the group's menu is open"
        );
        assert!(!h.painted(add), "{style:?}: a role group adds nobody");
    }
}

/// A member of a group chat, right-clicked in the members' panel or in the
/// older window's participants: the moderator options for a moderator, the
/// ban with its power, neither for a plain member nor in a conference, and
/// the same under RLVa's `@shownames` (these lists always name their people).
#[test]
fn a_group_chat_is_moderated_from_its_members_in_every_style() {
    use crate::ui::context::{CtxAction, take_requests};
    use aurora_net::groups::powers;
    // named nowhere but in the list
    const CAROL: Uuid = Uuid::from_u128(0xCA);
    let (options, ban) = (
        aurora_i18n::tr!("ui-chat-moderator-options"),
        aurora_i18n::tr!("ui-chat-ban-member"),
    );
    let all = powers::MEMBER_EJECT | powers::ROLE_REMOVE_MEMBER | powers::GROUP_BAN_ACCESS;
    for style in ALL {
        for hidden_names in [false, true] {
            let at = format!("{style:?}, @shownames {hidden_names}");
            let new = |moderator: bool, powers: u64| {
                let mut h = H::new(style);
                h.world.agent_id = Uuid::from_u128(0x3E);
                h.world.social.names.insert(CAROL, "Carol Doe".into());
                let me = h.world.agent_id;
                h.world.groups.groups[0].powers = powers;
                let session = h.world.groups.sessions.entry(GROUP).or_default();
                session.group = true;
                session.name = "Builders".into();
                session.participants = [me, JANE, CAROL].into_iter().collect();
                if moderator {
                    session.moderators.insert(me);
                }
                let meeting = h.world.groups.sessions.get_mut(&MEETING).expect("the conference");
                meeting.participants.insert(CAROL);
                meeting.moderators.insert(me);
                h.world.social.avatar_names.set_rlva_privacy(hidden_names, Default::default());
                h.open(Some(GROUP));
                h.st.members_open = true;
                h.st.show_profile = true;
                h.settle();
                h
            };
            let menu = |h: &mut H| {
                let pos = h.text_rect("Carol Doe").center();
                h.right_click(pos);
                assert!(h.painted(aurora_i18n::tr!("common-view-profile")), "{at}: the name menu");
            };

            let mut h = new(true, all);
            menu(&mut h);
            h.press_text(options);
            h.press_text(aurora_i18n::tr!("ui-chat-forbid-text-chat"));
            assert!(
                take_requests(&h.frames.ctx).iter().any(|a| matches!(
                    a,
                    CtxAction::ModerateGroupText { session, agent, allow: false } if *session == GROUP && *agent == CAROL
                )),
                "{at}: text forbidden"
            );
            menu(&mut h);
            h.press_text(options);
            h.press_text(aurora_i18n::tr!("ui-chat-eject-from-group"));
            assert!(
                take_requests(&h.frames.ctx)
                    .iter()
                    .any(|a| matches!(a, CtxAction::GroupChatEject { group, agent } if *group == GROUP && *agent == CAROL)),
                "{at}: ejected"
            );
            menu(&mut h);
            h.press_text(ban);
            assert!(
                take_requests(&h.frames.ctx)
                    .iter()
                    .any(|a| matches!(a, CtxAction::GroupChatBan { group, agent } if *group == GROUP && *agent == CAROL)),
                "{at}: banned"
            );
            // a conference is nobody's to moderate, whatever its server says
            h.open(Some(MEETING));
            h.st.show_profile = true;
            h.settle();
            menu(&mut h);
            assert!(!h.painted(options) && !h.painted(ban), "{at}: a conference");

            // a moderator without the powers: no ban, the ejection greyed
            let mut h = new(true, 0);
            menu(&mut h);
            assert!(h.painted(options) && !h.painted(ban), "{at}: a moderator without the ban power");
            h.press_text(options);
            h.press_text(aurora_i18n::tr!("ui-chat-eject-from-group"));
            assert!(take_requests(&h.frames.ctx).is_empty(), "{at}: no ejection without its power");

            // the ban power alone, then a plain member
            let mut h = new(false, all);
            menu(&mut h);
            assert!(!h.painted(options) && h.painted(ban), "{at}: the ban power without moderating");
            let mut h = new(false, 0);
            menu(&mut h);
            assert!(!h.painted(options) && !h.painted(ban), "{at}: a plain member");
        }
    }
}

/// The nearby chat's volume in every style: its menu, the lines it sends,
/// the typed "/whisper" and "/shout", RLVa's limits on what leaves, and a
/// row that keeps the window's width.
#[test]
fn the_volume_selector_works_in_every_conversation_style() {
    use aurora_net::ChatType;
    // what leaves the viewer under an RLVa restriction ("" for RLVa off)
    let leaves = |restriction: &str, out: &super::OutgoingChat| {
        let mut rlva = crate::world::rlva::Rlva::default();
        rlva.configure(!restriction.is_empty());
        if !restriction.is_empty() {
            assert!(rlva.receive(&aurora_net::ChatMessage {
                from_name: "Controller".into(),
                source_id: Uuid::from_u128(0x0B),
                owner_id: Uuid::from_u128(0x3E),
                source_type: aurora_net::ChatSourceType::Object,
                chat_type: ChatType::OwnerSay,
                region: None,
                position: glam::Vec3::ZERO,
                message: restriction.into(),
            }));
        }
        rlva.outgoing_chat(&out.message, out.channel, out.chat_type)
            .into_iter()
            .map(|command| match command {
                aurora_net::NetCommand::Chat { chat_type, .. } => chat_type,
                _ => panic!("a chat line"),
            })
            .collect::<Vec<_>>()
    };
    for style in ALL {
        for width in [960.0, 460.0] {
            let at = format!("{style:?} at {width}");
            let mut h = H::new(style);
            crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(width, 580.0));
            h.st.show_channel = true;
            h.open(None);
            // (the workspace's column eases to the rail)
            for _ in 0..20 {
                h.settle();
            }
            let said = |h: &mut H, text: &str| {
                h.st.conv_focus_request = true;
                h.settle();
                h.type_text(text);
                h.enter(Default::default());
                h.take()
                    .into_iter()
                    .find_map(|a| match a {
                        ConvAction::Local(out) => Some(out),
                        _ => None,
                    })
                    .expect("a line said")
            };
            assert_eq!(said(&mut h, "hello").chat_type, ChatType::Normal, "{at}: said by default");
            for (row, volume, chat_type) in [
                (aurora_i18n::tr!("ui-chat-volume-whisper"), Volume::Whisper, ChatType::Whisper),
                (aurora_i18n::tr!("ui-chat-volume-shout"), Volume::Shout, ChatType::Shout),
                (aurora_i18n::tr!("ui-chat-volume-say"), Volume::Say, ChatType::Normal),
            ] {
                h.press(control_id("box-volume"));
                h.press_text(row);
                assert_eq!(h.st.volume, volume, "{at}");
                let out = said(&mut h, "hello");
                assert_eq!((out.message.as_str(), out.chat_type), ("hello", chat_type), "{at}: {volume:?}");
                // RLVa has the last word on the volume chosen
                assert_eq!(leaves("", &out), [chat_type], "{at}: RLVa off");
                let quietest = [ChatType::Whisper];
                assert_eq!(leaves("@chatnormal=n", &out), quietest, "{at}: only whispers allowed");
                let no_shout = if volume == Volume::Shout { ChatType::Normal } else { chat_type };
                assert_eq!(leaves("@chatshout=n", &out), [no_shout], "{at}: no shouting");
                let no_whisper = if volume == Volume::Whisper { ChatType::Normal } else { chat_type };
                assert_eq!(leaves("@chatwhisper=n", &out), [no_whisper], "{at}: no whispering");
            }
            // the typed triggers, from Say (chat_type_trigger, in the app)
            for (typed, chat_type) in [("/whisper psst", ChatType::Whisper), ("/shout hey", ChatType::Shout)] {
                let mut out = said(&mut h, typed);
                assert_eq!(out.message, typed, "{at}: the trigger reaches the app");
                let volume = super::chat_type_trigger(&mut out.message, out.chat_type);
                assert_eq!(volume, chat_type, "{at}: {typed}");
            }
            // the row ends inside its window, frame after frame
            let button = h.shown(control_id("box-volume")).expect("the volume");
            for _ in 0..10 {
                h.settle();
            }
            assert_eq!(h.shown(control_id("box-volume")), Some(button), "{at}: the row keeps its width");
            assert!(button.right() < 20.0 + width, "{at}: inside the window");
            // a conversation has no volume
            for other in [JANE, GROUP, MEETING] {
                h.open(Some(other));
                assert!(h.shown(control_id("box-volume")).is_none(), "{at}: no volume in {other}");
            }
        }
    }
}

/// The nearby chat's row in the smallest window, every optional button
/// shown: Send stays inside, and the window keeps its size.
#[test]
fn send_stays_inside_the_smallest_window_of_nearby_chat() {
    for style in [ChatStyle::Bubbles, ChatStyle::Legacy] {
        for detached in [false, true] {
            let at = format!("{style:?}, detached={detached}");
            let mut h = H::new(style);
            h.st.show_channel = true;
            h.st.gifs.demo = true;
            h.st.recent_emojis.control = crate::settings::RecentEmojisToggle::Arrow;
            h.open(None);
            let floater = if detached {
                h.st.pop_out(None);
                super::popout::floater_id(None)
            } else {
                "conversations".to_owned()
            };
            crate::ui::widgets::place_floater(&h.frames.ctx, &floater, egui::pos2(100.0, 100.0), egui::vec2(100.0, 100.0));
            for _ in 0..10 {
                h.settle();
            }
            let window = |h: &H| {
                h.frames
                    .ctx
                    .memory(|m| m.area_rect(egui::Id::unique(floater.as_str())))
                    .expect("the window")
            };
            let small = window(&h);
            // each window has its own ids (`classic_id`, `control_id`)
            let host = detached.then_some(None::<Uuid>);
            let of = |kind: &str, name: &str| egui::Id::unique((kind, name, host));
            let send = h.shown(of("conv_classic", "send")).expect("Send");
            let volume = h.shown(of("conv_control", "box-volume")).expect("the volume");
            assert!(volume.right() <= send.left(), "{at}: {volume:?} before {send:?}");
            assert!(send.right() <= small.right(), "{at}: {send:?} inside {small:?}");
            for _ in 0..10 {
                h.settle();
            }
            assert_eq!(window(&h), small, "{at}: the window keeps its size");
        }
    }
}

/// The window of tabs (Bubbles, Lines): its tabs, its head's buttons, the
/// emoji, find (Ctrl+F) and send still act as before the redesign.
#[test]
fn the_window_of_tabs_still_acts() {
    for style in [ChatStyle::Bubbles, ChatStyle::Legacy] {
        let mut h = H::new(style);
        h.settle();
        // its tabs: Bob's, by its name
        let name = h.world.session_title(&BOB);
        h.press_text(&name);
        assert_eq!(h.st.selected, Some(BOB), "{style:?}: tab");
        h.press(classic_id("user-filled"));
        assert!(
            has(&h.take(), |a| matches!(a, ConvAction::Profile(id) if *id == BOB)),
            "{style:?}: profile"
        );
        h.press(classic_id("send-filled"));
        assert!(
            has(&h.take(), |a| matches!(a, ConvAction::OfferTeleport(id) if *id == BOB)),
            "{style:?}: teleport"
        );
        h.press(classic_id(super::head::REQUEST_TELEPORT_ICON));
        assert!(
            crate::ui::context::take_requests(&h.frames.ctx)
                .iter()
                .any(|a| matches!(a, crate::ui::context::CtxAction::RequestTeleport(id) if *id == BOB)),
            "{style:?}: request a teleport"
        );
        h.world.social.friends.push(crate::world::social::Friend {
            id: BOB,
            online: false,
            rights_given: 1,
            rights_has: 1,
        });
        h.settle();
        h.press(classic_id(super::head::REQUEST_TELEPORT_ICON));
        assert!(
            crate::ui::context::take_requests(&h.frames.ctx).is_empty(),
            "{style:?}: no request to an offline friend"
        );
        h.world.social.friends.clear();
        h.settle();
        h.press(classic_id("x"));
        assert!(
            has(&h.take(), |a| matches!(a, ConvAction::Close(id) if *id == BOB)),
            "{style:?}: close"
        );
        // its neighbour in the list shows next (#4373)
        let order = if style.workspace() {
            super::sidebar::tab_order(&h.world, &h.st)
        } else {
            super::keys::legacy_order(&h.world, &h.st)
        };
        let next = super::keys::after_close(&order, BOB);
        assert!(next.is_some() && next != Some(BOB), "{style:?}: a conversation beside Bob");
        assert_eq!(h.st.selected, next, "{style:?}: the neighbour shown");
        // the harness keeps the closed conversation: back to Bob's
        h.st.selected = Some(BOB);
        h.settle();
        h.press(classic_id("phone-filled"));
        assert!(
            has(&h.take(), |a| matches!(a, ConvAction::Call(id) if *id == BOB)),
            "{style:?}: call"
        );
        h.press(classic_id("mood-smile-filled"));
        assert!(h.st.emoji_open, "{style:?}: emoji");
        h.press(classic_id("mood-smile-filled"));
        h.st.conv_focus_request = true;
        h.settle();
        h.frame(vec![egui::Event::Key {
            key: egui::Key::F,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }]);
        h.settle();
        assert!(h.st.searches.get(&Some(BOB)).is_some_and(|s| s.find.is_some()), "{style:?}: Ctrl+F");
        h.st.searches.clear();
        h.st.conv_focus_request = true;
        h.settle();
        h.type_text("yo Bob");
        h.press(classic_id("send"));
        assert!(
            has(
                &h.take(),
                |a| matches!(a, ConvAction::Im { to, text } if *to == BOB && text == "yo Bob")
            ),
            "{style:?}: send"
        );
        // a group: its participants' button
        let group = h.world.session_title(&MEETING);
        h.press_text(&group);
        let before = h.st.show_profile;
        h.press(classic_id("users-group"));
        assert_ne!(h.st.show_profile, before, "{style:?}: participants");
    }
}

/// Ctrl+F opens the find bar in every style.
#[test]
fn find_opens_in_every_style() {
    for style in ALL {
        let mut h = H::new(style);
        h.open(Some(JANE));
        h.frame(vec![egui::Event::Key {
            key: egui::Key::F,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }]);
        h.settle();
        assert!(h.st.searches.get(&Some(JANE)).is_some_and(|s| s.find.is_some()), "{style:?}");
    }
}

/// The picture keeps clear of a stranger's nine buttons at 340 points, of a
/// friend's eight at 308.
#[test]
fn the_request_button_needs_room_beside_the_picture() {
    assert!(super::head::request_fits(340.0, 9));
    assert!(!super::head::request_fits(339.0, 9));
    assert!(super::head::request_fits(308.0, 8));
    assert!(!super::head::request_fits(307.0, 8));
}

/// A narrow workspace drops the head's button, and its "…" row still asks.
#[test]
fn a_narrow_head_leaves_the_request_to_its_menu() {
    let mut h = H::new(ChatStyle::Aurora);
    h.open(Some(BOB));
    let button = control_id(&format!("head-{}", super::head::REQUEST_TELEPORT_ICON));
    assert!(h.shown(button).is_some(), "the button in a wide window");
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(10.0, 10.0), egui::vec2(460.0, 400.0));
    h.settle();
    assert!(h.shown(button).is_none(), "no button in a narrow window");
    assert!(h.shown(control_id("head-send-filled")).is_some(), "the offer stays");
    h.press(control_id("head-dots-filled"));
    h.press_text(aurora_i18n::tr!("common-request-teleport"));
    assert!(
        crate::ui::context::take_requests(&h.frames.ctx)
            .iter()
            .any(|a| matches!(a, crate::ui::context::CtxAction::RequestTeleport(id) if *id == BOB)),
        "… › request a teleport"
    );
}

/// The OOC shortcut uses the same send path in local chat, IMs, groups,
/// conferences and detached panes. Other Alt chords leave the draft alone.
#[test]
fn ooc_shortcut_sends_in_every_conversation_style() {
    for style in ALL {
        for conversation in [None, Some(JANE), Some(GROUP), Some(MEETING)] {
            for detached in [false, true] {
                let mut h = H::new(style);
                h.open(conversation);
                if detached {
                    h.st.pop_out(conversation);
                    h.st.conv_focus_request = true;
                    h.settle();
                }
                h.history_key(egui::Key::Enter, egui::Modifiers::ALT);
                assert!(
                    !h.take().iter().any(|a| matches!(a, ConvAction::Local(_) | ConvAction::Im { .. })),
                    "empty OOC"
                );
                h.type_text("brb");
                for extra in [egui::Modifiers::CTRL, egui::Modifiers::SHIFT, egui::Modifiers::MAC_CMD] {
                    h.history_key(egui::Key::Enter, egui::Modifiers::ALT | extra);
                    assert!(!h.take().iter().any(|a| matches!(a, ConvAction::Local(_) | ConvAction::Im { .. })));
                    assert_eq!(h.st.draft_mut(conversation), "brb");
                }
                h.history_key(egui::Key::Enter, egui::Modifiers::ALT);
                assert!(
                    h.take().iter().any(|a| match a {
                        ConvAction::Local(out) => {
                            out.message == "(( brb ))" && out.channel == 0 && out.chat_type == aurora_net::ChatType::Normal
                        }
                        ConvAction::Im { to, text } => Some(*to) == conversation && text == "(( brb ))",
                        _ => false,
                    }),
                    "{style:?}, {conversation:?}, detached={detached}"
                );
            }
        }
    }
}

/// OOC overrides a selected whisper/shout for this send only. The user's
/// selected volume still applies to the following ordinary message.
#[test]
fn ooc_shortcut_always_uses_normal_volume() {
    for style in ALL {
        for volume in [Volume::Whisper, Volume::Say, Volume::Shout] {
            for detached in [false, true] {
                let mut h = H::new(style);
                // the settings' default: the nearby field keeps the keyboard
                // after a message, for the second line
                h.st.keep_focus = true;
                h.open(None);
                if detached {
                    h.st.pop_out(None);
                    h.st.conv_focus_request = true;
                    h.settle();
                }
                // This test types twice without clicking the field again.
                h.st.keep_focus = true;
                h.st.volume = volume;
                h.type_text("brb");
                h.history_key(egui::Key::Enter, egui::Modifiers::ALT);
                assert!(
                    h.take().iter().any(|a| matches!(a, ConvAction::Local(out)
                        if out.message == "(( brb ))" && out.chat_type == aurora_net::ChatType::Normal)),
                    "{style:?}, {volume:?}, detached={detached}: normal OOC"
                );
                assert_eq!(h.st.volume, volume);
                let field = egui::Id::unique(("conv_input", None::<Uuid>));
                assert!(
                    h.frames.ctx.memory(|m| m.has_focus(field)),
                    "{style:?}, detached={detached}: ready for the next message"
                );
                h.type_text("ordinary");
                h.history_key(egui::Key::Enter, egui::Modifiers::NONE);
                let expected = match volume {
                    Volume::Whisper => aurora_net::ChatType::Whisper,
                    Volume::Say => aurora_net::ChatType::Normal,
                    Volume::Shout => aurora_net::ChatType::Shout,
                };
                assert!(h.take().iter().any(|a| matches!(a, ConvAction::Local(out)
                    if out.message == "ordinary" && out.chat_type == expected)));
            }
        }
    }
}

/// Events are queued until a frame is drawn: a later modifier release or
/// press must not turn a refused chord into a send or change its formatting.
#[test]
fn ooc_shortcut_uses_the_enter_events_modifiers() {
    use egui::Modifiers as M;
    let cases = [
        (M::ALT, M::NONE, Some("(( brb ))")),
        (M::NONE, M::ALT, Some("brb")),
        (M::CTRL | M::ALT, M::ALT, None),
        (M::CTRL | M::ALT, M::CTRL, None),
        (M::SHIFT | M::ALT, M::ALT, None),
    ];
    for style in ALL {
        for conversation in [None, Some(JANE), Some(GROUP), Some(MEETING)] {
            for (pressed, after, expected) in cases {
                let mut h = H::new(style);
                h.open(conversation);
                h.type_text("brb");
                let mut events = history_events(egui::Key::Enter, pressed);
                events.push(egui::Event::ModifiersChanged(after));
                h.frame(events);
                let sent = h.take().into_iter().find_map(|a| match a {
                    ConvAction::Local(out) => {
                        assert_eq!(out.chat_type, aurora_net::ChatType::Normal);
                        Some(out.message)
                    }
                    ConvAction::Im { text, .. } => Some(text),
                    _ => None,
                });
                assert_eq!(sent.as_deref(), expected, "{style:?}, {conversation:?}, {pressed:?} -> {after:?}");
                if expected.is_none() {
                    assert_eq!(h.st.draft_mut(conversation), "brb");
                }
            }
        }
    }
}

/// The bar/island shares event classification with conversations. Wrapping
/// comes before channel parsing; with no Shout key (the default) Ctrl+Enter
/// sends at the selected volume (Shift+Enter is the line break:
/// `paragraph_chord_edits_…`).
#[test]
fn ooc_shortcut_keeps_bar_channel_focus_and_event_volume() {
    use aurora_net::ChatType as C;
    use egui::Modifiers as M;
    let cases = [
        (M::ALT, M::NONE, Some((0, "(( /5 brb ))", C::Normal))),
        (M::CTRL | M::ALT, M::ALT, None),
        (M::SHIFT | M::ALT, M::ALT, None),
        (M::CTRL, M::NONE, Some((5, "brb", C::Normal))),
    ];
    for (pressed, after, expected) in cases {
        let mut h = H::new(ChatStyle::Aurora);
        h.st.keep_focus = true;
        h.st.focus_request = true;
        h.bar_frame(Vec::new());
        h.bar_frame(Vec::new());
        h.bar_frame(vec![egui::Event::Text("/5 brb".into())]);
        let mut events = history_events(egui::Key::Enter, pressed);
        events.push(egui::Event::ModifiersChanged(after));
        let sent = h.bar_frame(events);
        assert_eq!(
            sent.as_ref().map(|out| (out.channel, out.message.as_str(), out.chat_type)),
            expected
        );
        h.bar_frame(Vec::new());
        assert!(h.frames.ctx.memory(|m| m.has_focus(super::bar_input_id())));
        if expected.is_none() {
            assert_eq!(h.st.input, "/5 brb");
        } else {
            assert!(h.st.input.is_empty());
        }
    }
}

/// An emote's sender is clickable like a header's name in every style
/// (#4757): clicking the name in "/me waves" opens their profile.
#[test]
fn an_emotes_sender_opens_their_profile_in_every_style() {
    for style in ALL {
        let mut h = H::new(style);
        h.world
            .conversation_line(GROUP, line("Jane", JANE, ChatKind::Im, "/me waves at everyone"));
        h.open(Some(GROUP));
        h.settle();
        // the conversation's line, not the sidebar's preview of it
        let body = h
            .texts
            .iter()
            .rfind(|t| t.rect.left() > 150.0 && t.source.ends_with("waves at everyone"))
            .unwrap_or_else(|| {
                panic!(
                    "{style:?}: the emote's action is painted: {:?}",
                    h.texts.iter().map(|t| &t.source).collect::<Vec<_>>()
                )
            });
        // the sender's name, drawn on the action's own line
        let name = h
            .texts
            .iter()
            .filter(|t| t.source == "Jane")
            .min_by(|a, b| {
                (a.rect.center().y - body.rect.center().y)
                    .abs()
                    .total_cmp(&(b.rect.center().y - body.rect.center().y).abs())
            })
            .filter(|t| (t.rect.center().y - body.rect.center().y).abs() <= 3.0);
        assert!(name.is_some(), "{style:?}: the emote's sender sits on its line");
        let at = name.map_or(egui::pos2(body.rect.left() + 4.0, body.rect.center().y), |t| t.rect.center());
        h.at(at);
        assert_eq!(
            crate::ui::profile::take_open_request(&h.frames.ctx),
            Some(JANE),
            "{style:?}: clicking the emote's sender opens the profile"
        );
    }
}

/// The emote's sender leads where its header's name does and no further.
/// In the nearby chat the profile is asked for as the world names people,
/// the scope `@shownames` rules (`ProfileUi::open_in` refuses a resident it
/// hides, as for the header's name); an object's emote asks for no profile.
#[test]
fn an_emotes_sender_follows_its_headers_link_in_the_nearby_chat() {
    const THING: Uuid = Uuid::from_u128(0x0b1ec7);
    for style in ALL {
        for (from, source, kind) in [
            ("Jane", JANE, ChatKind::Local(aurora_net::ChatType::Normal)),
            ("Worn Thing", THING, ChatKind::Object(aurora_net::ChatType::Normal)),
        ] {
            let mut h = H::new(style);
            h.world.chat.push_back(line(from, source, kind, "/me waves at everyone"));
            h.open(None);
            h.settle();
            let body = h
                .texts
                .iter()
                .rfind(|t| t.rect.left() > 150.0 && t.source.ends_with("waves at everyone"))
                .unwrap_or_else(|| panic!("{style:?} {from}: the emote's action is painted"))
                .rect;
            // the name before the action, on its line (the action's rows
            // start at the line's left, as the name does)
            let name = h
                .texts
                .iter()
                .filter(|t| t.source == from && (t.rect.center().y - body.center().y).abs() <= 3.0 && t.rect.left() <= body.left())
                .max_by(|a, b| a.rect.left().total_cmp(&b.rect.left()))
                .unwrap_or_else(|| panic!("{style:?} {from}: the emote's sender sits on its line"))
                .rect;
            h.at(name.center());
            let asked = crate::ui::profile::take_open_request_in(&h.frames.ctx);
            if source == JANE {
                assert_eq!(
                    asked,
                    Some((crate::world::names::NameScope::World, JANE)),
                    "{style:?}: the nearby chat asks as the world names people"
                );
            } else {
                assert_eq!(asked, None, "{style:?}: an object has no profile");
            }
        }
    }
}

/// The rects a frame filled with `fill`, and the texts it painted with the
/// rows of each (in screen points).
fn fills_and_text_rows(shapes: &[egui::epaint::ClippedShape], fill: egui::Color32) -> (Vec<egui::Rect>, Vec<(String, Vec<egui::Rect>)>) {
    fn walk(shape: &egui::Shape, fill: egui::Color32, rects: &mut Vec<egui::Rect>, texts: &mut Vec<(String, Vec<egui::Rect>)>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, fill, rects, texts)),
            egui::Shape::Rect(r) if r.fill == fill => rects.push(r.rect),
            egui::Shape::Text(t) => texts.push((
                t.galley.job.text.clone(),
                t.galley.rows.iter().map(|row| row.rect().translate(t.pos.to_vec2())).collect(),
            )),
            _ => {}
        }
    }
    let (mut rects, mut texts) = (Vec::new(), Vec::new());
    for s in shapes {
        walk(&s.shape, fill, &mut rects, &mut texts);
    }
    (rects, texts)
}

fn row_input() -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(380.0, 240.0))),
        ..Default::default()
    }
}

/// A selected web link that starts on the row of a compact line's name and
/// goes on under it (#3137) has its selection under each of its rows: the
/// one rect around them covered the name before it.
#[test]
fn a_selected_link_that_wraps_leaves_the_name_before_it_clear() {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let label = "a link written with many words, long enough to start after the name and to go on under it on the rows below";
    let mut name = egui::Rect::NOTHING;
    let mut out = ctx.run_ui(row_input(), |ui| {
        super::select::row(ui, 1, Some(0..label.chars().count()), true, |ui| {
            super::select::colors(p.teal, p.ink);
            crate::ui::emoji::text_rows_continued(ui, 13.5, |ui| {
                name = ui.label("The sender's name").rect;
                super::web_link(ui, &p, "https://example.org/", label, 13.5, Default::default());
            });
        });
    });
    out.textures_delta.clear();
    let _ = super::select::take_drawn();
    let (selected, _) = fills_and_text_rows(&out.shapes, p.teal);
    assert!(selected.len() >= 2, "one background per row of the link: {selected:?}");
    for rect in &selected {
        assert!(!rect.shrink(0.5).intersects(name), "{rect:?} is over the name {name:?}");
    }
    let first = selected[0];
    assert!(
        first.left() >= name.right() && first.center().y < name.bottom(),
        "{first:?} after {name:?}"
    );
    assert!(
        selected[1..]
            .iter()
            .any(|r| r.left() < name.right() && r.top() >= name.bottom() - 1.0),
        "a row of the link is under the name: {selected:?}"
    );
}

/// A message read from right to left, in a compact row (#3137): its first
/// row stands between the name and the right edge, where it is read from,
/// and its next rows come back under the name, over the whole width. It
/// wrapped in a column after the name. A click at the right end of its
/// first row is at its first character.
#[test]
fn a_right_to_left_message_wraps_under_the_name_of_its_compact_row() {
    let ctx = egui::Context::default();
    let p = crate::theme::Theme::default().palette();
    let mut emoji = crate::ui::emoji::Emoji::load();
    let said = "שלום לכולם כאן היום אני כותב הודעה ארוכה מאוד שעוברת כמה שורות בשיחה כדי לראות איך היא נשברת                 ואיך השורות הבאות שלה חוזרות מתחת לשם השולח ומשתמשות בכל רוחב החלון עד הקצה השמאלי שלו";
    let (mut name, mut right) = (egui::Rect::NOTHING, 0.0);
    let mut out = ctx.run_ui(row_input(), |ui| {
        super::select::row(ui, 1, None, true, |ui| {
            crate::ui::emoji::text_rows_continued(ui, 13.5, |ui| {
                right = ui.max_rect().right();
                name = ui.label("The sender's name").rect;
                emoji.rich_text(ui, said, 13.5, p.ink, false);
            });
        });
    });
    out.textures_delta.clear();
    let drawn = super::select::take_drawn();
    let (_, texts) = fills_and_text_rows(&out.shapes, p.teal);
    let rows = &texts
        .iter()
        .find(|(text, _)| text.contains('ש'))
        .unwrap_or_else(|| panic!("the message is painted: {texts:?}"))
        .1;
    assert!(rows.len() >= 3, "the message wraps: {rows:?}");
    for (r, row) in rows.iter().enumerate() {
        assert!((row.right() - right).abs() < 1.0, "row {r} ends at the right edge {right}: {row:?}");
        assert!(row.left() >= right - 380.0 - 0.5, "row {r} stays in the row: {row:?}");
    }
    assert!(
        rows[0].left() >= name.right() && rows[0].center().y < name.bottom(),
        "the first row is after the name {name:?}: {:?}",
        rows[0]
    );
    assert!(
        rows[1..]
            .iter()
            .any(|row| row.left() < name.right() && row.top() >= name.bottom() - 1.0),
        "a row comes back under the name {name:?}: {rows:?}"
    );
    let (point, _) = super::select::hit(&drawn, egui::pos2(right - 1.0, rows[0].center().y)).expect("a line is drawn");
    assert!(point.at <= 1, "the right end of the first row is the start of the text: {point:?}");
}

/// A message of emoji alone, drawn large, in a compact row: the name stays
/// on the line of the time, as before a message of text, not in the middle
/// of the pictures (it stood 9 points lower than the time).
#[test]
fn the_name_of_a_message_of_emoji_alone_stays_on_the_line_of_its_time() {
    let offset = |said: &str| {
        let mut h = H::new(ChatStyle::Compact);
        h.st.timestamps_im = true;
        h.world.social.session_mut(JANE).lines = [line("Jane", JANE, ChatKind::Im, said)].into();
        h.open(Some(JANE));
        let name = h
            .texts
            .iter()
            .rev()
            .find(|t| t.source == "Jane")
            .unwrap_or_else(|| panic!("{said}: the name is painted"))
            .rect;
        let time = h
            .texts
            .iter()
            .rev()
            .find(|t| t.source.contains(':') && t.rect.right() <= name.left() && (t.rect.center().y - name.center().y).abs() < 40.0)
            .unwrap_or_else(|| panic!("{said}: the time is painted before the name"))
            .rect;
        name.center().y - time.center().y
    };
    assert!(
        crate::ui::emoji::Emoji::load().message_size("😀😀", 13.5) > 13.5,
        "a message of emoji alone is drawn large"
    );
    let (text, emoji) = (offset("hello there"), offset("😀😀"));
    // (the name's row is in the middle of the time's line: at the top of
    // the column, it stood 2.5 points above the time)
    assert!(text.abs() <= 1.0, "the name is {text} under the time before a text");
    assert!(
        (emoji - text).abs() <= 0.5,
        "the name is {emoji} under the time, {text} before a text"
    );
}
