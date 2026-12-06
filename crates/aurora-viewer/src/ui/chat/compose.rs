// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaternearbychat.cpp, newview/fsfloaternearbychat.h,
//   newview/fsnearbychathub.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The field of a conversation in Aurora's workspace: who is typing above
//! it, then a wide box with the emoji, the volume of the nearby chat (a
//! menu of whisper, say, shout, kept at every width: the Shout and Whisper
//! keys, when set, override whatever is chosen, like the chat bar), the text, the
//! channel of the nearby chat (when Preferences show its selector) and send.
//! The gestures are played from their
//! window, their keys or their trigger typed in the nearby chat.
//! Each conversation keeps its draft, and its field takes the keyboard as
//! in the other styles (#422, #425).

use super::{ChatUi, ConvAction, OutgoingChat, SendKey, ooc, send_enter, sidebar, suggest, typing};
use crate::theme::Palette;
use crate::ui::menu;
use crate::world::World;
use aurora_net::ChatType;

/// The line of who is typing, and the least height of the box.
const TYPING_H: f32 = 18.0;
pub(super) const BOX_H: f32 = 42.0;
const BUTTON: f32 = 28.0;

/// The box's margins around the field: its scroll bar runs close to the
/// right edge, the buttons beside it keep the left side's gap.
const BOX_MARGIN: egui::Margin = egui::Margin {
    left: 6,
    right: 2,
    top: 7,
    bottom: 7,
};
/// Rows the field shows before it scrolls (human request of 2026-11-15;
/// the Legacy Viewer's field stops at 5, expand_lines_count).
const ROWS: f32 = 30.0;
/// The messages keep at least this much of the pane while the box grows.
const MIN_MESSAGES: f32 = 120.0;

/// What the field takes under the messages: typing line, box, the recent
/// emojis and margin. `cap` is `field_cap`'s.
pub(super) fn height(ctx: &egui::Context, conversation: Option<uuid::Uuid>, recent: f32, cap: f32) -> f32 {
    let field = egui::Id::unique(("conv_input", conversation));
    let margin = BOX_MARGIN.sum().y;
    TYPING_H + BOX_H.max(super::input::height(ctx, field, BUTTON).min(cap) + margin) + recent + 12.0
}

/// The field's greatest height when the messages and the box share `room`:
/// it grows to `ROWS` rows while the messages keep `MIN_MESSAGES`.
pub(super) fn field_cap(room: f32, recent: f32) -> f32 {
    (room - MIN_MESSAGES - TYPING_H - BOX_MARGIN.sum().y - recent - 12.0).max(BUTTON)
}

/// The volume of what we say in the nearby chat.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Volume {
    Whisper,
    #[default]
    Say,
    Shout,
}

impl Volume {
    fn chat_type(self) -> ChatType {
        match self {
            Volume::Whisper => ChatType::Whisper,
            Volume::Say => ChatType::Normal,
            Volume::Shout => ChatType::Shout,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Volume::Whisper => aurora_i18n::tr!("ui-chat-volume-whisper"),
            Volume::Say => aurora_i18n::tr!("ui-chat-volume-say"),
            Volume::Shout => aurora_i18n::tr!("ui-chat-volume-shout"),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Volume::Whisper => "volume-2",
            Volume::Say => "volume",
            Volume::Shout => "speakerphone",
        }
    }
}

