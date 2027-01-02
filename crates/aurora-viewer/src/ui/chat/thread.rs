// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fschathistory.cpp, newview/fschathistory.h, llui/lltexteditor.cpp,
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

//! The messages of a conversation in Aurora's workspace, as a desktop chat
//! shows them (the human's choice of 2026-10-15): left
//! aligned and grouped by author.
//!
//! - Roomy (`Aurora`): the author's picture in a 56 px gutter, their name,
//!   tags and time once at the head of a group, then the lines; the time of
//!   a following line shows in the gutter under the pointer.
//! - Compact: one row per message, `time · name · text`, no pictures.
//!
//! Both: the row under the pointer is tinted, without buttons (the human's
//! choice of 2026-10-16): a right click on a message copies or quotes it
//! and holds its author's menu (`message_menu`), a click on the picture or
//! the name opens the profile; a message that names us is marked with an
//! amber bar; an emote is in italics, a shout and a
//! whisper say so with a tag; the conversation's days and its "New" line
//! are separators; notices are discreet rows with an icon; invitation cards
//! stay in the thread. The texts are the classic lines' (`chat_text_marked`:
//! links, places, mentions, emoji, find highlights, selection).

use super::{LineEnv, Mark, chat_text_bracketed, chat_text_marked, hhmm, history_tone, line_name_menu, sender_name, view};
use crate::theme::Palette;
use crate::ui::fonts::chat_size;
use crate::world::chat_log::format::Slt;
use crate::world::{ChatKind, ChatLine, Origin};
use aurora_i18n::UiUpper;
use aurora_net::ChatType;
use egui::{Color32, RichText};
use std::collections::HashSet;

/// The gutter of the pictures (roomy) and their side.
pub(super) const GUTTER: f32 = 56.0;
const AVATAR: f32 = 36.0;
/// The time column of the compact rows: "23:59", or "12:59 PM" in 12 hours
/// (`time_w`).
const TIME_W: f32 = 40.0;
const TIME_W_12: f32 = 62.0;

/// The width of the compact rows' time column, as the chat writes its times;
/// it grows with the chat's text size, like the time it holds.
fn time_w(ctx: &egui::Context) -> f32 {
    let w = if crate::ui::bars::clock::chat_twelve_hours() {
        TIME_W_12
    } else {
        TIME_W
    };
    w * chat_size(ctx, 1.0)
}
const TEXT: f32 = 13.5;
/// Room kept at the right of a row.
const RIGHT: f32 = 14.0;
/// Space above the head of a group (roomy) or a row (compact).
const GROUP_GAP: f32 = 12.0;
const ROW_GAP: f32 = 2.0;

/// What drawing the workspace's rows needs besides `LineEnv`.
pub(super) struct Thread<'a> {
    pub compact: bool,
    /// The times are shown (Preferences › Chat).
    pub times: bool,
    /// The moderators of a group or conference: their name says MOD.
    pub moderators: Option<&'a HashSet<uuid::Uuid>>,
    /// Our names, lowercase, whose mention marks a message.
    pub me: &'a [String],
    /// What the rows asked of the conversation.
    pub out: &'a mut Vec<ThreadAction>,
}

/// What a message's menu asks of the conversation.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ThreadAction {
    /// "> text" for the field.
    Quote(String),
}

