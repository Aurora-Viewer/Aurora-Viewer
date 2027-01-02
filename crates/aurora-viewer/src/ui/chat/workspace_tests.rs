// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaterim.cpp, newview/fsfloaterim.h,
//   newview/llavataractions.cpp, newview/llavataractions.h,
//   llui/lltabcontainer.cpp, llui/lltabcontainer.h, llui/lltexteditor.cpp,
//   llui/lltexteditor.h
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

//! Aurora's workspace through real egui frames: the column, the menu of
//! a line, the members' panel, the rail and the window that stays in place.

use super::super::sidebar::{Kind, Pinned, entry_id};
use super::super::{ChatUi, ConvAction, show};
use crate::settings::ChatStyle;
use crate::ui::widgets::elide_tests::{Frames, painted};
use crate::world::{ChatKind, ChatLine, Origin, World};
use std::collections::HashMap;
use uuid::Uuid;

const JANE: Uuid = Uuid::from_u128(0xA);
const BOB: Uuid = Uuid::from_u128(0xB);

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

/// Where the last text `source` is painted (a line of the thread, after
/// the column's sub-line saying the same).
fn last(texts: &[crate::ui::widgets::elide_tests::Text], source: &str) -> egui::Rect {
    texts.iter().rev().find(|t| t.source == source).expect("the text is painted").rect
}

/// The window, its world and what it asked, frame after frame.
struct Harness {
    frames: Frames,
    world: World,
    st: ChatUi,
    icons: crate::ui::icons::Icons,
    emoji: crate::ui::emoji::Emoji,
    contacts: crate::ui::contacts::ContactsUi,
    contacts_settings: crate::ui::contacts::ContactsSettings,
    gestures: crate::gestures::Manager,
    actions: Vec<ConvAction>,
    /// Preferences › Chat › Show the Contacts tab.
    show_contacts: bool,
    friends_pane: bool,
    people: crate::ui::people::PeopleUi,
    friends: crate::ui::people::FriendsSettings,
    /// The window is open (its cross or Ctrl+W closes it).
    open: bool,
    /// `Settings::chat_column_collapsed`, given every frame as the app does.
    column_setting: bool,
    confirm_close_all_ims: bool,
    /// The viewer runs in demo mode (the button never writes the settings).
    demo: bool,
}

impl Harness {
    fn new(style: ChatStyle) -> Harness {
        let frames = Frames::new();
        let icons = crate::ui::icons::Icons::load(&frames.ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.conversation_line(JANE, line("Jane", JANE, ChatKind::Im, "hello from Jane"));
        world.conversation_line(BOB, line("Bob", BOB, ChatKind::Im, "hello from Bob"));
        Harness {
            frames,
            world,
            st: ChatUi {
                style,
                ..ChatUi::default()
            },
            icons,
            emoji: crate::ui::emoji::Emoji::load(),
            contacts: Default::default(),
            contacts_settings: Default::default(),
            gestures: Default::default(),
            actions: Vec::new(),
            show_contacts: false,
            friends_pane: false,
            people: Default::default(),
            friends: Default::default(),
            open: true,
            column_setting: false,
            confirm_close_all_ims: true,
            demo: false,
        }
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> Vec<crate::ui::widgets::elide_tests::Text> {
        self.frame_with(events, |frames, events, body| frames.run(events, body))
    }

    /// One frame's shapes, for what is painted besides texts.
    fn shapes(&mut self) -> Vec<egui::Shape> {
        self.frame_with(Vec::new(), |frames, events, body| frames.shapes(events, body))
    }

    /// One frame of the window, run by `run` (its texts, or its shapes).
    fn frame_with<R>(
        &mut self,
        events: Vec<egui::Event>,
        run: impl FnOnce(&mut Frames, Vec<egui::Event>, &mut dyn FnMut(&mut egui::Ui)) -> R,
    ) -> R {
        let p = crate::theme::Theme::default().palette();
        let pics = HashMap::new();
        let Harness {
            frames,
            world,
            st,
            icons,
            emoji,
            contacts,
            contacts_settings,
            gestures,
            actions,
            show_contacts,
            friends_pane,
            people,
            friends,
            open,
            column_setting,
            confirm_close_all_ims,
            demo,
        } = self;
        // as the app does every frame, and with what the button asked
        st.follow_column_setting(*column_setting);
        let asked = actions.len();
        let radar = crate::world::radar::Radar::default();
        let mut radar_settings = crate::ui::people::RadarSettings::default();
        let voice = HashMap::new();
        let data = crate::ui::people::RadarData {
            radar: &radar,
            settings: &mut radar_settings,
            voice: &voice,
            draw_distance: 64.0,
            second_life: true,
            now: 0.0,
            pics: &pics,
        };
        let out = run(frames, events, &mut |ui| {
            // as the app does before any window
            crate::ui::close_key::begin(ui.ctx());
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
                *show_contacts,
                (*friends_pane).then_some(crate::ui::people::FriendsPane {
                    st: people,
                    data: &data,
                    settings: friends,
                    images: &pics,
                }),
                open,
            ));
            if st.close_all_dialog(ui.ctx(), &p, world) {
                *confirm_close_all_ims = false;
            }
        });
        for action in &actions[asked..] {
            if let ConvAction::ColumnCollapsed(collapsed) = action {
                st.column_collapsed_by_button(column_setting, *collapsed, *demo);
            }
        }
        out
    }

    fn settle(&mut self) -> Vec<crate::ui::widgets::elide_tests::Text> {
        self.frame(Vec::new());
        self.frame(Vec::new());
        self.frame(Vec::new())
    }

    fn rect(&self, id: egui::Id) -> egui::Rect {
        self.frames.ctx.read_response(id).expect("the widget was drawn").rect
    }

    fn click(&mut self, at: egui::Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        self.frame(vec![egui::Event::PointerMoved(at)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]);
    }

    fn hold(&mut self, at: egui::Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        self.frame(vec![egui::Event::PointerMoved(at)]);
        self.frame(vec![button(true)]);
        // past the hold that opens a sheet (`rows::SHEET_HOLD_SECONDS`)
        for _ in 0..72 {
            self.frame(Vec::new());
        }
        self.frame(vec![button(false)]);
    }

    /// A right click at `at`, and the frames that show its menu.
    fn right_click(&mut self, at: egui::Pos2) -> Vec<crate::ui::widgets::elide_tests::Text> {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Default::default(),
        };
        self.frame(vec![egui::Event::PointerMoved(at)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]);
        self.settle()
    }
}

/// The column lists the conversations; a click shows one and gives its
/// field the keyboard, the × of an entry under the pointer closes it.
#[test]
fn the_column_shows_and_closes_conversations() {
    let mut h = Harness::new(ChatStyle::Aurora);
    let texts = h.settle();
    assert!(
        painted(&texts, "hello from Bob").rect.width() > 0.0,
        "the last message under the name"
    );
    let bob = h.rect(entry_id(Pinned::Conversation(BOB)));
    h.click(bob.center());
    h.settle();
    assert_eq!(h.st.selected, Some(BOB));
    let field = egui::Id::unique(("conv_input", Some(BOB)));
    assert!(h.frames.ctx.memory(|m| m.has_focus(field)));
    // back to the nearby chat, then Jane's entry closed from its ×
    let local = h.rect(entry_id(Pinned::Local));
    h.click(local.center());
    assert_eq!(h.st.selected, None);
    let jane = h.rect(entry_id(Pinned::Conversation(JANE)));
    h.frame(vec![egui::Event::PointerMoved(jane.center())]);
    h.frame(Vec::new());
    let close = h.rect(entry_id(Pinned::Conversation(JANE)).with("close"));
    h.click(close.center());
    assert!(
        h.actions.iter().any(|a| matches!(a, ConvAction::Close(id) if *id == JANE)),
        "the × closes the conversation"
    );
    assert_eq!(h.st.selected, None, "without showing it");
}

/// The conversation shown closed from its × in the column: the one below
/// it shows next, the one above at the end of the list, as with Ctrl+W
/// (LLTabContainer::removeTabPanel), not the nearby chat at the top (#4373).
#[test]
fn closing_the_conversation_shown_shows_its_neighbour() {
    let mut h = Harness::new(ChatStyle::Aurora);
    h.settle();
    let order = super::super::sidebar::tab_order(&h.world, &h.st);
    assert_eq!(order.len(), 3, "the nearby chat, then two conversations");
    let (first, last) = (order[1].expect("a conversation"), order[2].expect("a conversation"));
    let close_shown = |h: &mut Harness, id: Uuid| {
        h.st.selected = Some(id);
        h.settle();
        h.actions.clear();
        let entry = h.rect(entry_id(Pinned::Conversation(id)));
        h.frame(vec![egui::Event::PointerMoved(entry.center())]);
        h.frame(Vec::new());
        let close = h.rect(entry_id(Pinned::Conversation(id)).with("close"));
        h.click(close.center());
        assert!(h.actions.iter().any(|a| matches!(a, ConvAction::Close(c) if *c == id)));
    };
    close_shown(&mut h, first);
    assert_eq!(h.st.selected, Some(last), "the one below");
    close_shown(&mut h, last);
    assert_eq!(h.st.selected, Some(first), "the last one: the one above");
}

/// The right-click menu of a message: Quote puts "> text" in the field,
/// which takes the keyboard.
#[test]
fn a_line_is_quoted_from_its_menu() {
    let mut h = Harness::new(ChatStyle::Aurora);
    h.st.selected = Some(JANE);
    let texts = h.settle();
    // the line (the column's sub-line says it too, further left)
    let text = last(&texts, "hello from Jane");
    let button = |pressed| egui::Event::PointerButton {
        pos: text.center(),
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: Default::default(),
    };
    h.frame(vec![egui::Event::PointerMoved(text.center())]);
    h.frame(vec![button(true)]);
    h.frame(vec![button(false)]);
    let texts = h.settle();
    h.click(last(&texts, aurora_i18n::tr!("ui-chat-quote-message")).center());
    h.settle();
    assert_eq!(h.st.draft_mut(Some(JANE)), "> hello from Jane ");
    assert!(h.frames.ctx.memory(|m| m.has_focus(egui::Id::unique(("conv_input", Some(JANE))))));
}

/// A double click on a line selects the word under the pointer, as in the
/// Legacy Viewer's transcript (LLTextEditor::handleDoubleClick); its second
/// click no longer just clears the selection.
#[test]
fn a_double_click_selects_one_word_of_a_line() {
    let mut h = Harness::new(ChatStyle::Aurora);
    h.st.selected = Some(JANE);
    let texts = h.settle();
    let text = last(&texts, "hello from Jane");
    // the middle of "from", the second word of the 15 characters
    let at = egui::pos2(text.left() + text.width() * 8.0 / 15.0, text.center().y);
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    h.frame(vec![egui::Event::PointerMoved(at)]);
    for _ in 0..2 {
        h.frame(vec![button(true)]);
        h.frame(vec![button(false)]);
    }
    h.settle();
    let (start, end) = h.st.selection.1.bounds().expect("a word is selected");
    assert_eq!((start.seq, start.at, end.at), (end.seq, 6, 10), "\"from\" of \"hello from Jane\"");
    // a third click selects the whole paragraph instead of clearing it
    h.frame(vec![button(true)]);
    h.frame(vec![button(false)]);
    h.settle();
    let (start, end) = h.st.selection.1.bounds().expect("the paragraph is selected");
    assert_eq!((start.seq, start.at, end.at), (end.seq, 0, 15), "\"hello from Jane\"");
}

#[test]
fn clearing_the_message_filter_keeps_the_selected_text_and_its_message_in_view() {
    for style in [ChatStyle::Aurora, ChatStyle::Legacy] {
        for method in 0..3 {
            let mut h = Harness::new(style);
            for i in 0..150 {
                let text = if i == 75 {
                    "Needle".into()
                } else {
                    format!("Other message {i:03}")
                };
                h.world.conversation_line(JANE, line("Jane", JANE, ChatKind::Im, &text));
            }
            h.st.selected = Some(JANE);
            h.st.searches.entry(Some(JANE)).or_default().filter = Some("Needle".into());
            let texts = h.settle();
            let at = last(&texts, "Needle").center();
            for _ in 0..2 {
                h.click(at);
            }
            let bounds = h.st.selection.1.bounds().expect("the message's word is selected");
            let field = super::super::find::filter_id(Some(JANE));
            let at = h.rect(if method == 0 { field.with("clear") } else { field }).center();
            h.click(at);
            if method != 0 {
                let modifiers = egui::Modifiers {
                    ctrl: true,
                    command: true,
                    ..Default::default()
                };
                h.frame(vec![
                    egui::Event::Key {
                        key: egui::Key::A,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers,
                    },
                    egui::Event::Key {
                        key: if method == 1 { egui::Key::Delete } else { egui::Key::Backspace },
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
            }
            assert_eq!(h.st.searches[&Some(JANE)].filter.as_deref(), Some(""));
            for _ in 0..3 {
                h.settle();
            }
            assert_eq!(h.st.selection.1.bounds(), Some(bounds), "{style:?}, method={method}");
            let texts = h.settle();
            let rect = last(&texts, "Needle");
            assert!(rect.top() > 0.0 && rect.bottom() < 900.0, "{style:?}, method={method}: {rect:?}");
            assert!(h.frames.ctx.memory(|m| m.has_focus(field)));
        }
    }
}

/// A drag on the head (not the title bar) leaves the window in place.
#[test]
fn the_window_does_not_move_from_its_workspace() {
    let mut h = Harness::new(ChatStyle::Compact);
    h.st.selected = Some(JANE);
    let texts = h.settle();
    let before = last(&texts, "hello from Jane");
    let bob = h.rect(entry_id(Pinned::Conversation(BOB)));
    // the column's background under its entries, then the head's middle
    for from in [
        egui::pos2(bob.center().x, bob.bottom() + 120.0),
        egui::pos2(before.center().x + 120.0, before.top() - 200.0),
    ] {
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        h.frame(vec![egui::Event::PointerMoved(from), button(from, true)]);
        for k in 1..=4 {
            h.frame(vec![egui::Event::PointerMoved(from + egui::vec2(30.0, 20.0) * k as f32)]);
        }
        h.frame(vec![button(from + egui::vec2(120.0, 80.0), false)]);
    }
    let texts = h.settle();
    assert_eq!(last(&texts, "hello from Jane"), before, "the window stayed in place");
}

/// On macOS Option+Left/Right stay in the composer for word movement;
/// Option+Up/Down keep cycling as before.
#[test]
fn option_left_right_stay_in_the_composer_on_mac() {
    if !cfg!(target_os = "macos") {
        return;
    }
    let mut h = Harness::new(ChatStyle::Legacy);
    h.st.conv_focus_request = true;
    h.st.draft_mut(None).push_str("Aurora Viewer");
    h.settle();
    let field = egui::Id::unique(("conv_input", None::<Uuid>));
    let ctx = h.frames.ctx.clone();
    let caret = move || {
        egui::TextEdit::load_state(&ctx, field)
            .and_then(|state| state.cursor.char_range())
            .map(|range| (range.secondary.index.0, range.primary.index.0))
    };
    assert_eq!(caret(), Some((13, 13)), "the caret starts at the end");
    h.frame(key(egui::Key::ArrowLeft, egui::Modifiers::ALT));
    h.settle();
    assert_eq!(caret(), Some((7, 7)), "Option+Left moves one word back");
    h.frame(key(egui::Key::ArrowRight, egui::Modifiers::ALT));
    h.settle();
    assert_eq!(caret(), Some((13, 13)), "Option+Right moves one word on");
    assert_eq!(h.st.selected, None, "Option+Left/Right do not cycle");
    let order = super::super::keys::legacy_order(&h.world, &h.st);
    let (first, last) = (order[1], order[2]);
    h.frame(key(egui::Key::ArrowDown, egui::Modifiers::ALT));
    h.settle();
    assert_eq!(h.st.selected, first, "Option+Down still cycles");
    h.frame(key(egui::Key::ArrowUp, egui::Modifiers::ALT));
    h.settle();
    assert_eq!(h.st.selected, None, "Option+Up still cycles");
    h.frame(key(egui::Key::ArrowDown, egui::Modifiers::ALT));
    h.frame(key(egui::Key::ArrowDown, egui::Modifiers::ALT));
    h.settle();
    assert_eq!(h.st.selected, last, "Option+Down still goes round");
}

/// Narrow, the column is a rail of pictures: no search field, no names.
#[test]
fn a_narrow_window_has_a_rail() {
    let mut h = Harness::new(ChatStyle::Aurora);
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(460.0, 420.0));
    let texts = h.settle();
    let entry = h.rect(entry_id(Pinned::Conversation(BOB)));
    assert!(entry.width() <= super::super::sidebar::RAIL, "{entry:?}");
    assert!(texts.iter().all(|t| t.source != "hello from Bob"), "no sub-line in the rail");
}

/// How the column marks an unread conversation (Preferences › Chat ›
/// Unread conversations in the list): a tick against its left edge, a
/// grey pulse behind the entry with no edge, or a grey glow round
/// its picture, only the one chosen, wide and in the rail.
#[test]
fn an_unread_conversation_wears_the_chosen_mark() {
    use crate::settings::UnreadMark;
    let p = crate::theme::Theme::default().palette();
    for rail in [false, true] {
        for mark in [UnreadMark::Tick, UnreadMark::Pulse, UnreadMark::Glow] {
            let mut h = Harness::new(ChatStyle::Aurora);
            h.st.unread_mark = mark;
            // Bob's messages unread, the nearby chat shown
            h.world.social.session_mut(BOB).unread = 2;
            if rail {
                crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(460.0, 420.0));
            }
            h.settle();
            assert_eq!(shows_rail(&h), rail);
            let shapes = h.shapes();
            let bob = h.rect(entry_id(Pinned::Conversation(BOB)));
            let rects = || {
                shapes.iter().filter_map(|s| match s {
                    egui::Shape::Rect(r) => Some(r),
                    _ => None,
                })
            };
            let tick = rects().any(|r| r.fill == p.ink && r.rect.right() < bob.left() && (r.rect.center().y - bob.center().y).abs() < 1.0);
            // the flash off (the harness's default): the rest, still
            let pulse = rects().any(|r| r.rect == bob && r.fill == p.ink.gamma_multiply(super::super::sidebar::PULSE_REST));
            let edge = rects().any(|r| r.rect == bob && r.stroke.width > 0.0);
            let glow = rects().any(|r| r.blur_width > 0.0 && bob.contains(r.rect.center()) && r.rect.width() < bob.height() * 2.0);
            let case = format!("rail={rail} {mark:?}");
            assert_eq!(tick, mark == UnreadMark::Tick, "{case}: the tick");
            assert_eq!(pulse, mark == UnreadMark::Pulse, "{case}: the pulse");
            assert!(!edge, "{case}: no box round the entry");
            assert_eq!(glow, mark == UnreadMark::Glow, "{case}: the glow");
        }
    }
}

/// A key pressed and released (a key egui still holds down comes back as
/// a repeat).
fn key(key: egui::Key, modifiers: egui::Modifiers) -> Vec<egui::Event> {
    [true, false]
        .map(|pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        })
        .to_vec()
}

/// Ctrl+Tab and Ctrl+Shift+Tab go round the conversations with the keyboard
/// in the window, the field of the one shown taking it; Ctrl+W closes the
/// one shown and shows the next, then on the nearby chat closes the window
/// (#651), in both styles of the list.
#[test]
fn the_keyboard_goes_round_the_conversations_and_closes_them() {
    for style in [ChatStyle::Legacy, ChatStyle::Aurora] {
        let mut h = Harness::new(style);
        h.st.conv_focus_request = true;
        h.st.draft_mut(None).push_str("draft");
        h.settle();
        let order = if style.workspace() {
            super::super::sidebar::tab_order(&h.world, &h.st)
        } else {
            super::super::keys::legacy_order(&h.world, &h.st)
        };
        assert_eq!(order.len(), 3, "{style:?}: the nearby chat, Jane and Bob");
        let (first, last) = (order[1], order[2]);
        let field = |tab| egui::Id::unique(("conv_input", tab));
        let ctrl = egui::Modifiers::CTRL;
        h.frame(key(egui::Key::Tab, ctrl));
        h.settle();
        assert_eq!(h.st.selected, first, "{style:?}");
        assert_eq!(h.st.draft_mut(None), "draft", "{style:?}: Ctrl+Tab types no tab");
        assert!(
            h.frames.ctx.memory(|m| m.has_focus(field(first))),
            "{style:?}: its field has the keyboard"
        );
        h.frame(key(egui::Key::Tab, ctrl | egui::Modifiers::SHIFT));
        h.settle();
        assert_eq!(h.st.selected, None, "{style:?}");
        // round the list
        h.frame(key(egui::Key::Tab, ctrl | egui::Modifiers::SHIFT));
        h.settle();
        assert_eq!(h.st.selected, last, "{style:?}");
        // the keyboard elsewhere: the camera's keys
        h.frames.ctx.memory_mut(|m| m.surrender_focus(field(last)));
        h.frame(key(egui::Key::Tab, ctrl));
        h.settle();
        assert_eq!(h.st.selected, last, "{style:?}");
        // Ctrl+W: the conversation shown, the one above it shown next (it was the last)
        h.frame(key(egui::Key::W, egui::Modifiers::COMMAND));
        h.settle();
        let closed = last.expect("a conversation");
        assert!(
            h.actions.iter().any(|a| matches!(a, ConvAction::Close(id) if *id == closed)),
            "{style:?}"
        );
        assert_eq!(h.st.selected, first, "{style:?}");
        assert!(h.open, "{style:?}");
        // on the nearby chat, the window
        h.st.selected = None;
        h.settle();
        h.actions.clear();
        h.frame(key(egui::Key::W, egui::Modifiers::COMMAND));
        assert!(!h.open, "{style:?}");
        assert!(!h.actions.iter().any(|a| matches!(a, ConvAction::Close(_))), "{style:?}");
    }
}