/// The names of who types in the conversation shown: the resident of an
/// IM (IM_TYPING_START), the avatars in chat range in the nearby chat
/// (their typing notices or animation). A group's session carries no typing.
fn typing_names(world: &World, st: &ChatUi) -> Vec<String> {
    match st.selected {
        None => st.nearby_typing_names(world),
        Some(id) if sidebar::kind(world, &id) == sidebar::Kind::Private && world.social.is_typing(&id) => {
            vec![world.social.display_name_in(crate::world::names::NameScope::Roster, &id)]
        }
        Some(_) => Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn show(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &crate::ui::icons::Icons,
    emoji: &mut crate::ui::emoji::Emoji,
    gestures: &crate::gestures::Manager,
    world: &World,
    st: &mut ChatUi,
    actions: &mut Vec<ConvAction>,
    quote: Option<String>,
    cap: f32,
) {
    let conv_input = egui::Id::unique(("conv_input", st.selected));
    let kind = st.selected.map(|id| sidebar::kind(world, &id));
    let width = ui.available_width();
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        ui.vertical(|ui| {
            ui.set_width(width - 28.0);
            // ---- who is typing
            let (line, _) = ui.allocate_exact_size(egui::vec2(width - 28.0, TYPING_H), egui::Sense::hover());
            let names = typing_names(world, st);
            if let Some(text) = typing::text(&names) {
                let t = ui.input(|i| i.time) as f32;
                for k in 0..3 {
                    let phase = ((t * 1.2 - k as f32 * 0.17).rem_euclid(1.0) * std::f32::consts::TAU).sin() * 0.5 + 0.5;
                    let c = egui::pos2(line.left() + 6.0 + k as f32 * 6.0, line.center().y);
                    ui.painter().circle_filled(c, 2.0, p.muted.gamma_multiply(0.25 + 0.75 * phase));
                }
                // the names in the ink, semi-bold (the mockup's `.typing b`)
                // (the job is built before the fonts are taken: it reads them)
                let job = typing_job(ui.ctx(), p, &text, &names, line.width() - 26.0);
                let galley = ui.painter().layout_job(job);
                crate::ui::widgets::paint_row_text(ui.painter(), galley, line.left() + 26.0, line.center().y, p.muted);
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
            } else if let Some(id) = st.selected.filter(|id| sidebar::kind(world, id) == sidebar::Kind::Private)
                && world.chat_service.loading(id)
            {
                // the Chat Service's history is read or fetched (the IM
                // window's loading panel, Snapshot::service_work_active)
                // painted, not placed: `ui.put` would move the cursor up to
                // the spinner's bottom and lift the box under the line
                let spin = egui::Rect::from_center_size(egui::pos2(line.left() + 10.0, line.center().y), egui::vec2(12.0, 12.0));
                egui::Spinner::new().size(12.0).color(p.violet_light).paint_at(ui, spin);
                let galley = ui.painter().layout_no_wrap(
                    aurora_i18n::tr!("ui-chat-history-loading").to_string(),
                    egui::FontId::proportional(11.0),
                    p.muted,
                );
                crate::ui::widgets::paint_row_text(ui.painter(), galley, line.left() + 26.0, line.center().y, p.muted);
            }
            // ---- the box
            let mut draft = std::mem::take(st.draft_mut(st.selected));
            if let Some(q) = quote {
                draft = format!("{q}{draft}");
                st.conv_focus_request = true;
            }
            // a translation of the text that came, put in its place (the
            // caret at its end), or dropped for a text changed meanwhile
            super::translation::demo_type(st, &mut draft);
            if st.translations.follow(st.selected, &mut draft) {
                st.conv_focus_request = true;
            }
            let mut emoji_btn = None;
            let mut gif_btn = None;
            let mut send_clicked = false;
            let local = st.selected.is_none();
            let roomy = width > 520.0;
            // ---- the recent emojis, over the box
            if st.recent_emojis.above {
                st.recent_emojis.strip(ui, p, emoji, width - 28.0, conv_input, &mut draft);
            }
            let field = egui::Frame::new()
                .fill(p.raised)
                .corner_radius(ui.visuals().window_corner_radius)
                .inner_margin(BOX_MARGIN)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_min_height(BOX_H - BOX_MARGIN.sum().y);
                    // the buttons level with the first line, rising with
                    // the box as it grows (human request of 2026-11-15)
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        // the recent emojis' arrow, before the emoji button
                        // (`emoji::recent`): up shows the row, down hides
                        // it; none when Preferences › Chat chooses the
                        // right click or neither
                        if st.recent_emojis.arrow_shown() {
                            let (arrow, tip) = st.recent_emojis.arrow();
                            if box_button(ui, p, arrow, tip, false).clicked() {
                                st.recent_emojis.ask_toggle();
                                st.conv_focus_request = true;
                            }
                        }
                        let tip = st.recent_emojis.emoji_tip();
                        let b = box_button(ui, p, "mood-smile-filled", &tip, st.emoji_open);
                        emoji_btn = Some(b.rect);
                        // its right click turns the recent emojis' row when
                        // Preferences › Chat chooses it over the arrow
                        if b.secondary_clicked() && st.recent_emojis.right_click_toggles() {
                            st.recent_emojis.ask_toggle();
                            st.conv_focus_request = true;
                        }
                        if b.clicked() {
                            st.emoji_open = !st.emoji_open;
                            st.gif_open = false;
                        }
                        // shown once a key is entered (Preferences › Chat › GIFs)
                        if st.gifs.usable() {
                            let b = box_button(ui, p, "gif", aurora_i18n::tr!("ui-chat-gif"), st.gif_open);
                            gif_btn = Some(b.rect);
                            super::gif_picker::button(&b, p, st);
                        }
                        // the local translation of what is typed, once a
                        // model is set (its tooltip says what a click does)
                        if super::translation::wanted(st) {
                            let lit = st.translations.lit(st.selected, &draft);
                            let b = box_button(ui, p, "language", "", lit);
                            super::translation::button(ui, &b, p, st, &mut draft, conv_input);
                        }
                        // narrow, only its icon. An IM has no attach button:
                        // inventory is given by dropping it on the
                        // conversation, which says so during the drag (#627)
                        if kind.is_none() {
                            volume_button(ui, p, st, roomy);
                        }
                        // the right end: the channel and send, in a column
                        // the text leaves free inside the field's scroll
                        // area, whose bar runs along the box's right edge.
                        // The Legacy Viewer's selector remains available at
                        // every width; `/n` also works when it is hidden.
                        let chip = local && st.show_channel;
                        let chip_w = if chip { super::channel::RESERVED_WIDTH } else { 0.0 };
                        let beside = chip_w + BUTTON + 8.0;
                        let area_w = ui.available_width();
                        let strip = ui.spacing().scroll.allocated_width();
                        let field_w = (area_w - beside - strip).max(40.0);
                        let area_top = ui.cursor().min;
                        let hint = super::input::hint(
                            ui,
                            conv_input,
                            match st.selected {
                                None => aurora_i18n::tr!("ui-chat-write-local").to_owned(),
                                Some(id) => aurora_i18n::tr!("ui-chat-write-to", name = world.session_title(&id)),
                            },
                            field_w,
                            false,
                        );
                        super::input::prepare(ui, conv_input, local);
                        let recalled = st.input_history.entry(st.selected).or_default().recall(ui, conv_input, &mut draft);
                        let nav = crate::ui::emoji::codes::keys(ui, conv_input);
                        let suggest_nav = if nav.is_none() { suggest::keys(ui, conv_input) } else { None };
                        let limits = super::input::Limits {
                            rows: ROWS,
                            height: cap,
                            beside,
                        };
                        let mut output =
                            super::input::show_with(ui, Some(&mut *emoji), conv_input, &mut draft, area_w, BUTTON, limits, |edit| {
                                edit.id(conv_input).hint_text(hint).frame(egui::Frame::NONE)
                            });
                        if recalled {
                            output.response.mark_changed();
                        }
                        crate::ui::emoji::codes::after(ui, p, Some(&mut *emoji), &mut output, &mut draft, nav);
                        crate::ui::spelling::field(ui, p, &mut output, &mut draft, true);
                        let selected = st.selected;
                        let people = move || selected.map_or_else(Vec::new, |id| suggest::members(world, id));
                        let scope = match selected {
                            None => suggest::Scope::Nearby(gestures),
                            Some(id) => suggest::Scope::Session(id, &people),
                        };
                        suggest::after(ui, p, &mut output, &mut draft, suggest_nav, &mut st.suggest, scope);
                        // over the scroll area's free column, at its top
                        // (added after it: they take the pointer first)
                        let right = area_top.x + area_w - strip;
                        let column =
                            egui::Rect::from_min_max(egui::pos2(right - beside + 8.0, area_top.y), egui::pos2(right, area_top.y + BUTTON));
                        let has_text = !draft.trim().is_empty();
                        ui.scope_builder(
                            egui::UiBuilder::new()
                                .max_rect(column)
                                .layout(egui::Layout::right_to_left(egui::Align::Center)),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                send_clicked = send_button(ui, p, has_text).clicked() && has_text;
                                // `chip` is only for the nearby chat
                                if chip {
                                    super::channel::show(ui, p, &mut st.chat_channel, sidebar::control_id("box-channel"));
                                }
                            },
                        );
                        let field = output.response.response;
                        // the hint of the keys hides the last line while typing (#3211)
                        if !draft.is_empty() && field.has_focus() {
                            field
                        } else {
                            field.on_hover_ui(|ui| {
                                ui.label(super::shortcuts::tip(&super::shortcuts::get(ui.ctx()), local, false));
                            })
                        }
                    })
                    .inner
                });
            let resp = field.inner;
            // ---- or under it, with the Legacy chat style
            if !st.recent_emojis.above {
                st.recent_emojis.strip(ui, p, emoji, width - 28.0, conv_input, &mut draft);
            }
            let picker_buttons: Vec<egui::Rect> = emoji_btn.into_iter().chain(gif_btn).collect();
            if st.emoji_open && super::popout::claim_picker(ui.ctx()) {
                let anchor = emoji_btn.unwrap_or(resp.rect).left_top();
                let mut close = false;
                // one per conversation: one in each window (`popout.rs`)
                let shown = egui::Area::new(egui::Id::unique(("emoji_picker", st.selected)))
                    .fade_in(false)
                    .order(egui::Order::Foreground)
                    .pivot(egui::Align2::LEFT_BOTTOM)
                    .fixed_pos(anchor - egui::vec2(0.0, 8.0))
                    .show(ui.ctx(), |ui| {
                        crate::ui::widgets::overlay(ui, p, egui::Margin::same(6), |ui| {
                            ui.set_width(300.0);
                            let picked = emoji.picker(ui, p, icons, st.recent_emojis.favorites());
                            if let Some(c) = picked.favorite {
                                st.recent_emojis.toggle_favorite(c);
                            }
                            if let Some(c) = picked.chosen {
                                // at the caret, which follows it (chat.rs,
                                // the Legacy style, does the same)
                                crate::ui::emoji::recent::place(ui.ctx(), conv_input, &mut draft, c);
                                close = !ui.input(|i| i.modifiers.shift);
                            }
                            close |= picked.escape;
                        });
                    });
                if close {
                    st.emoji_open = false;
                    ui.ctx().memory_mut(|m| m.request_focus(conv_input));
                } else if super::popout::pressed_away(ui.ctx(), &shown.response, &picker_buttons) {
                    // the click goes where it landed, the keyboard with it
                    st.emoji_open = false;
                }
            }
            let anchor = emoji_btn.unwrap_or(resp.rect).left_top();
            let chat_type = st.volume.chat_type();
            super::gif_picker::popup(ui.ctx(), p, icons, st, anchor, 8.0, &picker_buttons, conv_input, chat_type, actions);
            // the Enter that asked for the keyboard (start_chat) is not one
            // typed in the field: taken as Enter on an empty field, it would
            // hand the keyboard straight back to the world
            let focusing = std::mem::take(&mut st.conv_focus_request);
            if focusing {
                resp.request_focus();
                super::cursor_to_end(ui.ctx(), conv_input, &draft);
            }
            // clicked into, or given the keyboard: the field last used
            if resp.gained_focus() {
                st.used_conversation(st.selected);
            }
            let mut sent = false;
            let send = if send_clicked {
                Some(SendKey::Normal)
            } else if !focusing && (resp.has_focus() || resp.lost_focus()) {
                let keys = super::shortcuts::get(ui.ctx());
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
                            let (channel, message) = super::channel::resolve(&text, st.selector_channel());
                            let volume = st.volume.chat_type();
                            actions.push(ConvAction::Local(OutgoingChat {
                                message,
                                channel,
                                chat_type: send.chat_type(volume),
                            }));
                        }
                        Some(to) => actions.push(ConvAction::Im { to, text }),
                    }
                    st.used_conversation(st.selected);
                }
                draft.clear();
                if returns_to_world(local, st.enter_toggles_in(local), st.keep_focus, sent, send_clicked) {
                    resp.surrender_focus();
                } else {
                    resp.request_focus();
                }
            }
            st.typing_field = Some(typing::Field {
                to: st
                    .selected
                    .filter(|_| kind == Some(sidebar::Kind::Private) && (resp.has_focus() || sent)),
                typed: resp.changed(),
                empty: draft.trim().is_empty(),
                sent,
            });
            if local {
                let said = typing::says_aloud(&draft, st.type_during_emote, st.colon_emote) && st.selector_channel().unwrap_or(0) == 0;
                st.local_field(&resp, said, sent);
            }
            if !draft.is_empty() {
                *st.draft_mut(st.selected) = draft;
            } else {
                st.drafts.remove(&st.selected);
            }
        });
    });
}

