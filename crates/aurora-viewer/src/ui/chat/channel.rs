// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaternearbychat.cpp, newview/fsfloaternearbychat.h,
//   newview/fsnearbychathub.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//     with changes by Tonya Souther (chat channel selector)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The nearby-chat channel selector shared by the Conversations, Legacy
//! Viewer-style chat window and bottom-bar input fields. As the Legacy
//! Viewer's `ChatChannel` spinner (floater_fs_nearby_chat.xml, FSShowChatChannel),
//! its channel stays outside the text and is kept from one message to the
//! next; a `/n` typed before the text still wins (FSFloaterNearbyChat::sendChat).

use super::{OutgoingChat, chat_type_trigger, parse_channel};
use crate::theme::Palette;
use crate::ui::menu;
use aurora_net::ChatType;
use egui::RichText;

/// Keep a 4-point gap and the 30-point selector inside the input row.
pub(super) const RESERVED_WIDTH: f32 = 34.0;

/// A click opens the channel's number; `channel` is the selector's own
/// value, shared by every nearby chat field. Returns whether its menu is open.
pub(super) fn show(ui: &mut egui::Ui, p: &Palette, channel: &mut i32, id: egui::Id) -> bool {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(30.0, 22.0), egui::Sense::hover());
    let resp = ui.interact(rect, id, egui::Sense::click());
    ui.painter().rect_filled(
        rect,
        ui.visuals().widgets.inactive.corner_radius,
        if resp.hovered() { p.field.gamma_multiply(1.3) } else { p.field },
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        format!("/{channel}"),
        egui::FontId::proportional(11.0),
        if *channel == 0 { p.muted } else { p.amber },
    );
    let resp = resp.on_hover_text(aurora_i18n::tr!("ui-chat-channel-tip"));
    menu::dropdown(&resp, p, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
        ui.set_min_width(170.0);
        ui.label(RichText::new(aurora_i18n::tr!("ui-chat-channel")).size(11.5).color(p.muted));
        ui.add(egui::DragValue::new(channel).range(-2_147_483_648..=2_147_483_647).speed(0.2));
        if *channel != 0 && menu::item(ui, p, "x", aurora_i18n::tr!("ui-chat-channel-reset")) {
            *channel = 0;
            ui.close();
        }
    })
}

/// The channel and message of a nearby line, read after the OOC wrap as the
/// Legacy Viewer does: a `/n` opening the text, else the selector's channel
/// when it is shown (`selector`), else 0. A line on the selector's channel
/// still takes the "/whisper" and "/shout" triggers, which
/// FSFloaterNearbyChat::sendChat (Firestorm) reads whatever the channel: "/shout
/// hi" with the selector on 5 shouts "hi" on channel 5. A typed "/5 /shout hi"
/// does not (the trigger is not at the start), and a channel-0 line takes them
/// after its gesture (`prepare_local_line`).
pub(super) fn resolve(text: &str, selector: Option<i32>, chat_type: ChatType) -> OutgoingChat {
    let (channel, mut message) = parse_channel(text);
    // parse_channel gives the text back unchanged when it has no `/n`
    match selector {
        Some(chosen) if message == text => {
            let chat_type = if chosen == 0 {
                chat_type
            } else {
                chat_type_trigger(&mut message, chat_type)
            };
            OutgoingChat {
                message,
                channel: chosen,
                chat_type,
            }
        }
        _ => OutgoingChat {
            message,
            channel,
            chat_type,
        },
    }
}

#[cfg(test)]
mod tests {
    use aurora_net::ChatType;

    fn resolve(text: &str, selector: Option<i32>) -> (i32, String) {
        let out = super::resolve(text, selector, ChatType::Normal);
        assert_eq!(out.chat_type, ChatType::Normal, "{text}");
        (out.channel, out.message)
    }

    /// FSFloaterNearbyChat::sendChat reads the triggers on every channel:
    /// the selector's channel keeps them, a typed `/n` before them does not
    /// put them at the start, and channel 0 leaves them to the send.
    #[test]
    fn the_selector_channel_takes_the_whisper_and_shout_triggers() {
        let out = super::resolve("/shout hi", Some(5), ChatType::Normal);
        assert_eq!((out.channel, out.message.as_str(), out.chat_type), (5, "hi", ChatType::Shout));
        let out = super::resolve("/whisper hi", Some(-3), ChatType::Shout);
        assert_eq!((out.channel, out.message.as_str(), out.chat_type), (-3, "hi", ChatType::Shout));
        let out = super::resolve("/7 /shout hi", Some(5), ChatType::Normal);
        assert_eq!(
            (out.channel, out.message.as_str(), out.chat_type),
            (7, "/shout hi", ChatType::Normal)
        );
        for selector in [Some(0), None] {
            let out = super::resolve("/shout hi", selector, ChatType::Normal);
            assert_eq!(
                (out.channel, out.message.as_str(), out.chat_type),
                (0, "/shout hi", ChatType::Normal)
            );
        }
    }

    #[test]
    fn the_selector_channel_applies_unless_the_text_names_one() {
        assert_eq!(resolve("hi", Some(5)), (5, "hi".into()));
        assert_eq!(resolve("/7 hi", Some(5)), (7, "hi".into()));
        // "/0" typed is a channel set, as stripChannelNumber's is_set
        assert_eq!(resolve("/0 hi", Some(5)), (0, "hi".into()));
        assert_eq!(resolve("/me waves", Some(5)), (5, "/me waves".into()));
        // hidden selector: the text alone decides
        assert_eq!(resolve("hi", None), (0, "hi".into()));
        // Alt+Enter wraps first, so the selector's channel carries the OOC line
        assert_eq!(resolve(&super::super::ooc("brb"), Some(5)), (5, "(( brb ))".into()));
    }
}