/// Ctrl+W with the emoji or GIF picker open: the next conversation shows
/// with the pickers closed from the pass of the key on, not one pass with
/// the other conversation's picker (#4867), in both styles of the list.
#[test]
fn closing_a_conversation_with_ctrl_w_closes_its_picker() {
    for style in [ChatStyle::Legacy, ChatStyle::Aurora] {
        for gif in [false, true] {
            let mut h = Harness::new(style);
            h.st.gifs.demo = true;
            h.settle();
            let order = if style.workspace() {
                super::super::sidebar::tab_order(&h.world, &h.st)
            } else {
                super::super::keys::legacy_order(&h.world, &h.st)
            };
            let last = order[2];
            h.st.select_tab(last);
            h.st.conv_focus_request = true;
            h.settle();
            if gif {
                h.st.gif_open = true;
            } else {
                h.st.emoji_open = true;
            }
            h.settle();
            assert!(h.st.emoji_open || h.st.gif_open, "{style:?} gif {gif}: open");
            h.frame(key(egui::Key::W, egui::Modifiers::COMMAND));
            assert_ne!(h.st.selected, last, "{style:?} gif {gif}: the next one shown");
            assert!(
                !h.st.emoji_open && !h.st.gif_open,
                "{style:?} gif {gif}: closed on the pass of the key"
            );
        }
    }
}

/// Ctrl+W on the last conversation of the window, with the nearby chat torn
/// off into its own window and put away: that window stays put away, and
/// its unread lines stay unread (the window never shows the nearby chat for
/// a pass, #6327), in both styles of the list.
#[test]
fn closing_the_last_conversation_keeps_a_hidden_nearby_chat_unread() {
    for style in [ChatStyle::Legacy, ChatStyle::Aurora] {
        let mut h = Harness::new(style);
        h.st.close_im(&mut h.world, BOB);
        h.st.popped.pop_out(None, false, false, false);
        assert!(h.st.popped.set_hidden(None, true), "{style:?}: the nearby chat put away");
        h.world.chat_unread = 2;
        h.world.chat_badge = 2;
        h.st.select_tab(Some(JANE));
        h.st.conv_focus_request = true;
        h.settle();
        assert_eq!(h.st.selected, Some(JANE), "{style:?}");
        assert_eq!(h.world.chat_unread, 2, "{style:?}: unread before the close");
        h.frame(key(egui::Key::W, egui::Modifiers::COMMAND));
        assert!(
            h.actions.iter().any(|a| matches!(a, ConvAction::Close(id) if *id == JANE)),
            "{style:?}: Ctrl+W closes Jane's conversation"
        );
        // as the app does with the action
        h.st.close_im(&mut h.world, JANE);
        h.settle();
        assert_eq!(h.world.chat_unread, 2, "{style:?}: the nearby lines stay unread");
        assert_eq!(h.world.chat_badge, 2, "{style:?}: the nearby badge stays");
        assert!(!h.st.popped.shown(None), "{style:?}: the nearby chat stays put away");
    }
}

/// The kinds of the column's sections.
#[test]
fn sessions_fall_in_their_sections() {
    let h = Harness::new(ChatStyle::Aurora);
    assert_eq!(super::super::sidebar::kind(&h.world, &JANE), Kind::Private);
}

/// A contact set shown apart takes its members' private conversations into
/// a section of its own, named after it, above the private messages
/// (#1104): the keyboard follows it, and a drag does not leave it.
#[test]
fn a_set_shown_apart_has_its_own_section() {
    use super::super::sidebar::{Section, section, tab_order};
    let mut h = Harness::new(ChatStyle::Aurora);
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(960.0, 650.0));
    h.world.contact_sets.add_set("Besties");
    h.world.contact_sets.add_to_set(&[BOB], "Besties", |_| true);
    let texts = h.settle();
    assert_eq!(tab_order(&h.world, &h.st), [None, Some(JANE), Some(BOB)], "off: with the others");
    assert!(texts.iter().all(|t| t.source != aurora_i18n::upper("Besties")));
    h.world.contact_sets.set_separate_chats("Besties", true);
    let texts = h.settle();
    assert_eq!(section(&h.world, &BOB), Section::Set(0));
    assert_eq!(tab_order(&h.world, &h.st), [None, Some(BOB), Some(JANE)]);
    let head = painted(&texts, &aurora_i18n::upper("Besties")).rect;
    let private = painted(&texts, &aurora_i18n::upper(aurora_i18n::tr!("ui-chat-section-private"))).rect;
    let (bob, jane) = (h.conversation_rect(BOB), h.conversation_rect(JANE));
    assert!(head.center().y < bob.center().y, "{head:?} {bob:?}");
    assert!(bob.center().y < private.center().y && private.center().y < jane.center().y);
    let original = h.st.reorder.sessions(&h.world);
    h.drag_conversation(bob.center(), jane.center(), Harness::drop_at(jane.center()));
    assert_eq!(h.st.reorder.sessions(&h.world), original, "no move out of the set's section");
}

impl Harness {
    fn conversation_rect(&mut self, id: Uuid) -> egui::Rect {
        let texts = self.settle();
        if self.st.style.workspace() {
            self.rect(entry_id(Pinned::Conversation(id)))
        } else {
            painted(&texts, &self.world.session_title(&id)).rect
        }
    }

    fn drag_conversation(&mut self, from: egui::Pos2, to: egui::Pos2, end: Vec<egui::Event>) {
        self.frame(vec![egui::Event::PointerMoved(from)]);
        self.frame(vec![egui::Event::PointerButton {
            pos: from,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        }]);
        for t in [0.3, 0.6, 1.0] {
            self.frame(vec![egui::Event::PointerMoved(from.lerp(to, t))]);
        }
        self.frame(end);
    }

    fn drop_at(at: egui::Pos2) -> Vec<egui::Event> {
        vec![egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        }]
    }
}

#[test]
fn conversation_drag_reorders_every_style_without_switching_or_changing_sessions() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact, ChatStyle::Bubbles, ChatStyle::Legacy] {
        let mut h = Harness::new(style);
        // The older tabs have automatic widget ids: locate their painted
        // names, which must be distinct rather than two unresolved "…".
        h.world.social.names.insert(JANE, "Jane".into());
        h.world.social.names.insert(BOB, "Bob".into());
        h.st.selected = Some(BOB);
        *h.st.draft_mut(Some(BOB)) = "unfinished".into();
        let jane = h.conversation_rect(JANE).center();
        let bob = h.conversation_rect(BOB).center() + egui::vec2(0.0, 5.0);
        h.drag_conversation(jane, bob, Harness::drop_at(bob));
        let bob = h.conversation_rect(BOB);
        let jane = h.conversation_rect(JANE);
        assert!(bob.center().y < jane.center().y, "{style:?}: Bob is now first");
        assert_eq!(h.st.selected, Some(BOB));
        assert_eq!(h.st.draft_mut(Some(BOB)), "unfinished");
        assert_eq!(h.world.social.ims.iter().map(|s| s.other).collect::<Vec<_>>(), [JANE, BOB]);
        assert!(h.actions.is_empty(), "ordering sends no network action");
        // Switching presentation keeps the same order.
        h.st.style = if style.workspace() { ChatStyle::Legacy } else { ChatStyle::Aurora };
        let bob = h.conversation_rect(BOB);
        let jane = h.conversation_rect(JANE);
        assert!(
            bob.center().y < jane.center().y,
            "{style:?} to {:?}: Bob {bob:?}, Jane {jane:?}, order {:?}",
            h.st.style,
            h.st.reorder.sessions(&h.world)
        );
    }
}

#[test]
fn conversation_drag_stays_in_its_category_and_keeps_pinned_entries() {
    const GROUP: Uuid = Uuid::from_u128(0xC0);
    const GROUP2: Uuid = Uuid::from_u128(0xC1);
    const CONFERENCE: Uuid = Uuid::from_u128(0xC2);
    let mut h = Harness::new(ChatStyle::Aurora);
    h.show_contacts = true;
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(960.0, 650.0));
    for (id, group) in [(GROUP, true), (GROUP2, true), (CONFERENCE, false)] {
        let mut info = crate::world::groups::SessionInfo::default();
        info.group = group;
        info.name = id.to_string();
        h.world.groups.sessions.insert(id, info);
        h.world.conversation_line(id, line("Jane", JANE, ChatKind::Im, "test"));
    }
    h.settle();
    let original = h.st.reorder.sessions(&h.world);
    for (source, target) in [(JANE, GROUP), (GROUP, JANE), (GROUP, CONFERENCE)] {
        let from = h.conversation_rect(source).center();
        let to = h.conversation_rect(target).center();
        h.drag_conversation(from, to, Harness::drop_at(to));
        assert_eq!(h.st.reorder.sessions(&h.world), original, "no cross-category move");
    }
    for pinned in [Pinned::Contacts, Pinned::Local] {
        h.settle();
        let from = h.conversation_rect(JANE).center();
        let to = h.rect(entry_id(pinned)).center();
        h.drag_conversation(from, to, Harness::drop_at(to));
        assert_eq!(h.st.reorder.sessions(&h.world), original);
        let to = h.conversation_rect(BOB).center();
        h.drag_conversation(h.rect(entry_id(pinned)).center(), to, Harness::drop_at(to));
        assert_eq!(h.st.reorder.sessions(&h.world), original, "pinned entries cannot start a move");
    }
    let from = h.conversation_rect(GROUP2).center();
    let to = h.conversation_rect(GROUP).center() - egui::vec2(0.0, 5.0);
    h.drag_conversation(from, to, Harness::drop_at(to));
    assert!(h.conversation_rect(GROUP2).center().y < h.conversation_rect(GROUP).center().y);
}

#[test]
fn conversation_drag_pops_out_outside_cancels_with_escape_and_works_in_the_rail() {
    let mut h = Harness::new(ChatStyle::Compact);
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(460.0, 500.0));
    let original = [JANE, BOB];
    let ids = |h: &Harness| h.st.reorder.sessions(&h.world).into_iter().map(|(id, _)| id).collect::<Vec<_>>();
    // dropped outside the window: in its own window there, the order kept
    let from = h.conversation_rect(JANE).center();
    let outside = egui::pos2(1000.0, 700.0);
    h.drag_conversation(from, outside, Harness::drop_at(outside));
    h.settle();
    assert_eq!(ids(&h), original);
    assert!(h.st.popped.contains(Some(JANE)), "the rail's entry popped out");
    h.st.popped.remove(Some(JANE));
    h.settle();
    let from = h.conversation_rect(JANE).center();
    let to = h.conversation_rect(BOB).center() + egui::vec2(0.0, 5.0);
    h.drag_conversation(
        from,
        to,
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }],
    );
    h.frame(Harness::drop_at(to));
    assert_eq!(ids(&h), original);
    let from = h.conversation_rect(JANE).center();
    let to = h.conversation_rect(BOB).center() + egui::vec2(0.0, 5.0);
    h.drag_conversation(from, to, Harness::drop_at(to));
    assert_eq!(ids(&h), [BOB, JANE]);
}

#[test]
fn conversation_order_survives_filtering_messages_and_new_or_closed_sessions() {
    let mut h = Harness::new(ChatStyle::Aurora);
    let from = h.conversation_rect(JANE).center();
    let to = h.conversation_rect(BOB).center() + egui::vec2(0.0, 5.0);
    h.drag_conversation(from, to, Harness::drop_at(to));
    h.st.side_filter = "no matching conversation".into();
    h.settle();
    h.world.conversation_line(JANE, line("Jane", JANE, ChatKind::Im, "another message"));
    const NEW: Uuid = Uuid::from_u128(0xD);
    h.world.conversation_line(NEW, line("New", NEW, ChatKind::Im, "new session"));
    h.st.side_filter.clear();
    h.settle();
    assert_eq!(
        h.st.reorder.sessions(&h.world).into_iter().map(|(id, _)| id).collect::<Vec<_>>(),
        [BOB, JANE, NEW]
    );
    h.world.social.ims.retain(|s| s.other != BOB);
    h.st.forget(BOB);
    h.settle();
    h.world.conversation_line(BOB, line("Bob", BOB, ChatKind::Im, "reopened"));
    h.settle();
    assert_eq!(
        h.st.reorder.sessions(&h.world).into_iter().map(|(id, _)| id).collect::<Vec<_>>(),
        [JANE, NEW, BOB]
    );
}

#[test]
fn conversation_drag_tolerates_small_click_movements_and_a_disappearing_source() {
    let mut h = Harness::new(ChatStyle::Aurora);
    let from = h.conversation_rect(JANE).center();
    let to = from + egui::vec2(2.0, 1.0);
    h.drag_conversation(from, to, Harness::drop_at(to));
    assert_eq!(h.st.selected, Some(JANE), "a small movement is still a click");
    assert_eq!(
        h.st.reorder.sessions(&h.world).iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        [JANE, BOB]
    );
    let from = h.conversation_rect(JANE).center();
    let to = h.conversation_rect(BOB).center() + egui::vec2(0.0, 5.0);
    h.drag_conversation(from, to, Vec::new());
    h.world.social.ims.retain(|s| s.other != JANE);
    h.frame(Vec::new());
    h.frame(Harness::drop_at(to));
    assert_eq!(h.st.reorder.sessions(&h.world).iter().map(|(id, _)| *id).collect::<Vec<_>>(), [BOB]);
}

#[test]
fn conversation_drag_scrolls_to_conversations_below_the_viewport() {
    let mut h = Harness::new(ChatStyle::Aurora);
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(700.0, 400.0));
    for n in 0..20 {
        let id = Uuid::from_u128(0x100 + n);
        h.world.conversation_line(id, line("Other", id, ChatKind::Im, "test"));
    }
    let from = h.conversation_rect(JANE).center();
    let before = h.rect(entry_id(Pinned::Conversation(BOB))).top();
    let last_visible = |h: &Harness| {
        h.world
            .social
            .ims
            .iter()
            .filter_map(|s| {
                let r = h.frames.ctx.read_response(entry_id(Pinned::Conversation(s.other)))?.interact_rect;
                (r.height() > 3.0).then_some(r)
            })
            .max_by(|a, b| a.bottom().total_cmp(&b.bottom()))
            .expect("a visible entry")
    };
    let last = last_visible(&h);
    let edge = egui::pos2(last.center().x, last.bottom() - 2.0);
    h.drag_conversation(from, edge, Vec::new());
    for _ in 0..90 {
        h.frame(Vec::new());
    }
    assert!(
        h.rect(entry_id(Pinned::Conversation(BOB))).top() < before - 100.0,
        "the list scrolled while held"
    );
    let target = last_visible(&h).center();
    h.frame(vec![egui::Event::PointerMoved(target)]);
    h.frame(Harness::drop_at(target));
    let order = h.st.reorder.sessions(&h.world);
    assert!(
        order.iter().position(|(id, _)| *id == JANE).unwrap() > 3,
        "the first conversation moved beyond the initial viewport"
    );
}

/// Dropped outside the Conversations window, an entry's conversation opens
/// in its own window where the entry was let go, its top left corner where
/// the ghost's was (#910), in the workspace and the tabs.
#[test]
fn an_entry_dropped_outside_opens_its_window_where_it_was_let_go() {
    for style in [ChatStyle::Aurora, ChatStyle::Legacy] {
        let mut h = Harness::new(style);
        h.world.social.names.insert(JANE, "Jane".into());
        h.world.social.names.insert(BOB, "Bob".into());
        crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(500.0, 40.0), egui::vec2(700.0, 500.0));
        h.settle();
        let jane = h.conversation_rect(JANE);
        let from = jane.center();
        let to = egui::pos2(160.0, 300.0);
        h.drag_conversation(from, to, Vec::new());
        let ghost = h
            .frames
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("conversation_drag_ghost")))
            .expect("the ghost is drawn while held");
        assert!(ghost.contains(to), "{style:?}: under the pointer");
        // where the entry was taken
        if style.workspace() {
            assert!((ghost.min - (to - (from - jane.min))).length() < 1.0, "{style:?}: {ghost:?}");
        }
        h.frame(Harness::drop_at(to));
        h.settle();
        assert!(h.st.popped.contains(Some(JANE)), "{style:?}");
        assert_eq!(
            h.st.reorder.sessions(&h.world).iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            [JANE, BOB],
            "{style:?}: the order is kept"
        );
        let window = h
            .frames
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique(super::super::popout::floater_id(Some(JANE)).as_str())))
            .expect("its window is drawn");
        assert!(
            (window.min - ghost.min).length() < 2.0,
            "{style:?}: the window at {:?}, the ghost was at {:?}",
            window.min,
            ghost.min
        );
        assert!(h.actions.is_empty(), "{style:?}: no network action");
    }
}

/// A drop in the window but off the list (the messages) changes nothing.
#[test]
fn a_drop_in_the_window_off_the_list_does_nothing() {
    let mut h = Harness::new(ChatStyle::Aurora);
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(300.0, 40.0), egui::vec2(800.0, 560.0));
    h.settle();
    let from = h.conversation_rect(JANE).center();
    let messages = egui::pos2(800.0, 300.0);
    h.drag_conversation(from, messages, Harness::drop_at(messages));
    h.settle();
    assert!(!h.st.popped.contains(Some(JANE)));
    assert_eq!(
        h.st.reorder.sessions(&h.world).iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        [JANE, BOB]
    );
}

/// A long name in the field's placeholder stays on one line and ends with
/// "…", in the workspace's field and the Legacy style's (human report of
/// 2026-11-15: "Write to Ødesså Drækåvik (OdessaDraekavik)" took two lines).
#[test]
fn a_long_name_in_the_placeholder_stays_on_one_line() {
    let name = "Ødesså Drækåvik Ødesså Drækåvik (OdessaDraekavik.Resident)";
    for style in [ChatStyle::Aurora, ChatStyle::Legacy] {
        let mut h = Harness::new(style);
        crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(520.0, 420.0));
        h.world.social.names.insert(JANE, name.into());
        h.st.select_tab(Some(JANE));
        let texts = h.settle();
        let hint = if style.workspace() {
            aurora_i18n::tr!("ui-chat-write-to", name = h.world.session_title(&JANE))
        } else {
            aurora_i18n::tr!("ui-chat-at", value0 = h.world.session_title(&JANE))
        };
        let long = painted(&texts, &hint);
        assert!(long.cut && long.shown.ends_with('…'), "{style:?}: shown as {:?}", long.shown);
        let long = long.rect;
        // a short one is left whole, and the long one is as tall: one line
        h.world.social.names.insert(JANE, "Jane".into());
        let texts = h.settle();
        let hint = if style.workspace() {
            aurora_i18n::tr!("ui-chat-write-to", name = h.world.session_title(&JANE))
        } else {
            aurora_i18n::tr!("ui-chat-at", value0 = h.world.session_title(&JANE))
        };
        let short = painted(&texts, &hint);
        assert!(!short.cut, "{style:?}");
        assert!(
            (long.height() - short.rect.height()).abs() < 0.5,
            "{style:?}: {:?} vs {:?}",
            long,
            short.rect
        );
    }
}

/// While an entry is carried over its new place, the entries between slide
/// out of its way (their places, which keep the pointer, stay); Escape
/// slides them back and moves nothing. Let go, the entry glides from where
/// it was dropped into its place, and the others from where they were
/// drawn: nothing snaps (human report of 2026-11-15).
#[test]
fn the_entries_make_way_and_the_dropped_one_glides_into_place() {
    let mut h = Harness::new(ChatStyle::Aurora);
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(300.0, 40.0), egui::vec2(800.0, 560.0));
    h.settle();
    let jane = h.conversation_rect(JANE);
    let bob = h.conversation_rect(BOB);
    let order = |h: &Harness| h.st.reorder.sessions(&h.world).iter().map(|(id, _)| *id).collect::<Vec<_>>();
    // Bob taken up above Jane, held there
    let to = egui::pos2(jane.center().x + 12.0, jane.top() + 6.0);
    h.drag_conversation(bob.center(), to, Vec::new());
    for _ in 0..20 {
        h.frame(Vec::new());
    }
    let slid = h.st.reorder.offset_of(JANE);
    assert!(
        (slid.y - (bob.top() - jane.top())).abs() < 1.0,
        "Jane slid down by a whole entry, to Bob's place: {slid:?}"
    );
    assert_eq!(h.rect(entry_id(Pinned::Conversation(JANE))), jane, "her place keeps the pointer");
    h.frame(key(egui::Key::Escape, egui::Modifiers::NONE));
    // Bob, carried, glides home from his card instead of snapping there
    let home = h.st.reorder.offset_of(BOB);
    assert!(home.y.abs() > 4.0, "Bob starts where his card was: {home:?}");
    h.frame(Vec::new());
    assert!(h.st.reorder.offset_of(BOB).y.abs() < home.y.abs(), "and eases home");
    for _ in 0..20 {
        h.frame(Vec::new());
    }
    assert_eq!(h.st.reorder.offset_of(JANE), egui::Vec2::ZERO, "she slid back");
    assert_eq!(h.st.reorder.offset_of(BOB), egui::Vec2::ZERO, "he is home");
    h.frame(Harness::drop_at(jane.center()));
    h.settle();
    assert_eq!(order(&h), [JANE, BOB]);
    // the same carry, let go this time
    h.drag_conversation(bob.center(), to, Vec::new());
    for _ in 0..20 {
        h.frame(Vec::new());
    }
    h.frame(Harness::drop_at(to));
    h.frame(Vec::new());
    assert_eq!(order(&h), [BOB, JANE]);
    // laid out in the new order, Bob still stands where his card was let go
    let card = to - (bob.center() - bob.min);
    // (his new place is Jane's old one)
    let place = jane;
    let first = h.st.reorder.offset_of(BOB);
    assert!(
        ((place.min + first) - card).length() < 1.5,
        "Bob starts at his card: {:?} vs {card:?}",
        place.min + first
    );
    assert!(first.length() > 5.0, "a real glide, not a snap");
    assert!(h.st.reorder.offset_of(JANE).length() < 1.0, "Jane was already at her new place");
    let mut last = first.length();
    for _ in 0..40 {
        h.frame(Vec::new());
        let now = h.st.reorder.offset_of(BOB).length();
        assert!(now <= last + 0.01, "it only moves toward its place");
        last = now;
    }
    assert_eq!(h.st.reorder.offset_of(BOB), egui::Vec2::ZERO, "landed");
}