/// A row of the thread: its day, its "New" line, then the message.
pub(super) fn draw(
    ui: &mut egui::Ui,
    env: &mut LineEnv,
    th: &mut Thread,
    line: &ChatLine,
    look: view::Look,
    mark: Option<Mark>,
    painted: bool,
) {
    let p = env.p;
    ui.spacing_mut().item_spacing.y = 0.0;
    if let Some(day) = look.marker {
        day_separator(ui, p, &super::bubbles::day_text(day));
    }
    let indent = if th.compact { time_w(ui.ctx()) + 8.0 } else { GUTTER };
    if let ChatKind::Invite(invite) = line.kind {
        if look.new {
            new_separator(ui, p, 0.0);
        }
        super::invite_card::draw_card(ui, env, line, invite, indent);
        return;
    }
    if let ChatKind::InventoryOffer(offer) = line.kind {
        if look.new {
            new_separator(ui, p, 0.0);
        }
        super::offer_card::draw_card(ui, env, line, offer, indent);
        return;
    }
    if let ChatKind::Payment(payment) = line.kind {
        if look.new {
            new_separator(ui, p, 0.0);
        }
        super::payment_card::draw_card(ui, env, line, payment, indent);
        return;
    }
    if line.kind == ChatKind::System {
        if look.new {
            new_separator(ui, p, 0.0);
        }
        notice(ui, env, th, line, mark);
        return;
    }
    // (the notices above are compact rows already)
    if super::object_row::compact_in(line, env) {
        if look.new {
            new_separator(ui, p, 0.0);
        }
        // the cube under the pictures, or after the compact rows' times
        let place = if th.compact {
            super::object_row::Place {
                icon_center: 0.0,
                text_left: 0.0,
                time_column: th.times.then(|| time_w(ui.ctx())),
            }
        } else {
            super::object_row::Place {
                icon_center: GUTTER * 0.5,
                text_left: GUTTER,
                time_column: None,
            }
        };
        if look.first {
            ui.add_space(5.0);
        }
        super::object_row::draw(ui, env, line, mark, place, th.times);
        return;
    }
    let head = look.header;
    if head && !look.first && look.marker.is_none() {
        let gap = if th.compact { ROW_GAP } else { GROUP_GAP };
        if look.new {
            new_separator(ui, p, gap);
        }
        ui.add_space(gap);
    } else if look.first {
        ui.add_space(6.0);
    } else if look.new {
        new_separator(ui, p, 0.0);
    }
    let left = ui.max_rect().left();
    let width = ui.available_width();
    let top = ui.cursor().top();
    let behind = ui.painter().add(egui::Shape::Noop);
    let name = sender_name(env.world, env.own_name, line);
    let who = Who::of(env, line);
    let rect = if th.compact {
        compact_row(ui, env, th, line, &name, &who, mark)
    } else {
        roomy_row(ui, env, th, line, head, &name, &who, mark, width)
    };
    // (the current match's marker: this message, not the lines above it)
    super::find::note_message(ui, top, Some(rect.bottom()));
    let rect = egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(left + width, rect.bottom() + ROW_GAP));
    ui.add_space(ROW_GAP);
    if !painted {
        return;
    }
    let mentioned = mentions(env, th.me, line);
    // (not while a selection is dragged across the rows)
    let hovered = ui.rect_contains_pointer(rect) && !ui.input(|i| i.pointer.is_decidedly_dragging());
    let radius = ui.visuals().window_corner_radius;
    if mentioned {
        ui.painter()
            .set(behind, egui::epaint::RectShape::filled(rect, 0.0, p.amber.gamma_multiply(0.07)));
        ui.painter()
            .rect_filled(egui::Rect::from_min_size(rect.min, egui::vec2(2.0, rect.height())), 0.0, p.amber);
    } else if hovered {
        ui.painter()
            .set(behind, egui::epaint::RectShape::filled(rect, radius, p.raised.gamma_multiply(0.35)));
    }
    if hovered && !th.compact && !head {
        // the time of a following line, in the gutter
        let t = hhmm(line.time);
        if th.times && !t.is_empty() {
            // smaller when it would reach the text (a 12-hour time at a
            // large chat size)
            let size = chat_size(ui.ctx(), 10.0);
            let w = ui
                .painter()
                .layout_no_wrap(t.clone(), egui::FontId::proportional(size), p.muted_dim)
                .size()
                .x;
            let size = if w > GUTTER - 2.0 { size * (GUTTER - 2.0) / w } else { size };
            ui.painter().text(
                egui::pos2(left + GUTTER * 0.5, rect.top() + 11.0),
                egui::Align2::CENTER_CENTER,
                t,
                egui::FontId::proportional(size),
                p.muted_dim,
            );
        }
    }
}

/// Who wrote a line, for its picture, its menu and its profile.
struct Who {
    /// The avatar to look up (none for an object, nor for a history line
    /// whose sender's name was not cached).
    avatar: uuid::Uuid,
    object: bool,
    logged: bool,
    /// A member of the Aurora team or of Linden Lab (`world::staff`).
    mark: Option<crate::world::staff::Mark>,
}

impl Who {
    fn is_moderator(&self, source: uuid::Uuid, moderators: Option<&HashSet<uuid::Uuid>>) -> bool {
        let avatar = if self.logged { source } else { self.avatar };
        !self.object && !avatar.is_nil() && moderators.is_some_and(|m| m.contains(&avatar))
    }

