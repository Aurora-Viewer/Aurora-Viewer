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
//!
//! The Second Life viewer forgets an offer still waiting when the session
//! ends: OfferFriendship is not one of the notifications it keeps across a
//! logout (`persist`, LLPersistentNotificationStorage). Aurora keeps them,
//! per account and grid on this computer ([`file_name`], never sent
//! anywhere): the exit dialog names the offers still waiting
//! (`World::waiting_friend_offers`), and the next login shows them again,
//! entry and card, answered as the live offer was: AcceptFriendship /
//! DeclineFriendship with the offer's own transaction
//! (`friendship_offer_callback` for an online offer). The offline path (the
//! AcceptFriendship capability, which names the resident) does not work for
//! it: checked on Second Life on 2026-12-17, the server answered that it did
//! not process it and the resident who offered did not get the friendship;
//! with the transaction, after a logout and after a quit, both residents
//! did. An offer that first came while we were offline keeps the offline
//! path its first session would have taken (not checked across a logout).

use super::notifications::{Data, Kind, Response, im as dialog};
use super::teleport_invites::{Answer, Invite, InviteKind, Rating, agent_link};
use super::{ChatKind, UiSound, World};
use aurora_net::{InstantMessage, NetCommand};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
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

/// How much later than a kept offer received online an offline copy without
/// a transaction may be dated and still be that offer (the clocks of the
/// server's offline store and of the live IM).
const SAME_OFFER_MARGIN_SECS: u32 = 120;

/// What an offer's invitation remembers to keep it for the next login.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stamp {
    /// Who offered, as the offer named them.
    pub name: String,
    /// The body the server keeps, when an Omnifilter rule changed the one
    /// shown: what its Chat Service row pairs with (#4891).
    pub raw: Option<String>,
    /// When it was sent (Unix time).
    pub sent: u32,
    /// When it was received online, on the Chat Service capture's clock
    /// (`direct_history::grid_now`); 0 for an offer sent while we were
    /// offline, whose capture uses `sent`.
    pub received: u32,
    /// Kept by the last session and shown again.
    pub carried: bool,
}

/// When an offer was made, on the grid's clock: its receipt time when it
/// came online (`sent` is then this computer's clock), else its own date.
fn made_at(sent: u32, received: u32) -> u32 {
    if received != 0 { received } else { sent }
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
    /// [`Stamp::raw`].
    #[serde(default)]
    pub raw: Option<String>,
    /// [`Stamp::received`].
    #[serde(default)]
    pub received: u32,
}

/// The offers of the last session on their way back.
#[derive(Default)]
pub struct KeptOffers {
    /// Read at login, shown again once in the world.
    pub carried: Vec<Kept>,
    /// The account's file, when it was there at login but could not be read:
    /// not written until it has been (`World::friend_offers_file_read`).
    unread: Option<std::path::PathBuf>,
    /// The offer of `carried` being shown again.
    carrying: Option<Kept>,
}

/// `im` is `k` delivered again: its transaction, or, for an offline message
/// that has none (`ReadOfflineMsgs` may give none, aurora-net
/// `offline_im.rs`), not dated after it. A kept offer first received offline
/// has the offline store's own date, so no margin then: an offer made a
/// minute later is another one. Received online, the two clocks may differ
/// ([`SAME_OFFER_MARGIN_SECS`]).
fn same_offer(tx: Uuid, sent: u32, received: u32, im: &InstantMessage) -> bool {
    if !im.session_id.is_nil() {
        return tx == im.session_id;
    }
    im.offline && (im.timestamp == 0 || im.timestamp <= latest_copy(sent, received))
}