/// The photo mode hides the chat's windows and leaves them open: what they
/// hold is out of sight meanwhile, so a message there is news.
#[test]
fn a_conversation_the_photo_mode_hides_is_not_in_sight() {
    for style in [ChatStyle::Aurora, ChatStyle::Legacy] {
        let mut h = Harness::new(style);
        crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(500.0, 40.0), egui::vec2(700.0, 500.0));
        h.st.selected = Some(JANE);
        h.settle();
        let ctx = h.frames.ctx.clone();
        let in_sight = |h: &Harness, main_open, drawn| super::super::conversations_in_sight(&ctx, &h.st, main_open, drawn);
        assert_eq!(in_sight(&h, true, true), [Some(JANE)], "{style:?}");
        assert!(in_sight(&h, true, false).is_empty(), "{style:?}: Conversations left open");
        // the nearby chat in a window of its own
        h.st.popped.pop_out(None, false, false, false);
        h.settle();
        assert_eq!(in_sight(&h, false, true), [None], "{style:?}");
        assert!(in_sight(&h, false, false).is_empty(), "{style:?}: a window of its own left open");
    }
}

/// A message told while the photo mode hid its conversation is read on the
/// frame the window shows it again: with the read entries put away between
/// the window and the notices, as `App::draw_ui` does, no card starts.
#[test]
fn a_message_shown_again_as_the_photo_mode_ends_starts_no_card() {
    use crate::ui::notification_center::{CenterUi, Moment, update};
    let mut h = Harness::new(ChatStyle::Aurora);
    h.st.selected = Some(JANE);
    h.settle();
    h.world.conversation_line(JANE, line("Jane", JANE, ChatKind::Im, "are you there?"));
    let message = crate::ui_sound::ImMessage {
        kind: crate::ui_sound::ImKind::Private,
        session: JANE,
        new_session: false,
        mention: false,
    };
    h.world.notify_message(&message, false);
    // (as a message received is; the harness's line counts none)
    let jane = h.world.social.ims.iter_mut().find(|s| s.other == JANE);
    jane.expect("the conversation").unread = 1;
    let cards = |h: &Harness| {
        let mut center = CenterUi::default();
        update(&h.world.notifications, &mut center, Moment::default(), 30.0);
        center.peek.len()
    };
    h.world.acknowledge_read_messages();
    assert_eq!(cards(&h), 1, "news while the window is hidden");
    h.frame(Vec::new());
    h.world.acknowledge_read_messages();
    assert_eq!(cards(&h), 0, "read in the window that shows again");
}

/// The nearby chat drags out of the window into its own (#910); the chat
/// island's button then shows and hides that window alone.
#[test]
fn the_nearby_chat_drags_out_and_its_button_shows_and_hides_it() {
    for style in [ChatStyle::Aurora, ChatStyle::Legacy] {
        let mut h = Harness::new(style);
        crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(500.0, 40.0), egui::vec2(700.0, 500.0));
        h.settle();
        let local = if style.workspace() {
            h.rect(entry_id(Pinned::Local))
        } else {
            let texts = h.settle();
            painted(&texts, aurora_i18n::tr!("common-nearby-chat")).rect
        };
        let to = egui::pos2(160.0, 300.0);
        h.drag_conversation(local.center(), to, Harness::drop_at(to));
        h.settle();
        assert!(h.st.nearby_apart(), "{style:?}");
        assert!(h.st.nearby_window_shown(&h.frames.ctx), "{style:?}");
        let ctx = h.frames.ctx.clone();
        let in_sight = |h: &Harness| super::super::conversations_in_sight(&ctx, &h.st, false, true).contains(&None);
        assert!(in_sight(&h), "{style:?}");
        // put away: the window is not drawn, the nearby chat out of sight
        h.st.toggle_nearby_window(&ctx);
        h.settle();
        assert!(!h.st.nearby_window_shown(&ctx) && h.st.nearby_apart(), "{style:?}");
        assert!(!in_sight(&h), "{style:?}");
        let window = egui::Id::unique(super::super::popout::floater_id(None).as_str());
        let drawn = |h: &Harness| {
            h.frames
                .ctx
                .memory(|m| m.areas().visible_last_frame(&egui::LayerId::new(egui::Order::Middle, window)))
        };
        assert!(!drawn(&h), "{style:?}");
        // shown back
        h.st.toggle_nearby_window(&ctx);
        h.settle();
        assert!(h.st.nearby_window_shown(&ctx) && drawn(&h), "{style:?}");
        // the nearby chat cannot move among the conversations
        assert_eq!(
            h.st.reorder.sessions(&h.world).iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            [JANE, BOB],
            "{style:?}"
        );
    }
}

#[test]
fn conversation_reorder_demo_drags_out_of_the_window() {
    for (demo, popped) in [
        (super::super::ReorderDemo::Out, Some(JANE)),
        (super::super::ReorderDemo::Nearby, None),
    ] {
        let mut h = Harness::new(ChatStyle::Aurora);
        h.st.demo_reorder = Some(demo);
        crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(500.0, 60.0), egui::vec2(700.0, 560.0));
        h.settle();
        for frame in 700..=760 {
            let events = super::super::reorder::demo_events(&h.frames.ctx, frame);
            h.frame(events);
        }
        h.settle();
        assert!(h.st.popped.contains(popped), "{demo:?}");
    }
}

#[test]
fn conversation_reorder_demo_uses_the_current_window_position() {
    let mut h = Harness::new(ChatStyle::Aurora);
    h.st.demo_reorder = Some(super::super::ReorderDemo::Drop);
    h.settle();
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(100.0, 60.0), egui::vec2(800.0, 560.0));
    h.settle();
    for frame in 700..=760 {
        let events = super::super::reorder::demo_events(&h.frames.ctx, frame);
        h.frame(events);
    }
    h.settle();
    assert!(h.rect(entry_id(Pinned::Conversation(BOB))).top() < h.rect(entry_id(Pinned::Conversation(JANE))).top());
    assert_eq!(
        h.st.selected, None,
        "the synthetic drag does not select text or change conversations"
    );
}

/// An entry says who types before its last message.
#[test]
fn an_entry_says_who_types() {
    let mut h = Harness::new(ChatStyle::Aurora);
    h.world.social.set_typing(BOB, true);
    let texts = h.settle();
    let typing = aurora_i18n::tr!("ui-chat-sub-typing");
    assert!(texts.iter().any(|t| t.source == typing), "Bob's entry says he types");
    assert!(texts.iter().all(|t| t.source != "hello from Bob"));
}

/// In the window of tabs, the tab of a resident typing to us says so, and
/// says their name again once they stop.
#[test]
fn a_tab_says_who_types() {
    for style in [ChatStyle::Bubbles, ChatStyle::Legacy] {
        let mut h = Harness::new(style);
        let name = h.world.session_title(&BOB);
        let typing = super::super::typing::text(&[h.world.social.display_name_of(&BOB)]).expect("one name");
        h.world.social.set_typing(BOB, true);
        let texts = h.settle();
        assert!(texts.iter().any(|t| t.source == typing), "{style:?}: Bob's tab says he types");
        h.world.social.set_typing(BOB, false);
        let texts = h.settle();
        assert!(texts.iter().all(|t| t.source != typing), "{style:?}");
        assert!(texts.iter().any(|t| t.source == name), "{style:?}: Bob's tab names him again");
    }
}

/// The head of a resident's conversation offers them a teleport, and its ×
/// at the right edge closes the conversation; in the window of tabs too.
/// The nearby chat has no ×.
#[test]
fn the_head_offers_a_teleport_and_closes_the_conversation() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact, ChatStyle::Bubbles, ChatStyle::Legacy] {
        let mut h = Harness::new(style);
        crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(100.0, 60.0), egui::vec2(800.0, 560.0));
        h.settle();
        let id = |icon: &str| {
            if style.workspace() {
                super::super::sidebar::control_id(&format!("head-{icon}"))
            } else {
                super::super::classic_id(icon)
            }
        };
        assert!(h.frames.ctx.read_response(id("x")).is_none(), "{style:?}: no × for the nearby chat");
        h.st.open(BOB);
        h.settle();
        let tp = h.rect(id("send-filled"));
        h.click(tp.center());
        assert!(
            h.actions.iter().any(|a| matches!(a, ConvAction::OfferTeleport(id) if *id == BOB)),
            "{style:?}: a teleport offered to Bob"
        );
        let close = h.rect(id("x"));
        let window = h
            .frames
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("conversations")))
            .expect("window");
        assert!(close.right() > window.right() - 60.0, "{style:?}: the × at the right edge");
        h.click(close.center());
        assert!(
            h.actions.iter().any(|a| matches!(a, ConvAction::Close(id) if *id == BOB)),
            "{style:?}: the × closes Bob's conversation"
        );
    }
}

/// The window keeps its size while conversations open and close and long
/// messages come in, in every style, at the interface scales of the
/// options (the Resize of egui widened it by what its content measured, a
/// pixel or two at a time, and never gave it back).
#[test]
fn the_window_keeps_its_size_through_tabs_and_long_messages() {
    const NEW: Uuid = Uuid::from_u128(0xD);
    let styles = [ChatStyle::Aurora, ChatStyle::Compact, ChatStyle::Bubbles, ChatStyle::Legacy];
    let cases = styles.into_iter().flat_map(|s| {
        [1.0f32, 1.25, 1.5].into_iter().flat_map(move |z| {
            [egui::vec2(700.0, 440.0), egui::vec2(523.3, 301.7)]
                .into_iter()
                .map(move |size| (s, z, size))
        })
    });
    for (style, zoom, size) in cases {
        let mut h = Harness::new(style);
        crate::theme::Theme::default().apply(&h.frames.ctx, 1.0);
        crate::ui::fonts::apply(&h.frames.ctx, crate::ui::fonts::DEFAULT);
        h.frames.ctx.set_zoom_factor(zoom);
        crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(100.0, 60.0), size);
        h.settle();
        let case = format!("{style:?} at {zoom}, {size:?}");
        let win = |h: &Harness| {
            h.frames
                .ctx
                .memory(|m| m.area_rect(egui::Id::unique("conversations")))
                .expect("window")
        };
        let r0 = win(&h);
        assert!((r0.width() - size.x).abs() < 1.0, "{case}: placed at {r0:?}");
        let mut log = Vec::new();
        let mut step = |h: &mut Harness, what: &str| {
            for k in 0..6 {
                h.frame(Vec::new());
                let r = win(h);
                if r != r0 {
                    log.push(format!("{what}, frame {k}: {r:?}"));
                }
            }
        };
        h.st.open(JANE);
        step(&mut h, "select Jane");
        h.world.conversation_line(NEW, line("Newcomer", NEW, ChatKind::Im, "hi"));
        h.st.open(NEW);
        step(&mut h, "open new");
        h.world
            .conversation_line(NEW, line("Newcomer", NEW, ChatKind::Im, &"long words ".repeat(60)));
        step(&mut h, "long line");
        h.world
            .conversation_line(NEW, line("Newcomer", NEW, ChatKind::Im, &"x".repeat(400)));
        step(&mut h, "long word");
        h.world.conversation_closed(&NEW);
        h.world.leave_session(NEW);
        h.st.forget(NEW);
        h.st.selected = None;
        step(&mut h, "close new");
        h.world.conversation_closed(&JANE);
        h.world.leave_session(JANE);
        h.st.forget(JANE);
        step(&mut h, "close Jane");
        assert!(log.is_empty(), "{case}: placed at {r0:?}, then\n{}", log.join("\n"));
    }
}

/// A conference's members' panel: its moderators, then its participants,
/// opened and closed from the head.
#[test]
fn the_members_panel_lists_a_conference() {
    const MEETING: Uuid = Uuid::from_u128(0xC0);
    let mut h = Harness::new(ChatStyle::Aurora);
    let mut info = crate::world::groups::SessionInfo::default();
    info.name = "Meeting".into();
    info.participants = [JANE, BOB].into_iter().collect();
    info.moderators = [JANE].into_iter().collect();
    h.world.groups.sessions.insert(MEETING, info);
    h.world.conversation_line(MEETING, line("Bob", BOB, ChatKind::Im, "hi all"));
    h.st.selected = Some(MEETING);
    h.st.members_open = true;
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(960.0, 560.0));
    let texts = h.settle();
    let title = |name: &str| format!("{} — ", aurora_i18n::upper(name));
    let moderators = title(aurora_i18n::tr!("ui-chat-members-moderators"));
    let participants = title(aurora_i18n::tr!("ui-chat-members-participants"));
    let m = texts.iter().find(|t| t.source.starts_with(&moderators)).expect("the moderators");
    let p = texts
        .iter()
        .find(|t| t.source.starts_with(&participants))
        .expect("the participants");
    assert!(m.rect.top() < p.rect.top());
    assert_eq!(super::super::sidebar::kind(&h.world, &MEETING), Kind::Conference);
    h.st.members_open = false;
    let texts = h.settle();
    assert!(texts.iter().all(|t| !t.source.starts_with(&moderators)), "closed");
}

/// The style chosen in Preferences › Aurora switches the window at once,
/// over a demo scenario's style too (the human's report of 2026-10-15:
/// the choice did nothing while `AURORA_DEMO_CONV=aurora` held its own).
#[test]
fn the_style_of_the_preferences_switches_the_window_live() {
    let mut h = Harness::new(ChatStyle::Aurora);
    h.st.demo_style = Some(ChatStyle::Aurora);
    let workspace_shown = |h: &Harness| h.frames.ctx.read_response(entry_id(Pinned::Local)).is_some();
    h.st.set_style(ChatStyle::Aurora);
    h.settle();
    assert!(workspace_shown(&h));
    for style in [
        ChatStyle::Bubbles,
        ChatStyle::Legacy,
        ChatStyle::Compact,
        ChatStyle::Aurora,
        ChatStyle::Legacy,
    ] {
        h.st.set_style(style);
        h.settle();
        assert_eq!(workspace_shown(&h), style.workspace(), "{style:?}");
    }
}

/// Switching to Lines must retain live media and the same consent cards,
/// in the Conversations window and in an independent conversation (#976).
#[test]
fn link_previews_survive_style_switches_and_detached_conversations() {
    for popped in [false, true] {
        let mut h = Harness::new(ChatStyle::Aurora);
        h.st.selected = Some(JANE);
        h.st.previews.demo = true;
        h.st.previews.settings.size = crate::link_preview::Size::Small;
        h.world
            .conversation_line(JANE, line("Jane", JANE, ChatKind::Im, "https://i.imgur.com/demo.gif"));
        if popped {
            h.st.popped.pop_out(Some(JANE), false, false, false);
            h.open = false;
        }
        for style in [
            ChatStyle::Aurora,
            ChatStyle::Compact,
            ChatStyle::Bubbles,
            ChatStyle::Legacy,
            ChatStyle::Aurora,
        ] {
            h.st.set_style(style);
            let texts = h.settle();
            assert!(
                texts.iter().any(|t| t.source == "GIF"),
                "{style:?}, popped={popped}: the animated picture is drawn"
            );
            assert!(
                texts
                    .iter()
                    .all(|t| t.source != "https://i.imgur.com/demo.gif" || t.rect.right() <= painted(&texts, "GIF").rect.left()),
                "{style:?}, popped={popped}: the ready GIF replaces its raw link in the thread (#933); the sidebar keeps its message summary"
            );
        }
        h.st.set_style(ChatStyle::Legacy);
        h.world
            .conversation_line(JANE, line("Jane", JANE, ChatKind::Im, "https://example.com/picture.png"));
        let texts = h.settle();
        assert!(
            texts.iter().any(|t| t.source == aurora_i18n::tr!("ui-chat-preview-not-loaded")),
            "popped={popped}: an unknown image site still waits for consent"
        );
    }
}

/// Enabling cards in Lines must preserve the opt-out and never fetch links
/// restored from transcripts.
#[test]
fn legacy_link_previews_respect_privacy_and_transcript_history() {
    for (origin, enabled) in [(Origin::Live, false), (Origin::Log, true), (Origin::ServerLog, true)] {
        let mut h = Harness::new(ChatStyle::Legacy);
        h.st.selected = Some(JANE);
        h.st.previews.demo = true;
        h.st.previews.settings.ims = enabled;
        let mut message = line("Jane", JANE, ChatKind::Im, "https://example.com/picture.png");
        message.origin = origin;
        h.world.conversation_line(JANE, message);
        let texts = h.settle();
        assert!(texts.iter().any(|t| t.source == "https://example.com/picture.png"));
        assert!(!texts.iter().any(|t| t.source == aurora_i18n::tr!("ui-chat-preview-not-loaded")));
    }
}

/// A conference lists who is not in it: those it started with who never
/// joined and those who left; a role group's chat lists only who is in it.
#[test]
fn a_conference_lists_its_offline_members() {
    const MEETING: Uuid = Uuid::from_u128(0xC0);
    const LEFT: Uuid = Uuid::from_u128(0xC1);
    const NEVER: Uuid = Uuid::from_u128(0xC2);
    let mut h = Harness::new(ChatStyle::Aurora);
    let mut info = crate::world::groups::SessionInfo::default();
    info.name = "Meeting".into();
    info.participants = [JANE].into_iter().collect();
    info.left = [LEFT].into_iter().collect();
    h.world.groups.sessions.insert(MEETING, info);
    h.world.calls.conferences.insert(MEETING, vec![JANE, NEVER]);
    h.world.conversation_line(MEETING, line("Jane", JANE, ChatKind::Im, "hi all"));
    h.st.selected = Some(MEETING);
    h.st.members_open = true;
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(960.0, 560.0));
    let texts = h.settle();
    let offline = format!("{} — 2", aurora_i18n::upper(aurora_i18n::tr!("ui-chat-members-offline")));
    assert!(
        texts.iter().any(|t| t.source == offline),
        "the one who left and the one who never came"
    );
    let note = aurora_i18n::tr!("ui-chat-members-present-only");
    assert!(texts.iter().all(|t| t.source != note), "a conference is not a role group");
}

/// The column draws only the sections that hold a conversation: with IMs
/// alone, no "Groups" nor "Conferences" head (the human's choice of
/// 2026-10-16); conversations start from the one button beside the search
/// field.
#[test]
fn empty_sections_are_not_drawn() {
    let mut h = Harness::new(ChatStyle::Aurora);
    let texts = h.settle();
    let head = |key: &'static str| aurora_i18n::upper(aurora_i18n::text(key));
    assert!(texts.iter().any(|t| t.source == head("ui-chat-section-private")), "the IMs' head");
    // (the window's title may read the same: Japanese writes 会話 for both)
    let title = aurora_i18n::tr!("common-conversations");
    for key in ["ui-chat-section-groups", "ui-chat-section-conferences"] {
        let drawn = texts.iter().filter(|t| t.source == head(key)).count();
        assert_eq!(drawn, usize::from(head(key) == title), "{key} drawn while empty");
    }
    let new = super::super::sidebar::control_id("new-conversation");
    assert!(h.frames.ctx.read_response(new).is_some(), "the new conversation button");
}

/// A threshold crossed back needs a margin past it: a window resized
/// around 600 points (or around the room of the members' panel) switches
/// its layout once each way (the human's report of 2026-10-16).
#[test]
fn layout_thresholds_have_a_margin() {
    use super::{RAIL_BELOW, members_room_now, narrow_now};
    assert!(narrow_now(None, RAIL_BELOW - 1.0));
    assert!(!narrow_now(None, RAIL_BELOW + 1.0));
    assert!(narrow_now(Some(true), RAIL_BELOW + 20.0), "a narrow window stays one past 600");
    assert!(!narrow_now(Some(true), RAIL_BELOW + 41.0));
    assert!(!narrow_now(Some(false), RAIL_BELOW + 1.0));
    let room = super::members::WIDTH + super::MESSAGES_MIN;
    assert!(members_room_now(None, room));
    assert!(!members_room_now(None, room - 1.0));
    assert!(members_room_now(Some(true), room - 20.0), "the panel stays a little under its room");
    assert!(!members_room_now(Some(true), room - 41.0));
}

/// The window narrowed past 600 points: the column eases to the rail over
/// a few frames instead of jumping in one.
#[test]
fn the_column_eases_to_the_rail() {
    let mut h = Harness::new(ChatStyle::Aurora);
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(700.0, 560.0));
    h.settle();
    let wide = h.rect(entry_id(Pinned::Local)).width();
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(560.0, 560.0));
    let mut widths = Vec::new();
    for _ in 0..30 {
        h.frame(Vec::new());
        widths.push(h.rect(entry_id(Pinned::Local)).width());
    }
    let narrow = *widths.last().expect("frames");
    let between = widths.iter().filter(|w| **w < wide - 1.0 && **w > narrow + 1.0).count();
    assert!(narrow < wide && between >= 3, "{wide} → {widths:?}");
}