    fn of(env: &LineEnv, line: &ChatLine) -> Who {
        let logged = line.origin != Origin::Live;
        let object = matches!(line.kind, ChatKind::Object(_) | ChatKind::ObjectIm);
        // (nor the speaker `@shownames` hid when the line arrived: no
        // picture, mark nor menu, FSChatHistoryHeader)
        let avatar = if object || line.anonymous() {
            uuid::Uuid::nil()
        } else if line.kind.is_own() {
            env.world.agent_id
        } else {
            line.source
        };
        let mark = (!object).then(|| crate::world::staff::mark(env.world, &avatar)).flatten();
        Who {
            avatar,
            object,
            logged,
            mark,
        }
    }
}

/// The colour of an author's name: a moderator's in light violet, a
/// history line's greyed, any other in the senders' colour of Preferences ›
/// Emitter (Avatars, ours included, or Objects), as FSChatHistory::appendMessage
/// (indra/newview/fschathistory.cpp) gives every resident ChatNameColor.
fn name_color(env: &LineEnv, th: &Thread, line: &ChatLine, who: &Who) -> Color32 {
    let p = env.p;
    if let Some(color) = crate::ui::colors::contact_sender_color(line, env.world) {
        return color;
    }
    if let Some(tone) = history_tone(p, line.origin) {
        return tone;
    }
    if who.is_moderator(line.source, th.moderators) {
        return p.violet_light;
    }
    crate::ui::colors::sender_color(line)
}

/// The text of a message and how it reads: an emote is the name and its
/// action in italics, a whisper in italics and a shout in bold, each in its
/// sender's colour (the volume changes the font only, #6040).
/// The lines drawn pass `shown_name` ("(You)" with the option); a quote
/// passes the real name, since it is pasted for others to read.
fn body(env: &LineEnv, line: &ChatLine, name: &str) -> (String, Color32, bool) {
    let emote = line.text.starts_with("/me ") || line.text.starts_with("/me'");
    let text = if emote {
        format!("{name}{}", &line.text[3..])
    } else {
        line.text.clone()
    };
    (text, super::message_color(line, env.p, env.world), emote)
}

/// The tags after a name: MOD and OBJECT on a pill, SHOUTS and WHISPERS
/// as words (the mockup's `.tag` and `.vol`).
fn tags(ui: &mut egui::Ui, p: &Palette, th: &Thread, line: &ChatLine, who: &Who) {
    if !who.object {
        // the size of the pills below
        crate::ui::staff::after_name(ui, p, who.mark, 9.5);
    }
    if who.object {
        tag(ui, aurora_i18n::tr!("ui-chat-tag-object"), Some(p.raised), p.muted);
    } else if who.is_moderator(line.source, th.moderators) {
        tag(
            ui,
            aurora_i18n::tr!("ui-chat-tag-moderator"),
            Some(p.violet.gamma_multiply(0.22)),
            p.violet_pale,
        );
    }
    match line.kind.volume() {
        Some(ChatType::Shout) => tag(ui, aurora_i18n::tr!("ui-chat-tag-shouts"), None, p.warn),
        Some(ChatType::Whisper) => tag(ui, aurora_i18n::tr!("ui-chat-tag-whispers"), None, p.muted),
        _ => {}
    }
}

/// A tag: small semi-bold capitals, on a pill of `fill` when given (also
/// the cards of the nearby chat lines, `console.rs`).
pub(super) fn tag(ui: &mut egui::Ui, text: &str, fill: Option<Color32>, color: Color32) {
    // beside the names: at the chat's text size
    let k = chat_size(ui.ctx(), 1.0);
    let font = egui::FontId::new(k * if fill.is_some() { 9.5 } else { 10.0 }, crate::ui::fonts::semibold(ui.ctx()));
    let galley = ui.painter().layout_no_wrap(text.ui_upper(), font, color);
    let pad = if fill.is_some() { 5.0 } else { 0.0 };
    let size = egui::vec2(galley.size().x + 2.0 * pad, 15.0 * k);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    if let Some(fill) = fill {
        ui.painter().rect_filled(rect, crate::ui::widgets::inner_radius(ui.visuals()), fill);
    }
    crate::ui::widgets::paint_row_text(ui.painter(), galley, rect.left() + pad, rect.center().y, color);
}

