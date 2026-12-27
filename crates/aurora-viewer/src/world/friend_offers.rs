// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/llimprocessing.cpp
//     Copyright (C) 2018, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llnotificationhandlerutil.cpp,
//   newview/llnotificationofferhandler.cpp, newview/llviewermessage.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/skins/default/xui/en/notifications.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! A resident's offer of friendship (IM_FRIENDSHIP_OFFERED): an entry of the
//! notification centre and a card in the conversation with them, as
//! LLOfferHandler::processNotification does for OfferFriendship (`log_to_im`:
//! spawnIMSession, addNotifPanelToIM). One left for later is found where the
//! resident is, not only under the bell (#5552). The card is the one of the
//! teleport invitations (`teleport_invites.rs`), whichever answers first
//! closes the entry and leaves the card with its answer.

use super::notifications::{Data, Kind, Response};
use super::teleport_invites::{Answer, InviteKind, Rating, agent_link};
use super::{ChatKind, UiSound, World};
use aurora_net::{InstantMessage, NetCommand};
use uuid::Uuid;

impl World {
    /// IM_FRIENDSHIP_OFFERED (process_improved_im): the entry, the card, and
    /// its text in the sender's transcript (log_to_im). RLVa hides nothing of
    /// it there: neither the name nor the message is tested.
    pub(super) fn on_friendship_offer(&mut self, im: &InstantMessage, from: &str) {
        self.ui_sounds.push(UiSound::FriendshipOffer);
        let sender = im.from_agent_id;
        let (tx, offline) = (im.session_id, im.offline);
        let title = aurora_i18n::tr!("world-mod-offers-you-friendship", from = from.to_string());
        let with_message = |title: &str| {
            let text = format!("{title}\n{}", im.message.replace('\r', ""));
            text.trim_end().to_owned()
        };
        let invite = self
            .teleport_invites
            .push(sender, InviteKind::Friendship { tx, offline }, im.message.clone(), Rating::Allowed);
        self.add_card(im, ChatKind::Invite(invite), with_message(&title));
        // the service keeps the offer: its copy pairs with the card (#4891)
        self.direct_offer_received(im, ChatKind::Invite(invite));
        let entry = self.notifications.push(
            Kind::Friendship,
            title,
            im.message.clone(),
            Data::Friend { from: sender, tx, offline },
        );
        self.set_invite_notification(invite, entry);
        let logged = aurora_i18n::tr!("world-mod-offers-you-friendship", from = agent_link(sender));
        let line = self.notice_line(with_message(&logged));
        self.direct_offer_logged(sender, ChatKind::Invite(invite), &line);
        self.transcript_only(sender, &line);
    }

    /// friendship_offer_callback on accept: formFriendship.
    pub(super) fn befriend(&mut self, who: Uuid) {
        self.social.form_friendship(who);
        self.status.hide_from_new_friend(&mut self.social, &mut self.groups.out, who);
    }

    /// The offer of the card `invite` answered from the card: through its
    /// entry, as the entry's own button would.
    pub(super) fn answer_friendship_card(&mut self, invite: u64, accept: bool) -> Vec<NetCommand> {
        let Some(v) = self.teleport_invites.get(invite).filter(|v| v.answer == Answer::Pending) else {
            return Vec::new();
        };
        let InviteKind::Friendship { tx, offline } = v.kind else {
            return Vec::new();
        };
        let (from, entry) = (v.from, v.notification);
        if self.notifications.list.iter().any(|n| n.id == entry) {
            let answer = if accept { Response::Accept } else { Response::Decline };
            return self.respond_notification(entry, answer).0;
        }
        // (a full list dropped its entry: the offer still waits)
        self.friendship_answered(entry, accept);
        if accept {
            self.befriend(from);
        }
        let folder = self.calling_card_folder();
        vec![self.notifications.friend_answer(from, tx, offline, accept, folder)]
    }

    /// The entry `notification` of an offer of friendship was answered: its
    /// card says so.
    pub(super) fn friendship_answered(&mut self, notification: u64, accept: bool) {
        let mut cards = self.teleport_invites.list.iter_mut();
        if let Some(v) =
            cards.find(|v| v.notification == notification && v.answer == Answer::Pending && matches!(v.kind, InviteKind::Friendship { .. }))
        {
            v.answer = if accept { Answer::Accepted } else { Answer::Declined };
        }
    }
}