/// The window at `width`, then the frames of the column's easing.
fn resize(h: &mut Harness, width: f32) {
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(width, 560.0));
    for _ in 0..30 {
        h.frame(Vec::new());
    }
}

/// A click on the column's button, then the frames of the column's easing.
fn toggle_column(h: &mut Harness) {
    let button = h.rect(super::super::sidebar::control_id("column-toggle"));
    h.click(button.center());
    h.frame(vec![egui::Event::PointerGone]);
    for _ in 0..30 {
        h.frame(Vec::new());
    }
}

fn shows_rail(h: &Harness) -> bool {
    h.rect(entry_id(Pinned::Local)).width() <= super::super::sidebar::RAIL
}

fn collapsed_asked(h: &Harness) -> Vec<bool> {
    h.actions
        .iter()
        .filter_map(|a| match a {
            ConvAction::ColumnCollapsed(collapsed) => Some(*collapsed),
            _ => None,
        })
        .collect()
}

/// The rail has no search field: it ignores a search, whatever made it a
/// rail (its button, a narrower window), and keeps the text for the column,
/// where it filters again. Alt+arrows go through what the rail shows. A
/// window narrowed for a moment loses nothing, as before the button.
#[test]
fn the_rail_ignores_a_search_and_keeps_it_for_the_column() {
    let mut h = Harness::new(ChatStyle::Aurora);
    resize(&mut h, 700.0);
    let all = super::super::sidebar::tab_order(&h.world, &h.st).len();
    h.st.side_filter = "nobody".into();
    h.frame(Vec::new());
    assert!(super::super::sidebar::tab_order(&h.world, &h.st).len() < all, "the column filters");
    resize(&mut h, 460.0);
    assert!(shows_rail(&h), "the rail shows its entries");
    assert_eq!(
        super::super::sidebar::tab_order(&h.world, &h.st).len(),
        all,
        "Alt+arrows: the whole rail"
    );
    assert_eq!(h.st.side_filter, "nobody", "the text is kept");
    resize(&mut h, 700.0);
    assert!(
        super::super::sidebar::tab_order(&h.world, &h.st).len() < all,
        "and filters the column again"
    );

    toggle_column(&mut h);
    assert!(shows_rail(&h), "collapsed by the button: the same");
    assert_eq!(h.st.side_filter, "nobody");
}

/// The button's choice goes through the settings the app gives back every
/// frame (`ChatUi::follow_column_setting`): a collapse is kept on the next
/// frames and after a relog, an expand is not undone by the setting, and the
/// demo's own collapse ends with the button.
#[test]
fn the_buttons_choice_lives_in_the_settings() {
    let mut h = Harness::new(ChatStyle::Aurora);
    resize(&mut h, 700.0);
    toggle_column(&mut h);
    assert!(h.column_setting, "the setting keeps the collapse");
    resize(&mut h, 700.0);
    assert!(shows_rail(&h), "still collapsed on the frames after");

    // a relog: the window state made again from the saved settings
    let saved = crate::settings::Settings {
        chat_column_collapsed: h.column_setting,
        ..Default::default()
    };
    let mut relog = Harness::new(ChatStyle::Aurora);
    relog.st = ChatUi::from_settings(&saved);
    relog.column_setting = saved.chat_column_collapsed;
    resize(&mut relog, 700.0);
    assert!(shows_rail(&relog), "collapsed after a relog");
    toggle_column(&mut relog);
    assert!(!relog.column_setting && !shows_rail(&relog), "expanded");
    resize(&mut relog, 700.0);
    assert!(!shows_rail(&relog), "the setting does not collapse it again");

    // demo mode (AURORA_DEMO_CONV=aurora:collapsed): the session's own
    // state, never the settings, even when they say collapsed
    let mut demo = Harness::new(ChatStyle::Aurora);
    demo.demo = true;
    demo.st.demo_column = Some(true);
    resize(&mut demo, 700.0);
    assert!(shows_rail(&demo) && !demo.column_setting);
    toggle_column(&mut demo);
    resize(&mut demo, 700.0);
    assert!(!shows_rail(&demo), "the button expands it");
    assert_eq!(demo.st.demo_column, Some(false));
    assert!(!demo.column_setting, "the settings are untouched");
    demo.column_setting = true;
    resize(&mut demo, 700.0);
    assert!(!shows_rail(&demo), "the session's state stands in for the settings");
}

/// At the window's least height, during a call, the list still shows its
/// first two entries whole above the call panel, in the rail and in the
/// full column (`ui/chat.rs`, the floater's least size).
#[test]
fn the_least_window_shows_two_entries_above_the_call() {
    // with and without the Contacts tab (Contacts pinned over Nearby chat,
    // or Nearby chat then a section's head)
    for contacts in [false, true] {
        let mut h = Harness::new(ChatStyle::Aurora);
        h.show_contacts = contacts;
        h.world.start_call(JANE);
        h.settle();
        // Nearby chat shown, as in AURORA_DEMO_CONV=aurora:call-away
        h.st.selected = None;
        for width in [460.0, 700.0] {
            // asked smaller than the least: the floater keeps its least size
            crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(width, 120.0));
            for _ in 0..30 {
                h.frame(Vec::new());
            }
            assert!(
                h.frames
                    .ctx
                    .read_response(super::super::sidebar::control_id("panel-hang-up"))
                    .is_some(),
                "contacts={contacts} width {width}: the call panel is in the column"
            );
            let whole = [
                Pinned::Contacts,
                Pinned::Local,
                Pinned::Conversation(BOB),
                Pinned::Conversation(JANE),
            ]
            .into_iter()
            .filter_map(|entry| h.frames.ctx.read_response(entry_id(entry)))
            .filter(|entry| entry.interact_rect == entry.rect)
            .count();
            assert!(
                whole >= 2,
                "contacts={contacts} width {width}: {whole} whole entries above the call panel"
            );
        }
    }
}

/// The window's least height. Without a call it is what it was before the
/// button; during one it keeps two whole entries above the call's panel,
/// whether the panel shows or not (the call's own conversation hides it),
/// and it comes back down when the call ends. The column's button is in the
/// head at every height.
#[test]
fn the_least_height_grows_only_during_a_call() {
    use super::super::sidebar::least_column_short;
    // two entries of 100 and a call panel of 80, with its gap (12) and the
    // margin under the list (6): a 198 column fits them exactly
    assert_eq!(least_column_short(198.0, 100.0, 80.0), 0.0);
    assert_eq!(least_column_short(150.0, 100.0, 80.0), 48.0);
    assert_eq!(least_column_short(250.0, 100.0, 80.0), -52.0);

    let mut h = Harness::new(ChatStyle::Aurora);
    let toggle = super::super::sidebar::control_id("column-toggle");
    // asked smaller than the least: the floater keeps its least size
    let least = |h: &mut Harness| {
        crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(700.0, 120.0));
        for _ in 0..30 {
            h.frame(Vec::new());
        }
        assert!(h.frames.ctx.read_response(toggle).is_some(), "the button stays in the head");
        h.frames
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("conversations")))
            .expect("the window was drawn")
            .height()
    };
    let without = least(&mut h);
    assert!(without <= 240.5, "no call: the least height of before, {without}");
    assert!(h.st.column_short.is_none(), "no call: the column asks nothing");

    h.world.start_call(JANE);
    h.settle();
    h.st.open(BOB);
    let during = least(&mut h);
    assert!(during > without, "a call: two entries above its panel, {without} → {during}");
    // the call's own conversation: no panel, the same least height
    h.st.open(JANE);
    assert!(
        (least(&mut h) - during).abs() <= 0.5,
        "the window does not jump with the conversation"
    );

    h.world.end_call();
    assert!((least(&mut h) - without).abs() <= 0.5, "the call ended: back to before");
}

/// The column's least height is taken by the window each frame: once the
/// column is no longer drawn (the Legacy style here), nothing it measured
/// keeps the window tall.
#[test]
fn a_column_not_drawn_leaves_no_least_height() {
    let mut h = Harness::new(ChatStyle::Aurora);
    h.world.start_call(JANE);
    h.settle();
    h.st.open(BOB);
    resize(&mut h, 700.0);
    assert!(h.st.column_short.is_some(), "measured during the call");
    h.st.style = ChatStyle::Legacy;
    h.settle();
    assert!(h.st.column_short.is_none(), "taken, and not measured again");
}

/// All false is the automatic layout; each click departs from it or comes
/// back to it, whatever the width.
#[test]
fn the_column_choice_comes_back_to_automatic() {
    use super::ColumnChoice;
    let auto = ColumnChoice::default();
    assert!(auto.rail(true) && !auto.rail(false), "automatic: the window decides");

    let collapsed = auto.toggled(false);
    assert_eq!(
        collapsed,
        ColumnChoice {
            collapsed: true,
            opened: false
        }
    );
    assert!(collapsed.rail(false) && collapsed.rail(true), "a rail at any width");
    assert_eq!(collapsed.toggled(false), auto, "expanded in a wide window: automatic");

    let opened = auto.toggled(true);
    assert_eq!(
        opened,
        ColumnChoice {
            collapsed: false,
            opened: true
        }
    );
    assert!(!opened.rail(true), "the column in a narrow window");
    assert_eq!(opened.toggled(true), auto, "closed again: nothing stays collapsed");

    // collapsed in a wide window, then expanded in a narrow one: the last
    // click is the wish, not the older collapse
    assert_eq!(collapsed.toggled(true), opened);

    assert!(!auto.by_hand(), "the button is plain while automatic");
    assert!(collapsed.by_hand() && opened.by_hand(), "and lit by hand, in both directions");
}

/// In a wide window the button collapses the column for good: the window
/// narrowed and widened again leaves it a rail, and the settings are told.
#[test]
fn the_button_collapses_the_column_at_any_width() {
    let mut h = Harness::new(ChatStyle::Aurora);
    resize(&mut h, 700.0);
    assert!(!shows_rail(&h));
    h.st.side_filter = "nobody".into();
    h.frame(Vec::new());
    toggle_column(&mut h);
    assert!(h.st.column.collapsed);
    assert!(shows_rail(&h), "collapsed in a wide window");
    assert_eq!(h.st.side_filter, "nobody", "the rail ignores the search and keeps its text");
    assert_eq!(collapsed_asked(&h), [true]);
    // (the rest without it: back on the column it would hide every entry)
    h.st.side_filter.clear();

    resize(&mut h, 460.0);
    resize(&mut h, 700.0);
    assert!(shows_rail(&h), "still collapsed once wide again");

    toggle_column(&mut h);
    assert!(!h.st.column.collapsed);
    assert!(!shows_rail(&h), "expanded");
    assert_eq!(collapsed_asked(&h), [true, false]);

    resize(&mut h, 460.0);
    assert!(shows_rail(&h), "automatic again: narrow, a rail");
    resize(&mut h, 700.0);
    assert!(!shows_rail(&h), "automatic again: wide, the column");
}

/// In a narrow window the button opens the column until the window is wide
/// enough to have it anyway: narrowed again, the rail comes back by itself.
/// Nothing of it is saved.
#[test]
fn the_button_opens_the_column_in_a_narrow_window() {
    let mut h = Harness::new(ChatStyle::Aurora);
    resize(&mut h, 580.0);
    assert!(shows_rail(&h));
    toggle_column(&mut h);
    assert!(!shows_rail(&h), "opened");
    assert!(h.rect(super::super::sidebar::search_id()).width() > 0.0, "with its search field");
    toggle_column(&mut h);
    assert!(shows_rail(&h), "closed");
    toggle_column(&mut h);
    assert!(!shows_rail(&h), "opened again");

    resize(&mut h, 700.0);
    assert!(!h.st.column.opened, "automatic once wide");
    resize(&mut h, 580.0);
    assert!(shows_rail(&h), "narrow again: the rail by itself");
    assert_eq!(collapsed_asked(&h), [] as [bool; 0]);
}

/// Below `OPEN_FROM` the column does not fit: the button is greyed out, a
/// click does nothing, and the column opened closes by itself, for good.
#[test]
fn the_button_is_greyed_out_when_the_column_does_not_fit() {
    let mut h = Harness::new(ChatStyle::Aurora);
    let button = super::super::sidebar::control_id("column-toggle");
    resize(&mut h, 460.0);
    assert!(!h.frames.ctx.read_response(button).expect("drawn").sense.senses_click());
    toggle_column(&mut h);
    assert!(shows_rail(&h) && !h.st.column.opened, "a click on it does nothing");

    resize(&mut h, super::OPEN_FROM + 4.0);
    assert!(h.frames.ctx.read_response(button).expect("drawn").sense.senses_click());
    toggle_column(&mut h);
    assert!(!shows_rail(&h), "opened from the threshold");

    resize(&mut h, 460.0);
    assert!(shows_rail(&h) && !h.st.column.opened, "no room left: closed");
    resize(&mut h, super::OPEN_FROM + 4.0);
    assert!(shows_rail(&h), "room again: still automatic");

    // collapsed by hand it stays so, greyed out until the room is back
    h.column_setting = true;
    resize(&mut h, 460.0);
    toggle_column(&mut h);
    assert!(h.st.column.collapsed);
    resize(&mut h, 700.0);
    toggle_column(&mut h);
    assert!(!h.st.column.collapsed && !shows_rail(&h));
}

/// The column's button sits in the column's head: first in the row of the
/// search field and the "new conversation" button, their height, and alone
/// at the top of the rail, above the entries. Each one stands under the
/// other's centre, so the pointer that clicked stays on it.
#[test]
fn the_column_button_sits_in_the_head() {
    use super::super::sidebar::control_id;
    let mut h = Harness::new(ChatStyle::Aurora);
    resize(&mut h, 700.0);
    let button = h.rect(control_id("column-toggle"));
    let search = h.rect(super::super::sidebar::search_id());
    let new = h.rect(control_id("new-conversation"));
    assert!(
        button.right() < search.left() && search.right() < new.left(),
        "{button:?} {search:?} {new:?}"
    );
    assert_eq!(button.size(), new.size(), "the head's buttons alike");
    assert!((button.center().y - new.center().y).abs() <= 0.5);
    assert!(button.bottom() < h.rect(entry_id(Pinned::Local)).top(), "above the list");

    toggle_column(&mut h);
    assert!(shows_rail(&h));
    let rail_button = h.rect(control_id("column-toggle"));
    let first = h.rect(entry_id(Pinned::Local));
    assert_eq!(rail_button.size(), button.size());
    assert!((rail_button.top() - button.top()).abs() <= 0.5, "the same row");
    assert!(rail_button.bottom() < first.top(), "above the rail's pictures");
    assert!(
        rail_button.contains(button.center()) && button.contains(rail_button.center()),
        "under the pointer both ways: {button:?} {rail_button:?}"
    );
}

/// The button takes nothing from the list's foot: the call panel stands
/// where it stood before the button, its gap above the window's bottom.
#[test]
fn the_call_panel_keeps_its_place() {
    let mut h = Harness::new(ChatStyle::Aurora);
    h.world.start_call(JANE);
    h.settle();
    h.st.open(BOB);
    // the microphone's button, as the app gives it (its three buttons fill
    // the panel's foot, stacked in the rail)
    h.st.mic = Some(true);
    for collapse in [false, true] {
        if collapse {
            toggle_column(&mut h);
        } else {
            resize(&mut h, 700.0);
        }
        let window = h
            .frames
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("conversations")))
            .expect("the window was drawn");
        let hang_up = h.rect(super::super::sidebar::control_id("panel-hang-up"));
        // the panel's 8 points of padding under its buttons, its 12 of gap
        let gap = window.bottom() - hang_up.bottom();
        assert!((gap - 20.0).abs() <= 1.0, "collapsed={collapse}: {gap} under the panel's buttons");
    }
}

/// The column collapsed by hand leaves the members' panel its place: only
/// a narrow window takes it away.
#[test]
fn a_collapsed_column_keeps_the_members_panel() {
    let mut h = Harness::new(ChatStyle::Aurora);
    h.column_setting = true;
    resize(&mut h, 700.0);
    assert!(h.st.layout_members_room == Some(true), "room in a wide window, rail or not");
    resize(&mut h, 560.0);
    assert!(h.st.layout_members_room == Some(false), "none in a narrow one");
}

/// Finding in a conversation opens the field in the head's row: no strip
/// pushes the messages (the box keeps its place), and Escape gives the head
/// back (the human's request of 2026-10-16).
#[test]
fn the_find_field_opens_in_the_head_row() {
    let mut h = Harness::new(ChatStyle::Aurora);
    h.st.selected = Some(JANE);
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(960.0, 560.0));
    h.settle();
    let input = egui::Id::unique(("conv_input", Some(JANE)));
    let box_before = h.rect(input);
    h.st.searches.entry(Some(JANE)).or_default().open_find();
    h.settle();
    let field = h.rect(super::super::find::field_id(Some(JANE)));
    assert!(
        field.bottom() < box_before.top() - 200.0,
        "the field is up in the head, not over the box: {field:?}"
    );
    assert!(
        field.top() < 20.0 + 32.0 + super::super::head::HEIGHT,
        "in the head's row: {field:?}"
    );
    assert_eq!(h.rect(input), box_before, "the messages and the box did not move");
    let escape = egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame(vec![escape]);
    h.settle();
    assert!(h.st.searches.get(&Some(JANE)).is_some_and(|s| s.find.is_none()), "Escape closed it");
}

/// Thirty friends, all online, named "Friend 00" to "Friend 29".
fn add_friends(world: &mut World) {
    for i in 0..30u128 {
        let id = Uuid::from_u128(0xF000 + i);
        world.social.friends.push(crate::world::social::Friend {
            id,
            online: true,
            rights_given: 1,
            rights_has: 1,
        });
        world.social.names.insert(id, format!("Friend {i:02}"));
    }
}

fn contacts_navigation(style: ChatStyle, width: f32) -> Harness {
    let mut h = Harness::new(style);
    add_friends(&mut h.world);
    h.show_contacts = true;
    h.friends_pane = true;
    h.st.contacts = true;
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(width, 560.0));
    h
}

#[test]
fn contacts_workspace_search_stays_available_with_old_settings() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        let mut h = contacts_navigation(style, 700.0);
        h.contacts_settings.show_search = false;
        h.people.filter = "Friend 03".into();
        let texts = h.settle();
        assert!(texts.iter().any(|t| t.source == "Friend 03"));
        assert!(!texts.iter().any(|t| t.source == "Friend 05"));
        assert!(h.actions.is_empty(), "filtering never starts an action");
    }
}

/// Hover actions deliberately cover names; the avatar remains a row click target.
fn contact_avatar(texts: &[crate::ui::widgets::elide_tests::Text], name: &str) -> egui::Pos2 {
    painted(texts, name).rect.left_center() - egui::vec2(25.0, 0.0)
}

/// A single click must leave the row available for the second click even
/// when the friend's sheet will replace the list in a reduced layout.
#[test]
fn contacts_navigation_double_click_opens_im_at_every_width() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        for width in [960.0, 700.0, 460.0] {
            for waiting_frames in [0, 10] {
                let mut h = contacts_navigation(style, width);
                let texts = h.settle();
                let at = contact_avatar(&texts, "Friend 00");
                h.click(at);
                assert!(h.actions.is_empty(), "a single click does not start an IM");
                h.settle();
                for _ in 0..waiting_frames {
                    h.frame(Vec::new());
                }
                h.click(at);
                let ims = h
                    .actions
                    .iter()
                    .filter(
                        |a| matches!(a, ConvAction::People(crate::ui::people::PeopleAction::OpenIm(id)) if *id == Uuid::from_u128(0xF000)),
                    )
                    .count();
                assert_eq!(ims, 1, "{style:?} at {width}: double-click starts exactly one IM");
                if width != 960.0 {
                    for _ in 0..30 {
                        h.frame(Vec::new());
                    }
                    assert_eq!(h.people.sheet, None, "a double click cannot show a sheet after the IM");
                }
            }
        }
    }
}

/// Contacts returns from a sheet to the list, with the same state as its
/// close button, both in the column and in the rail of pictures.
#[test]
fn contacts_navigation_entry_returns_from_sheet_to_list() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        for width in [960.0, 700.0, 460.0] {
            let mut h = contacts_navigation(style, width);
            let texts = h.settle();
            h.people.filter = "Friend 0".into();
            h.hold(contact_avatar(&texts, "Friend 00"));
            for _ in 0..30 {
                h.frame(Vec::new());
            }
            assert_eq!(h.people.sheet, Some(Uuid::from_u128(0xF000)), "a long press opens the sheet");
            assert!(h.actions.is_empty(), "releasing the hold cannot also start an IM");
            let selected = h.people.sel.clone();
            let texts = h.settle();
            assert_eq!(
                texts.iter().any(|t| t.source == "Friend 01"),
                width == 960.0,
                "{width}: reduced layouts show only the sheet"
            );
            h.click(h.rect(entry_id(Pinned::Contacts)).center());
            let texts = h.settle();
            assert_eq!(
                h.people.sheet,
                (width == 960.0).then_some(Uuid::from_u128(0xF000)),
                "{style:?} at {width}: Contacts returns to the list, retaining the permanent large-layout sheet"
            );
            assert!(texts.iter().any(|t| t.source == "Friend 01"), "the list is back");
            assert_eq!(h.people.filter, "Friend 0", "the filter is preserved");
            assert_eq!(h.people.sel, selected, "the selection is preserved");
            assert!(h.st.contacts);
            let at = contact_avatar(&texts, "Friend 00");
            h.click(at);
            h.click(at);
            assert!(
                h.actions.iter().any(
                    |a| matches!(a, ConvAction::People(crate::ui::people::PeopleAction::OpenIm(id)) if *id == Uuid::from_u128(0xF000))
                ),
                "{style:?} at {width}: double-click still works immediately after returning to Contacts"
            );
        }
    }
}