/// The latest date, on the grid's clock, of another copy of a kept offer.
fn latest_copy(sent: u32, received: u32) -> u32 {
    if received != 0 {
        received.saturating_add(SAME_OFFER_MARGIN_SECS)
    } else {
        sent
    }
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The offers kept by the last session of the account, the ones too old
/// dropped; none when there is no file or it is damaged. An error when the
/// file is there and cannot be read, or cannot be set aside once found
/// damaged: it must not be replaced then.
pub fn load(path: &Path) -> std::io::Result<Vec<Kept>> {
    crate::saves::wait_for(path, crate::saves::BEFORE_READ);
    parse(path, crate::atomic_file::read_published(path))
}

/// [`load`]'s result from what reading `path` gave.
fn parse(path: &Path, read: crate::atomic_file::Published) -> std::io::Result<Vec<Kept>> {
    use crate::atomic_file::Published;
    let kept = match read {
        Published::Bytes(bytes) => match serde_json::from_slice::<Vec<Kept>>(&bytes) {
            Ok(kept) => kept,
            Err(e) => {
                // set aside, not left for the next logout to replace: what it
                // held can still be read by hand
                let aside = damaged_name(path);
                log::warn!(
                    "cannot read the friendship offers kept at the last logout ({e}); file kept as {}",
                    aside.display()
                );
                if let Err(e) = std::fs::rename(path, &aside) {
                    log::warn!("cannot set the unreadable friendship offers file aside: {e}");
                    return Err(e);
                }
                Vec::new()
            }
        },
        Published::Absent => Vec::new(),
        Published::Refused(e) => {
            log::warn!("cannot read the friendship offers kept at the last logout: {e}");
            return Err(e);
        }
    };
    Ok(fresh(kept))
}

/// `kept` without the offers too old to show again, or dated ahead of the
/// clock: what [`load`] gives, for a list this process saved itself (read
/// from that save rather than its file, `App::friend_offers_saved`).
pub fn fresh(kept: Vec<Kept>) -> Vec<Kept> {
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

/// How long after a failed write it is tried again.
pub const RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(30);

/// Whether a login reads its offers from this process's last save of the
/// file (`written`, [`save`]'s result) rather than from the file: only while
/// that save is not known to be written (still queued, or failed). Once it
/// is, the file is the truth, and may hold what another viewer kept since.
pub fn read_from_save(written: Option<bool>) -> bool {
    written != Some(true)
}

/// Whether a save whose write failed is tried again, `since` it was asked.
pub fn retry_due(written: Option<bool>, since: std::time::Duration) -> bool {
    written == Some(false) && since >= RETRY_AFTER
}

/// Whether a failed save of `path` is tried again by itself: not the file of
/// the session in the world (`current`), which is written from the world.
pub fn retries_alone(path: &Path, current: Option<&Path>, written: Option<bool>, since: std::time::Duration) -> bool {
    current != Some(path) && retry_due(written, since)
}

/// Where an unreadable file of kept offers is set aside.
fn damaged_name(path: &Path) -> std::path::PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".unreadable");
    path.with_file_name(name)
}

/// Keep the offers still waiting, on a save thread (saves.rs); none waiting
/// removes the file. The result is set once written, `false` when it could
/// not be (left unset if a newer save replaced this one before it ran).
pub fn save(path: &Path, kept: Vec<Kept>) -> Arc<OnceLock<bool>> {
    let path = path.to_path_buf();
    let written = Arc::new(OnceLock::new());
    let done = written.clone();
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
        // once, until a write succeeds again: the autosave tries again
        static FAILING: AtomicBool = AtomicBool::new(false);
        match &result {
            Ok(()) => FAILING.store(false, Ordering::Relaxed),
            Err(e) if !FAILING.swap(true, Ordering::Relaxed) => log::warn!("cannot keep the friendship offers still waiting: {e}"),
            Err(_) => {}
        }
        let _ = done.set(result.is_ok());
    });
    written
}

impl World {
    /// At login: the offers of the account's file wait to be shown again.
    /// A file that could not be read is remembered.
    pub fn carry_friend_offers(&mut self, path: &Path, loaded: std::io::Result<Vec<Kept>>) {
        self.friend_offers.unread = loaded.is_err().then(|| path.to_path_buf());
        self.friend_offers.carried = loaded.unwrap_or_default();
    }

    /// Whether `path` may be written: `false` while it is the file not read
    /// at login and it still cannot be, as writing would lose what it holds.
    /// Once read, its offers join the ones to show again.
    pub fn friend_offers_file_read(&mut self, path: &Path) -> bool {
        if self.friend_offers.unread.as_deref() != Some(path) {
            return true;
        }
        // one attempt, no wait: this runs in the frame pass, and a file
        // still held is tried again later
        let Ok(kept) = parse(path, crate::atomic_file::read_published_once(path)) else {
            return false;
        };
        // not the ones delivered again meanwhile: their card waits, or was
        // answered
        for k in &kept {
            self.complete_friend_card(k);
        }
        let kept: Vec<Kept> = kept.into_iter().filter(|k| !self.friend_offer_has_card(k)).collect();
        self.friend_offers.carried.extend(kept);
        self.friend_offers.unread = None;
        true
    }