/// The name of a head or a compact row: clickable to the profile, with the
/// author's menu on a right click.
fn name_label(ui: &mut egui::Ui, env: &LineEnv, line: &ChatLine, name: &str, color: Color32, who: &Who, max: f32) {
    // "(You)" with the option; a moderator's name style adds its italics
    // (the names are semi-bold already)
    let mut text = RichText::new(super::chat_header_name(env.world, line, name, env.usernames))
        .font(egui::FontId::new(chat_size(ui.ctx(), 13.5), crate::ui::fonts::semibold(ui.ctx())))
        .color(color);
    if super::moderator_look(env, line).is_some_and(|(n, _)| n.italics) {
        text = text.italics();
    }
    // the head of the line, selected as the rest of it (`select::head_end`)
    let behind = super::select::head_begin(ui);
    let r = ui.add(crate::ui::widgets::elided_label(ui, text, max).sense(egui::Sense::click()));
    super::select::head_end(ui, behind, r.rect);
    if who.object {
        super::line_object_sender(r, env.p, env.world, line, env.menu);
        return;
    }
    if who.avatar.is_nil() {
        return;
    }
    line_name_menu(&r, env.p, env.world, who.avatar, env.names, line, env.menu);
    if r.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(aurora_i18n::tr!("common-view-profile"))
        .clicked()
    {
        crate::ui::profile::request_open_in(ui.ctx(), env.names, who.avatar);
    }
}

/// "today at 10:30", "yesterday at 22:41", "3 October 2026 at 09:12".
pub(super) fn when(line: &ChatLine) -> String {
    let time = hhmm(line.time);
    if time.is_empty() {
        return time;
    }
    let now = std::time::SystemTime::now();
    let day = Slt::of(line.time);
    let date = super::bubbles::day_text((day.year, day.month, day.day));
    let yesterday = Slt::of(now - std::time::Duration::from_secs(86_400));
    match super::bubbles::day_label((day.year, day.month, day.day), &Slt::of(now), &yesterday) {
        super::bubbles::DayLabel::Today => aurora_i18n::tr!("ui-chat-today-at", time = time.as_str()).to_owned(),
        super::bubbles::DayLabel::Yesterday => aurora_i18n::tr!("ui-chat-yesterday-at", time = time.as_str()).to_owned(),
        super::bubbles::DayLabel::Date(..) => aurora_i18n::tr!("ui-chat-date-at", date = date.as_str(), time = time.as_str()).to_owned(),
    }
}

/// A roomy row: the picture and the head for the first line of a group,
/// the text alone for the others. Returns its rect.
#[allow(clippy::too_many_arguments)]
fn roomy_row(
    ui: &mut egui::Ui,
    env: &mut LineEnv,
    th: &Thread,
    line: &ChatLine,
    head: bool,
    name: &str,
    who: &Who,
    mark: Option<Mark>,
    width: f32,
) -> egui::Rect {
    let p = env.p;
    let text_w = (width - GUTTER - RIGHT).max(60.0);
    let row = ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let (gutter, _) = ui.allocate_exact_size(egui::vec2(GUTTER, if head { AVATAR } else { 1.0 }), egui::Sense::hover());
        if head {
            let pic = egui::Rect::from_min_size(
                egui::pos2(gutter.center().x - AVATAR * 0.5, gutter.top() + 2.0),
                egui::Vec2::splat(AVATAR),
            );
            picture(ui, env, line, name, who, pic);
        }
        ui.vertical(|ui| {
            ui.set_width(text_w);
            ui.spacing_mut().item_spacing.y = 1.0;
            if head {
                // what does not fit goes on the next row, whole: a head past
                // the message's width widened the message, whose text was
                // then cut (the time is a date on older lines, itself wider
                // than a narrow window at a large chat text size)
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    let color = name_color(env, th, line, who);
                    name_label(ui, env, line, name, color, who, text_w * 0.6);
                    tags(ui, p, th, line, who);
                    let time = when(line);
                    if th.times && !time.is_empty() {
                        let behind = super::select::head_begin(ui);
                        let time = RichText::new(time).size(chat_size(ui.ctx(), 11.0)).color(p.muted_dim);
                        let r = ui.add(crate::ui::widgets::elided_label(ui, time, text_w));
                        super::select::head_end(ui, behind, r.rect);
                    }
                });
            }
            let (text, color, italics) = body(env, line, super::shown_name(line, name));
            let emphasis = super::line_emphasis(env, line, italics);
            let visible = super::previews::text(env.previews.as_deref(), line, &text, ui.available_width());
            if !visible.is_empty() {
                let size = env.emoji.message_size(&visible, chat_size(ui.ctx(), TEXT));
                if let Some(action) = super::emote_action(line) {
                    let action = super::previews::text(env.previews.as_deref(), line, action, ui.available_width());
                    super::emote_text_marked(
                        ui,
                        p,
                        env.emoji,
                        env.world,
                        line.wording(env.names),
                        env.want_names,
                        super::EmoteName {
                            name: super::shown_name(line, name),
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
                        env.world,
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
            super::previews::cards(ui, env, line, &text);
        });
    });
    row.response.rect
}