#[test]
fn contacts_navigation_single_click_opens_sheet_only_at_large_width() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        for width in [960.0, 860.0, 700.0, 460.0, 394.0] {
            let mut h = contacts_navigation(style, width);
            let texts = h.settle();
            h.click(contact_avatar(&texts, "Friend 00"));
            for _ in 0..45 {
                h.frame(Vec::new());
            }
            assert_eq!(
                h.people.sheet,
                (width >= 860.0).then_some(Uuid::from_u128(0xF000)),
                "{style:?} at {width}: a row click opens the sheet only when the list stays beside it"
            );
            assert_eq!(h.people.sel, vec![Uuid::from_u128(0xF000)], "the contact is selected");
            assert!(h.actions.is_empty());
            let texts = h.settle();
            assert!(texts.iter().any(|t| t.source == "Friend 01"), "the list stays visible");
            if width >= 860.0 {
                h.click(contact_avatar(&texts, "Friend 01"));
                assert_eq!(
                    h.people.sheet,
                    Some(Uuid::from_u128(0xF001)),
                    "clicking another row updates the open sheet"
                );
                assert!(h.actions.is_empty(), "switching sheets does not start an IM");
            }
        }
    }
}

/// The explicit contact-details action stays immediately before More,
/// including reduced layouts where permissions would crowd it out.
#[test]
fn contacts_navigation_details_button_opens_sheet() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        for width in [960.0, 860.0, 700.0, 460.0, 394.0] {
            for online in [false, true] {
                for permissions in [false, true] {
                    let mut h = contacts_navigation(style, width);
                    let id = Uuid::from_u128(0xF000);
                    for friend in &mut h.world.social.friends {
                        friend.online = online;
                    }
                    h.contacts_settings.column_permissions = permissions;
                    let texts = h.settle();
                    let name = contact_avatar(&texts, "Friend 00");
                    h.frame(vec![egui::Event::PointerMoved(name)]);
                    h.settle();
                    let hovered = h.frames.ctx.interaction_snapshot(|i| i.hovered.clone());
                    let row = hovered
                        .iter()
                        .filter_map(|id| h.frames.ctx.read_response(*id))
                        .filter(|r| r.sense.senses_drag() && r.rect.contains(name))
                        .min_by(|a, b| a.rect.width().total_cmp(&b.rect.width()))
                        .expect("the hovered friend row");
                    let mut buttons: Vec<_> = h.frames.ctx.viewport(|v| {
                        v.this_pass
                            .widgets
                            .get_layer(row.layer_id)
                            .filter(|w| {
                                w.sense.senses_click()
                                    && w.rect.height() == 24.0
                                    && w.rect.width() <= 26.0
                                    && row.rect.contains_rect(w.rect)
                            })
                            .map(|w| w.rect)
                            .collect()
                    });
                    buttons.sort_by(|a, b| a.top().total_cmp(&b.top()).then(a.left().total_cmp(&b.left())));
                    assert_eq!(buttons.len(), if online { 6 } else { 4 }, "all quick actions remain visible");
                    assert_eq!(row.rect.height(), 42.0, "contact rows keep their height at every window width");
                    assert!(buttons.iter().all(|button| button.center().y == row.rect.center().y));
                    let details = buttons[buttons.len() - 2].center();
                    h.click(details);
                    assert_eq!(
                        h.people.sheet,
                        Some(id),
                        "{style:?} at {width}, online={online}, permissions={permissions}: the button before More opens the inline sheet"
                    );
                    assert_eq!(h.people.sel, vec![id]);
                    assert!(h.actions.is_empty(), "details does not open a profile, IM or teleport offer");
                    h.settle();
                    h.click(h.rect(entry_id(Pinned::Contacts)).center());
                    let texts = h.settle();
                    assert_eq!(h.people.sheet, (width >= 860.0).then_some(id));
                    assert!(texts.iter().any(|t| t.source == "Friend 01"), "Contacts returns to the list");
                }
            }
        }
    }
}

#[test]
fn contacts_navigation_large_details_preserve_selection_and_show_empty_state() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        let mut h = contacts_navigation(style, 960.0);
        h.settle();
        assert_eq!(
            h.people.sheet,
            Some(Uuid::from_u128(0xF000)),
            "the first visible friend is selected automatically"
        );
        assert_eq!(h.people.sel, vec![Uuid::from_u128(0xF000)]);
        h.people.close_sheet();
        h.people.sel = vec![Uuid::from_u128(0xF005)];
        h.settle();
        assert_eq!(
            h.people.sheet,
            Some(Uuid::from_u128(0xF005)),
            "an existing selection wins over the first row"
        );
        h.people.filter = "Friend 12".into();
        h.settle();
        assert_eq!(
            h.people.sheet,
            Some(Uuid::from_u128(0xF00C)),
            "the first matching friend replaces a filtered-out selection"
        );
        h.people.filter = "no matching contact".into();
        let texts = h.settle();
        assert_eq!(h.people.sheet, None);
        assert!(h.people.sel.is_empty());
        assert!(texts.iter().any(|t| t.source == aurora_i18n::tr!("people-contact-details-empty")));
        h.people.filter.clear();
        h.settle();
        assert_eq!(
            h.people.sheet,
            Some(Uuid::from_u128(0xF000)),
            "clearing the filter restores the detail panel"
        );
        h.world.social.friends.clear();
        let texts = h.settle();
        assert!(
            texts.iter().any(|t| t.source == aurora_i18n::tr!("people-contact-details-empty")),
            "an empty friend list keeps a placeholder"
        );
        assert!(h.actions.is_empty(), "automatic selection never starts a conversation");
    }
}

#[test]
fn contacts_navigation_resizing_keeps_the_list_and_selection() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        let mut h = contacts_navigation(style, 960.0);
        let selected = Uuid::from_u128(0xF005);
        h.people.sel = vec![selected];
        h.settle();
        for width in [
            960.0, 880.0, 860.0, 850.0, 840.0, 820.0, 700.0, 640.0, 620.0, 600.0, 580.0, 460.0, 580.0, 600.0, 620.0, 640.0, 700.0, 820.0,
            840.0, 860.0, 880.0, 960.0,
        ] {
            crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(width, 560.0));
            for frame in 0..18 {
                let texts = h.frame(Vec::new());
                assert!(
                    texts.iter().any(|t| t.source == "Friend 00"),
                    "{style:?} at {width}, frame {frame}: the list stays visible through each threshold"
                );
                assert_eq!(h.people.sel, vec![selected], "resizing preserves the chosen friend");
            }
            if width >= 880.0 {
                assert_eq!(h.people.sheet, Some(selected), "the large layout always shows the selected friend");
            } else if width <= 820.0 {
                assert_eq!(h.people.sheet, None, "the reduced layout returns to the list");
            }
        }
    }
}

#[test]
fn contacts_navigation_narrow_sort_menu_keeps_all_choices() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        let mut h = contacts_navigation(style, 400.0);
        let texts = h.settle();
        h.click(painted(&texts, aurora_i18n::tr!("people-sort-online-first")).rect.center());
        let texts = h.settle();
        let old = h.friends.sort;
        h.click(painted(&texts, aurora_i18n::tr!("common-username")).rect.center());
        assert_ne!(h.friends.sort, old, "the collapsed sort menu still changes the sort");
    }
}

/// The contact list shown in the workspace's Contacts tab fills the pane:
/// inside a row of the layout it took one line's height and showed three
/// friends of thirty (the human's report of 2026-10-16).
#[test]
fn the_contact_list_fills_the_contacts_pane() {
    let mut h = Harness::new(ChatStyle::Aurora);
    add_friends(&mut h.world);
    h.show_contacts = true;
    h.st.contacts = true;
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(960.0, 560.0));
    let texts = h.settle();
    let rows: Vec<&crate::ui::widgets::elide_tests::Text> = texts.iter().filter(|t| t.source.starts_with("Friend ")).collect();
    assert!(rows.len() >= 15, "{} friends shown", rows.len());
    let lowest = rows.iter().map(|t| t.rect.bottom()).fold(f32::MIN, f32::max);
    assert!(lowest > 20.0 + 560.0 - 120.0, "the list ends at {lowest}");
}

/// In Aurora's look of People the Contacts tab is People's friends tab:
/// its rows, and the column's entry counting the friends online.
#[test]
fn the_contacts_tab_shows_peoples_friends() {
    let mut h = Harness::new(ChatStyle::Aurora);
    add_friends(&mut h.world);
    h.st.contacts = true;
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(960.0, 560.0));
    let p = crate::theme::Theme::default().palette();
    let radar = crate::world::radar::Radar::default();
    let mut radar_settings = crate::ui::people::RadarSettings::default();
    let (voice, pics) = (HashMap::new(), HashMap::new());
    let data = crate::ui::people::RadarData {
        radar: &radar,
        settings: &mut radar_settings,
        voice: &voice,
        draw_distance: 64.0,
        second_life: true,
        now: 0.0,
        pics: &pics,
    };
    let mut people = crate::ui::people::PeopleUi::default();
    let mut friends = crate::ui::people::FriendsSettings::default();
    let mut texts = Vec::new();
    for _ in 0..3 {
        let mut open = true;
        let Harness {
            frames,
            world,
            st,
            icons,
            emoji,
            contacts,
            contacts_settings,
            gestures,
            actions,
            ..
        } = &mut h;
        texts = frames.run(Vec::new(), |ui| {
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
                true,
                Some(crate::ui::people::FriendsPane {
                    st: &mut people,
                    data: &data,
                    settings: &mut friends,
                    images: &pics,
                }),
                &mut open,
            ));
        });
    }
    assert!(texts.iter().any(|t| t.source == "Friend 00"), "the friends' rows");
    let sub = aurora_i18n::tr!("ui-chat-contacts-friends-sub", online = 30);
    assert!(texts.iter().any(|t| t.source == sub), "the column says {sub:?}");
    // the contact list's own tabs are not there
    let groups = aurora_i18n::tr!("ui-contacts-contact-sets");
    assert!(texts.iter().all(|t| t.source != groups), "no contact list tabs");
}

/// Two of our groups, for the Contacts tab's Groups pill.
fn add_groups(world: &mut World) {
    for (n, name) in ["Builders Guild", "Night Owls"].into_iter().enumerate() {
        world.groups.groups.push(aurora_net::GroupMembership {
            id: Uuid::from_u128(0x6000 + n as u128),
            name: name.to_owned(),
            insignia: Uuid::nil(),
            powers: 0,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        });
    }
}

/// The frames of a click at `at` (a move, a press, a release).
fn click_frames(at: egui::Pos2) -> Vec<Vec<egui::Event>> {
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    vec![vec![egui::Event::PointerMoved(at)], vec![button(true)], vec![button(false)]]
}

/// Conversations with the Contacts tab in Aurora's look of People, a frame
/// per `input` entry then three still ones; the texts of the last.
fn contacts_pane_frames(
    h: &mut Harness,
    people: &mut crate::ui::people::PeopleUi,
    input: Vec<Vec<egui::Event>>,
) -> Vec<crate::ui::widgets::elide_tests::Text> {
    let p = crate::theme::Theme::default().palette();
    let radar = crate::world::radar::Radar::default();
    let mut radar_settings = crate::ui::people::RadarSettings::default();
    let (voice, pics) = (HashMap::new(), HashMap::new());
    let data = crate::ui::people::RadarData {
        radar: &radar,
        settings: &mut radar_settings,
        voice: &voice,
        draw_distance: 64.0,
        second_life: true,
        now: 0.0,
        pics: &pics,
    };
    let mut friends = crate::ui::people::FriendsSettings::default();
    let mut texts = Vec::new();
    for events in input.into_iter().chain([Vec::new(), Vec::new(), Vec::new()]) {
        let mut open = true;
        let Harness {
            frames,
            world,
            st,
            icons,
            emoji,
            contacts,
            contacts_settings,
            gestures,
            actions,
            ..
        } = &mut *h;
        texts = frames.run(events, |ui| {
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
                true,
                Some(crate::ui::people::FriendsPane {
                    st: &mut *people,
                    data: &data,
                    settings: &mut friends,
                    images: &pics,
                }),
                &mut open,
            ));
        });
    }
    texts
}

/// The pane's pill named `label`, right of the column (which may name its
/// groups section).
fn pane_pill(texts: &[crate::ui::widgets::elide_tests::Text], label: &str) -> egui::Pos2 {
    texts
        .iter()
        .filter(|t| t.source == label)
        .max_by(|a, b| a.rect.min.x.total_cmp(&b.rect.min.x))
        .unwrap_or_else(|| panic!("the {label} pill"))
        .rect
        .center()
}

/// The Contacts tab's Groups pill in Aurora's look of People: our groups'
/// rows instead of the friends', and back to the friends with the other
/// pill (the Legacy look's Contacts › Groups tab).
#[test]
fn the_contacts_tab_shows_our_groups_under_its_pill() {
    let mut h = Harness::new(ChatStyle::Aurora);
    add_friends(&mut h.world);
    add_groups(&mut h.world);
    h.st.contacts = true;
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(960.0, 560.0));
    let mut people = crate::ui::people::PeopleUi::default();
    let texts = contacts_pane_frames(&mut h, &mut people, Vec::new());
    assert!(!people.pane_groups, "the friends first");
    assert!(texts.iter().any(|t| t.source == "Friend 00"), "the friends' rows");
    let pill = pane_pill(&texts, aurora_i18n::tr!("common-groups"));
    let texts = contacts_pane_frames(&mut h, &mut people, click_frames(pill));
    assert!(people.pane_groups, "the Groups pill opened");
    assert!(texts.iter().any(|t| t.source == "Builders Guild"), "the groups' rows");
    assert!(texts.iter().all(|t| t.source != "Friend 00"), "no friend left");
    let sub = aurora_i18n::tr!("ui-chat-contacts-groups-sub", count = 2);
    assert!(texts.iter().any(|t| t.source == sub), "the column says {sub:?}");
    let pill = pane_pill(&texts, aurora_i18n::tr!("common-friends"));
    let texts = contacts_pane_frames(&mut h, &mut people, click_frames(pill));
    assert!(!people.pane_groups, "back to the friends");
    assert!(texts.iter().any(|t| t.source == "Friend 00"), "the friends' rows again");
}

/// In a Contacts pane too narrow for the group's sheet beside the list, a
/// double click on a group opens its chat: the first click only selects,
/// the list stays under the pointer for the second (the sheet alone would
/// take the pane, its buttons under the second click).
#[test]
fn a_double_click_on_a_group_in_a_narrow_contacts_pane_opens_its_chat() {
    let mut h = Harness::new(ChatStyle::Aurora);
    add_groups(&mut h.world);
    h.st.contacts = true;
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(640.0, 560.0));
    let mut people = crate::ui::people::PeopleUi::default();
    people.pane_groups = true;
    let texts = contacts_pane_frames(&mut h, &mut people, Vec::new());
    let row = texts
        .iter()
        .find(|t| t.source == "Night Owls")
        .expect("the group's row")
        .rect
        .center();
    // too narrow for the sheet beside the list: no "No group to display"
    let empty = aurora_i18n::tr!("people-group-details-empty");
    assert!(texts.iter().all(|t| t.source != empty), "the pane is narrow");
    let mut input = click_frames(row);
    input.extend(click_frames(row).into_iter().skip(1));
    let texts = contacts_pane_frames(&mut h, &mut people, input);
    let group = Uuid::from_u128(0x6001);
    assert!(
        h.actions
            .iter()
            .any(|a| matches!(a, ConvAction::People(crate::ui::people::PeopleAction::GroupChat(id)) if *id == group)),
        "the group's chat opened"
    );
    assert!(texts.iter().any(|t| t.source == "Builders Guild"), "the list stayed");
}

/// A group shown beside the list in a wide Contacts pane comes back when the
/// pane, made too narrow for the sheet, is widened again: the sheet is not
/// left empty.
#[test]
fn a_group_sheet_comes_back_when_the_contacts_pane_widens_again() {
    let mut h = Harness::new(ChatStyle::Aurora);
    add_groups(&mut h.world);
    h.st.contacts = true;
    let wide = egui::vec2(960.0, 560.0);
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), wide);
    let mut people = crate::ui::people::PeopleUi::default();
    people.pane_groups = true;
    let empty = aurora_i18n::tr!("people-group-details-empty");
    let texts = contacts_pane_frames(&mut h, &mut people, Vec::new());
    assert!(texts.iter().any(|t| t.source == empty), "the pane is wide, nothing shown yet");
    let row = texts
        .iter()
        .find(|t| t.source == "Night Owls")
        .expect("the group's row")
        .rect
        .center();
    let texts = contacts_pane_frames(&mut h, &mut people, click_frames(row));
    assert!(texts.iter().all(|t| t.source != empty), "the click shows the group");
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(640.0, 560.0));
    contacts_pane_frames(&mut h, &mut people, Vec::new());
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), wide);
    let texts = contacts_pane_frames(&mut h, &mut people, Vec::new());
    assert!(texts.iter().any(|t| t.source == "Builders Guild"), "the list is back");
    assert!(
        texts.iter().all(|t| t.source != empty),
        "the group's sheet is back, not an empty one"
    );
}

/// Who types in the nearby chat shows above the field, their name in the
/// ink (a layout that once took the fonts' lock twice and froze the
/// viewer at its first frame: this frame must end).
#[test]
fn the_field_says_who_types_nearby() {
    let mut h = Harness::new(ChatStyle::Aurora);
    h.st.nearby_typing = vec![BOB];
    h.st.nearby_count = 1;
    let texts = h.settle();
    let name = h.world.social.display_name_of(&BOB);
    assert!(
        texts.iter().any(|t| t.source.contains(&name) && t.source != name),
        "the typing line names {name}"
    );
}

/// The "New" line: away from a conversation, two lines arrive; back, it is
/// above them; what we write then, and lines arriving under our eyes, do
/// not move it; away and back with nothing new, it is gone. The window
/// without the focus counts as away; each conversation keeps its own.
#[test]
fn the_new_line_marks_what_arrived_while_away() {
    use std::collections::VecDeque;
    let mut lines: VecDeque<ChatLine> = (0..3).map(|k| line("Jane", JANE, ChatKind::Im, &format!("old {k}"))).collect();
    let mut nl = super::NewLines::default();
    let (jane, bob) = (Some(JANE), Some(BOB));
    // first sight, nothing unread: no line
    nl.frame(jane, 1, true, 10, &lines, 0);
    assert_eq!(nl.at(jane), None);
    // under our eyes: no line either
    lines.push_back(line("Jane", JANE, ChatKind::Im, "while looking"));
    nl.frame(jane, 2, true, 10, &lines, 1);
    assert_eq!(nl.at(jane), None, "a line arriving in sight");
    // Bob's conversation shown (frames 3-5), two lines arrive meanwhile
    nl.frame(bob, 3, true, 0, &VecDeque::new(), 0);
    lines.push_back(line("Jane", JANE, ChatKind::Im, "away 1"));
    lines.push_back(line("Jane", JANE, ChatKind::Im, "away 2"));
    nl.frame(jane, 6, true, 10, &lines, 2);
    assert_eq!(nl.at(jane), Some(14), "above the first line that arrived away");
    // we answer, Jane answers, under our eyes: it stays
    lines.push_back(line("Me", Uuid::nil(), ChatKind::OWN, "mine"));
    nl.frame(jane, 7, true, 10, &lines, 0);
    lines.push_back(line("Jane", JANE, ChatKind::Im, "reply"));
    nl.frame(jane, 8, true, 10, &lines, 1);
    assert_eq!(nl.at(jane), Some(14), "what we write never moves it");
    // the window closed (no frame 9-19) then reopened, nothing new: gone
    nl.frame(jane, 20, true, 10, &lines, 0);
    assert_eq!(nl.at(jane), None, "back with nothing new");
    // the viewer loses the focus, a line arrives, the focus comes back
    nl.frame(jane, 21, false, 10, &lines, 0);
    lines.push_back(line("Jane", JANE, ChatKind::Im, "while unfocused"));
    nl.frame(jane, 22, false, 10, &lines, 1);
    nl.frame(jane, 23, true, 10, &lines, 0);
    assert_eq!(nl.at(jane), Some(18), "the focus away counts as away");
    // only our own lines arrived while away (written from elsewhere): none
    nl.frame(bob, 24, true, 0, &VecDeque::new(), 0);
    lines.push_back(line("Me", Uuid::nil(), ChatKind::OWN, "from elsewhere"));
    nl.frame(jane, 25, true, 10, &lines, 0);
    assert_eq!(nl.at(jane), None, "no line above our own");
    assert_eq!(nl.at(bob), None, "each conversation its own");
}

/// The first sight of a conversation since the login: the lines unread
/// then are under the "New" line.
#[test]
fn the_new_line_on_first_sight_is_above_the_unread_lines() {
    use std::collections::VecDeque;
    let lines: VecDeque<ChatLine> = (0..5).map(|k| line("Jane", JANE, ChatKind::Im, &format!("l{k}"))).collect();
    let mut nl = super::NewLines::default();
    nl.frame(None, 1, true, 100, &lines, 2);
    assert_eq!(nl.at(None), Some(103));
}

/// Shown while the viewer has not the focus (just logged in, another
/// application in front): the unread lines keep their "New" line, and the
/// focus coming back does not take it away.
#[test]
fn the_new_line_waits_for_the_focus() {
    use std::collections::VecDeque;
    let lines: VecDeque<ChatLine> = (0..5).map(|k| line("Jane", JANE, ChatKind::Im, &format!("l{k}"))).collect();
    let mut nl = super::NewLines::default();
    nl.frame(None, 1, false, 0, &lines, 2);
    assert_eq!(nl.at(None), Some(3));
    nl.frame(None, 2, false, 0, &lines, 0);
    nl.frame(None, 3, true, 0, &lines, 0);
    assert_eq!(nl.at(None), Some(3), "still unseen when the focus comes");
    nl.frame(None, 4, true, 0, &lines, 0);
    assert_eq!(nl.at(None), Some(3));
}