    /// A card still waiting that a copy without a transaction made while the
    /// file could not be read takes what the kept offer `k` knows, so that it
    /// is answered, and kept, as `k` would have been.
    fn complete_friend_card(&mut self, k: &Kept) {
        if k.tx.is_nil() {
            return;
        }
        let latest = latest_copy(k.sent, k.received);
        let card = self.teleport_invites.list.iter_mut().find(|v| {
            v.from == k.from
                && v.answer == Answer::Pending
                && matches!(&v.kind, InviteKind::Friendship { tx, stamp, .. }
                    if tx.is_nil() && made_at(stamp.sent, stamp.received) <= latest)
        });
        let Some(v) = card else {
            return;
        };
        let entry = v.notification;
        if let InviteKind::Friendship { tx, offline, stamp } = &mut v.kind {
            (*tx, *offline) = (k.tx, k.received == 0);
            (stamp.sent, stamp.received, stamp.carried) = (k.sent, k.received, true);
        }
        if let Some(n) = self.notifications.list.iter_mut().find(|n| n.id == entry)
            && let Data::Friend { tx, offline, .. } = &mut n.data
        {
            (*tx, *offline) = (k.tx, k.received == 0);
        }
    }

    /// The offer `k` already has its card in this session, answered or not:
    /// the same transaction, or, when one of the two has none, not made after
    /// it.
    fn friend_offer_has_card(&self, k: &Kept) -> bool {
        self.teleport_invites.list.iter().any(|v| {
            v.from == k.from
                && match &v.kind {
                    InviteKind::Friendship { tx, stamp, .. } if !tx.is_nil() && !k.tx.is_nil() => *tx == k.tx,
                    InviteKind::Friendship { stamp, .. } => made_at(stamp.sent, stamp.received) <= latest_copy(k.sent, k.received),
                    _ => false,
                }
        })
    }