/// A compact row: the time, the name and its tags, then the text, which
/// wraps under itself.
#[allow(clippy::too_many_arguments)]
fn compact_row(
    ui: &mut egui::Ui,
    env: &mut LineEnv,
    th: &Thread,
    line: &ChatLine,
    name: &str,
    who: &Who,
    mark: Option<Mark>,
) -> egui::Rect {
    let p = env.p;
    let row = ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.add_space(4.0);
        if th.times {
            // the column grows with the chat's text size
            let k = chat_size(ui.ctx(), 1.0);
            let (r, _) = ui.allocate_exact_size(egui::vec2(time_w(ui.ctx()), 20.0 * k), egui::Sense::hover());
            let behind = super::select::head_begin(ui);
            let at = ui.painter().text(
                egui::pos2(r.right(), r.top() + 10.5 * k),
                egui::Align2::RIGHT_CENTER,
                hhmm(line.time),
                egui::FontId::proportional(10.5 * k),
                p.muted_dim,
            );
            super::select::head_end(ui, behind, at);
        }
        let emote = line.text.starts_with("/me ") || line.text.starts_with("/me'");
        let (text, color, italics) = body(env, line, super::shown_name(line, name));
        let emphasis = super::line_emphasis(env, line, italics);
        // the text and the cards in one column after the times; the name
        // and its tags lead the text's first row, and its next rows come back
        // under the name, using the whole width (#3137; the Legacy Viewer's
        // plain-text history writes "[time] Name: text" as one paragraph,
        // FSChatHistory::appendMessage, indra/newview/fschathistory.cpp)
        ui.vertical(|ui| {
            ui.set_width((ui.available_width() - RIGHT).max(40.0));
            let visible = super::previews::text(env.previews.as_deref(), line, &text, ui.available_width());
            let text_size = chat_size(ui.ctx(), TEXT);
            let size = env.emoji.message_size(&visible, text_size);
            // the first row (the name, its tags and the text) in the middle
            // of the time's line, where the name's own 20-point block was
            // before the text went on after it (#3137): left at the top of
            // the column, the name stood 2.5 points above the time
            let first_row = ui.fonts_mut(|f| f.row_height(&egui::FontId::proportional(text_size)));
            ui.add_space(((20.0 * chat_size(ui.ctx(), 1.0) - first_row) / 2.0).max(0.0));
            crate::ui::emoji::text_rows_continued(ui, size, |ui| {
                if !emote {
                    let name_color = name_color(env, th, line, who);
                    let max = (ui.available_width() * 0.35).max(60.0);
                    // (set here, not in `lead`: the same gap after the name
                    // and its tags on either path below)
                    ui.spacing_mut().item_spacing.x = 5.0;
                    let lead = |ui: &mut egui::Ui| {
                        name_label(ui, env, line, name, name_color, who, max);
                        tags(ui, p, th, line, who);
                    };
                    if size > text_size {
                        // a message of emoji alone has rows as tall as its
                        // large pictures: the name and its tags keep the
                        // row of a line of text, at the top with the time,
                        // instead of the middle of the pictures (9 points
                        // lower than the time)
                        let (tall, row) = (ui.spacing().interact_size.y, first_row);
                        let room = egui::vec2(ui.available_size_before_wrap().x, tall);
                        ui.allocate_ui_with_layout(room, egui::Layout::left_to_right(egui::Align::Min), |ui| {
                            ui.spacing_mut().interact_size.y = row;
                            let line_room = egui::vec2(ui.available_width(), row);
                            ui.allocate_ui_with_layout(line_room, egui::Layout::left_to_right(egui::Align::Center), lead);
                        });
                    } else {
                        lead(ui);
                    }
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(1.0);
                }
                if visible.is_empty() {
                    return;
                }
                if let Some(action) = super::emote_action(line) {
                    let action = super::previews::text(env.previews.as_deref(), line, action, ui.available_width() - RIGHT);
                    super::emote_text_marked(
                        ui,
                        p,
                        env.emoji,
                        env.world,
                        line.wording(env.names),
                        env.want_names,
                        super::EmoteName {
                            name: super::shown_name(line, name),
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
                        env.world,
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
            super::previews::cards(ui, env, line, &text);
        });
    });
    row.response.rect
}

/// The picture at the head of a group: the avatar's, a box for an object,
/// initials for a history line; clickable to the profile. No status dot:
/// the head and the column already show it (the human's choice of
/// 2026-10-16), and a dot on every group of a busy chat said it again.
fn picture(ui: &mut egui::Ui, env: &mut LineEnv, line: &ChatLine, name: &str, who: &Who, rect: egui::Rect) {
    let p = env.p;
    if who.object {
        ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.raised);
        let (glyph, tint) = super::object_row::object_glyph(line, p, crate::ui::colors::sender_color(line));
        paint_icon(ui.painter(), glyph, rect.shrink(9.0), tint);
        let cube = ui.interact(
            rect,
            ui.scope_id().with(("thread_pic", line.time, line.source)),
            egui::Sense::click(),
        );
        super::line_object_sender(cube.on_hover_text(name), p, env.world, line, env.menu);
        return;
    }
    // asked for once in sight, not while the row is only measured
    // (`draw_line`)
    if !who.avatar.is_nil() && ui.is_visible() {
        env.wanted.insert(who.avatar);
    }
    crate::ui::widgets::avatar_disc(ui, p, rect, env.pics.get(&who.avatar), name, who.logged);
    if who.avatar.is_nil() {
        return;
    }
    let r = ui.interact(
        rect,
        ui.scope_id().with(("thread_pic", line.time, line.source)),
        egui::Sense::click(),
    );
    line_name_menu(&r, p, env.world, who.avatar, env.names, line, env.menu);
    if r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(name).clicked() {
        crate::ui::profile::request_open_in(ui.ctx(), env.names, who.avatar);
    }
}

/// A Tabler icon in a rect, in a colour.
pub(super) fn paint_icon(painter: &egui::Painter, icon: &str, rect: egui::Rect, color: Color32) {
    // a name that is not built in would paint nothing (a blank button)
    debug_assert!(crate::ui::icons::embedded(icon), "icon {icon:?} is not embedded");
    if let Some(t) = crate::ui::icons::global(icon) {
        painter.image(
            t.id(),
            rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            color,
        );
    }
}

/// A notice of the viewer (someone online, a call, an automatic response):
/// a discreet row with an icon.
fn notice(ui: &mut egui::Ui, env: &mut LineEnv, th: &Thread, line: &ChatLine, mark: Option<Mark>) {
    let p = env.p;
    let tone = history_tone(p, line.origin).unwrap_or(p.muted);
    ui.add_space(4.0);
    let top = ui.cursor().top();
    // its time like any line's (FSChatHistory::appendMessage stamps the
    // system's lines too, #1999): in the compact column, else before its
    // text, as a group's head shows it after the name
    let time = if th.times { hhmm(line.time) } else { String::new() };
    let row = ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if th.compact && !time.is_empty() {
            ui.add_space(4.0);
            // the column grows with the chat's text size, as the lines'
            let k = chat_size(ui.ctx(), 1.0);
            let (r, _) = ui.allocate_exact_size(egui::vec2(time_w(ui.ctx()), 18.0), egui::Sense::hover());
            let behind = super::select::head_begin(ui);
            let at = ui.painter().text(
                egui::pos2(r.right(), r.top() + 9.0),
                egui::Align2::RIGHT_CENTER,
                &time,
                egui::FontId::proportional(10.5 * k),
                p.muted_dim,
            );
            super::select::head_end(ui, behind, at);
        }
        // compact: the icon where the names start after the time column
        // (its own 4 px margin without one), the text at the object rows'
        let lead = match (th.compact, time.is_empty()) {
            (true, false) => 14.0,
            (true, true) => 4.0 + 14.0,
            (false, _) => GUTTER,
        };
        let (r, _) = ui.allocate_exact_size(egui::vec2(lead, 18.0), egui::Sense::hover());
        let icon = if th.compact {
            egui::Rect::from_min_size(egui::pos2(r.right() - 14.0, r.top() + 2.0), egui::Vec2::splat(14.0))
        } else {
            egui::Rect::from_center_size(egui::pos2(r.center().x, r.top() + 9.0), egui::Vec2::splat(14.0))
        };
        // what it is about, with #741's option (`object_row::icon`)
        let name = if env.compact_notices {
            super::object_row::icon(env.world, line)
        } else {
            "info-circle-filled"
        };
        paint_icon(ui.painter(), name, icon, p.muted_dim);
        if !th.compact && !time.is_empty() {
            let behind = super::select::head_begin(ui);
            let r = ui.label(RichText::new(&time).size(chat_size(ui.ctx(), 11.0)).color(p.muted_dim));
            super::select::head_end(ui, behind, r.rect);
        }
        ui.vertical(|ui| {
            ui.set_width((ui.available_width() - RIGHT).max(40.0));
            ui.add_space(1.0);
            chat_text_bracketed(
                ui,
                p,
                env.emoji,
                env.world,
                line.wording(env.names),
                env.want_names,
                &line.text,
                chat_size(ui.ctx(), 12.0),
                tone,
                false,
                mark,
                super::system_brackets(env.world, line),
            );
        });
    });
    super::find::note_message(ui, top, Some(row.response.rect.bottom()));
    ui.add_space(4.0);
}

