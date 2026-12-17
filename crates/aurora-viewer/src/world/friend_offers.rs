// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/llnotificationofferhandler.cpp,
//   newview/llnotificationhandlerutil.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/skins/default/xui/en/notifications.xml
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer
// contributors from December 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Friendship offers (IM_FRIENDSHIP_OFFERED) in the conversation with the
//! resident who offers, as LLOfferHandler::processNotification does for
//! OfferFriendship, a log_to_im notification with buttons
//! (indra/newview/llnotificationofferhandler.cpp, notifications.xml):
//! spawnIMSession and addNotifPanelToIM open the conversation on a card,
//! next to the entry of the notification centre. Whichever answers first
//! (the card, the entry, the friendship prompt in the middle of the screen)
//! closes the entry and leaves the card with its answer. Firestorm and
//! Alchemy keep the Second Life viewer's handler as it is, so the three
//! behave the same.
//!
//! An offer waits only while the viewer runs: the entry is not kept across
//! a logout, so the exit dialog names the offers still waiting
//! (`World::waiting_friend_offers`).

use super::notifications::{Data, Response};
use super::{ChatKind, ChatLine, World};
use aurora_net::{InstantMessage, NetCommand};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Pending,
    Accepted,
    Declined,
    /// Its entry left the list unanswered (a full list, a new session):
    /// nothing can answer it any more.
    Gone,
}

#[derive(Debug, Clone)]
pub struct Offer {
    pub id: u64,
    pub from: Uuid,
    /// The resident's message, as received.
    pub message: String,
    pub answer: Answer,
    /// Its entry in the notification centre.
    pub notification: u64,
    /// Its card as the conversation first showed it, for a conversation
    /// closed and opened again while the offer waits.
    pub card: Option<ChatLine>,
}

/// Offers kept once answered, for the conversation cards.
const MAX_OFFERS: usize = 50;

#[derive(Default)]
pub struct FriendOffers {
    pub list: Vec<Offer>,
    next: u64,
}

impl FriendOffers {
    fn push(&mut self, from: Uuid, message: String, notification: u64) -> u64 {
        self.next += 1;
        self.list.push(Offer {
            id: self.next,
            from,
            message,
            answer: Answer::Pending,
            notification,
            card: None,
        });
        if self.list.len() > MAX_OFFERS
            && let Some(i) = self.list.iter().position(|v| v.answer != Answer::Pending)
        {
            self.list.remove(i);
        }
        self.next
    }

    pub fn get(&self, id: u64) -> Option<&Offer> {
        self.list.iter().find(|v| v.id == id)
    }
}

impl World {
    /// A friendship offer whose entry `notification` was just listed: its
    /// card in the conversation with the resident, opened if needed and
    /// counted as unread (spawnIMSession, addNotifPanelToIM).
    pub(super) fn on_friend_offer_card(&mut self, im: &InstantMessage, title: String, notification: u64) {
        let offer = self.friend_offers.push(im.from_agent_id, im.message.clone(), notification);
        let text = if im.message.trim().is_empty() {
            title
        } else {
            format!("{title}\n{}", im.message)
        };
        self.add_card(im, ChatKind::FriendOffer(offer), text);
        let card = self
            .social
            .ims
            .iter()
            .find(|s| s.other == im.from_agent_id)
            .and_then(|s| s.lines.iter().rev().find(|l| l.kind == ChatKind::FriendOffer(offer)))
            .cloned();
        if let Some(v) = self.friend_offers.list.iter_mut().find(|v| v.id == offer) {
            v.card = card;
        }
        // the service keeps the offer: its copy pairs with the card, so the
        // offer shows once (#4891)
        self.direct_offer_received(im, ChatKind::FriendOffer(offer));
    }

    /// Answer an offer from its card: through its entry, as its Accept or
    /// Decline button would, which closes the entry and leaves the card
    /// with its answer.
    pub fn answer_friend_offer(&mut self, offer: u64, accept: bool) -> Vec<NetCommand> {
        let Some(v) = self.friend_offers.get(offer) else {
            return Vec::new();
        };
        if v.answer != Answer::Pending {
            return Vec::new();
        }
        let notification = v.notification;
        let r = if accept { Response::Accept } else { Response::Decline };
        let (out, _) = self.respond_notification(notification, r);
        self.close_orphan_friend_offers();
        out
    }