/// Enter in a conversation's field gives the keyboard back to the world.
/// After a message, the nearby chat lets go without "Keep the chat bar
/// active after sending", like FSFloaterNearbyChat::sendChat
/// (CloseChatOnReturn, FSUnfocusChatHistoryOnReturn); on an empty field it
/// keeps the keyboard, as there (onChatBoxCommit sends nothing and keeps
/// it). "Enter toggles typing in conversations" (Aurora's) gives every
/// conversation the chat bar's rule: an empty Enter returns to the world,
/// and a message follows "Keep the chat bar active". The Send button always
/// keeps the keyboard.
pub(super) fn returns_to_world(local: bool, enter_toggles: bool, keep_focus: bool, sent: bool, send_clicked: bool) -> bool {
    !send_clicked
        && if sent {
            (local || enter_toggles) && !keep_focus
        } else {
            enter_toggles
        }
}

/// "Nova is typing…" with the names in the ink, semi-bold, cut at `width`.
fn typing_job(ctx: &egui::Context, p: &Palette, text: &str, names: &[String], width: f32) -> egui::text::LayoutJob {
    let plain = egui::TextFormat::simple(egui::FontId::proportional(11.0), p.muted);
    let bold = crate::ui::fonts::semibold_format(&crate::ui::fonts::semibold(ctx), 11.0, p.ink);
    let mut job = egui::text::LayoutJob::default();
    let mut rest = text;
    while !rest.is_empty() {
        let next = names
            .iter()
            .filter(|n| !n.is_empty())
            .filter_map(|n| rest.find(n.as_str()).map(|at| (at, n.len())))
            .min();
        match next {
            Some((at, len)) => {
                job.append(&rest[..at], 0.0, plain.clone());
                job.append(&rest[at..at + len], 0.0, bold.clone());
                rest = &rest[at + len..];
            }
            None => {
                job.append(rest, 0.0, plain.clone());
                rest = "";
            }
        }
    }
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(10.0));
    job
}

