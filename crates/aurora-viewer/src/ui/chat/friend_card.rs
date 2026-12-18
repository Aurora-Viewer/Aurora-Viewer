// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/fschathistory.cpp, newview/llimprocessing.cpp
//     Copyright (C) 2010-2018, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llnotificationofferhandler.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from December 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The card of a friendship offer in the conversation with the resident
//! who offers, OfferFriendship's panel in an IM (LLIMToastNotifyPanel,
//! fschathistory.cpp): who offers, their message, Accept and Decline, then
//! the answer once given. A button goes through `World::answer_friend_offer`,
//! which answers the entry: whichever answers first (the card, the entry,
//! the prompt in the middle of the screen) closes the entry and leaves the
//! card greyed.
//!
//! The same card as a teleport invitation's (`invite_card.rs`) with the
//! bubbles, the same line with the legacy lines.

use super::invite_card::{answered, card_frame, icon, notice};
use super::{LineEnv, chat_text_marked};
use crate::theme::Palette;
use crate::ui::context::{CtxAction, request};
use crate::ui::fonts::chat_size;
use crate::ui::widgets;
use crate::world::ChatLine;
use crate::world::friend_offers::{Answer, Offer};
use crate::world::names::NameScope;
use egui::{RichText, Vec2};

/// The friendship kind's icon, the same as in the notification centre.
const ICON: &str = "heart-handshake";
const BUTTON: Vec2 = Vec2::new(88.0, 24.0);

/// "X offers you friendship": an offer names who makes it whatever
/// `@shownames` says (process_improved_im tests nothing for
/// IM_FRIENDSHIP_OFFERED, llimprocessing.cpp).
fn title(env: &LineEnv, line: &ChatLine, v: &Offer) -> String {
    let name = env
        .world
        .person_name_in(NameScope::Roster, &v.from)
        .unwrap_or_else(|| line.from.clone());
    aurora_i18n::tr!("world-mod-offers-you-friendship", from = name).to_owned()
}

/// None while it waits for an answer, else what to say instead of the
/// buttons.
fn answer_label(v: &Offer) -> Option<&'static str> {
    match v.answer {
        Answer::Pending => None,
        Answer::Accepted => Some(aurora_i18n::tr!("ui-chat-invite-accepted")),
        Answer::Declined => Some(aurora_i18n::tr!("ui-chat-invite-declined")),
        Answer::Gone => Some(aurora_i18n::tr!("ui-chat-friend-offer-gone")),
    }
}

/// Accept and Decline, as the entry's buttons, sent as a request of the
/// interface (the app answers it).
fn buttons(ui: &mut egui::Ui, p: &Palette, offer: u64, size: Vec2) {
    if widgets::primary_button_sized(ui, p, aurora_i18n::tr!("ui-notifications-accept"), size).clicked() {
        request(ui.ctx(), CtxAction::AnswerFriendship { offer, accept: true });
    }
    if widgets::flat_button_sized(ui, p, aurora_i18n::tr!("ui-notifications-decline"), size).clicked() {
        request(ui.ctx(), CtxAction::AnswerFriendship { offer, accept: false });
    }
}

/// The resident's message, as written.
fn message(ui: &mut egui::Ui, env: &mut LineEnv, text: &str, color: egui::Color32) {
    let world = env.world;
    chat_text_marked(
        ui,
        env.p,
        env.emoji,
        world,
        NameScope::Roster.into(),
        env.want_names,
        text,
        chat_size(ui.ctx(), 12.5),
        color,
        false,
        None,
    );
}

/// The card, on the resident's side after `indent`.
pub(super) fn draw_card(ui: &mut egui::Ui, env: &mut LineEnv, line: &ChatLine, offer: u64, indent: f32) {
    let p = env.p;
    let Some(v) = env.world.friend_offers.get(offer).cloned() else {
        // the offer was dropped (old and answered): its text only
        notice(ui, env, line);
        return;
    };
    let title = title(env, line, &v);
    let done = answer_label(&v);
    card_frame(ui, env, line, indent, done.is_some(), |ui, env| {
        let (ink, muted) = if done.is_some() { (p.muted, p.muted_dim) } else { (p.ink, p.muted) };
        ui.horizontal(|ui| {
            icon(ui, env, ICON, if done.is_some() { p.muted_dim } else { p.teal });
            ui.add(egui::Label::new(RichText::new(&title).size(chat_size(ui.ctx(), 13.0)).strong().color(ink)).wrap());
        });
        let text = v.message.trim();
        if !text.is_empty() {
            message(ui, env, text, ink);
        }
        match done {
            None => {
                // OfferFriendship's note on what friends see of each other
                ui.add(
                    egui::Label::new(
                        RichText::new(aurora_i18n::tr!("ui-friend-prompt-note"))
                            .size(chat_size(ui.ctx(), 12.0))
                            .color(muted),
                    )
                    .wrap(),
                );
                ui.add_space(5.0);
                ui.horizontal(|ui| buttons(ui, p, offer, BUTTON));
            }
            Some(label) => answered(ui, p, label),
        }
    });
}