#[test]
fn the_menu_boundary_ignores_our_replies_and_survives_focus_changes() {
    use std::collections::VecDeque;
    let mut lines = VecDeque::from([line("Jane", JANE, ChatKind::Im, "already seen")]);
    let mut nl = super::NewLines::default();
    nl.frame(Some(JANE), 1, true, 100, &lines, 0);
    nl.pause_at(Some(JANE), 101);
    lines.push_back(line("Me", Uuid::nil(), ChatKind::OWN, "our reply"));
    nl.frame(Some(JANE), 2, false, 100, &lines, 0);
    assert_eq!(nl.at(Some(JANE)), Some(102));
    lines.push_back(line("Jane", JANE, ChatKind::Im, "arrived during the menu"));
    nl.frame(Some(JANE), 3, false, 100, &lines, 1);
    assert_eq!(nl.at(Some(JANE)), Some(102));
    nl.frame(Some(JANE), 4, true, 100, &lines, 0);
    assert_eq!(
        nl.at(Some(JANE)),
        Some(102),
        "closing/refocusing preserves the first unread arrival"
    );
}

/// The first sight of a conversation with unread lines paints the "New"
/// line above the first of them.
#[test]
fn the_first_sight_of_unread_lines_paints_the_new_line() {
    let mut h = Harness::new(ChatStyle::Aurora);
    h.st.selected = Some(JANE);
    h.world.conversation_line(JANE, line("Jane", JANE, ChatKind::Im, "and one unread"));
    let session = h
        .world
        .social
        .ims
        .iter_mut()
        .find(|s| s.other == JANE)
        .expect("Jane's conversation");
    session.unread = 1;
    let texts = h.settle();
    assert!(
        texts
            .iter()
            .any(|t| t.source == aurora_i18n::upper(aurora_i18n::tr!("ui-chat-new-messages"))),
        "the New line is painted"
    );
}

/// The "New" line is drawn over the space already there: it appears when
/// the window takes the focus back and goes on the next absence with
/// nothing new, without either moving the messages around it (the report
/// of 2026-11-29, #5335).
#[test]
fn the_new_line_moves_no_message_when_it_appears_or_goes() {
    let mut h = Harness::new(ChatStyle::Aurora);
    h.st.selected = Some(JANE);
    for k in 0..40 {
        h.world
            .conversation_line(JANE, line("Jane", JANE, ChatKind::Im, &format!("old {k}")));
    }
    let settle = |h: &mut Harness| {
        let mut texts = Vec::new();
        for _ in 0..20 {
            texts = h.frame(Vec::new());
        }
        texts
    };
    let _ = settle(&mut h);
    // another application holds the focus; Jane answers there
    h.frames.focused = false;
    h.world.conversation_line(JANE, line("Jane", JANE, ChatKind::Im, "while away"));
    let away = settle(&mut h);
    let new_line = aurora_i18n::upper(aurora_i18n::tr!("ui-chat-new-messages"));
    let placed = last(&away, "old 38").top();
    // looking back shows the line, and moves no message
    h.frames.focused = true;
    let back = settle(&mut h);
    assert!(back.iter().any(|t| t.source == new_line), "the New line appears");
    assert_eq!(last(&back, "old 38").top(), placed, "coming back moves no message");
    assert_eq!(last(&back, "while away").top(), last(&away, "while away").top());
    // away again with nothing new: the line goes, and no message moves
    h.frames.focused = false;
    let away2 = settle(&mut h);
    assert!(away2.iter().any(|t| t.source == new_line), "the line is still there away");
    h.frames.focused = true;
    let back2 = settle(&mut h);
    assert!(!back2.iter().any(|t| t.source == new_line), "the line goes");
    assert_eq!(last(&back2, "old 38").top(), placed, "going moves no message");
}

/// The window's right edge dragged quickly in past the rail's threshold and
/// back out: the column takes its width at once on every frame (never
/// between the two, which kept the content wider than the window), and the
/// window follows the pointer all the way (the human's report of
/// 2026-10-16: it "shrinks a bit" and catches up).
#[test]
fn a_dragged_edge_is_followed_at_once() {
    let mut h = Harness::new(ChatStyle::Aurora);
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(700.0, 560.0));
    h.settle();
    let wide = h.rect(entry_id(Pinned::Local)).width();
    let window = |h: &Harness| {
        h.frames
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("conversations")))
            .expect("the window")
    };
    let start = window(&h);
    let grab = egui::pos2(start.right() - 1.0, start.center().y);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    h.frame(vec![egui::Event::PointerMoved(grab)]);
    h.frame(vec![button(grab, true)]);
    let mut widths = Vec::new();
    let mut gaps = Vec::new();
    for dx in [
        -40.0, -80.0, -120.0, -160.0, -200.0, -160.0, -120.0, -80.0, -40.0, 0.0, -100.0, -200.0,
    ] {
        let at = grab + egui::vec2(dx, 0.0);
        h.frame(vec![egui::Event::PointerMoved(at)]);
        widths.push(h.rect(entry_id(Pinned::Local)).width());
        gaps.push(window(&h).right() - at.x);
    }
    h.frame(vec![button(grab + egui::vec2(-200.0, 0.0), false)]);
    let narrow = widths.iter().copied().fold(f32::MAX, f32::min);
    assert!(narrow < wide - 50.0, "the rail was reached: {widths:?}");
    assert!(
        widths.iter().all(|w| (w - wide).abs() < 1.0 || (w - narrow).abs() < 1.0),
        "no column between its widths during the drag: {widths:?}"
    );
    assert!(
        gaps.iter().all(|g| (g - gaps[0]).abs() < 1.5),
        "the window follows the pointer: {gaps:?}"
    );
}

/// Each edge and a corner of the window dragged quickly in and out, past
/// its minimum: the edges that are not dragged never move, on any frame
/// (the human's report of 2026-10-16: the opposite edge jumped for a frame
/// then came back).
#[test]
fn the_fixed_edges_stay_while_one_is_dragged_fast() {
    // (grab point from the window's rect, direction of the drag, which
    // sides move: left, right, top, bottom)
    type Grab = fn(egui::Rect) -> egui::Pos2;
    let cases: [(&str, Grab, egui::Vec2, [bool; 4]); 5] = [
        (
            "right",
            |r| egui::pos2(r.right() - 1.0, r.center().y),
            egui::vec2(-1.0, 0.0),
            [false, true, false, false],
        ),
        (
            "left",
            |r| egui::pos2(r.left() + 1.0, r.center().y),
            egui::vec2(1.0, 0.0),
            [true, false, false, false],
        ),
        (
            "bottom",
            |r| egui::pos2(r.center().x, r.bottom() - 1.0),
            egui::vec2(0.0, -1.0),
            [false, false, false, true],
        ),
        (
            "top",
            |r| egui::pos2(r.center().x, r.top() + 1.0),
            egui::vec2(0.0, 1.0),
            [false, false, true, false],
        ),
        (
            "corner",
            |r| r.right_bottom() - egui::vec2(6.0, 6.0),
            egui::vec2(-1.0, -1.0),
            [false, true, false, true],
        ),
    ];
    for (name, grab_of, dir, moves) in cases {
        for style in [ChatStyle::Aurora, ChatStyle::Legacy] {
            let mut h = Harness::new(style);
            h.st.selected = Some(JANE);
            crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(200.0, 150.0), egui::vec2(800.0, 560.0));
            h.settle();
            let window = |h: &Harness| {
                h.frames
                    .ctx
                    .memory(|m| m.area_rect(egui::Id::unique("conversations")))
                    .expect("the window")
            };
            let start = window(&h);
            let grab = grab_of(start);
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            h.frame(vec![egui::Event::PointerMoved(grab)]);
            h.frame(vec![button(grab, true)]);
            let mut rects = Vec::new();
            // quick flicks: 150 points a frame, in past the minimum and out
            for d in [150.0, 300.0, 450.0, 600.0, 450.0, 150.0, -100.0, 200.0, 500.0, 0.0, 600.0, 0.0] {
                h.frame(vec![egui::Event::PointerMoved(grab + dir * d)]);
                rects.push(window(&h));
            }
            h.frame(vec![button(grab, false)]);
            let sides = |r: egui::Rect| [r.left(), r.right(), r.top(), r.bottom()];
            let fixed = sides(start);
            for (k, r) in rects.iter().enumerate() {
                for (s, (&now, &was)) in sides(*r).iter().zip(fixed.iter()).enumerate() {
                    assert!(
                        moves[s] || (now - was).abs() < 0.5,
                        "{name} {style:?}, frame {k}: side {s} moved from {was} to {now} ({rects:?})"
                    );
                }
            }
        }
    }
}

/// The window's height dragged, slowly and quickly, by its bottom edge
/// then by its top edge, in a short conversation and in one longer than the
/// window: the messages keep their place against the field (bottom edge:
/// they slide with it) and on the screen (top edge), on every frame; the
/// Legacy style's short conversation, standing at the top, against the
/// window's top (the human's report of 2026-10-16: the lines "hop" while
/// the window moves).
#[test]
fn the_messages_stay_put_while_the_height_is_dragged() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact, ChatStyle::Legacy] {
        for long in [false, true] {
            let mut h = Harness::new(style);
            if long {
                for k in 0..40 {
                    h.world
                        .conversation_line(JANE, line("Jane", JANE, ChatKind::Im, &format!("line {k}")));
                }
            }
            let last = if long { "line 39" } else { "hello from Jane" };
            h.st.selected = Some(JANE);
            crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(200.0, 150.0), egui::vec2(800.0, 560.0));
            h.settle();
            h.settle();
            let window = |h: &Harness| {
                h.frames
                    .ctx
                    .memory(|m| m.area_rect(egui::Id::unique("conversations")))
                    .expect("the window")
            };
            for (edge, steps) in [
                ("bottom slow", [-7.3_f32; 12].to_vec()),
                ("bottom fast", vec![-80.0, -80.0, -80.0, 120.0, 120.0, -60.5, 60.5]),
                ("top slow", [7.3_f32; 12].to_vec()),
                ("top fast", vec![80.0, 80.0, 80.0, -120.0, -120.0, 60.5, -60.5]),
            ] {
                let start = window(&h);
                let top = edge.starts_with("top");
                let grab = if top {
                    egui::pos2(start.center().x, start.top() + 1.0)
                } else {
                    egui::pos2(start.center().x, start.bottom() - 1.0)
                };
                let button = |pos, pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                h.frame(vec![egui::Event::PointerMoved(grab)]);
                h.frame(vec![button(grab, true)]);
                let mut at = grab;
                let mut seen = Vec::new();
                for dy in steps {
                    at.y += dy;
                    let texts = h.frame(vec![egui::Event::PointerMoved(at)]);
                    let row = last_text(&texts, last);
                    let w = window(&h);
                    // against the window's bottom (the field), or on the screen;
                    // a short conversation of the Legacy style stands at the
                    // top: against the window's top
                    seen.push(if !long && style == ChatStyle::Legacy {
                        row.top() - w.top()
                    } else if top {
                        row.top()
                    } else {
                        row.top() - w.bottom()
                    });
                }
                h.frame(vec![button(at, false)]);
                h.settle();
                assert!(
                    seen.iter().all(|y| (y - seen[0]).abs() < 0.01),
                    "{style:?}, {} conversation, {edge}: {seen:?}",
                    if long { "long" } else { "short" }
                );
            }
        }
    }
}

/// Where the last text `source` is painted, if it is.
fn last_text(texts: &[crate::ui::widgets::elide_tests::Text], source: &str) -> egui::Rect {
    texts
        .iter()
        .rev()
        .find(|t| t.source == source)
        .map_or(egui::Rect::NOTHING, |t| t.rect)
}

const GROUP: Uuid = Uuid::from_u128(0x6);

/// Whether a text `label` is painted.
fn shown(texts: &[crate::ui::widgets::elide_tests::Text], label: &str) -> bool {
    texts.iter().any(|t| t.source == label)
}

/// The right-click menu of a private conversation in the column: Close and
/// its call, the resident's own menu (the one of their name) and the rows
/// the conversation item adds; its Close closes the conversation.
#[test]
fn a_private_conversation_opens_its_menu_in_the_column() {
    let mut h = Harness::new(ChatStyle::Aurora);
    h.settle();
    let jane = h.rect(entry_id(Pinned::Conversation(JANE)));
    let texts = h.right_click(jane.center());
    let close = aurora_i18n::tr!("ui-chat-close-conversation");
    for label in [
        close,
        aurora_i18n::tr!("common-voice-call"),
        aurora_i18n::tr!("common-view-profile"),
        aurora_i18n::tr!("common-copy-name"),
        aurora_i18n::tr!("common-pay"),
    ] {
        assert!(shown(&texts, label), "{label:?} in the menu");
    }
    assert!(!shown(&texts, aurora_i18n::tr!("people-group-profile")), "no group rows");
    h.click(last(&texts, close).center());
    assert!(h.actions.iter().any(|a| matches!(a, ConvAction::Close(id) if *id == JANE)));
}

/// A group's conversation: Close, its call, the transcript and the group's
/// actions (profile, activate unless it is the active group, stop its
/// chat, leave), none of a resident's.
#[test]
fn a_group_conversation_opens_the_group_actions() {
    use crate::ui::context::{CtxAction, take_requests};
    let mut h = Harness::new(ChatStyle::Aurora);
    h.world.groups.groups.push(aurora_net::GroupMembership {
        id: GROUP,
        name: "Builders".into(),
        insignia: Uuid::nil(),
        powers: 0,
        accept_notices: true,
        list_in_profile: true,
        contribution: 0,
    });
    h.world.conversation_line(GROUP, line("Bob", BOB, ChatKind::Im, "hello builders"));
    h.world.calls.voice_enabled = true;
    h.settle();
    let group = h.rect(entry_id(Pinned::Conversation(GROUP)));
    let texts = h.right_click(group.center());
    let activate = aurora_i18n::tr!("ui-chat-menu-activate-group");
    let call = aurora_i18n::tr!("common-voice-call");
    assert!(
        shown(&texts, aurora_i18n::tr!("ui-chat-close-conversation"))
            || shown(&texts, aurora_i18n::tr!("ui-chat-close-conversation-leave"))
    );
    for label in [
        call,
        aurora_i18n::tr!("common-view-conversation-history"),
        aurora_i18n::tr!("people-group-profile"),
        activate,
        aurora_i18n::tr!("common-stop-receiving-this-group-s-chat"),
        aurora_i18n::tr!("ui-contacts-leave-group"),
    ] {
        assert!(shown(&texts, label), "{label:?} in the menu");
    }
    assert!(!shown(&texts, aurora_i18n::tr!("common-view-profile")), "no resident rows");
    take_requests(&h.frames.ctx);
    h.click(last(&texts, activate).center());
    let asked = take_requests(&h.frames.ctx);
    assert!(
        asked.iter().any(|a| matches!(a, CtxAction::ActivateGroup(id) if *id == GROUP)),
        "{asked:?}"
    );
    // the active group already: greyed
    h.world.groups.active = GROUP;
    h.settle();
    let texts = h.right_click(group.center());
    h.click(last(&texts, activate).center());
    assert!(take_requests(&h.frames.ctx).is_empty(), "nothing asked from a greyed row");
    let texts = h.right_click(group.center());
    h.click(last(&texts, call).center());
    assert!(h.actions.iter().any(|a| matches!(a, ConvAction::Call(id) if *id == GROUP)));
}

/// The same Close All command is available from nearby chat, but never closes it.
#[test]
fn close_all_ims_leaves_sessions_and_preserves_detached_nearby() {
    let mut h = Harness::new(ChatStyle::Aurora);
    let group = Uuid::from_u128(0x1234);
    h.world.groups.sessions.entry(group).or_default().group = true;
    h.world.conversation_line(group, line("Jane", JANE, ChatKind::Im, "group"));
    h.settle();
    let local = h.rect(entry_id(Pinned::Local));
    let label = aurora_i18n::tr!("ui-chat-close-all-ims");
    let texts = h.right_click(local.center());
    h.click(last(&texts, label).center());
    assert!(h.actions.iter().any(|a| matches!(a, ConvAction::CloseAll)));
    h.st.selected = Some(JANE);
    h.st.popped.pop_out(Some(BOB), false, false, false);
    h.st.popped.pop_out(None, false, false, false);

    h.st.request_close_all(&mut h.world, true);
    assert!(h.world.social.ims.is_empty());
    assert!(h.st.selected.is_none());
    assert!(h.world.groups.sessions.is_empty());
    assert!(!h.st.popped.contains(Some(BOB)));
    assert!(h.st.popped.contains(None));
    assert!(h.open);
    assert!(
        h.world
            .groups
            .out
            .iter()
            .any(|cmd| matches!(cmd, aurora_net::NetCommand::SendImDialog { id, dialog, .. }
        if *id == group && *dialog == crate::world::groups::dialog::SESSION_LEAVE))
    );

    h.st.popped.remove(None);
    h.actions.clear();
    h.settle();
    let local = h.rect(entry_id(Pinned::Local));
    let texts = h.right_click(local.center());
    h.click(last(&texts, label).center());
    assert!(!h.actions.iter().any(|a| matches!(a, ConvAction::CloseAll)));
}

#[test]
fn close_all_ims_prompts_for_voice_and_cancel_keeps_every_session() {
    let mut h = Harness::new(ChatStyle::Aurora);
    h.world.start_call(JANE);
    h.world.calls.active.as_mut().unwrap().state = crate::world::calls::CallState::Connected;
    h.st.request_close_all(&mut h.world, true);
    let texts = h.settle();
    assert!(shown(&texts, aurora_i18n::tr!("ui-chat-close-all-ims-question")));
    h.click(last(&texts, aurora_i18n::tr!("ui-context-do-not-show-again")).center());
    h.click(last(&texts, aurora_i18n::tr!("common-cancel")).center());
    assert!(h.st.close_all_prompt.is_none());
    assert!(h.confirm_close_all_ims);
    assert!(h.world.call_of(&JANE).is_some());
    assert_eq!(h.world.social.ims.len(), 2);

    h.st.request_close_all(&mut h.world, true);
    let texts = h.settle();
    h.click(last(&texts, aurora_i18n::tr!("ui-context-do-not-show-again")).center());
    h.click(last(&texts, aurora_i18n::tr!("common-ok")).center());
    assert!(!h.confirm_close_all_ims);
    assert!(h.world.calls.active.is_none());
    assert!(h.world.social.ims.is_empty());

    h.world.start_call(BOB);
    h.world.calls.active.as_mut().unwrap().state = crate::world::calls::CallState::Connected;
    h.st.request_close_all(&mut h.world, h.confirm_close_all_ims);
    assert!(h.st.close_all_prompt.is_none());
    assert!(h.world.calls.active.is_none());
    assert!(h.world.social.ims.is_empty());
}

/// Nearby chat offers its transcript and has no individual Close action.
#[test]
fn the_nearby_chat_menu_holds_its_transcript() {
    let mut h = Harness::new(ChatStyle::Aurora);
    h.settle();
    let local = h.rect(entry_id(Pinned::Local));
    let texts = h.right_click(local.center());
    assert!(shown(&texts, aurora_i18n::tr!("common-view-conversation-history")));
    assert!(!shown(&texts, aurora_i18n::tr!("ui-chat-close-conversation")));
    assert!(!shown(&texts, aurora_i18n::tr!("common-voice-call")));
}

/// The tabs of the Bubbles and Lines styles open the same menu.
#[test]
fn the_tabs_of_the_other_styles_open_the_menu() {
    for style in [ChatStyle::Bubbles, ChatStyle::Legacy] {
        let mut h = Harness::new(style);
        let texts = h.settle();
        let name = h.world.session_title(&JANE);
        // the tab: the leftmost text with the conversation's name
        let tab = texts
            .iter()
            .filter(|t| t.source == name)
            .min_by(|a, b| a.rect.left().total_cmp(&b.rect.left()))
            .expect("the tab is drawn")
            .rect;
        let texts = h.right_click(tab.center());
        let close = aurora_i18n::tr!("ui-chat-close-conversation");
        assert!(shown(&texts, close), "{style:?}");
        assert!(shown(&texts, aurora_i18n::tr!("ui-chat-close-all-ims")), "{style:?}");
        assert!(shown(&texts, aurora_i18n::tr!("common-view-profile")), "{style:?}");
        h.click(last(&texts, close).center());
        assert!(
            h.actions.iter().any(|a| matches!(a, ConvAction::Close(id) if *id == JANE)),
            "{style:?}"
        );
    }
}

/// Compare the whole painted text with the button disabled: any unwanted
/// label is caught, whatever its wording or unread count.
fn assert_no_latest_button(h: &mut Harness) {
    let texts = |h: &mut Harness| {
        // Scrolling and overscroll can still move the viewport after twelve
        // frames. Compare steady frames, with no pointer tooltip appearing.
        h.frame(vec![egui::Event::PointerGone]);
        let mut previous = Vec::new();
        let mut steady = 0;
        for _ in 0..240 {
            let current = h.frame(Vec::new()).into_iter().map(|t| t.source).collect::<Vec<_>>();
            if current == previous {
                steady += 1;
                if steady >= 24 {
                    return current;
                }
            } else {
                steady = 0;
                previous = current;
            }
        }
        panic!("the conversation's painted text did not settle");
    };
    let shown = texts(h);
    h.st.hide_latest = true;
    let hidden = texts(h);
    h.st.hide_latest = false;
    assert_eq!(shown, hidden, "{:?}: no latest-message button should be painted", h.st.style);
}