    /// The entry `notification` of a friendship offer was answered:
    /// `accepted` only when AcceptFriendship was sent (every other answer,
    /// closing included, declines it, `Notifications::respond`). Its card
    /// says so.
    pub(super) fn friend_offer_answered(&mut self, notification: u64, accepted: bool) {
        if let Some(v) = self
            .friend_offers
            .list
            .iter_mut()
            .find(|v| v.notification == notification && v.answer == Answer::Pending)
        {
            v.answer = if accepted { Answer::Accepted } else { Answer::Declined };
        }
    }

    /// Each frame: a conversation closed while its offer waits drops the
    /// card with its lines (`World::leave_session`); opened again, from
    /// anywhere, it shows the card again, at its end and not counted as
    /// unread (the user opened it). Like the first card, it stays out of
    /// the transcript.
    pub(super) fn restore_friend_cards(&mut self) {
        for v in &self.friend_offers.list {
            if v.answer != Answer::Pending {
                continue;
            }
            let Some(card) = &v.card else { continue };
            let Some(s) = self.social.ims.iter_mut().find(|s| s.other == v.from) else {
                continue;
            };
            if s.lines.iter().any(|l| l.kind == ChatKind::FriendOffer(v.id)) {
                continue;
            }
            s.lines.push_back(card.clone());
            s.clock.pushed_back();
            super::transcripts::trim(&mut s.lines, &mut s.clock);
        }
    }

    /// Pending cards whose entry left the list some other way: their
    /// buttons could answer nothing.
    pub(super) fn close_orphan_friend_offers(&mut self) {
        let listed = &self.notifications.list;
        for v in self.friend_offers.list.iter_mut() {
            if v.answer == Answer::Pending && !listed.iter().any(|n| n.id == v.notification) {
                v.answer = Answer::Gone;
            }
        }
    }

