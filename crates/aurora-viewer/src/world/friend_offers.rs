// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/llnotificationofferhandler.cpp,
//   newview/llnotificationhandlerutil.cpp, newview/llviewermessage.cpp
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
//! The Second Life viewer forgets an offer still waiting when the session
//! ends: OfferFriendship is not one of the notifications it keeps across a
//! logout (`persist`, LLPersistentNotificationStorage). Aurora keeps them,
//! per account on this computer ([`file_name`], never sent anywhere): the exit
//! dialog names the offers still waiting (`World::waiting_friend_offers`),
//! and the next login shows them again, entry, prompt and card, answered as
//! the live offer was: AcceptFriendship / DeclineFriendship with the offer's
//! own transaction (`friendship_offer_callback` for an online offer). The
//! offline path (the AcceptFriendship capability, which names the resident)
//! does not work for it: checked on Second Life on 2026-12-17, the server
//! answered that it did not process it and the resident who offered did not
//! get the friendship; with the transaction, after a logout and after a
//! quit, both residents did.
//! An offer that first came while we were offline keeps the offline path
//! its first session would have taken (not checked across a logout).

use super::direct_history::KeptCapture;
use super::notifications::{Data, Response};
use super::{ChatKind, ChatLine, World};
use aurora_net::{InstantMessage, NetCommand};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

/// The account's file of the offers still waiting when its last session on
/// `grid` (`chat_log::grid_name`) ended: an account id says nothing of the
/// grid (`settings::accounts_dir`), and an offer is only answered on the
/// grid that made it.
pub fn file_name(grid: &str) -> String {
    format!("waiting_friend_offers-{grid}.json")
}
/// A kept offer older than this is dropped: the resident has likely
/// withdrawn or forgotten it (30 days, like the notification history).
const MAX_KEPT_AGE_SECS: u64 = 30 * 24 * 3600;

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
    /// Its card's Chat Service capture, given back with the card so that
    /// the service's copy still pairs with it (#4891).
    pub(super) capture: Option<KeptCapture>,
    /// Who offered, as the offer named them.
    pub name: String,
    /// The offer's transaction (its IM session).
    pub tx: Uuid,
    /// When it was sent (Unix time).
    pub sent: u32,
    /// Shown again from the last session ([`file_name`]).
    pub carried: bool,
    /// The body the server keeps, when an Omnifilter rule changed the one
    /// shown: what its Chat Service row pairs with (#4891).
    pub raw: Option<String>,
    /// When it was received online, on the Chat Service capture's clock
    /// (`direct_history::grid_now`); 0 for an offer sent while we were
    /// offline, whose capture uses `sent`.
    pub received: u32,
}

/// An offer kept from one session to the next ([`file_name`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    pub from: Uuid,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub tx: Uuid,
    #[serde(default)]
    pub sent: u32,
    /// [`Offer::raw`].
    #[serde(default)]
    pub raw: Option<String>,
    /// [`Offer::received`].
    #[serde(default)]
    pub received: u32,
}

/// How much later than a kept offer's `sent` an offline copy without a
/// transaction may be dated and still be that offer (the clocks of the
/// server's offline store and of the live IM).
const SAME_OFFER_MARGIN_SECS: u32 = 120;

/// `im` is the offer `v` delivered again: its transaction, or, for an
/// offline message that has none (`ReadOfflineMsgs` may give none,
/// aurora-net `offline_im.rs`), not dated clearly after it.
fn same_offer(v: &Offer, im: &InstantMessage) -> bool {
    if !im.session_id.is_nil() {
        return v.tx == im.session_id;
    }
    // the grid's clock, as the offline copy's date: the receipt time of an
    // offer received online (its `sent` is this computer's clock)
    let at = if v.received != 0 { v.received } else { v.sent };
    im.offline && (im.timestamp == 0 || im.timestamp <= at.saturating_add(SAME_OFFER_MARGIN_SECS))
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The offers kept by the last session of the account, the ones too old
/// dropped; none when there is no file or it cannot be read.
pub fn load(path: &Path) -> Vec<Kept> {
    crate::saves::wait_for(path, crate::saves::BEFORE_READ);
    let kept = match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<Vec<Kept>>(&bytes).unwrap_or_else(|e| {
            // set aside, not left for the next logout to replace: what it
            // held can still be read by hand
            let aside = damaged_name(path);
            log::warn!(
                "cannot read the friendship offers kept at the last logout ({e}); file kept as {}",
                aside.display()
            );
            if let Err(e) = std::fs::rename(path, &aside) {
                log::warn!("cannot set the unreadable friendship offers file aside: {e}");
            }
            Vec::new()
        }),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                log::warn!("cannot read the friendship offers kept at the last logout: {e}");
            }
            Vec::new()
        }
    };
    let now = unix_now();
    kept.into_iter()
        .filter(|k| {
            // a send time ahead of the clock (a wrong timestamp) would
            // never age: a day ahead is not believed
            let sent = u64::from(k.sent);
            !k.from.is_nil() && now.saturating_sub(sent) <= MAX_KEPT_AGE_SECS && sent <= now + 24 * 3600
        })
        .collect()
}

