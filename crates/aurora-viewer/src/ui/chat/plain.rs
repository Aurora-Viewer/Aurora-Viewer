// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/fschathistory.cpp, newview/fsfloaterim.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Liny Odell (FS:LO, faded IM text in nearby chat), Holy
//     Gavenkrantz (FS:HG, moderator name and text styles), Ansariel Hiller (the
//     (You) label), Cinder Roxley (FS:CR, chat history format options)
//   [Firestorm] newview/fsfloaternearbychat.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The Lines (Legacy) style's messages as plain text (#6086): each message
//! one line, "[12:34] Name: text", wrapping under its time, with no header
//! strip, picture nor gap between senders. Firestorm's PlainTextChatHistory
//! ("Use V1 style chat headers", on by default), the compact branch of
//! FSChatHistory::appendMessage (indra/newview/fschathistory.cpp), which
//! FSFloaterNearbyChat and FSFloaterIM pass it for the nearby chat and every
//! conversation:
//!
//! - the time in brackets first, when the conversation shows its times
//!   (`show_time`: FSShowTimestampsNearbyChat, FSShowTimestampsIM), in the
//!   timestamps' colour;
//! - the sender's name in the senders' colour, a link to their profile (an
//!   `agent/…/inspect` link in Firestorm, the profile here as on the header
//!   strips; an object's to its inspector), underlined under the pointer,
//!   then ": ";
//! - an emote is the name and its action, without the colon (`irc_me`);
//! - a system line is its time and its text, in brackets with
//!   FSIMSystemMessageBrackets (`system_brackets`);
//! - a history line is greyed, its time and name too (a contact set's
//!   colour still marks its name, as on the header strips).
//!
//! The Second Life viewer and Alchemy have the same branch
//! (LLChatHistory::appendMessage, indra/newview/llchathistory.cpp), off by
//! default: the Second Life viewer's "Compact view" of a conversation's menu
//! (PlainTextChatHistory, 0), Alchemy's AlchemyChatHistoryStyle (0 expanded,
//! 1 plain, 2 an irssi look with names in a fixed column). Firestorm is followed: the Lines style
//! is its look, and its option covers the nearby chat and the conversations
//! alike. What Aurora keeps of its own: the name stays a link on a history
//! line whose sender is known, as on the header strips; a shout or a whisper
//! says so in its text ("(shouts) "), bold or in italics as on the header
//! strips, as the copy of the line does, where Firestorm writes "Name shouts:
//! text" and makes the name and the colon bold or italic too (the name keeps
//! the senders' style here, a moderator's included). The time and the name
//! are the line's head for the selection (`select::head_begin`), as in every
//! style: a drag from them, or across them to the text, copies "[12:34]
//! Name: text", and one from the text's first letter copies the text alone.

use super::{LineEnv, Mark, SenderLink};
use crate::world::{ChatKind, ChatLine};
use egui::{Color32, RichText};

/// How the plain text lines are drawn: with or without their times.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Plain {
    pub times: bool,
}

/// The text's size: the header strips' body (`draw_line`).
const TEXT: f32 = 13.5;

/// The time before a line: "[12:34] ", or nothing for a line without one
/// (a history line written without its time).
fn stamp(time: &str) -> String {
    if time.is_empty() { String::new() } else { format!("[{time}] ") }
}