/// A button of the box: an icon, lit while its picker is open; no tooltip
/// for an empty `tip` (the caller gives its own).
fn box_button(ui: &mut egui::Ui, p: &Palette, icon: &str, tip: &str, active: bool) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(BUTTON), egui::Sense::hover());
    let resp = ui.interact(rect, sidebar::control_id(&format!("box-{icon}")), egui::Sense::click());
    if active || resp.hovered() {
        ui.painter()
            .rect_filled(rect, ui.visuals().widgets.inactive.corner_radius, p.field.gamma_multiply(0.8));
    }
    super::thread::paint_icon(
        ui.painter(),
        icon,
        egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(19.0)),
        if active || resp.hovered() { p.ink } else { p.muted },
    );
    if tip.is_empty() { resp } else { resp.on_hover_text(tip) }
}

/// The volume of the nearby chat: its icon, its name when `named`, and a
/// menu of the three.
fn volume_button(ui: &mut egui::Ui, p: &Palette, st: &mut ChatUi, named: bool) {
    let galley = named.then(|| {
        ui.painter().layout_no_wrap(
            st.volume.label().to_owned(),
            egui::FontId::proportional(12.5),
            egui::Color32::PLACEHOLDER,
        )
    });
    let text_w = galley.as_ref().map_or(0.0, |g| g.size().x + 5.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(6.0 + 17.0 + text_w + 3.0 + 12.0 + 5.0, BUTTON), egui::Sense::hover());
    let resp = ui.interact(rect, sidebar::control_id("box-volume"), egui::Sense::click());
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let lit = open || resp.hovered();
    if lit {
        ui.painter()
            .rect_filled(rect, ui.visuals().widgets.inactive.corner_radius, p.field.gamma_multiply(0.8));
    }
    let tint = if lit { p.ink } else { p.muted };
    let mut x = rect.left() + 6.0;
    super::thread::paint_icon(
        ui.painter(),
        st.volume.icon(),
        egui::Rect::from_min_size(egui::pos2(x, rect.center().y - 8.5), egui::Vec2::splat(17.0)),
        tint,
    );
    x += 17.0;
    if let Some(g) = galley {
        x += 5.0;
        let size = g.size();
        ui.painter().galley(egui::pos2(x, rect.center().y - size.y * 0.5), g, tint);
        x += size.x;
    }
    super::thread::paint_icon(
        ui.painter(),
        "chevron-down",
        egui::Rect::from_min_size(egui::pos2(x + 3.0, rect.center().y - 6.0), egui::Vec2::splat(12.0)),
        tint,
    );
    let resp = resp.on_hover_ui(|ui| {
        ui.label(super::shortcuts::volume_tip(&super::shortcuts::get(ui.ctx())));
    });
    if std::mem::take(&mut st.demo_volume_menu) {
        egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&resp));
    }
    // above the field, at the bottom of the window
    let place = Some((egui::RectAlign::TOP_START, 6.0));
    menu::dropdown_placed(&resp, p, egui::PopupCloseBehavior::CloseOnClick, place, |ui| {
        for v in [Volume::Whisper, Volume::Say, Volume::Shout] {
            if menu::check(ui, p, v.icon(), v.label(), st.volume == v, true) {
                st.volume = v;
            }
        }
    });
}

/// Send, in the accent (dimmed while there is nothing to send).
fn send_button(ui: &mut egui::Ui, p: &Palette, enabled: bool) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(BUTTON), egui::Sense::hover());
    let resp = ui.interact(rect, sidebar::control_id("box-send"), egui::Sense::click());
    if enabled && resp.hovered() {
        ui.painter()
            .rect_filled(rect, ui.visuals().widgets.inactive.corner_radius, p.field.gamma_multiply(0.8));
    }
    super::thread::paint_icon(
        ui.painter(),
        "send-filled",
        egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(18.0)),
        if enabled {
            p.violet_light
        } else {
            p.violet_light.gamma_multiply(0.45)
        },
    );
    resp.on_hover_text(aurora_i18n::tr!("ui-chat-send"))
}