    /// IM_FRIENDSHIP_OFFERED (process_improved_im): the entry, the card, and
    /// its text in the sender's transcript (log_to_im). RLVa hides nothing of
    /// it there: neither the name nor the message is tested.
    pub(super) fn on_friendship_offer(&mut self, im: &InstantMessage, from: &str) {
        let sender = im.from_agent_id;
        // shown again by us, or delivered by the server before we did
        let again = match self.friend_offers.carrying.take() {
            Some(k) => Some(k),
            None if self.friend_offer_shown_already(im) => return,
            None => {
                let carried = &mut self.friend_offers.carried;
                carried
                    .iter()
                    .position(|k| k.from == sender && same_offer(k.tx, k.sent, k.received, im))
                    .map(|i| carried.remove(i))
            }
        };
        self.ui_sounds.push(UiSound::FriendshipOffer);
        let (tx, offline, stamp) = match &again {
            Some(k) => (
                if im.session_id.is_nil() { k.tx } else { im.session_id },
                // received online (a receipt time), it is answered as it
                // would have been then (module comment)
                k.received == 0,
                Stamp {
                    name: k.name.clone(),
                    raw: k.raw.clone(),
                    sent: k.sent,
                    received: k.received,
                    carried: true,
                },
            ),
            None => (
                im.session_id,
                im.offline,
                Stamp {
                    name: im.from_name.clone(),
                    raw: self.chat_service.unfiltered_body.clone(),
                    sent: match im.timestamp {
                        0 => u32::try_from(unix_now()).unwrap_or(u32::MAX),
                        t => t,
                    },
                    received: if im.offline { 0 } else { super::direct_history::grid_now() },
                    carried: false,
                },
            ),
        };
        let title = aurora_i18n::tr!("world-mod-offers-you-friendship", from = from.to_string());
        let with_message = |title: &str| {
            let text = format!("{title}\n{}", im.message.replace('\r', ""));
            text.trim_end().to_owned()
        };
        let invite = self.teleport_invites.push(
            sender,
            InviteKind::Friendship { tx, offline, stamp },
            im.message.clone(),
            Rating::Allowed,
        );
        self.add_card(im, ChatKind::Invite(invite), with_message(&title));
        // the service keeps the offer: its copy pairs with the card (#4891),
        // a kept one on the clock it was first received on
        match &again {
            Some(k) => self.direct_kept_offer_received(im, ChatKind::Invite(invite), k.received),
            None => self.direct_offer_received(im, ChatKind::Invite(invite)),
        }
        let entry = self.notifications.push(
            Kind::Friendship,
            title,
            im.message.clone(),
            Data::Friend { from: sender, tx, offline },
        );
        self.set_invite_notification(invite, entry);
        // (an offer shown again is in the transcript since it first came)
        if again.is_some() {
            return;
        }
        let logged = aurora_i18n::tr!("world-mod-offers-you-friendship", from = agent_link(sender));
        let line = self.notice_line(with_message(&logged));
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
        // accepting any offer of a resident answers their newest, whose
        // transaction the server waits on; declining stays per offer
        let v = self.newest_friend_offer(v.from).filter(|_| accept).unwrap_or(v);
        let InviteKind::Friendship { tx, offline, .. } = v.kind else {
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
            self.friend_offers_settled(from);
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

    /// `from`'s newest offer still waiting, by when it was made: an older
    /// offline one can arrive after a newer live one.
    pub(super) fn newest_friend_offer(&self, from: Uuid) -> Option<&Invite> {
        self.pending_friend_offers()
            .filter(|v| v.from == from)
            .max_by_key(|v| self.offer_made_at(v))
    }

    /// When the offer of the card `v` was made, on the grid's clock: its
    /// receipt time as the login clock refined it since
    /// (`refine_direct_receipts` moves the capture, not the stamp), else its
    /// own date. The same for choosing the offer to answer and the one to
    /// keep.
    fn offer_made_at(&self, v: &Invite) -> u32 {
        match &v.kind {
            InviteKind::Friendship { stamp, .. } => match stamp.received {
                0 => stamp.sent,
                r => self.offer_capture_time(v.from, ChatKind::Invite(v.id)).unwrap_or(r),
            },
            _ => 0,
        }
    }

    /// Writes each waiting online offer's time, as its capture holds it, into
    /// the offer itself: called before captures are dropped (a conversation
    /// closed, the history deleted), which must not change which offer is the
    /// newest or the time it is kept with.
    pub(super) fn keep_offer_times(&mut self) {
        let times: Vec<(u64, u32)> = self
            .pending_friend_offers()
            .filter_map(|v| match &v.kind {
                InviteKind::Friendship { stamp, .. } if stamp.received != 0 => {
                    self.offer_capture_time(v.from, ChatKind::Invite(v.id)).map(|t| (v.id, t))
                }
                _ => None,
            })
            .collect();
        for (id, time) in times {
            if let Some(v) = self.teleport_invites.list.iter_mut().find(|v| v.id == id)
                && let InviteKind::Friendship { stamp, .. } = &mut v.kind
            {
                stamp.received = time;
            }
        }
    }

    /// The offers still waiting for an answer, in the order they came.
    fn pending_friend_offers(&self) -> impl Iterator<Item = &Invite> {
        self.teleport_invites
            .list
            .iter()
            .filter(|v| v.answer == Answer::Pending && matches!(v.kind, InviteKind::Friendship { .. }))
    }

    /// `from` is a friend now (an offer of theirs accepted, or ours accepted
    /// by them): their other offers still waiting answer nothing any more.
    /// Their cards read "Accepted" and their entries go as answered, with
    /// nothing sent, so neither the middle of the view nor the exit dialog
    /// asks about a friend.
    pub(super) fn friend_offers_settled(&mut self, from: Uuid) {
        for v in &mut self.teleport_invites.list {
            if v.from == from && v.answer == Answer::Pending && matches!(v.kind, InviteKind::Friendship { .. }) {
                v.answer = Answer::Accepted;
            }
        }
        let theirs = |d: &Data| matches!(d, Data::Friend { from: f, .. } if *f == from);
        let entries: Vec<u64> = self.notifications.list.iter().filter(|n| theirs(&n.data)).map(|n| n.id).collect();
        for id in entries {
            self.notifications
                .note_departing(id, super::notification_history::Outcome::Answered);
        }
        self.notifications.list.retain(|n| !theirs(&n.data));
        self.friend_offers.carried.retain(|k| k.from != from);
    }

    /// Each frame: the offers kept by the last session come back as an offer
    /// does (entry, card), unless the resident offers again meanwhile or is a
    /// friend by now (answered in another viewer). One from a resident
    /// blocked since is declined, as a live one is (forceResponse
    /// "OfferFriendship" 1, `World::im_blocked`). They wait for the block list, asked for
    /// only once the movement is complete (a list that never comes counts as
    /// loaded after its timeout).
    pub(super) fn bring_back_friend_offers(&mut self) {
        if self.friend_offers.carried.is_empty() || !self.mutes.is_loaded() {
            return;
        }
        let me = self.agent_id;
        for k in std::mem::take(&mut self.friend_offers.carried) {
            if self.social.is_friend(&k.from) {
                continue;
            }
            if self.mutes.text_muted(&k.from, &k.name) {
                // on the path it would have been answered on: one first
                // received offline may have no transaction (module comment)
                let folder = self.calling_card_folder();
                let decline = self.notifications.friend_answer(k.from, k.tx, k.received == 0, false, folder);
                self.groups.out.push(decline);
                continue;
            }
            // an offer of theirs that came during the loading: the kept one
            // is skipped only when that one is at least as new (an older
            // offline one can arrive first), else both wait and accepting
            // answers the newest
            let kept_at = made_at(k.sent, k.received);
            if self.newest_friend_offer(k.from).is_some_and(|v| self.offer_made_at(v) >= kept_at) {
                continue;
            }
            log::info!("friendship offer kept from the last session shown again");
            self.friend_offers.carrying = Some(k.clone());
            // as an offline message, on the time its Chat Service row pairs
            // with; the body as received, for the Omnifilter rules again
            self.on_im(InstantMessage {
                from_agent_id: k.from,
                from_name: k.name,
                to_agent_id: me,
                dialog: dialog::FRIENDSHIP_OFFERED,
                session_id: k.tx,
                message: k.raw.unwrap_or(k.message),
                offline: true,
                from_group: false,
                binary_bucket: Vec::new(),
                timestamp: if k.received != 0 { k.received } else { k.sent },
            });
            self.friend_offers.carrying = None;
        }
    }

    /// A kept offer is being shown again: not live traffic, so the anti-spam
    /// counters leave it alone (one blocked there would be lost).
    pub(super) fn restoring_friend_offer(&self) -> bool {
        self.friend_offers.carrying.is_some()
    }

    /// `im` offers friendship while the offer kept from the last session
    /// has its card, waiting or answered, from the same resident: the same
    /// offer delivered again (the server's offline copy, or its transaction),
    /// shown once. A new
    /// offer made since, online or while we were offline, is another one,
    /// and shows.
    fn friend_offer_shown_already(&self, im: &InstantMessage) -> bool {
        self.teleport_invites.list.iter().any(|v| {
            v.from == im.from_agent_id
                && matches!(&v.kind, InviteKind::Friendship { tx, stamp, .. }
                    if stamp.carried && same_offer(*tx, stamp.sent, stamp.received, im))
        })
    }

    /// The offers still waiting, to show again at the next login
    /// ([`file_name`]), with those of the last session not shown again yet
    /// (a loading cancelled before the world). One per resident: the newest,
    /// whose transaction the server waits on. None from a resident blocked
    /// since.
    pub fn kept_friend_offers(&self) -> Vec<Kept> {
        let waiting = self.pending_friend_offers().filter_map(|v| match &v.kind {
            InviteKind::Friendship { tx, stamp, .. } => Some(Kept {
                from: v.from,
                name: stamp.name.clone(),
                message: v.message.clone(),
                tx: *tx,
                sent: stamp.sent,
                raw: stamp.raw.clone(),
                // received online: the receipt time its service copy pairs
                // on, as the login clock refined it since
                received: match stamp.received {
                    0 => 0,
                    _ => self.offer_made_at(v),
                },
            }),
            _ => None,
        });
        let mut newest: Vec<Kept> = Vec::new();
        for k in waiting.chain(self.friend_offers.carried.iter().cloned()) {
            // a friend by now, or blocked: nothing left to ask
            if self.social.is_friend(&k.from) || self.mutes.text_muted(&k.from, &k.name) {
                continue;
            }
            match newest.iter_mut().find(|n| n.from == k.from) {
                Some(n) if made_at(k.sent, k.received) >= made_at(n.sent, n.received) => *n = k,
                Some(_) => {}
                None => newest.push(k),
            }
        }
        newest
    }

    /// The residents whose friendship offer still waits for an answer, in
    /// the order they came: what the exit dialog names. Read from the cards,
    /// which wait even once a full list dropped their entry.
    pub fn waiting_friend_offers(&self) -> Vec<Uuid> {
        let mut residents = Vec::new();
        for v in self.pending_friend_offers() {
            // two offers from one resident name them once
            let InviteKind::Friendship { stamp, .. } = &v.kind else {
                continue;
            };
            // a resident blocked since holds no exit
            if !self.social.is_friend(&v.from) && !self.mutes.text_muted(&v.from, &stamp.name) && !residents.contains(&v.from) {
                residents.push(v.from);
            }
        }
        residents
    }
}

#[cfg(test)]
mod tests;