    /// The residents whose friendship offer still waits for an answer, in
    /// the order they came: what a logout or a quit would drop.
    pub fn waiting_friend_offers(&self) -> Vec<Uuid> {
        self.notifications
            .list
            .iter()
            .filter_map(|n| match n.data {
                Data::Friend { from, .. } => Some(from),
                _ => None,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::chat_log;
    use super::super::notifications::im;
    use super::*;
    use crate::scene::avatar::AvatarLibrary;
    use std::sync::Arc;

    const ME: Uuid = Uuid::from_u128(1);
    const JIN: Uuid = Uuid::from_u128(0x17bb);

    /// A world whose transcripts go to a folder of its own, removed when
    /// the test ends.
    struct Fixture {
        w: World,
        root: std::path::PathBuf,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = self.w.chat_log.flush(std::time::Duration::from_secs(10));
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    impl std::ops::Deref for Fixture {
        type Target = World;
        fn deref(&self) -> &World {
            &self.w
        }
    }

    impl std::ops::DerefMut for Fixture {
        fn deref_mut(&mut self) -> &mut World {
            &mut self.w
        }
    }

    fn world() -> Fixture {
        let root = std::env::temp_dir().join(format!("aurora-friend-offers-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("temp folder");
        let mut w = World::new(Arc::new(AvatarLibrary::load()));
        w.chat_log = chat_log::ChatLog::in_folder(root.clone());
        w.chat_log.set_grid("agni".into());
        w.agent_id = ME;
        w.chat_log.login(ME);
        Fixture { w, root }
    }

    fn offer(w: &mut World, tx: u128) {
        w.on_im(InstantMessage {
            from_agent_id: JIN,
            from_name: "Jin Ichibara".into(),
            to_agent_id: ME,
            dialog: im::FRIENDSHIP_OFFERED,
            session_id: Uuid::from_u128(tx),
            message: "Would you be my friend?".into(),
            offline: false,
            from_group: false,
            binary_bucket: Vec::new(),
            timestamp: 0,
        });
    }

    fn card(w: &World) -> u64 {
        let s = w.social.ims.iter().find(|s| s.other == JIN).expect("the conversation opened");
        s.lines
            .iter()
            .find_map(|l| match l.kind {
                ChatKind::FriendOffer(id) => Some(id),
                _ => None,
            })
            .expect("a friendship card")
    }

    /// The offer opens the conversation on a card that counts as unread,
    /// next to its entry under the bell, and is waiting.
    #[test]
    fn an_offer_opens_the_conversation_on_a_card() {
        let mut w = world();
        offer(&mut w, 0x10);
        let id = card(&w);
        let s = w.social.ims.iter().find(|s| s.other == JIN).expect("conversation");
        assert_eq!(s.unread, 1);
        assert_eq!(w.friend_offers.get(id).expect("kept").answer, Answer::Pending);
        assert_eq!(w.waiting_friend_offers(), vec![JIN]);
    }

    /// The card's Accept answers the entry (AcceptFriendship) and closes it;
    /// the card keeps its answer.
    #[test]
    fn the_card_answers_through_the_entry() {
        let mut w = world();
        offer(&mut w, 0x10);
        let id = card(&w);
        let out = w.answer_friend_offer(id, true);
        assert!(
            out.iter()
                .any(|c| matches!(c, NetCommand::AcceptFriendship { transaction, .. } if *transaction == Uuid::from_u128(0x10)))
        );
        assert_eq!(w.friend_offers.get(id).expect("kept").answer, Answer::Accepted);
        assert!(w.waiting_friend_offers().is_empty());
        // a second click sends nothing
        assert!(w.answer_friend_offer(id, false).is_empty());
    }

    /// Answered from the bell (or the prompt), the card follows: every
    /// answer but Accept sends DeclineFriendship, and the card never says
    /// "accepted" for it (Decline, closing, an Open no friendship
    /// entry offers).
    #[test]
    fn an_answer_from_the_bell_reaches_the_card() {
        for r in [Response::Decline, Response::Dismiss, Response::Open] {
            let mut w = world();
            offer(&mut w, 0x10);
            let id = card(&w);
            let entry = w.friend_offers.get(id).expect("kept").notification;
            let (out, _) = w.respond_notification(entry, r.clone());
            assert!(out.iter().any(|c| matches!(c, NetCommand::DeclineFriendship { .. })), "{r:?}");
            assert_eq!(w.friend_offers.get(id).expect("kept").answer, Answer::Declined, "{r:?}");
        }
    }

    /// A conversation closed while its offer waits shows the card again
    /// once opened again: once, not counted as unread; an answered offer
    /// does not come back.
    #[test]
    fn a_reopened_conversation_shows_its_waiting_card_again() {
        let cards = |w: &World| {
            w.social
                .ims
                .iter()
                .find(|s| s.other == JIN)
                .map_or(0, |s| s.lines.iter().filter(|l| matches!(l.kind, ChatKind::FriendOffer(_))).count())
        };
        let mut w = world();
        offer(&mut w, 0x10);
        let id = card(&w);
        w.leave_session(JIN);
        w.restore_friend_cards();
        assert_eq!(cards(&w), 0, "closed: no conversation to show it in");
        w.social.session_mut(JIN);
        w.restore_friend_cards();
        w.restore_friend_cards();
        assert_eq!(cards(&w), 1, "opened again: the card, once");
        assert_eq!(card(&w), id);
        assert_eq!(w.social.ims.iter().find(|s| s.other == JIN).expect("open").unread, 0);
        // answered, then closed and opened again: the card stays gone
        assert!(!w.answer_friend_offer(id, true).is_empty());
        w.leave_session(JIN);
        w.social.session_mut(JIN);
        w.restore_friend_cards();
        assert_eq!(cards(&w), 0);
    }

    /// An entry gone without an answer leaves a card that answers nothing.
    #[test]
    fn a_card_without_its_entry_is_gone() {
        let mut w = world();
        offer(&mut w, 0x10);
        let id = card(&w);
        w.notifications.list.clear();
        assert!(w.answer_friend_offer(id, true).is_empty());
        assert_eq!(w.friend_offers.get(id).expect("kept").answer, Answer::Gone);
    }
}