/// Scrolling alone shows no button (#2364). New messages bring it up; its
/// click reaches the end and clears the count, in every style and window.
#[test]
fn the_latest_button_brings_the_end_back() {
    // Measure every row deterministically: a busy machine must not change
    // which old lines are painted between the two visibility snapshots.
    crate::ui::chat::view::measure_rows_per_frame(Some(usize::MAX));
    let two = aurora_i18n::tr!("ui-chat-latest-new", count = 2usize);
    let count = |texts: &[crate::ui::widgets::elide_tests::Text], s: &str| texts.iter().filter(|t| t.source == s).count();
    for style in [ChatStyle::Aurora, ChatStyle::Compact, ChatStyle::Bubbles, ChatStyle::Legacy] {
        for detached in [false, true] {
            let mut h = Harness::new(style);
            for k in 0..60 {
                h.world
                    .conversation_line(JANE, line("Jane", JANE, ChatKind::Im, &format!("old {k}")));
            }
            h.st.selected = Some(JANE);
            if detached {
                h.st.demo_pop_out(&h.frames.ctx, Some(JANE), egui::pos2(40.0, 40.0), egui::vec2(420.0, 500.0));
            }
            h.settle();
            assert_no_latest_button(&mut h);
            h.st.views.get_mut(&Some(JANE)).expect("the conversation was drawn").scroll_to(0);
            assert_no_latest_button(&mut h);
            assert!(
                h.st.views[&Some(JANE)].below() > 300.0,
                "{style:?}, detached={detached}: at the top"
            );
            // Notices and blocked messages do not count. Someone else's
            // lines leave the reader scrolled up (#5590).
            h.world
                .conversation_line(JANE, line("System", uuid::Uuid::nil(), ChatKind::System, "notice"));
            let mut blocked = line("Jane", JANE, ChatKind::Im, "blocked");
            blocked.blocked = true;
            h.world.conversation_line(JANE, blocked);
            assert_no_latest_button(&mut h);
            assert!(
                h.st.views[&Some(JANE)].below() > 300.0,
                "{style:?}, detached={detached}: still at the top"
            );
            h.world.conversation_line(JANE, line("Jane", JANE, ChatKind::Im, "new 1"));
            h.world.conversation_line(JANE, line("Jane", JANE, ChatKind::Im, "new 2"));
            let texts = h.settle();
            assert!(
                h.st.views[&Some(JANE)].below() > 300.0,
                "{style:?}, detached={detached}: someone else's lines stay up"
            );
            let away = count(&texts, "new 2");
            h.click(painted(&texts, &two).rect.center());
            let texts = (0..12).map(|_| h.frame(Vec::new())).last().unwrap_or_default();
            assert_eq!(count(&texts, "new 2"), away + 1, "{style:?}, detached={detached}: the end in sight");
            assert_no_latest_button(&mut h);
            h.world.conversation_line(JANE, line("Jane", JANE, ChatKind::Im, "after"));
            assert_eq!(count(&h.settle(), "after"), away + 1, "{style:?}, detached={detached}");
            // Returning to old messages must not resurrect the cleared count.
            h.st.views.get_mut(&Some(JANE)).expect("the conversation was drawn").scroll_to(0);
            assert_no_latest_button(&mut h);
        }
    }
    crate::ui::chat::view::measure_rows_per_frame(None);
}

/// A chat of sixty residents asks for the pictures of those in sight, though
/// every row is laid out to learn its height, in every style that shows
/// pictures (the compact one has none).
#[test]
fn a_chat_asks_for_the_pictures_of_the_senders_in_sight() {
    let id = |k: u128| Uuid::from_u128(0x6539_0000 + k);
    // every row out of sight is measured at once, whatever the PC's speed
    crate::ui::chat::view::measure_rows_per_frame(Some(usize::MAX));
    for style in [ChatStyle::Aurora, ChatStyle::Compact, ChatStyle::Bubbles, ChatStyle::Legacy] {
        let mut h = Harness::new(style);
        for k in 0..60 {
            let kind = ChatKind::Local(aurora_net::ChatType::Normal);
            h.world.chat.push_back(line(&format!("Member{k} Tester"), id(k), kind, "hello"));
        }
        h.st.selected = None;
        // opened at its end, every row measured on the way
        h.settle();
        let asked = &h.st.wanted_pics;
        assert!(!asked.contains(&id(0)), "{style:?}: the oldest line is out of sight");
        if style != ChatStyle::Compact {
            assert!(asked.contains(&id(59)), "{style:?}: the newest is in sight");
        }
    }
    crate::ui::chat::view::measure_rows_per_frame(None);
}

/// Scrolling up and sending our own line jumps back to the end. Someone
/// else's line leaves the reader where they are and shows the new-message
/// button (#5590).
#[test]
fn sending_our_own_line_returns_to_the_end() {
    crate::ui::chat::view::measure_rows_per_frame(Some(usize::MAX));
    let one = aurora_i18n::tr!("ui-chat-latest-new", count = 1usize);
    let has = |texts: &[crate::ui::widgets::elide_tests::Text], s: &str| texts.iter().any(|t| t.source == s);
    for style in [ChatStyle::Aurora, ChatStyle::Legacy] {
        let mut h = Harness::new(style);
        for k in 0..60 {
            h.world
                .conversation_line(JANE, line("Jane", JANE, ChatKind::Im, &format!("old {k}")));
        }
        h.st.selected = Some(JANE);
        h.settle();
        h.st.views.get_mut(&Some(JANE)).expect("the conversation was drawn").scroll_to(0);
        h.settle();
        assert!(h.st.views[&Some(JANE)].below() > 300.0, "{style:?}: scrolled up");

        h.world.conversation_line(JANE, line("Jane", JANE, ChatKind::Im, "from Jane"));
        let texts = h.settle();
        assert!(h.st.views[&Some(JANE)].below() > 300.0, "{style:?}: someone else's line stays up");
        assert!(texts.iter().any(|t| t.source == one), "{style:?}: the new button");

        let mut logged = line("You", h.world.agent_id, ChatKind::OWN, "from the log");
        logged.origin = Origin::Log;
        h.world.conversation_line(JANE, logged);
        h.settle();
        assert!(h.st.views[&Some(JANE)].below() > 300.0, "{style:?}: a logged line stays up");

        h.world
            .conversation_line(JANE, line("You", h.world.agent_id, ChatKind::OWN, "our line"));
        let texts = h.settle();
        assert!(
            h.st.views[&Some(JANE)].below() < 1.0,
            "{style:?}: our line follows the end, below {}",
            h.st.views[&Some(JANE)].below()
        );
        assert!(has(&texts, "our line"), "{style:?}: our line is in sight");
        // The count fades out. Once it is gone, nothing of the button remains.
        assert_no_latest_button(&mut h);
    }
    crate::ui::chat::view::measure_rows_per_frame(None);
}

/// The Aurora box grows with its text up to thirty rows, its buttons level
/// with the first line, while the messages keep their end in sight; past
/// what the window has room for it scrolls, the messages keeping their
/// least height (human request of 2026-11-15).
#[test]
fn the_box_grows_to_thirty_rows_and_the_messages_keep_their_end() {
    let field = egui::Id::unique(("conv_input", Some(JANE)));
    let mut h = Harness::new(ChatStyle::Aurora);
    for k in 0..60 {
        h.world
            .conversation_line(JANE, line("Jane", JANE, ChatKind::Im, &format!("old {k}")));
    }
    h.st.selected = Some(JANE);
    for _ in 0..4 {
        h.settle();
    }
    // one row: the button's height (nothing stored while it is the least)
    let one = crate::ui::chat::input::height(&h.frames.ctx, field, 28.0);
    let has = |texts: &[crate::ui::widgets::elide_tests::Text], s: &str| texts.iter().any(|t| t.source == s);
    let field_text = |texts: &[crate::ui::widgets::elide_tests::Text]| {
        texts
            .iter()
            .find(|t| t.source.starts_with("row 1\n"))
            .map(|t| t.rect)
            .expect("the field's text drawn")
    };
    *h.st.draft_mut(Some(JANE)) = (1..=12).map(|k| format!("row {k}")).collect::<Vec<_>>().join("\n");
    let texts = (0..12).map(|_| h.frame(Vec::new())).last().unwrap_or_default();
    let twelve = crate::ui::chat::input::height(&h.frames.ctx, field, 28.0);
    let text = field_text(&texts);
    // every row in sight: the field as tall as its text, past four rows
    assert!(
        twelve >= text.height() && twelve > one * 4.0,
        "{one} -> {twelve}, text {}",
        text.height()
    );
    assert!(has(&texts, "old 59"), "the last message still in sight");
    assert!(h.st.views[&Some(JANE)].below() < 1.0, "still following the end");
    // the emoji button level with the first row, not centred on the box
    let emoji = h.rect(crate::ui::chat::sidebar::control_id("box-mood-smile-filled"));
    assert!((emoji.center().y - text.top()).abs() < 16.0, "{emoji:?} {text:?}");
    // far more than the window holds: it stops growing, the messages keep
    // their least height and the last of them shows
    *h.st.draft_mut(Some(JANE)) = (1..=80).map(|k| format!("row {k}")).collect::<Vec<_>>().join("\n");
    let texts = (0..12).map(|_| h.frame(Vec::new())).last().unwrap_or_default();
    let tall = crate::ui::chat::input::height(&h.frames.ctx, field, 28.0);
    let rows = field_text(&texts).height() / 80.0;
    assert!(tall <= rows * 30.0 + 12.0, "{tall} for rows of {rows}");
    assert!(has(&texts, "old 59"), "the last message still in sight");
    // a draft already long when the conversation opens: the same
    let mut h = Harness::new(ChatStyle::Aurora);
    for k in 0..60 {
        h.world
            .conversation_line(JANE, line("Jane", JANE, ChatKind::Im, &format!("old {k}")));
    }
    h.st.selected = Some(JANE);
    *h.st.draft_mut(Some(JANE)) = (1..=12).map(|k| format!("row {k}")).collect::<Vec<_>>().join("\n");
    let texts = (0..12).map(|_| h.frame(Vec::new())).last().unwrap_or_default();
    assert!(has(&texts, "old 59"), "opened with a long draft: the last message in sight");
    assert!(h.st.views[&Some(JANE)].below() < 1.0, "opened with a long draft: following the end");
}

/// With the button turned off (Preferences › Chat › Conversations), a
/// conversation scrolled away from its end shows none, even when lines come
/// in, and the reader stays where they are, in both windows.
#[test]
fn the_latest_button_can_be_turned_off() {
    let two = aurora_i18n::tr!("ui-chat-latest-new", count = 2usize);
    let has = |texts: &[crate::ui::widgets::elide_tests::Text], s: &str| texts.iter().any(|t| t.source == s);
    for style in [ChatStyle::Aurora, ChatStyle::Legacy] {
        let mut h = Harness::new(style);
        h.st.hide_latest = true;
        for k in 0..60 {
            h.world
                .conversation_line(JANE, line("Jane", JANE, ChatKind::Im, &format!("old {k}")));
        }
        h.st.selected = Some(JANE);
        h.settle();
        h.st.demo_scroll = Some(JANE);
        h.settle();
        h.settle();
        assert!(h.st.demo_scrolled, "{style:?}");
        let texts = (0..12).map(|_| h.frame(Vec::new())).last().unwrap_or_default();
        assert!(has(&texts, "old 0"), "{style:?}: at the top");
        h.world.conversation_line(JANE, line("Jane", JANE, ChatKind::Im, "new 1"));
        h.world.conversation_line(JANE, line("Jane", JANE, ChatKind::Im, "new 2"));
        let texts = (0..12).map(|_| h.frame(Vec::new())).last().unwrap_or_default();
        assert!(!has(&texts, &two), "{style:?}: no count either");
        assert!(has(&texts, "old 0"), "{style:?}: the reader stays at the top");
    }
}

/// The column's entries say the last line with its links by their labels,
/// as the thread shows them, never the raw `secondlife:///app` address
/// (#947): the nearby chat's entry and a conversation's.
#[test]
fn the_column_previews_show_link_labels() {
    let (lune, group) = (Uuid::from_u128(0x71), Uuid::from_u128(0x72));
    let mut h = Harness::new(ChatStyle::Aurora);
    h.world.social.names.insert(lune, "Lune Étoilée".into());
    h.world.land.group_names.insert(group, "Cercle des Brumes".into());
    let said = format!(
        "join secondlife:///app/group/{group}/about with secondlife:///app/agent/{lune}/about at secondlife:///app/teleport/Pinede/1/2/3"
    );
    h.world
        .chat
        .push_back(line("Nova Demo", BOB, ChatKind::Local(aurora_net::ChatType::Normal), &said));
    h.world.conversation_line(
        JANE,
        line("Jane", JANE, ChatKind::Im, &format!("ask secondlife:///app/agent/{lune}/about")),
    );
    let texts = h.settle();
    // (a teleport link reads "Teleport to Pinede (1,2,3)", in the language's
    // order: Japanese puts the place first)
    assert!(
        texts.iter().any(|t| {
            let (_, preview) = t
                .source
                .split_once(" · Nova : join Cercle des Brumes with Lune Étoilée at ")
                .unwrap_or_default();
            preview.contains("Pinede (1,2,3)")
        }),
        "the nearby chat's entry: {:?}",
        texts.iter().map(|t| &t.source).collect::<Vec<_>>()
    );
    assert!(texts.iter().any(|t| t.source.ends_with("ask Lune Étoilée")), "Jane's entry");
    assert!(texts.iter().all(|t| !t.source.contains("secondlife:")), "no raw address anywhere");
}

/// Adding a resident to a conversation with one resident turns it into a
/// conference, and the new conference's field takes the keyboard: FSFloaterIM::
/// addP2PSessionParticipants → startConference → FSFloaterIM::show →
/// setFocus(true) → focusFirstItem (indra/newview/fsfloaterim.cpp). The
/// keyboard follows the conference to the server's session id.
#[test]
fn a_conference_made_from_a_p2p_chat_takes_the_keyboard() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact, ChatStyle::Bubbles, ChatStyle::Legacy] {
        let mut h = Harness::new(style);
        h.st.selected = Some(JANE);
        h.st.conv_focus_request = true;
        h.settle();
        let field = |c: Uuid| egui::Id::unique(("conv_input", Some(c)));
        assert!(
            h.frames.ctx.memory(|m| m.has_focus(field(JANE))),
            "{style:?}: the P2P field starts with the keyboard"
        );
        h.world.convert_to_conference(JANE, vec![BOB]);
        let temp = h.world.social.focus_im.expect("the new conference is shown");
        assert!(h.world.social.focus_im_to_type, "{style:?}: ready to type in");
        h.settle();
        assert_eq!(h.st.selected, Some(temp));
        assert!(
            h.frames.ctx.memory(|m| m.has_focus(field(temp))),
            "{style:?}: the new conference takes the keyboard"
        );
        h.frame(vec![egui::Event::Text("hi".into())]);
        assert_eq!(h.st.draft_mut(Some(temp)), "hi", "{style:?}");
        // processSessionInitializedReply: the server's id replaces ours, and
        // the conversation keeps the keyboard
        let real = Uuid::from_u128(0xC0FFEE);
        h.world.apply(aurora_net::NetEvent::SessionStarted {
            temp_session: temp,
            session: real,
            success: true,
            error: String::new(),
            agents: Vec::new(),
        });
        h.settle();
        assert_eq!(h.st.selected, Some(real));
        assert!(
            h.frames.ctx.memory(|m| m.has_focus(field(real))),
            "{style:?}: the server's id keeps the keyboard"
        );
        h.frame(vec![egui::Event::Text("!".into())]);
        assert_eq!(
            h.st.draft_mut(Some(real)),
            "hi!",
            "{style:?}: the draft and caret stay in the conference"
        );
        assert!(!h.st.drafts.contains_key(&Some(temp)), "the temporary editor is gone");
        assert!(h.st.draft_mut(None).is_empty(), "{style:?}: not in the nearby chat");
    }
}

/// The server may acknowledge a new conference after the user has started
/// writing elsewhere. The server ID follows the draft, not the keyboard.
#[test]
fn a_voice_conference_takes_focus_once_and_keeps_its_draft_after_switching_chats() {
    for detached in [false, true] {
        let mut h = Harness::new(ChatStyle::Aurora);
        h.st.own_windows = detached;
        h.world.calls.voice_enabled = true;
        h.world.start_conference(vec![JANE, BOB]);
        let temp = h.world.social.focus_im.expect("outgoing voice conference");
        h.settle();
        let field = |c| egui::Id::unique(("conv_input", Some(c)));
        assert!(h.frames.ctx.memory(|m| m.has_focus(field(temp))));
        h.frame(vec![egui::Event::Text("conference draft".into())]);
        h.world.focus_conversation(JANE, true);
        h.settle();
        h.frame(vec![egui::Event::Text("to Jane".into())]);
        assert!(h.frames.ctx.memory(|m| m.has_focus(field(JANE))));
        let real = Uuid::from_u128(0xC0FFEE);
        h.world.apply(aurora_net::NetEvent::SessionStarted {
            temp_session: temp,
            session: real,
            success: true,
            error: String::new(),
            agents: Vec::new(),
        });
        assert!(h.world.social.focus_im.is_none(), "the reply does not open a conversation");
        h.settle();
        assert!(h.frames.ctx.memory(|m| m.has_focus(field(JANE))));
        h.frame(vec![egui::Event::Text("!".into())]);
        assert_eq!(h.st.draft_mut(Some(JANE)), "to Jane!");
        assert_eq!(h.st.draft_mut(Some(real)), "conference draft");
        assert!(!h.st.popped.contains(Some(temp)));
        assert_eq!(h.st.popped.contains(Some(real)), detached);
        assert!(!h.st.drafts.contains_key(&Some(temp)));
        assert!(h.st.draft_mut(None).is_empty());
    }
}

#[test]
fn conference_ack_keeps_the_picker_in_its_own_window() {
    let ctx = egui::Context::default();
    let unrelated = Uuid::from_u128(17);
    for (before, after) in [
        (None, None),
        (Some(None), Some(None)),
        (Some(Some(None)), Some(Some(None))),
        (Some(Some(Some(unrelated))), Some(Some(Some(unrelated)))),
        (Some(Some(Some(JANE))), Some(Some(Some(BOB)))),
    ] {
        let mut st = ChatUi {
            picker_window: before,
            ..Default::default()
        };
        st.rekey_conference(&ctx, JANE, BOB);
        assert_eq!(st.picker_window, after);
    }
}

#[test]
fn conference_ack_keeps_the_active_search_or_filter_editor() {
    use super::super::find;

    let (temp, real) = (Some(JANE), Some(BOB));
    for field in [find::field_id, find::filter_id] {
        let ctx = egui::Context::default();
        let mut st = ChatUi::default();
        ctx.memory_mut(|m| m.request_focus(field(temp)));
        st.rekey_conference(&ctx, JANE, BOB);
        assert!(ctx.memory(|m| m.has_focus(field(real))));
    }
}

#[test]
fn enter_returns_to_the_last_editor_after_a_conference_ack_with_the_keyboard_in_world() {
    let field = |id| egui::Id::unique(("conv_input", Some(id)));
    for switch_first in [false, true] {
        let mut h = Harness::new(ChatStyle::Aurora);
        h.st.enter_last_field = true;
        h.world.start_text_conference(vec![JANE, BOB]);
        let temp = h.world.social.focus_im.expect("outgoing conference");
        h.settle();
        h.frame(vec![egui::Event::Text("a draft".into())]);
        let last = if switch_first {
            h.world.focus_conversation(JANE, true);
            h.settle();
            h.frame(vec![egui::Event::Text("private".into())]);
            JANE
        } else {
            temp
        };
        assert!(h.frames.ctx.memory(|m| m.has_focus(field(last))));
        h.frames.ctx.memory_mut(|m| m.surrender_focus(field(last)));
        h.st.let_keyboard_go();
        let real = Uuid::from_u128(0xC0FFEE);
        h.world.apply(aurora_net::NetEvent::SessionStarted {
            temp_session: temp,
            session: real,
            success: true,
            error: String::new(),
            agents: Vec::new(),
        });
        h.settle();
        assert!(
            h.frames.ctx.memory(|m| m.focused()).is_none(),
            "the reply leaves the keyboard in the world"
        );
        let world = &h.world;
        h.st.start_chat(&h.frames.ctx, h.open, |id| {
            world.social.has_session(id) || world.groups.sessions.contains_key(id)
        });
        h.settle();
        let expected = if switch_first { JANE } else { real };
        assert!(h.frames.ctx.memory(|m| m.has_focus(field(expected))));
        h.frame(vec![egui::Event::Text("!".into())]);
        assert_eq!(h.st.draft_mut(Some(expected)), if switch_first { "private!" } else { "a draft!" });
    }
}

/// Send IM and the column's "new conversation" ask for a conversation and
/// its field takes the keyboard (LLAvatarActions::startIM → FSFloaterIM::show
/// → setFocus).
#[test]
fn a_conversation_the_user_starts_takes_the_keyboard() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact, ChatStyle::Bubbles, ChatStyle::Legacy] {
        let mut h = Harness::new(style);
        h.world.start_text_conference(vec![BOB]);
        h.settle();
        assert_eq!(h.st.selected, Some(BOB));
        assert!(
            h.frames.ctx.memory(|m| m.has_focus(egui::Id::unique(("conv_input", Some(BOB))))),
            "{style:?}: Send IM takes the keyboard"
        );
    }
}