/// The legacy lines: who offers and their message on one line, its
/// buttons (or its answer) at the end.
pub(super) fn draw_line(ui: &mut egui::Ui, env: &mut LineEnv, line: &ChatLine, offer: u64) {
    let p = env.p;
    let Some(v) = env.world.friend_offers.get(offer).cloned() else {
        notice(ui, env, line);
        return;
    };
    let mut text = title(env, line, &v);
    let said = v.message.trim();
    if !said.is_empty() {
        text = format!("{text} : {}", said.replace('\n', " "));
    }
    let done = answer_label(&v);
    ui.horizontal_wrapped(|ui| {
        icon(ui, env, ICON, if done.is_some() { p.muted_dim } else { p.teal });
        message(ui, env, &text, if done.is_some() { p.muted } else { p.ink });
        match done {
            None => buttons(ui, p, offer, Vec2::new(80.0, 20.0)),
            Some(label) => {
                ui.label(
                    RichText::new(format!("· {label}"))
                        .size(chat_size(ui.ctx(), 12.0))
                        .color(p.muted_dim),
                );
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::widgets::elide_tests::{Frames, Text};
    use crate::world::notifications::im;
    use crate::world::{ChatKind, World};
    use std::collections::{HashMap, HashSet};
    use uuid::Uuid;

    const JIN: Uuid = Uuid::from_u128(2);

    /// A world with Jin's friendship offer, and the line of its card.
    fn offered() -> (World, ChatLine) {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(1);
        world.apply(aurora_net::NetEvent::InstantMessage(aurora_net::InstantMessage {
            from_agent_id: JIN,
            from_name: "Jin Ichibara".into(),
            to_agent_id: world.agent_id,
            dialog: im::FRIENDSHIP_OFFERED,
            session_id: Uuid::from_u128(0x10),
            message: "Would you be my friend?".into(),
            offline: false,
            from_group: false,
            binary_bucket: Vec::new(),
            timestamp: 0,
        }));
        let line = world.social.ims[0].lines.back().expect("the card").clone();
        (world, line)
    }

    struct Card {
        frames: Frames,
        icons: crate::ui::icons::Icons,
        emoji: crate::ui::emoji::Emoji,
    }

    impl Card {
        fn new() -> Card {
            let frames = Frames::new();
            let icons = crate::ui::icons::Icons::load(&frames.ctx, None);
            Card {
                frames,
                icons,
                emoji: crate::ui::emoji::Emoji::load(),
            }
        }

        /// One frame of the card (`bubbles`) or of its legacy line.
        fn frame(&mut self, world: &World, line: &ChatLine, bubbles: bool, events: Vec<egui::Event>) -> Vec<Text> {
            let p = crate::theme::Theme::default().palette();
            let pics = HashMap::new();
            let (mut names, mut wanted) = (HashSet::new(), HashSet::new());
            let ChatKind::FriendOffer(offer) = line.kind else {
                panic!("not a friendship card: {:?}", line.kind);
            };
            let Card { frames, icons, emoji } = self;
            frames.run(events, |ui| {
                let mut env = LineEnv {
                    p: &p,
                    icons,
                    emoji,
                    pics: &pics,
                    world,
                    names: crate::world::names::NameScope::World,
                    want_names: &mut names,
                    wanted: &mut wanted,
                    own_name: "Aurora Demo",
                    plain_history: false,
                    compact_automated: false,
                    compact_notices: false,
                    menu: None,
                    usernames: true,
                    bubbles: Some(false),
                    previews: None,
                    moderators: None,
                };
                if bubbles {
                    draw_card(ui, &mut env, line, offer, 0.0);
                } else {
                    draw_line(ui, &mut env, line, offer);
                }
            })
        }

        /// A click on `label`, then the actions the card asked for.
        fn click(&mut self, world: &World, line: &ChatLine, bubbles: bool, label: &str) -> Vec<CtxAction> {
            let texts = self.frame(world, line, bubbles, Vec::new());
            let at = texts
                .iter()
                .find(|t| t.source == label)
                .unwrap_or_else(|| panic!("{label}: {:?}", texts.iter().map(|t| &t.source).collect::<Vec<_>>()))
                .rect
                .center();
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            self.frame(world, line, bubbles, vec![egui::Event::PointerMoved(at)]);
            self.frame(world, line, bubbles, vec![button(true)]);
            self.frame(world, line, bubbles, vec![button(false)]);
            crate::ui::context::take_requests(&self.frames.ctx)
        }
    }

    /// Both presentations: the buttons answer the offer through its entry,
    /// then give way to the answer.
    #[test]
    fn the_card_s_buttons_answer_the_offer_and_the_card_greys() {
        for (bubbles, accept) in [(true, true), (false, false), (true, false), (false, true)] {
            let (mut world, line) = offered();
            let mut card = Card::new();
            let texts = card.frame(&world, &line, bubbles, Vec::new());
            assert!(texts.iter().any(|t| t.source.contains("Jin Ichibara")), "{bubbles}");
            let label = if accept {
                aurora_i18n::tr!("ui-notifications-accept")
            } else {
                aurora_i18n::tr!("ui-notifications-decline")
            };
            let asked = card.click(&world, &line, bubbles, label);
            let [CtxAction::AnswerFriendship { offer, accept: a }] = asked[..] else {
                panic!("no answer asked: {asked:?}");
            };
            assert_eq!(a, accept);
            // what the app does with it: the entry's own answer
            let cmds = world.answer_friend_offer(offer, a);
            assert_eq!(cmds.len(), 1, "{cmds:?}");
            assert!(world.notifications.list.is_empty());
            let texts = card.frame(&world, &line, bubbles, Vec::new());
            let answer = if accept {
                aurora_i18n::tr!("ui-chat-invite-accepted")
            } else {
                aurora_i18n::tr!("ui-chat-invite-declined")
            };
            assert!(texts.iter().any(|t| t.source.contains(answer)), "{bubbles}/{accept}");
            assert!(!texts.iter().any(|t| t.source == label), "{bubbles}/{accept}");
        }
    }
}