/// The line between two days, with the day in its middle.
fn day_separator(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.add_space(8.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 18.0), egui::Sense::hover());
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), egui::FontId::proportional(chat_size(ui.ctx(), 11.0)), p.muted_dim);
    let half = galley.size().x * 0.5 + 8.0;
    let y = rect.center().y;
    let stroke = egui::Stroke::new(1.0, p.raised.gamma_multiply(0.8));
    let (l, r) = (rect.left() + 16.0, rect.right() - 16.0);
    if rect.center().x - half > l {
        ui.painter().hline(l..=rect.center().x - half, y, stroke);
        ui.painter().hline(rect.center().x + half..=r, y, stroke);
    }
    let left = rect.center().x - galley.size().x * 0.5;
    crate::ui::widgets::paint_row_text(ui.painter(), galley, left, y, p.muted_dim);
    ui.add_space(4.0);
}

/// The line above the first message that was unread when the conversation
/// opened: "NEW" at its right end, in the colour of the unread counts. It
/// is drawn over the space already there and takes none of its own, so a
/// line that appears or goes never moves the messages around it (the
/// report of 2026-11-29, #5335). `gap` is the space the row already keeps
/// above it: the line goes in its middle.
fn new_separator(ui: &mut egui::Ui, p: &Palette, gap: f32) {
    let k = chat_size(ui.ctx(), 1.0);
    let font = egui::FontId::proportional(10.0 * k);
    let rect = ui.max_rect();
    let y = ui.cursor().top() + gap * 0.5;
    let galley = ui
        .painter()
        .layout_no_wrap(aurora_i18n::tr!("ui-chat-new-messages").ui_upper(), font.clone(), p.danger);
    let text_left = rect.right() - 16.0 - galley.size().x;
    // a pill keeps the label legible over the end of a line it overlaps
    let pill = egui::Rect::from_center_size(
        egui::pos2(text_left + galley.size().x * 0.5, y),
        galley.size() + egui::vec2(8.0, 2.0),
    );
    ui.painter()
        .rect_filled(pill, crate::ui::widgets::inner_radius(ui.visuals()), p.bar);
    ui.painter().hline(
        rect.left() + 16.0..=pill.left() - 8.0,
        y,
        egui::Stroke::new(1.0, p.danger.gamma_multiply(0.6)),
    );
    // capitals only: their middle on the line
    let baseline = crate::ui::widgets::centered_baseline(ui.painter(), font, y);
    crate::ui::widgets::paint_on_baseline(ui.painter(), galley, text_left, baseline, p.danger);
}