/// A plain text line: the time, the sender's name and the text, then the
/// cards of its links.
pub(super) fn draw(ui: &mut egui::Ui, env: &mut LineEnv, line: &ChatLine, look: Plain, tone: Option<Color32>, mark: Option<Mark>) {
    let (p, world) = (env.p, env.world);
    let size = crate::ui::fonts::chat_size(ui.ctx(), TEXT);
    let stamp = if look.times {
        stamp(&super::hhmm(line.time))
    } else {
        String::new()
    };
    // FSChatHistory's ChatTimestampColor, greyed on a history line
    let stamp_color = tone.unwrap_or(p.muted);
    let width = ui.available_width();
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 6,
            right: 2,
            top: 0,
            bottom: 0,
        })
        .show(ui, |ui| {
            ui.set_width((width - 8.0).max(40.0));
            if line.kind == ChatKind::System {
                crate::ui::emoji::text_rows_continued(ui, size, |ui| {
                    head(ui, &stamp, size, stamp_color, 0.0);
                    super::chat_text_bracketed(
                        ui,
                        p,
                        env.emoji,
                        world,
                        line.wording(env.names),
                        env.want_names,
                        &line.text,
                        size,
                        tone.unwrap_or_else(|| crate::ui::colors::chat_color(line, world)),
                        true,
                        mark,
                        super::system_brackets(world, line),
                    );
                });
                return;
            }
            // the display name, as `draw_line` finds it; "(You)" and the
            // username, when Preferences › Chat shows them, as in the
            // workspace's rows (`chat_header_name`)
            let name = match super::cached_line_sender(world, line) {
                Some(n) => n.display(&world.social.avatar_names.options),
                None if line.kind.is_own() && line.origin == crate::world::Origin::Live => env.own_name.to_owned(),
                None => line.from.clone(),
            };
            let shown = super::shown_name(line, &name).to_owned();
            let (text, italics) = super::line_body(line, &shown);
            let visible = super::previews::text(env.previews.as_deref(), line, &text, ui.available_width());
            let color = tone.unwrap_or_else(|| crate::ui::colors::chat_color(line, world));
            let name_color = crate::ui::colors::contact_sender_color(line, world)
                .or(tone)
                .unwrap_or_else(|| crate::ui::colors::sender_color(line));
            let emphasis = super::line_emphasis(env, line, italics);
            let emote = super::emote_action(line);
            // FSModNameStyle, on the name of a line and of an emote alike
            let name_emphasis = super::moderator_look(env, line).map(|(n, _)| n).unwrap_or_default();
            crate::ui::emoji::text_rows_continued(ui, size, |ui| {
                head(ui, &stamp, size, stamp_color, 0.0);
                let label = super::chat_header_name(world, line, &name, env.usernames);
                // a line with no name has no "Name: " either
                // (FSChatHistory::appendMessage tests the trimmed mFromName)
                if emote.is_none() && !label.trim().is_empty() {
                    sender(ui, env, line, &label, size, name_color, name_emphasis);
                    // the colon in the text's colour, then a space
                    // (FSChatHistory's delimiter, ": ")
                    let space = ui.fonts_mut(|f| f.glyph_width(&egui::FontId::proportional(size), ' '));
                    head(ui, ":", size, color, space);
                }
                if visible.is_empty() {
                    return;
                }
                if let Some(action) = emote {
                    let action = super::previews::text(env.previews.as_deref(), line, action, ui.available_width());
                    super::emote_text_marked(
                        ui,
                        p,
                        env.emoji,
                        world,
                        line.wording(env.names),
                        env.want_names,
                        super::EmoteName {
                            name: &shown,
                            line,
                            names: env.names,
                            menu: env.menu,
                            // an emote's name is the link of its line, in the
                            // senders' colour (`irc_me`: the agent link with
                            // no delimiter)
                            color: Some(name_color),
                            // the moderator's name style, never the text's
                            // (FSModTextStyle), in the emote's italics
                            emphasis: Some(crate::ui::fonts::TextEmphasis {
                                italics: true,
                                strong: name_emphasis.strong,
                            }),
                            underline: true,
                        },
                        &action,
                        size,
                        color,
                        emphasis,
                        mark,
                    );
                } else {
                    super::chat_text_marked(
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
            });
            // Aurora's cards under the links, as on the header strips
            super::previews::cards(ui, env, line, &text);
        });
}

/// A piece of the line's head (the time, the colon) and the space after it:
/// not part of its text, selected and copied as the head of the line
/// (`select::head_end`).
fn head(ui: &mut egui::Ui, text: &str, size: f32, color: Color32, space: f32) {
    if text.is_empty() {
        return;
    }
    let behind = super::select::head_begin(ui);
    let mut rect = ui
        .add(
            egui::Label::new(RichText::new(text).size(size).color(color))
                .extend()
                .selectable(false),
        )
        .rect;
    if space > 0.0 {
        ui.add_space(space);
        rect.max.x += space;
    }
    // the text follows without a gap: the head ends in the space before it,
    // or a press on the text's first letter would count as on the head
    // (`select::on_head` takes a little around each piece)
    rect.max.x -= super::select::HEAD_MARGIN.min(rect.width());
    super::select::head_end(ui, behind, rect);
}

/// The sender's name: the profile on a click, the sender's menu on a right
/// click, an object's inspector; underlined under the pointer, as
/// FSChatHistory's name link (its "UNDERLINE" hover style). Part of the
/// line's head for the selection, like its time. Cut with an ellipsis only when it is wider
/// than the whole row.
fn sender(
    ui: &mut egui::Ui,
    env: &LineEnv,
    line: &ChatLine,
    label: &str,
    size: f32,
    color: Color32,
    emphasis: crate::ui::fonts::TextEmphasis,
) {
    let (p, world) = (env.p, env.world);
    let text = emphasis.rich_text(ui.ctx(), label, size, color);
    let max = (ui.max_rect().width() - 8.0).max(40.0);
    let galley = crate::ui::widgets::elided_galley(ui, text, max);
    let behind = super::select::head_begin(ui);
    let r = ui.add(egui::Label::new(galley).selectable(false).sense(egui::Sense::click()));
    super::select::head_end(ui, behind, r.rect);
    let target = super::sender_link(world, line);
    if target.is_some() && r.hovered() {
        let y = r.rect.bottom() - 1.0;
        ui.painter().hline(r.rect.x_range(), y, egui::Stroke::new(1.0, color));
    }
    match target {
        None => {}
        Some(SenderLink::Object(_)) => super::line_object_sender(r, p, world, line, env.menu),
        Some(SenderLink::Resident(id)) => {
            super::line_name_menu(&r, p, world, id, env.names, line, env.menu);
            if r.on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(aurora_i18n::tr!("common-view-profile"))
                .clicked()
            {
                crate::ui::profile::request_open_in(ui.ctx(), env.names, id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_is_in_brackets_before_the_line() {
        assert_eq!(stamp("12:34"), "[12:34] ");
        assert_eq!(stamp("2:16 PM"), "[2:16 PM] ");
        // a history line without its time: nothing, not "[] "
        assert_eq!(stamp(""), "");
    }
}