/// A new call opens the Conversations window (App::update_voice) but must
/// not take the keyboard: its conversation is only shown, as a call opener
/// leaves the caret where it was.
#[test]
fn an_outgoing_call_does_not_take_the_keyboard_when_it_opens_the_window() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact, ChatStyle::Bubbles, ChatStyle::Legacy] {
        let mut h = Harness::new(style);
        h.open = false;
        // the call starts while the Conversations window is closed
        h.world.focus_conversation(JANE, false);
        h.frame(Vec::new());
        // and the app opens the window for it
        h.open = true;
        h.settle();
        assert_eq!(h.st.selected, Some(JANE), "{style:?}: the call's conversation is shown");
        assert!(
            h.frames.ctx.memory(|m| m.focused()).is_none(),
            "{style:?}: a call must not focus its field"
        );
        // a conversation the user asks for, on the other hand, is ready to type
        h.world.focus_conversation(BOB, true);
        h.settle();
        assert!(
            h.frames.ctx.memory(|m| m.has_focus(egui::Id::unique(("conv_input", Some(BOB))))),
            "{style:?}: a user request takes the keyboard"
        );
    }
}

/// An emoji chosen in the picker takes the caret after it: what is typed
/// next follows the emoji, in Aurora's box as in the Legacy style's field.
/// It went to the end of the draft with the caret left where it was, so the
/// next characters came before it.
#[test]
fn an_emoji_of_the_picker_takes_the_caret_after_it() {
    for style in [ChatStyle::Aurora, ChatStyle::Legacy] {
        let mut h = Harness::new(style);
        h.st.selected = Some(JANE);
        h.st.conv_focus_request = true;
        h.settle();
        h.frame(vec![egui::Event::Text("hello".into())]);
        h.settle();
        assert_eq!(h.st.draft_mut(Some(JANE)).as_str(), "hello", "{style:?}: typed in the field");
        h.st.emoji_open = true;
        h.settle();
        let picker = h
            .frames
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique(("emoji_picker", Some(JANE)))))
            .unwrap_or_else(|| panic!("{style:?}: the picker is shown"));
        // down the picker's first column, to the first emoji met (the
        // search and the categories write nothing)
        let mut y = picker.top() + 10.0;
        while h.st.draft_mut(Some(JANE)).as_str() == "hello" && y < picker.bottom() {
            h.click(egui::pos2(picker.left() + 21.0, y));
            y += 12.0;
        }
        let picked = h.st.draft_mut(Some(JANE)).clone();
        assert!(
            picked.starts_with("hello") && picked.len() > "hello".len(),
            "{style:?}: an emoji of the picker is written: {picked:?} in {picker:?}"
        );
        assert!(!h.st.emoji_open, "{style:?}: the pick closes the picker");
        h.settle();
        h.frame(vec![egui::Event::Text("!".into())]);
        h.settle();
        assert_eq!(
            h.st.draft_mut(Some(JANE)).as_str(),
            format!("{picked}!"),
            "{style:?}: what is typed next follows the emoji"
        );
    }
}

/// A teleport as the network tells it: the region left, then its arrival,
/// the new region's name still unknown.
fn teleport(world: &mut World, handle: u64) {
    use aurora_net::NetEvent;
    let (position, look_at) = (world.agent.position, world.agent.forward());
    for event in [
        NetEvent::TeleportFinished { handle, flying: false },
        NetEvent::MainRegionChanged { handle },
        NetEvent::AgentMovementComplete { handle, position, look_at },
    ] {
        world.apply(event);
    }
}

/// The handshake of the region `handle`, which names it.
fn handshake(world: &mut World, handle: u64, name: &str) {
    let mut info = crate::demo::events()
        .into_iter()
        .find_map(|e| match e {
            aurora_net::NetEvent::RegionHandshake(info) => Some((*info).clone()),
            _ => None,
        })
        .expect("the demo's handshake");
    (info.handle, info.name) = (handle, name.to_owned());
    world.apply(aurora_net::NetEvent::RegionHandshake(std::sync::Arc::new(info)));
}

/// A line of the conversation, long enough to wrap now and then.
fn say(h: &mut Harness, who: Option<Uuid>, n: usize) {
    let text = format!("line {n} {}", "word and more ".repeat(n * 7 % 13));
    match who {
        None => {
            let said = line("Jane Doe", JANE, ChatKind::Local(aurora_net::ChatType::Normal), &text);
            h.world.chat.push_back(said);
            h.world.chat_clock.pushed_back();
        }
        Some(id) => h.world.conversation_line(id, line("Jane Doe", JANE, ChatKind::Im, &text)),
    }
}

/// A conversation of ninety lines at its end, in the Conversations window
/// or in its own, with the theme the viewer has.
fn at_the_end(style: ChatStyle, who: Option<Uuid>, detached: bool) -> Harness {
    let mut h = Harness::new(style);
    crate::theme::Theme::default().apply(&h.frames.ctx, 1.0);
    h.st.selected = who;
    h.world.contact_sets.add_set("Friends");
    h.world.contact_sets.add_to_set(&[JANE], "Friends", |_| false);
    teleport(&mut h.world, 1 << 40);
    handshake(&mut h.world, 1 << 40, "Old Region");
    for n in 0..90 {
        say(&mut h, who, n);
    }
    if detached {
        h.st.demo_pop_out(&h.frames.ctx, who, egui::pos2(40.0, 40.0), egui::vec2(420.0, 500.0));
    }
    // (the scroll bar's strip opens over a few frames)
    for _ in 0..30 {
        h.frame(Vec::new());
    }
    assert!(h.st.views[&who].below() < 0.01, "{style:?}, detached={detached}: opened at its end");
    h
}

/// The Legacy lines' head is taller with the region's name than without
/// it: from a teleport to the new region's handshake the nearby chat has a
/// little more room, and loses it as the name comes, often in the frame of a
/// line (the arrival's notice, a resident's arrival). It keeps following its
/// end through it, docked or in its own window, in every style (#4197).
#[test]
fn the_nearby_chat_follows_its_end_through_a_teleport() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact, ChatStyle::Bubbles, ChatStyle::Legacy] {
        for detached in [false, true] {
            let mut h = at_the_end(style, None, detached);
            teleport(&mut h.world, 2 << 40);
            assert!(h.world.region_name().is_empty(), "the region left's name is gone");
            h.settle();
            handshake(&mut h.world, 2 << 40, "New Region");
            for n in 90..110 {
                say(&mut h, None, n);
                h.frame(Vec::new());
                let below = h.st.views[&None].below();
                assert!(
                    below < 0.01,
                    "{style:?}, detached={detached}, line {n}: {below} points short of the end"
                );
            }
            let texts = h.settle();
            assert!(
                texts.iter().any(|t| t.source.contains("line 109 ")),
                "{style:?}, detached={detached}: the last line is in sight"
            );
            assert_no_latest_button(&mut h);
        }
    }
}

/// The lines lose room in the frame that brings one: a window made shorter,
/// a message being written that grows by rows. A conversation at its end
/// stays there; one scrolled up keeps what it shows where it is (#4197).
#[test]
fn a_conversation_that_loses_room_as_a_line_comes_keeps_its_place() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact, ChatStyle::Bubbles, ChatStyle::Legacy] {
        for detached in [false, true] {
            for typing in [false, true] {
                for up in [false, true] {
                    let case = format!("{style:?}, detached={detached}, typing={typing}, up={up}");
                    let who = Some(JANE);
                    let mut h = at_the_end(style, who, detached);
                    let floater = if detached {
                        super::super::popout::floater_id(who)
                    } else {
                        "conversations".to_owned()
                    };
                    let place = |h: &Harness, height: f32| {
                        crate::ui::widgets::place_floater(&h.frames.ctx, &floater, egui::pos2(40.0, 40.0), egui::vec2(700.0, height));
                    };
                    place(&h, 500.0);
                    for _ in 0..12 {
                        h.frame(Vec::new());
                    }
                    if up {
                        h.st.views.get_mut(&who).expect("the conversation was drawn").scroll_to(40);
                    }
                    // where line 40 is painted, once every row is measured
                    let place_of_40 = |h: &mut Harness| {
                        for _ in 0..12 {
                            h.frame(Vec::new());
                        }
                        let texts = h.settle();
                        texts.iter().rfind(|t| t.source.contains("line 40 ")).map(|t| t.rect.top())
                    };
                    let before = place_of_40(&mut h);
                    assert_eq!(before.is_some(), up, "{case}");
                    if typing {
                        // (its rows take their room a frame later)
                        *h.st.draft_mut(who) = "a\nb\nc".to_owned();
                        h.frame(Vec::new());
                    } else {
                        place(&h, 440.0);
                    }
                    say(&mut h, who, 90);
                    let after = place_of_40(&mut h);
                    let below = h.st.views[&who].below();
                    if up {
                        let (before, after) = (before.expect("shown"), after.expect("still shown"));
                        assert!((after - before).abs() < 1.0, "{case}: moved from {before} to {after}");
                        assert!(below > 300.0, "{case}: still scrolled up");
                    } else {
                        assert!(below < 0.01, "{case}: {below} points short of the end");
                    }
                }
            }
        }
    }
}

/// A group chat in the Conversations window, its members' panel closed.
fn group_chat(style: ChatStyle, group: Uuid) -> Harness {
    let mut h = Harness::new(style);
    let mut info = crate::world::groups::SessionInfo::default();
    info.group = true;
    info.name = "Builders".into();
    info.participants = [JANE, BOB].into_iter().collect();
    h.world.groups.sessions.insert(group, info);
    h.world.conversation_line(group, line("Bob", BOB, ChatKind::Im, "hi all"));
    h.st.selected = Some(group);
    h.settle();
    h
}

fn window_rect(h: &Harness, floater: &str) -> egui::Rect {
    h.frames
        .ctx
        .memory(|m| m.area_rect(egui::Id::unique(floater)))
        .expect("the window was drawn")
}

/// A press of the members' button, then the frames of the layout's easing.
fn toggle_members(h: &mut Harness) {
    press_members(h, super::super::sidebar::control_id("head-users"));
}

fn press_members(h: &mut Harness, button: egui::Id) {
    let button = h.rect(button);
    h.click(button.center());
    for _ in 0..30 {
        h.frame(Vec::new());
    }
}

fn members_listed(h: &mut Harness) -> bool {
    let title = format!("{} — ", aurora_i18n::tr!("ui-chat-members-participants").to_uppercase());
    h.settle().iter().any(|t| t.source.starts_with(&title))
}

const GROUP_CHAT: Uuid = Uuid::from_u128(0xC0);

fn same_rect(a: egui::Rect, b: egui::Rect) -> bool {
    (a.min - b.min).abs().max_elem() <= 1.0 && (a.max - b.max).abs().max_elem() <= 1.0
}

/// "Show the members" in a window with no room for the panel widens it by
/// what is missing, from the size it has, and closing the panel gives back
/// that very size and place, whether it is the default one or the user's
/// (#7354). A window with room keeps its size.
#[test]
fn the_members_button_widens_the_window_and_gives_the_width_back() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        // (None: the default window, at the bottom right)
        for size in [
            None,
            Some((655.0, 500.0)),
            Some((790.0, 380.0)),
            Some((480.0, 610.0)),
            Some((960.0, 560.0)),
        ] {
            for collapsed in [false, true] {
                let what = format!("{style:?} {size:?} collapsed={collapsed}");
                let mut h = group_chat(style, GROUP_CHAT);
                h.column_setting = collapsed;
                if let Some((w, tall)) = size {
                    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(60.0, 40.0), egui::vec2(w, tall));
                }
                for _ in 0..30 {
                    h.frame(Vec::new());
                }
                let before = window_rect(&h, "conversations");
                let room = h.st.layout_members_room == Some(true);
                assert!(!members_listed(&mut h), "{what}: closed at first");
                toggle_members(&mut h);
                assert!(members_listed(&mut h), "{what}: the members");
                assert!(!h.st.members_forced, "{what}: with all the room they need");
                let wide = window_rect(&h, "conversations");
                assert_eq!(wide.width() > before.width() + 1.0, !room, "{what}: {before:?} → {wide:?}");
                assert!((wide.height() - before.height()).abs() <= 1.0, "{what}: the height stays");
                assert!((wide.top() - before.top()).abs() <= 1.0, "{what}: the top stays");
                let work = crate::ui::layout::work_area(&h.frames.ctx);
                assert!(wide.right() <= work.right() + 1.0, "{what}: on screen");
                if size.is_some() {
                    assert!((wide.left() - before.left()).abs() <= 1.0, "{what}: room at its right");
                }
                if !room {
                    // no more than what was missing
                    let pane = h.st.layout_pane.expect("drawn");
                    let needs = super::super::members::WIDTH + super::MESSAGES_MIN;
                    let narrow_ends = (h.st.layout_width.expect("drawn") - super::RAIL_BELOW - super::HYSTERESIS).abs() <= 2.0;
                    assert!(pane >= needs && (pane <= needs + 2.0 || narrow_ends), "{what}: {pane}");
                }
                toggle_members(&mut h);
                assert!(!members_listed(&mut h), "{what}: closed");
                let after = window_rect(&h, "conversations");
                assert!(same_rect(before, after), "{what}: {before:?} came back as {after:?}");
                assert!(!crate::ui::widgets::panel_room::taken(&h.frames.ctx, "conversations"));
            }
        }
    }
}

/// The panel and the window's width change in the same frame: the messages
/// never wrap for a width in between.
#[test]
fn the_members_panel_comes_with_the_width() {
    let mut h = group_chat(ChatStyle::Aurora, GROUP_CHAT);
    resize(&mut h, 700.0);
    let messages = |h: &Harness, open: bool| h.st.layout_pane.expect("drawn") - if open { super::super::members::WIDTH } else { 0.0 };
    let before = messages(&h, false);
    let button = h.rect(super::super::sidebar::control_id("head-users"));
    h.click(button.center());
    assert!(!h.st.members_open && messages(&h, false) == before, "nothing before the next frame");
    h.frame(Vec::new());
    assert!(h.st.members_open);
    assert_eq!(h.st.layout_members_room, Some(true));
    assert!(
        (messages(&h, true) - super::MESSAGES_MIN).abs() <= 2.0,
        "at once: {}",
        messages(&h, true)
    );
}

/// A window resized with the panel open keeps what the user did: closing
/// takes away only what the panel added, and a window made too narrow for
/// the panel has a width of its own.
#[test]
fn closing_the_members_keeps_a_resize_made_meanwhile() {
    let mut h = group_chat(ChatStyle::Aurora, GROUP_CHAT);
    resize(&mut h, 655.0);
    let own = window_rect(&h, "conversations").width();
    toggle_members(&mut h);
    let wide = window_rect(&h, "conversations").width();
    resize(&mut h, wide + 100.0);
    toggle_members(&mut h);
    let after = window_rect(&h, "conversations").width();
    assert!((after - own - 100.0).abs() <= 1.0, "{own}, then 100 more: {after}");

    toggle_members(&mut h);
    resize(&mut h, 620.0);
    assert!(!members_listed(&mut h), "too narrow for the panel");
    h.st.members_open = false;
    h.settle();
    assert!((window_rect(&h, "conversations").width() - 620.0).abs() <= 1.0, "the user's");
}

/// A window left wide gives the width back when nothing shows the panel any
/// more: the next session, another style, the last group closed. A private
/// conversation in between leaves it.
#[test]
fn a_window_left_wide_for_the_members_comes_back() {
    type Leave = fn(&mut Harness);
    let ways: [(&str, Leave); 3] = [
        ("the next session", |h| h.st.members_open = false),
        ("the Legacy style", |h| h.st.style = ChatStyle::Legacy),
        ("no group left", |h| {
            h.world.groups.sessions.remove(&GROUP_CHAT);
            h.world.social.ims.retain(|s| s.other != GROUP_CHAT);
        }),
    ];
    for (what, leave) in ways {
        let mut h = group_chat(ChatStyle::Aurora, GROUP_CHAT);
        resize(&mut h, 655.0);
        let own = window_rect(&h, "conversations");
        toggle_members(&mut h);
        let wide = window_rect(&h, "conversations");
        h.st.selected = Some(JANE);
        h.settle();
        assert!(same_rect(window_rect(&h, "conversations"), wide), "{what}: another tab keeps it");
        leave(&mut h);
        h.settle();
        let after = window_rect(&h, "conversations");
        assert!(same_rect(after, own), "{what}: {own:?}, {after:?}");
    }
}

/// Minimized, a window owing its width waits: giving it back would expand it.
#[test]
fn a_minimized_window_gives_the_width_back_once_expanded() {
    let mut h = group_chat(ChatStyle::Aurora, GROUP_CHAT);
    resize(&mut h, 655.0);
    let own = window_rect(&h, "conversations").width();
    toggle_members(&mut h);
    crate::ui::widgets::minimize_floater(&h.frames.ctx, "conversations");
    h.st.members_open = false;
    h.settle();
    assert!(
        crate::ui::widgets::floater_minimized(&h.frames.ctx, "conversations"),
        "still minimized"
    );
    crate::ui::widgets::expand_floater(&h.frames.ctx, "conversations");
    h.settle();
    h.settle();
    let after = window_rect(&h, "conversations").width();
    assert!((after - own).abs() <= 1.0, "{own}, {after}");
}

/// A screen that cannot hold the messages and the panel shows the panel all
/// the same, beside narrower messages: the button is never without effect.
#[test]
fn the_members_panel_opens_on_a_small_screen() {
    let mut h = group_chat(ChatStyle::Aurora, GROUP_CHAT);
    h.frames.screen_size = egui::vec2(660.0, 600.0);
    crate::ui::widgets::place_floater(&h.frames.ctx, "conversations", egui::pos2(20.0, 20.0), egui::vec2(610.0, 440.0));
    h.settle();
    let before = window_rect(&h, "conversations");
    toggle_members(&mut h);
    assert!(members_listed(&mut h));
    let work = crate::ui::layout::work_area(&h.frames.ctx);
    assert!(window_rect(&h, "conversations").width() <= work.width() + 1.0);
    toggle_members(&mut h);
    assert!(!members_listed(&mut h));
    assert!(same_rect(window_rect(&h, "conversations"), before));
}

/// A group chat in its own window does the same, and the size its group of
/// windows remembers stays the user's: the next one opens at it.
#[test]
fn a_detached_group_chat_widens_for_its_members() {
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        let mut h = group_chat(style, GROUP_CHAT);
        h.st.popped.pop_out(Some(GROUP_CHAT), false, false, false);
        h.open = false;
        let floater = super::super::popout::floater_id(Some(GROUP_CHAT));
        let button = super::super::popout::control_id(Some(GROUP_CHAT), "head-users");
        h.settle();
        crate::ui::widgets::place_floater(&h.frames.ctx, &floater, egui::pos2(900.0, 100.0), egui::vec2(350.0, 300.0));
        h.settle();
        let before = window_rect(&h, &floater);
        press_members(&mut h, button);
        assert!(members_listed(&mut h), "{style:?}");
        let wide = window_rect(&h, &floater);
        let needs = super::super::members::WIDTH + super::MESSAGES_MIN;
        assert!(wide.width() >= needs && wide.width() <= needs + 4.0, "{style:?}: {wide:?}");
        assert!(wide.left() < before.left(), "{style:?}: moved left to stay on screen");
        let saved = |h: &Harness| {
            h.frames
                .ctx
                .data_mut(|d| d.get_persisted::<egui::Rect>(crate::ui::widgets::CascadeGroup::Conversation.test_saved_id()))
                .expect("a remembered place")
        };
        assert!(same_rect(saved(&h), before), "{style:?}: {:?}, not {before:?}", saved(&h));
        press_members(&mut h, button);
        assert!(same_rect(window_rect(&h, &floater), before), "{style:?}");
        assert!(same_rect(saved(&h), before), "{style:?}");
    }
}

/// The members' button goes with the window's edge: the pointer goes with
/// it, both ways, in the Conversations window and in one of its own; a
/// button that stays leaves the pointer alone.
#[test]
fn the_pointer_goes_with_the_members_button() {
    use crate::ui::widgets::{place_floater, pointer_follow};
    for style in [ChatStyle::Aurora, ChatStyle::Compact] {
        for detached in [false, true] {
            for (at, width, moves) in [(60.0, 655.0, true), (900.0, 370.0, true), (60.0, 960.0, false)] {
                let what = format!("{style:?} detached={detached} {width} wide at {at}");
                let mut h = group_chat(style, GROUP_CHAT);
                let mut floater = "conversations".to_string();
                let mut button = super::super::sidebar::control_id("head-users");
                if detached {
                    h.st.popped.pop_out(Some(GROUP_CHAT), false, false, false);
                    h.open = false;
                    floater = super::super::popout::floater_id(Some(GROUP_CHAT));
                    button = super::super::popout::control_id(Some(GROUP_CHAT), "head-users");
                }
                h.settle();
                place_floater(&h.frames.ctx, &floater, egui::pos2(at, 40.0), egui::vec2(width, 500.0));
                for _ in 0..30 {
                    h.frame(Vec::new());
                }
                for step in ["open", "close"] {
                    let before = h.rect(button);
                    press_members(&mut h, button);
                    let after = h.rect(button);
                    let jump = pointer_follow::take(&h.frames.ctx);
                    if moves && (after.min - before.min).length() >= 1.0 {
                        let jump = jump.unwrap_or_else(|| panic!("{what}, {step}: {before:?} → {after:?}"));
                        assert!(jump.to.distance(after.center()) <= 1.0, "{what}, {step}: {jump:?}, not {after:?}");
                    } else {
                        assert_eq!(jump, None, "{what}, {step}");
                    }
                    assert!(moves || before == after, "{what}, {step}");
                }
            }
        }
    }
}