/// Where an unreadable file of kept offers is set aside.
fn damaged_name(path: &Path) -> std::path::PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".unreadable");
    path.with_file_name(name)
}

/// Keep the offers still waiting as the session ends, on a save thread
/// (saves.rs); none waiting removes the file.
pub fn save(path: &Path, kept: Vec<Kept>) {
    let path = path.to_path_buf();
    crate::saves::replace(path.clone(), move || {
        let result = if kept.is_empty() {
            match std::fs::remove_file(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                r => r,
            }
        } else {
            serde_json::to_vec_pretty(&kept).map_err(std::io::Error::other).and_then(|bytes| {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                // a failed write leaves the last complete file
                crate::atomic_file::write(&path, &bytes)
            })
        };
        if let Err(e) = result {
            log::warn!("cannot keep the friendship offers still waiting at logout: {e}");
        }
    });
}

/// Offers kept once answered, for the conversation cards.
const MAX_OFFERS: usize = 50;

#[derive(Default)]
pub struct FriendOffers {
    pub list: Vec<Offer>,
    next: u64,
    /// Kept by the last session, shown again once in the world.
    pub carried: Vec<Kept>,
    /// The offer of `carried` being shown again.
    carrying: Option<Kept>,
}

impl FriendOffers {
    fn push(&mut self, im: &InstantMessage, notification: u64, carried: bool, raw: Option<String>, received: u32) -> u64 {
        self.next += 1;
        let sent = if im.timestamp != 0 {
            im.timestamp
        } else {
            u32::try_from(unix_now()).unwrap_or(u32::MAX)
        };
        self.list.push(Offer {
            id: self.next,
            from: im.from_agent_id,
            message: im.message.clone(),
            answer: Answer::Pending,
            notification,
            card: None,
            capture: None,
            name: im.from_name.clone(),
            tx: im.session_id,
            sent,
            carried,
            raw,
            received,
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

    /// The entries of the pending offers and who offered: one whose
    /// conversation is in sight raises no toast, as for the other offers
    /// (LLOfferHandler shows one only when the IM floater is not open).
    pub fn pending_notifications(&self) -> impl Iterator<Item = (u64, Uuid)> + '_ {
        self.list
            .iter()
            .filter(|v| v.answer == Answer::Pending)
            .map(|v| (v.notification, v.from))
    }
}

impl World {
    /// A friendship offer whose entry `notification` was just listed: its
    /// card in the conversation with the resident, opened if needed and
    /// counted as unread (spawnIMSession, addNotifPanelToIM).
    pub(super) fn on_friend_offer_card(&mut self, im: &InstantMessage, title: String, notification: u64) {
        let again = self.friend_offers.carrying.take();
        // what its Chat Service row pairs with: kept from the first receipt
        // for an offer shown again
        let (raw, received) = match &again {
            Some(k) => (k.raw.clone(), k.received),
            None => (
                self.chat_service.unfiltered_body.clone(),
                if im.offline { 0 } else { super::direct_history::grid_now() },
            ),
        };
        let offer = self.friend_offers.push(im, notification, again.is_some(), raw.clone(), received);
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
        let first_receipt = (again.is_some() && received != 0).then_some((raw, received));
        self.direct_offer_received_at(im, ChatKind::FriendOffer(offer), first_receipt);
        let capture = self.direct_offer_kept(im.from_agent_id, ChatKind::FriendOffer(offer));
        if let Some(v) = self.friend_offers.list.iter_mut().find(|v| v.id == offer) {
            v.capture = capture;
        }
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
    /// says so; accepted, the resident's other offers close
    /// ([`World::friend_offers_settled`]).
    pub(super) fn friend_offer_answered(&mut self, notification: u64, accepted: bool) {
        let mut settled = None;
        if let Some(v) = self
            .friend_offers
            .list
            .iter_mut()
            .find(|v| v.notification == notification && v.answer == Answer::Pending)
        {
            v.answer = if accepted { Answer::Accepted } else { Answer::Declined };
            if accepted {
                settled = Some(v.from);
            }
        }
        if let Some(from) = settled {
            self.friend_offers_settled(from, true);
        }
    }

    /// The entry of `from`'s newest friendship offer still listed: what an
    /// Accept of any of their offers answers (`World::respond_notification`).
    pub(super) fn newest_friend_offer_entry(&self, from: Uuid) -> Option<u64> {
        self.notifications
            .list
            .iter()
            .rev()
            .find(|n| matches!(n.data, Data::Friend { from: f, .. } if f == from))
            .map(|n| n.id)
    }

    /// `from` is a friend now (an offer of theirs accepted, or ours
    /// accepted by them): their other offers still waiting answer nothing
    /// any more. Their entries go, with no answer sent, so neither the
    /// prompt nor the exit dialog asks about a friend. `accepted`: one of
    /// their offers was accepted, and all their cards read "Accepted",
    /// whichever was clicked; otherwise they say they no longer wait.
    pub(super) fn friend_offers_settled(&mut self, from: Uuid, accepted: bool) {
        if accepted {
            for v in self.friend_offers.list.iter_mut() {
                if v.from == from && v.answer == Answer::Pending {
                    v.answer = Answer::Accepted;
                }
            }
            // and the history shows each of their entries as answered
            let entries: Vec<u64> = self
                .notifications
                .list
                .iter()
                .filter(|n| matches!(n.data, Data::Friend { from: f, .. } if f == from))
                .map(|n| n.id)
                .collect();
            for id in entries {
                self.notifications.note(id, super::notification_history::Outcome::Answered);
            }
        }
        self.notifications
            .list
            .retain(|n| !matches!(n.data, Data::Friend { from: f, .. } if f == from));
        self.close_orphan_friend_offers();
    }

    /// The pending offers take their card's capture again from the views,
    /// as the grid's clock may have refined it since (#6215), before a
    /// closed conversation's view goes.
    pub(super) fn keep_friend_offer_captures(&mut self) {
        let fresh: Vec<(u64, KeptCapture)> = self
            .friend_offers
            .list
            .iter()
            .filter(|v| v.answer == Answer::Pending)
            .filter_map(|v| Some((v.id, self.direct_offer_kept(v.from, ChatKind::FriendOffer(v.id))?)))
            .collect();
        for (id, capture) in fresh {
            if let Some(v) = self.friend_offers.list.iter_mut().find(|v| v.id == id) {
                v.capture = Some(capture);
            }
        }
    }

    /// Each frame: a conversation closed while its offer waits drops the
    /// card with its lines (`World::leave_session`); opened again, from
    /// anywhere, it shows the card again, at its end and not counted as
    /// unread (the user opened it). Like the first card, it stays out of
    /// the transcript. Its Chat Service capture comes back with it, so the
    /// service's copy of the offer still pairs with the card (#4891).
    pub(super) fn restore_friend_cards(&mut self) {
        let mut restored = Vec::new();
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
            if let Some(c) = &v.capture {
                restored.push((v.from, c.clone()));
            }
        }
        for (from, capture) in restored {
            self.direct_offer_restore(from, &capture);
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

    /// Each frame: the offers kept by the last session come back as an
    /// offline offer does (entry, prompt, card), unless the resident
    /// offers again meanwhile or is blocked (`World::on_im`).
    pub(super) fn bring_back_friend_offers(&mut self) {
        if self.friend_offers.carried.is_empty() {
            return;
        }
        let me = self.agent_id;
        for k in std::mem::take(&mut self.friend_offers.carried) {
            // answered meanwhile in another viewer, or offered again
            if self.friend_offer_waits_from(k.from) || self.social.is_friend(&k.from) {
                continue;
            }
            log::info!("friendship offer kept from the last session shown again");
            // received online (a receipt time), it is answered as it would
            // have been then; one that came offline keeps the offline route
            let was_online = k.received != 0;
            self.friend_offers.carrying = Some(k.clone());
            self.on_im(InstantMessage {
                from_agent_id: k.from,
                from_name: k.name,
                to_agent_id: me,
                dialog: super::notifications::im::FRIENDSHIP_OFFERED,
                session_id: k.tx,
                message: k.message,
                offline: true,
                from_group: false,
                binary_bucket: Vec::new(),
                timestamp: k.sent,
            });
            self.friend_offers.carrying = None;
            // answered with its transaction, as the live offer it was
            // (module comment), not through the offline capability
            let entry = self
                .friend_offers
                .list
                .last()
                .filter(|v| was_online && v.carried && v.from == k.from)
                .map(|v| v.notification);
            if let Some(n) = entry.and_then(|id| self.notifications.list.iter_mut().find(|n| n.id == id))
                && let Data::Friend { offline, .. } = &mut n.data
            {
                *offline = false;
            }
        }
    }

    /// An offer from `from` still waits for an answer.
    pub(super) fn friend_offer_waits_from(&self, from: Uuid) -> bool {
        self.friend_offers
            .list
            .iter()
            .any(|v| v.from == from && v.answer == Answer::Pending)
    }

    /// `im` offers friendship while the offer kept from the last session
    /// still waits from the same resident: the same offer delivered again
    /// (the server's offline copy, or its transaction), shown once. A new
    /// offer made since, online or while we were offline, is another one,
    /// and shows.
    pub(super) fn friend_offer_shown_already(&self, im: &InstantMessage) -> bool {
        self.friend_offers.carrying.is_none()
            && self
                .friend_offers
                .list
                .iter()
                .any(|v| v.from == im.from_agent_id && v.carried && v.answer == Answer::Pending && same_offer(v, im))
    }

    /// The offers still waiting as the session ends, to show again at the
    /// next login ([`file_name`]), with those of the last session not shown again
    /// yet (a loading cancelled before the world). One per resident: the
    /// newest, whose transaction the server waits on.
    pub fn kept_friend_offers(&self) -> Vec<Kept> {
        let all = self
            .friend_offers
            .list
            .iter()
            .filter(|v| v.answer == Answer::Pending)
            .map(|v| {
                // the receipt time its service row pairs with, as the grid's
                // clock refined it (#6215)
                let received = match (v.received, self.direct_offer_kept(v.from, ChatKind::FriendOffer(v.id))) {
                    (0, _) => 0,
                    (_, Some(c)) => c.timestamp(),
                    (r, None) => v.capture.as_ref().map_or(r, KeptCapture::timestamp),
                };
                Kept {
                    from: v.from,
                    name: v.name.clone(),
                    message: v.message.clone(),
                    tx: v.tx,
                    sent: v.sent,
                    raw: v.raw.clone(),
                    received,
                }
            })
            .chain(self.friend_offers.carried.iter().cloned())
            // a friend by now: nothing left to ask (`friend_offers_settled`)
            .filter(|k| !self.social.is_friend(&k.from));
        let mut newest: Vec<Kept> = Vec::new();
        for k in all {
            match newest.iter_mut().find(|n| n.from == k.from) {
                Some(n) if k.sent >= n.sent => *n = k,
                Some(_) => {}
                None => newest.push(k),
            }
        }
        newest
    }

    /// The residents whose friendship offer still waits for an answer, in
    /// the order they came: what the exit dialog names.
    pub fn waiting_friend_offers(&self) -> Vec<Uuid> {
        self.notifications
            .list
            .iter()
            .filter_map(|n| match n.data {
                // a friend by now asks nothing (`friend_offers_settled`)
                Data::Friend { from, .. } if !self.social.is_friend(&from) => Some(from),
                _ => None,
            })
            .fold(Vec::new(), |mut residents, from| {
                // two offers from one resident name them once
                if !residents.contains(&from) {
                    residents.push(from);
                }
                residents
            })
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

    /// A loading cancelled before the world: the offers of the last session,
    /// not shown again yet, are kept for the next login, not dropped.
    #[test]
    fn a_cancelled_loading_keeps_the_offers_not_shown_yet() {
        let mut w = world();
        let k = Kept {
            from: JIN,
            name: "Jin Ichibara".into(),
            message: String::new(),
            tx: Uuid::from_u128(0x10),
            sent: u32::try_from(unix_now()).expect("time"),
            raw: Some("raw body".into()),
            received: 1234,
        };
        w.friend_offers.carried = vec![k.clone()];
        assert_eq!(w.kept_friend_offers(), vec![k.clone()]);
        // shown again: kept once, with what its service row pairs with
        w.record_notification_history();
        assert_eq!(w.kept_friend_offers(), vec![k]);
    }

    /// An offer from a resident who is a friend by now (answered in another
    /// viewer) is not shown again.
    #[test]
    fn a_kept_offer_from_a_friend_now_is_not_shown_again() {
        let mut w = world();
        w.social.form_friendship(JIN);
        w.friend_offers.carried = vec![Kept {
            from: JIN,
            name: "Jin Ichibara".into(),
            message: String::new(),
            tx: Uuid::from_u128(0x10),
            sent: u32::try_from(unix_now()).expect("time"),
            raw: None,
            received: 0,
        }];
        w.record_notification_history();
        assert!(w.waiting_friend_offers().is_empty());
        assert!(w.kept_friend_offers().is_empty());
    }

    /// The offers still waiting at logout are written to the account's
    /// file and read back at the next login; an answered one is not kept,
    /// one older than 30 days or sent ahead of the clock is dropped, and none
    /// waiting removes the file.
    #[test]
    fn waiting_offers_are_kept_for_the_next_login() {
        let mut w = world();
        offer(&mut w, 0x10);
        let kept = w.kept_friend_offers();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].from, JIN);
        assert_eq!(kept[0].name, "Jin Ichibara");
        assert_eq!(kept[0].message, "Would you be my friend?");
        assert_eq!(kept[0].tx, Uuid::from_u128(0x10));
        let path = w.root.join("account").join(file_name("agni"));
        save(&path, kept.clone());
        assert_eq!(load(&path), kept);
        // too old: dropped
        let old = Kept {
            sent: 1,
            ..kept[0].clone()
        };
        save(&path, vec![old]);
        assert!(load(&path).is_empty());
        // sent more than a day ahead of the clock: it would never age
        let ahead = Kept {
            sent: u32::try_from(unix_now() + 3 * 24 * 3600).expect("fits"),
            ..kept[0].clone()
        };
        save(&path, vec![ahead]);
        assert!(load(&path).is_empty());
        // answered: nothing kept, and the file goes
        let id = card(&w);
        let _ = w.answer_friend_offer(id, false);
        assert!(w.kept_friend_offers().is_empty());
        save(&path, w.kept_friend_offers());
        crate::saves::wait_for(&path, std::time::Duration::from_secs(10));
        assert!(!path.exists());
        // a damaged file keeps nothing, and is set aside rather than
        // replaced at the next logout
        std::fs::write(&path, b"not a list").expect("write");
        assert!(load(&path).is_empty());
        assert!(!path.exists());
        assert_eq!(std::fs::read(damaged_name(&path)).expect("set aside"), b"not a list");
    }

    /// An offer kept from the last session comes back once in the world
    /// (entry, card), shown once even if the server delivers it again, kept
    /// again if the user leaves without answering, and answered with its
    /// own transaction, as the live offer it was.
    #[test]
    fn a_kept_offer_comes_back_at_login() {
        let mut w = world();
        let sent = u32::try_from(unix_now()).expect("time") - 3600;
        w.friend_offers.carried = vec![Kept {
            from: JIN,
            name: "Jin Ichibara".into(),
            message: "Would you be my friend?".into(),
            tx: Uuid::from_u128(0x10),
            sent,
            raw: None,
            received: sent,
        }];
        w.record_notification_history();
        assert!(w.friend_offers.carried.is_empty());
        assert_eq!(w.waiting_friend_offers(), vec![JIN]);
        let id = card(&w);
        assert!(w.friend_offers.get(id).expect("kept").carried);
        // the server's copy of the same offer: shown once
        offer(&mut w, 0x10);
        assert_eq!(w.waiting_friend_offers(), vec![JIN]);
        // leaving again keeps it, with its first time
        let again = w.kept_friend_offers();
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].sent, sent);
        // answered with its transaction, not the offline capability
        let out = w.answer_friend_offer(id, true);
        assert!(
            matches!(&out[..], [NetCommand::AcceptFriendship { transaction, .. }] if *transaction == Uuid::from_u128(0x10)),
            "{out:?}"
        );
        assert!(w.social.is_friend(&JIN));
        assert!(w.kept_friend_offers().is_empty());
    }

    fn kept(tx: u128, sent: u32) -> Kept {
        Kept {
            from: JIN,
            name: "Jin Ichibara".into(),
            message: String::new(),
            tx: Uuid::from_u128(tx),
            sent,
            raw: None,
            received: 0,
        }
    }

    /// A new offer from the resident whose kept offer is shown again is
    /// another offer: it shows, the resident is named once, the newest is
    /// the one kept, and its card answers its own transaction.
    #[test]
    fn a_new_offer_after_a_kept_one_is_not_lost() {
        let mut w = world();
        let now = u32::try_from(unix_now()).expect("time");
        w.friend_offers.carried = vec![kept(0x10, now - 3600)];
        w.record_notification_history();
        offer(&mut w, 0x20);
        let pending: Vec<u64> = w
            .friend_offers
            .list
            .iter()
            .filter(|v| v.answer == Answer::Pending)
            .map(|v| v.id)
            .collect();
        assert_eq!(pending.len(), 2, "the new offer shows");
        assert_eq!(w.waiting_friend_offers(), vec![JIN]);
        let saved = w.kept_friend_offers();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].tx, Uuid::from_u128(0x20));
        let out = w.answer_friend_offer(pending[1], true);
        assert!(
            matches!(&out[..], [NetCommand::AcceptFriendship { transaction, .. }] if *transaction == Uuid::from_u128(0x20)),
            "{out:?}"
        );
        // a friend now: the kept offer asks nothing more
        assert!(w.waiting_friend_offers().is_empty());
        assert_eq!(w.friend_offers.get(pending[0]).expect("kept").answer, Answer::Accepted);
    }

    /// An offline copy delivered after a kept offer shown again: its
    /// transaction, or with none its date, tells the same offer (shown
    /// once) from a new one made while we were away (shown, and the one
    /// kept at the next logout).
    #[test]
    fn an_offer_made_offline_after_a_kept_one_is_not_lost() {
        let offline = |w: &mut World, tx: u128, timestamp: u32| {
            w.on_im(InstantMessage {
                from_agent_id: JIN,
                from_name: "Jin Ichibara".into(),
                to_agent_id: ME,
                dialog: im::FRIENDSHIP_OFFERED,
                session_id: Uuid::from_u128(tx),
                message: "Still friends?".into(),
                offline: true,
                from_group: false,
                binary_bucket: Vec::new(),
                timestamp,
            });
        };
        let pending = |w: &World| w.friend_offers.list.iter().filter(|v| v.answer == Answer::Pending).count();
        let now = u32::try_from(unix_now()).expect("time");
        let first = Kept {
            received: now - 3600,
            ..kept(0x10, now - 3600)
        };
        // a new offer, no transaction, dated an hour later: shows
        let mut w = world();
        w.friend_offers.carried = vec![first.clone()];
        w.record_notification_history();
        offline(&mut w, 0, now - 60);
        assert_eq!(pending(&w), 2, "the new offer shows");
        assert_eq!(w.waiting_friend_offers(), vec![JIN]);
        let saved = w.kept_friend_offers();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].sent, now - 60, "the newest is kept");
        // the same offer again: no transaction, its own date
        let mut w = world();
        w.friend_offers.carried = vec![first.clone()];
        w.record_notification_history();
        offline(&mut w, 0, now - 3600);
        assert_eq!(pending(&w), 1, "shown once");
        // the same offer again: its transaction, whatever its date
        let mut w = world();
        w.friend_offers.carried = vec![first.clone()];
        w.record_notification_history();
        offline(&mut w, 0x10, now - 60);
        assert_eq!(pending(&w), 1, "shown once");
        // this computer's clock an hour fast: the grid's receipt time decides
        let mut w = world();
        w.friend_offers.carried = vec![Kept {
            sent: now,
            ..first.clone()
        }];
        w.record_notification_history();
        offline(&mut w, 0, now - 1800);
        assert_eq!(pending(&w), 2, "the new offer shows");
        // another transaction: a new offer
        let mut w = world();
        w.friend_offers.carried = vec![first];
        w.record_notification_history();
        offline(&mut w, 0x20, now - 3600);
        assert_eq!(pending(&w), 2, "the new offer shows");
    }

    /// Two offers from one resident, the newest accepted: the other closes
    /// with no decline sent, both cards read "Accepted", and nothing waits
    /// any more.
    #[test]
    fn accepting_one_offer_closes_the_others_of_that_resident() {
        let mut w = world();
        offer(&mut w, 0x10);
        offer(&mut w, 0x20);
        let ids: Vec<u64> = w.friend_offers.list.iter().map(|v| v.id).collect();
        let out = w.answer_friend_offer(ids[1], true);
        assert!(
            matches!(&out[..], [NetCommand::AcceptFriendship { transaction, .. }] if *transaction == Uuid::from_u128(0x20)),
            "{out:?}"
        );
        assert_eq!(w.friend_offers.get(ids[0]).expect("first").answer, Answer::Accepted);
        assert_eq!(w.friend_offers.get(ids[1]).expect("second").answer, Answer::Accepted);
        assert!(w.waiting_friend_offers().is_empty());
        assert!(w.kept_friend_offers().is_empty());
        assert!(!w.notifications.list.iter().any(|n| matches!(n.data, Data::Friend { .. })));
    }

    /// Two offers from one resident, the OLDER card accepted (the prompt
    /// shows the oldest first): the newest offer's transaction is the one
    /// answered, both cards read "Accepted", and nothing waits any more.
    #[test]
    fn accepting_the_older_card_answers_the_newest_offer() {
        let mut w = world();
        offer(&mut w, 0x10);
        offer(&mut w, 0x20);
        let ids: Vec<u64> = w.friend_offers.list.iter().map(|v| v.id).collect();
        let out = w.answer_friend_offer(ids[0], true);
        assert!(
            matches!(&out[..], [NetCommand::AcceptFriendship { transaction, .. }] if *transaction == Uuid::from_u128(0x20)),
            "{out:?}"
        );
        assert_eq!(w.friend_offers.get(ids[0]).expect("first").answer, Answer::Accepted);
        assert_eq!(w.friend_offers.get(ids[1]).expect("second").answer, Answer::Accepted);
        assert!(w.waiting_friend_offers().is_empty());
        assert!(!w.notifications.list.iter().any(|n| matches!(n.data, Data::Friend { .. })));
    }

    /// The older of two offers accepted from its entry under the bell (or
    /// the prompt): the newest offer's transaction is answered, and the
    /// history shows both entries as answered, the clicked one included.
    #[test]
    fn accepting_the_older_entry_answers_the_newest_offer() {
        use super::super::notification_history::Outcome;
        let mut w = world();
        offer(&mut w, 0x10);
        offer(&mut w, 0x20);
        w.record_notification_history();
        let older = w
            .notifications
            .list
            .iter()
            .find(|n| matches!(n.data, Data::Friend { .. }))
            .map(|n| n.id)
            .expect("the older entry");
        let (out, _) = w.respond_notification(older, Response::Accept);
        assert!(
            matches!(&out[..], [NetCommand::AcceptFriendship { transaction, .. }] if *transaction == Uuid::from_u128(0x20)),
            "{out:?}"
        );
        assert!(w.friend_offers.list.iter().all(|v| v.answer == Answer::Accepted));
        let gone = w.notifications.take_departures();
        assert_eq!(gone.len(), 2, "{gone:?}");
        assert!(gone.iter().all(|e| e.outcome == Outcome::Answered), "{gone:?}");
    }

    /// Three offers from one resident, the middle one accepted: every card
    /// reads "Accepted", whichever was clicked, and every entry shows as
    /// answered in the history.
    #[test]
    fn every_card_of_a_resident_accepted_reads_accepted() {
        let mut w = world();
        offer(&mut w, 0x10);
        offer(&mut w, 0x20);
        offer(&mut w, 0x30);
        w.record_notification_history();
        let ids: Vec<u64> = w.friend_offers.list.iter().map(|v| v.id).collect();
        let out = w.answer_friend_offer(ids[1], true);
        assert!(
            matches!(&out[..], [NetCommand::AcceptFriendship { transaction, .. }] if *transaction == Uuid::from_u128(0x30)),
            "{out:?}"
        );
        for id in ids {
            assert_eq!(w.friend_offers.get(id).expect("card").answer, Answer::Accepted);
        }
        // the history shows all three as answered, none as ignored
        let gone = w.notifications.take_departures();
        assert_eq!(gone.len(), 3, "{gone:?}");
        assert!(
            gone.iter()
                .all(|e| e.outcome == super::super::notification_history::Outcome::Answered),
            "{gone:?}"
        );
    }

    /// Declining the older card refuses only that offer: the newer one
    /// still waits, and the exit dialog still names the resident.
    #[test]
    fn declining_the_older_card_leaves_the_newer_offer_waiting() {
        let mut w = world();
        offer(&mut w, 0x10);
        offer(&mut w, 0x20);
        let ids: Vec<u64> = w.friend_offers.list.iter().map(|v| v.id).collect();
        let out = w.answer_friend_offer(ids[0], false);
        assert!(
            matches!(&out[..], [NetCommand::DeclineFriendship { transaction }] if *transaction == Uuid::from_u128(0x10)),
            "{out:?}"
        );
        assert_eq!(w.friend_offers.get(ids[0]).expect("first").answer, Answer::Declined);
        assert_eq!(w.friend_offers.get(ids[1]).expect("second").answer, Answer::Pending);
        assert_eq!(w.waiting_friend_offers(), vec![JIN]);
    }

    /// A kept offer received online, then a new offer made while we were
    /// away (no transaction): accepting the kept card answers the newest
    /// through the offline capability, naming the resident.
    #[test]
    fn accepting_a_kept_card_answers_a_newer_offline_offer_by_capability() {
        let mut w = world();
        let now = u32::try_from(unix_now()).expect("time");
        w.friend_offers.carried = vec![Kept {
            received: now - 3600,
            ..kept(0x10, now - 3600)
        }];
        w.record_notification_history();
        w.on_im(InstantMessage {
            from_agent_id: JIN,
            from_name: "Jin Ichibara".into(),
            to_agent_id: ME,
            dialog: im::FRIENDSHIP_OFFERED,
            session_id: Uuid::nil(),
            message: "Still friends?".into(),
            offline: true,
            from_group: false,
            binary_bucket: Vec::new(),
            timestamp: now - 60,
        });
        let ids: Vec<u64> = w.friend_offers.list.iter().map(|v| v.id).collect();
        assert_eq!(ids.len(), 2);
        let out = w.answer_friend_offer(ids[0], true);
        assert!(
            matches!(&out[..], [NetCommand::AnswerOfflineFriendship { from, accept: true, .. }] if *from == JIN),
            "{out:?}"
        );
        assert!(w.waiting_friend_offers().is_empty());
    }

    /// A kept offer first received offline has no receipt time: an offline
    /// copy is compared with its send time (the grid's clock).
    #[test]
    fn a_kept_offline_offer_is_compared_with_its_send_time() {
        let now = u32::try_from(unix_now()).expect("time");
        let pending = |w: &World| w.friend_offers.list.iter().filter(|v| v.answer == Answer::Pending).count();
        for (timestamp, shown) in [(now - 3600 + 60, 1), (now - 60, 2)] {
            let mut w = world();
            w.friend_offers.carried = vec![kept(0x10, now - 3600)];
            w.record_notification_history();
            w.on_im(InstantMessage {
                from_agent_id: JIN,
                from_name: "Jin Ichibara".into(),
                to_agent_id: ME,
                dialog: im::FRIENDSHIP_OFFERED,
                session_id: Uuid::nil(),
                message: "Still friends?".into(),
                offline: true,
                from_group: false,
                binary_bucket: Vec::new(),
                timestamp,
            });
            assert_eq!(pending(&w), shown, "dated {}", i64::from(timestamp) - i64::from(now));
        }
    }

    /// The resident accepts our own offer while theirs waits ("Later"):
    /// theirs closes, with nothing sent, and the exit dialog names no one.
    #[test]
    fn their_acceptance_of_our_offer_closes_their_waiting_offer() {
        let mut w = world();
        offer(&mut w, 0x10);
        let id = card(&w);
        w.on_im(InstantMessage {
            from_agent_id: JIN,
            from_name: "Jin Ichibara".into(),
            to_agent_id: ME,
            dialog: im::FRIENDSHIP_ACCEPTED,
            session_id: Uuid::from_u128(0x30),
            message: String::new(),
            offline: false,
            from_group: false,
            binary_bucket: Vec::new(),
            timestamp: 0,
        });
        assert!(w.social.is_friend(&JIN));
        assert_eq!(w.friend_offers.get(id).expect("offer").answer, Answer::Gone);
        assert!(w.waiting_friend_offers().is_empty());
        assert!(w.kept_friend_offers().is_empty());
    }

    /// The kept offers are per grid: an account id is the same on the
    /// main and the beta grid, and an offer is answered only where it
    /// was made.
    #[test]
    fn the_kept_offers_are_per_grid() {
        assert_ne!(file_name("agni"), file_name("aditi"));
        let w = world();
        let dir = w.root.join("account");
        let path = dir.join(file_name("agni"));
        save(&path, vec![kept(0x10, u32::try_from(unix_now()).expect("time"))]);
        crate::saves::wait_for(&path, std::time::Duration::from_secs(10));
        assert_eq!(load(&path).len(), 1);
        assert!(load(&dir.join(file_name("aditi"))).is_empty());
    }

    /// A pending offer lists its entry and who offered, for the toast
    /// that a conversation in sight holds back; an answered one does not.
    #[test]
    fn a_pending_offer_lists_its_entry_for_the_toast() {
        let mut w = world();
        offer(&mut w, 0x10);
        let id = card(&w);
        let entry = w.friend_offers.get(id).expect("offer").notification;
        assert_eq!(w.friend_offers.pending_notifications().collect::<Vec<_>>(), [(entry, JIN)]);
        let _ = w.answer_friend_offer(id, false);
        assert_eq!(w.friend_offers.pending_notifications().count(), 0);
    }

    /// Two offers from one resident left waiting in a session: the next
    /// login shows the newest.
    #[test]
    fn two_waiting_offers_from_one_resident_keep_the_newest() {
        let mut w = world();
        offer(&mut w, 0x10);
        offer(&mut w, 0x20);
        let saved = w.kept_friend_offers();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].tx, Uuid::from_u128(0x20));
        assert_eq!(w.waiting_friend_offers(), vec![JIN]);
    }
}