/// Actions for the menu's retained message, even after its row leaves the
/// viewport or its line is evicted: copy, quote, then its author's menu.
pub(super) fn message_menu(ui: &mut egui::Ui, env: &LineEnv, th: &mut Thread, target: &super::line_menu::Target) {
    let line = &target.line;
    let p = env.p;
    let name = sender_name(env.world, env.own_name, line);
    let who = Who::of(env, line);
    if crate::ui::menu::item(ui, p, "copy-filled", aurora_i18n::tr!("ui-chat-copy-message")) {
        // LLTextEditor::copy (indra/llui/lltexteditor.cpp): a transcript's
        // selected text takes priority over the message under the menu.
        let text = target.selected_text.clone().unwrap_or_else(|| {
            let prefix = super::copy_prefix(line, &name);
            format!("{prefix}{}", super::shown_text(env.world, env.names, line, &name))
        });
        ui.ctx().copy_text(text);
    }
    if crate::ui::menu::item(ui, p, "quote-filled", aurora_i18n::tr!("ui-chat-quote-message")) {
        let (text, _, _) = body(env, line, &name);
        // the field holds one line: the quote, then the answer after it
        let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        th.out.push(ThreadAction::Quote(format!("> {one_line} ")));
    }
    if !who.avatar.is_nil() {
        crate::ui::menu::separator(ui, p);
        crate::ui::context::chat_sender_menu(ui, p, env.world, who.avatar, env.names, line);
    } else if let Some(object) = super::line_object(line) {
        crate::ui::menu::separator(ui, p);
        super::sender_menu(ui, p, env.world, object, env.names, line);
    }
}

/// The message names us: an explicit mention, or our display or user name
/// as a word of its text.
fn mentions(env: &LineEnv, me: &[String], line: &ChatLine) -> bool {
    if matches!(line.kind, ChatKind::Own(_) | ChatKind::System) || line.kind.is_card() || line.origin != Origin::Live {
        return false;
    }
    let agent = env.world.agent_id;
    if super::segments(&line.text)
        .iter()
        .any(|s| matches!(s, super::Seg::Mention(id) if *id == agent))
    {
        return true;
    }
    names_in(&line.text, me)
}

/// One of `names` (lowercase) stands as a word of `text`.
pub(super) fn names_in(text: &str, names: &[String]) -> bool {
    names.iter().filter(|n| n.chars().count() >= 3).any(|name| {
        view::find_ci(text, name).into_iter().any(|m| {
            let before = text[..m.start].chars().next_back();
            let after = text[m.end..].chars().next();
            !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_twelve_hours_time_fits_its_column() {
        // the widest times, with the markers of every catalogue ("AM" /
        // "PM" in English and French, 午前 / 午後 in Japanese), at the size
        // the compact rows paint them (10.5, scaled with the column)
        for font in [
            crate::ui::fonts::INTER,
            crate::ui::fonts::NOTO,
            crate::ui::fonts::ROBOTO,
            crate::ui::fonts::OPEN_DYSLEXIC,
        ] {
            let ctx = egui::Context::default();
            crate::ui::fonts::apply(&ctx, font);
            ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
            for (text, column) in [("00:00", TIME_W), ("12:58 PM", TIME_W_12), ("12:58 午後", TIME_W_12)] {
                let w = ctx
                    .fonts_mut(|f| f.layout_no_wrap(text.into(), egui::FontId::proportional(10.5), egui::Color32::PLACEHOLDER))
                    .size()
                    .x;
                assert!(w <= column, "font={font}: {text} is {w} wide, its column {column}");
            }
            // the glyphs measured went to egui's atlas: its changes are
            // handed back before the context goes, as egui's debug
            // assertions ask (the merge queue's test profile)
            ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        }
    }

    #[test]
    fn moderator_badges_use_the_resolved_live_author() {
        let me = uuid::Uuid::from_u128(1);
        let other = uuid::Uuid::from_u128(2);
        let member = uuid::Uuid::from_u128(3);
        let nil = uuid::Uuid::nil();
        let moderators: HashSet<_> = [me, other].into_iter().collect();

        let author = |avatar, object, logged| Who {
            avatar,
            object,
            logged,
            mark: None,
        };

        assert!(author(me, false, false).is_moderator(nil, Some(&moderators)));
        assert!(author(other, false, false).is_moderator(other, Some(&moderators)));
        assert!(!author(member, false, false).is_moderator(member, Some(&moderators)));
        assert!(!author(member, false, false).is_moderator(nil, Some(&moderators)));
        assert!(!author(me, false, false).is_moderator(nil, None));
        assert!(!author(nil, false, false).is_moderator(other, Some(&moderators)));
        assert!(!author(other, true, false).is_moderator(other, Some(&moderators)));
        assert!(!author(me, false, true).is_moderator(nil, Some(&moderators)));
        assert!(author(other, false, true).is_moderator(other, Some(&moderators)));
    }

    #[test]
    fn our_name_counts_as_a_word_only() {
        let me = vec!["nova".to_owned(), "nova.exemple".to_owned()];
        assert!(names_in("hey Nova, ready?", &me));
        assert!(names_in("NOVA!", &me));
        assert!(names_in("ask nova.exemple", &me));
        assert!(!names_in("novan wine", &me));
        assert!(!names_in("nobody here", &me));
        // too short a name never marks
        assert!(!names_in("an ox", &["ox".to_owned()]));
    }
}
