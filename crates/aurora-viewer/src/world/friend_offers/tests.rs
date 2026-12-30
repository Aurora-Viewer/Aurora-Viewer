use super::super::chat_log;
use super::super::mutes::MuteType;
use super::super::notification_history::Outcome;
use super::super::notifications::im;
use super::*;
use crate::scene::avatar::AvatarLibrary;
use std::sync::Arc;

const ME: Uuid = Uuid::from_u128(1);
const JIN: Uuid = Uuid::from_u128(0x17bb);

/// A world whose transcripts go to a folder of its own, removed when the
/// test ends.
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
    // the block list has arrived, empty
    w.mutes.reset(ME);
    w.mutes.on_server(aurora_net::MuteListSource::ServerEmpty, None);
    Fixture { w, root }
}

fn friend_im(w: &mut World, dialog: u8, tx: u128, offline: bool, timestamp: u32) {
    w.on_im(InstantMessage {
        from_agent_id: JIN,
        from_name: "Jin Ichibara".into(),
        to_agent_id: ME,
        dialog,
        session_id: Uuid::from_u128(tx),
        message: "Would you be my friend?".into(),
        offline,
        from_group: false,
        binary_bucket: Vec::new(),
        timestamp,
    });
}

fn offer(w: &mut World, tx: u128) {
    friend_im(w, im::FRIENDSHIP_OFFERED, tx, false, 0);
}

fn offline_offer(w: &mut World, tx: u128, timestamp: u32) {
    friend_im(w, im::FRIENDSHIP_OFFERED, tx, true, timestamp);
}

/// The invitations of every offer, in the order they came.
fn cards(w: &World) -> Vec<u64> {
    w.teleport_invites.list.iter().map(|v| v.id).collect()
}

fn answer_of(w: &World, id: u64) -> Answer {
    w.teleport_invites.get(id).expect("card").answer
}

fn now() -> u32 {
    u32::try_from(unix_now()).expect("time")
}

fn kept(tx: u128, sent: u32) -> Kept {
    Kept {
        from: JIN,
        name: "Jin Ichibara".into(),
        message: "Would you be my friend?".into(),
        tx: Uuid::from_u128(tx),
        sent,
        raw: None,
        received: 0,
    }
}

fn accepts(out: &[NetCommand], tx: u128) -> bool {
    matches!(out, [NetCommand::AcceptFriendship { transaction, .. }] if *transaction == Uuid::from_u128(tx))
}

/// The offers still waiting are written to the account's file and read back
/// at the next login; an answered one is not kept, one older than 30 days or
/// sent ahead of the clock is dropped, and none waiting removes the file.
#[test]
fn waiting_offers_are_kept_for_the_next_login() {
    let mut w = world();
    offer(&mut w, 0x10);
    let saved = w.kept_friend_offers();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].from, JIN);
    assert_eq!(saved[0].name, "Jin Ichibara");
    assert_eq!(saved[0].message, "Would you be my friend?");
    assert_eq!(saved[0].tx, Uuid::from_u128(0x10));
    let path = w.root.join("account").join(file_name("agni"));
    save(&path, saved.clone());
    assert_eq!(load(&path).expect("read"), saved);
    // too old: dropped
    save(
        &path,
        vec![Kept {
            sent: 1,
            ..saved[0].clone()
        }],
    );
    assert!(load(&path).expect("read").is_empty());
    // sent more than a day ahead of the clock: it would never age
    let ahead = Kept {
        sent: now() + 3 * 24 * 3600,
        ..saved[0].clone()
    };
    save(&path, vec![ahead]);
    assert!(load(&path).expect("read").is_empty());
    // answered: nothing kept, and the file goes
    let card = cards(&w)[0];
    let _ = w.answer_teleport_invite(card, false);
    assert!(w.kept_friend_offers().is_empty());
    save(&path, w.kept_friend_offers());
    crate::saves::wait_for(&path, std::time::Duration::from_secs(10));
    assert!(!path.exists());
    // a damaged file keeps nothing, and is set aside rather than replaced
    // at the next logout
    std::fs::write(&path, b"not a list").expect("write");
    assert!(load(&path).expect("read").is_empty());
    assert!(!path.exists());
    assert_eq!(std::fs::read(damaged_name(&path)).expect("set aside"), b"not a list");
}

/// An offer kept from the last session comes back once in the world (entry,
/// card), shown once even if the server delivers it again, kept again if the
/// user leaves without answering, and answered with its own transaction, as
/// the live offer it was.
#[test]
fn a_kept_offer_comes_back_at_login() {
    let mut w = world();
    let sent = now() - 3600;
    w.friend_offers.carried = vec![Kept {
        received: sent,
        ..kept(0x10, sent)
    }];
    w.record_notification_history();
    assert!(w.friend_offers.carried.is_empty());
    assert_eq!(w.waiting_friend_offers(), vec![JIN]);
    assert_eq!(w.notifications.list.len(), 1);
    // the server's copy of the same offer: shown once
    offer(&mut w, 0x10);
    offline_offer(&mut w, 0x10, sent);
    assert_eq!(cards(&w).len(), 1);
    // leaving again keeps it, with its first time
    let again = w.kept_friend_offers();
    assert_eq!(again.len(), 1);
    assert_eq!((again[0].sent, again[0].received), (sent, sent));
    // answered with its transaction, not the offline capability
    let card = cards(&w)[0];
    let out = w.answer_teleport_invite(card, true);
    assert!(accepts(&out, 0x10), "{out:?}");
    assert!(w.social.is_friend(&JIN));
    assert!(w.kept_friend_offers().is_empty());
}

/// The server's offline copy arriving before the kept offer is shown again
/// is that offer: answered with its transaction, shown once.
#[test]
fn a_server_copy_arriving_first_is_the_kept_offer() {
    let mut w = world();
    let sent = now() - 3600;
    w.friend_offers.carried = vec![Kept {
        received: sent,
        ..kept(0x10, sent)
    }];
    offline_offer(&mut w, 0, sent);
    w.record_notification_history();
    assert_eq!(cards(&w).len(), 1);
    let card = cards(&w)[0];
    let out = w.answer_teleport_invite(card, true);
    assert!(accepts(&out, 0x10), "{out:?}");
}

/// A loading cancelled before the world: the offers of the last session, not
/// shown again yet, are kept for the next login; shown again, kept once,
/// with what its service row pairs with.
#[test]
fn a_cancelled_loading_keeps_the_offers_not_shown_yet() {
    let mut w = world();
    let k = Kept {
        raw: Some("raw body".into()),
        received: 1234,
        ..kept(0x10, now())
    };
    w.friend_offers.carried = vec![k.clone()];
    assert_eq!(w.kept_friend_offers(), vec![k.clone()]);
    w.record_notification_history();
    let again = w.kept_friend_offers();
    assert_eq!(again.len(), 1);
    assert_eq!((again[0].raw.as_deref(), again[0].received), (Some("raw body"), 1234));
}

/// An offer from a resident who is a friend by now (answered in another
/// viewer) is not shown again.
#[test]
fn a_kept_offer_from_a_friend_now_is_not_shown_again() {
    let mut w = world();
    w.social.form_friendship(JIN);
    w.friend_offers.carried = vec![kept(0x10, now())];
    w.record_notification_history();
    assert!(w.waiting_friend_offers().is_empty());
    assert!(cards(&w).is_empty());
    assert!(w.kept_friend_offers().is_empty());
}

/// Blocked since: an offer first received online is not brought back, and is
/// declined with its transaction, as a live offer from a blocked resident is.
#[test]
fn a_kept_offer_from_a_resident_muted_since_is_not_brought_back() {
    let mut w = world();
    w.block(JIN, "Jin Ichibara", MuteType::Agent).expect("blocked");
    let _ = w.take_social_commands();
    w.friend_offers.carried = vec![Kept {
        received: now() - 60,
        ..kept(0x10, now() - 61)
    }];
    w.record_notification_history();
    assert!(cards(&w).is_empty());
    assert!(w.notifications.list.is_empty());
    let out = w.take_social_commands();
    assert!(
        out.iter()
            .any(|c| matches!(c, NetCommand::DeclineFriendship { transaction } if *transaction == Uuid::from_u128(0x10))),
        "{out:?}"
    );
    assert!(w.kept_friend_offers().is_empty());
}

/// A kept offer that first came while we were offline, from a resident
/// blocked since: declined on the offline path its session would have
/// answered it on, not with a transaction it may not have.
#[test]
fn a_kept_offline_offer_from_a_resident_muted_since_is_declined_offline() {
    let mut w = world();
    w.block(JIN, "Jin Ichibara", MuteType::Agent).expect("blocked");
    let _ = w.take_social_commands();
    w.friend_offers.carried = vec![kept(0, now() - 60)];
    w.record_notification_history();
    assert!(cards(&w).is_empty());
    let out = w.take_social_commands();
    assert!(
        out.iter()
            .any(|c| matches!(c, NetCommand::AnswerOfflineFriendship { from, accept: false, .. } if *from == JIN)),
        "{out:?}"
    );
    assert!(!out.iter().any(|c| matches!(c, NetCommand::DeclineFriendship { .. })), "{out:?}");
}

/// An older offline offer of the same resident that arrives while the
/// world loads, before the kept one is shown: the kept one, newer, still
/// comes back, and accepting either card answers it.
#[test]
fn a_kept_offer_is_not_dropped_for_an_older_one_arriving_first() {
    let mut w = world();
    w.mutes.reset(ME);
    let now = now();
    w.friend_offers.carried = vec![Kept {
        received: now - 60,
        ..kept(0x20, now - 61)
    }];
    offline_offer(&mut w, 0x10, now - 3600);
    assert_eq!(cards(&w).len(), 1, "the older one only, the block list not there yet");
    w.mutes.on_server(aurora_net::MuteListSource::ServerEmpty, None);
    w.record_notification_history();
    let ids = cards(&w);
    assert_eq!(ids.len(), 2, "the kept offer comes back too");
    assert_eq!(w.kept_friend_offers()[0].tx, Uuid::from_u128(0x20));
    let out = w.answer_teleport_invite(ids[0], true);
    assert!(accepts(&out, 0x20), "{out:?}");
}

/// A login reads its offers from this process's own save only while that
/// save is not written (queued or failed): once written, from the file,
/// which another viewer may have changed. A failed write is tried again
/// after a while, a queued or written one never.
#[test]
fn a_relog_reads_its_own_save_until_written_and_retries_a_failed_one() {
    assert!(read_from_save(None), "still queued");
    assert!(read_from_save(Some(false)), "failed");
    assert!(!read_from_save(Some(true)), "written: the file");
    let long = RETRY_AFTER + std::time::Duration::from_secs(1);
    assert!(retry_due(Some(false), long));
    assert!(!retry_due(Some(false), std::time::Duration::from_secs(1)));
    assert!(!retry_due(None, long));
    assert!(!retry_due(Some(true), long));
}

/// Their offer and their acceptance of ours in one frame: the offer's entry
/// is settled before the history has seen it, and still reaches it.
#[test]
fn an_offer_settled_as_it_arrives_reaches_the_history() {
    let mut w = world();
    offer(&mut w, 0x10);
    friend_im(&mut w, im::FRIENDSHIP_ACCEPTED, 0x30, false, 0);
    let gone = w.notifications.take_departures();
    assert!(
        gone.iter()
            .any(|e| e.outcome == crate::world::notification_history::Outcome::Answered),
        "{}",
        gone.len()
    );
}

/// Blocked after their offer came, before the save: not kept for the next
/// login, and it does not hold the exit.
#[test]
fn an_offer_from_a_resident_muted_after_it_is_not_kept() {
    let mut w = world();
    offer(&mut w, 0x10);
    assert_eq!(w.waiting_friend_offers(), vec![JIN]);
    w.block(JIN, "Jin Ichibara", MuteType::Agent).expect("blocked");
    assert!(w.waiting_friend_offers().is_empty());
    assert!(w.kept_friend_offers().is_empty());
}

/// The block list is asked for after the arrival: until it is there a
/// blocked resident's offer could not be told, so nothing comes back.
#[test]
fn kept_offers_wait_for_the_block_list() {
    let mut w = world();
    w.mutes.reset(ME);
    w.friend_offers.carried = vec![kept(0x10, now())];
    w.record_notification_history();
    assert!(cards(&w).is_empty());
    assert_eq!(w.friend_offers.carried.len(), 1, "still to show");
    assert_eq!(w.kept_friend_offers().len(), 1, "still kept");
    // the list arrives with them blocked
    w.block(JIN, "Jin Ichibara", MuteType::Agent).expect("blocked");
    w.record_notification_history();
    assert!(cards(&w).is_empty());
    assert!(w.friend_offers.carried.is_empty());
}

/// An older offer made while we were away can arrive after a newer live one:
/// accepting answers the newer by when it was made.
#[test]
fn an_older_offline_offer_arriving_late_is_not_the_newest() {
    let mut w = world();
    offer(&mut w, 0x20);
    offline_offer(&mut w, 0x10, now() - 3600);
    let ids = cards(&w);
    let saved = w.kept_friend_offers();
    assert_eq!(saved[0].tx, Uuid::from_u128(0x20));
    let out = w.answer_teleport_invite(ids[1], true);
    assert!(accepts(&out, 0x20), "{out:?}");
    assert!(ids.iter().all(|id| answer_of(&w, *id) == Answer::Accepted));
}

/// A save that could not be written says so, for the next autosave to try
/// it again.
#[test]
fn a_failed_save_is_reported() {
    let w = world();
    // a file where the account's folder would be
    let blocker = w.root.join("blocker");
    std::fs::write(&blocker, b"").expect("write");
    let path = blocker.join(file_name("agni"));
    let failed = save(&path, vec![kept(0x10, now())]);
    crate::saves::wait_for(&path, std::time::Duration::from_secs(10));
    assert_eq!(failed.get(), Some(&false));
    let path = w.root.join(file_name("agni"));
    let written = save(&path, vec![kept(0x10, now())]);
    crate::saves::wait_for(&path, std::time::Duration::from_secs(10));
    assert_eq!(written.get(), Some(&true));
}

/// A new offer from the resident whose kept offer is shown again is another
/// offer: it shows, the resident is named once, the newest is the one kept,
/// and accepting answers its transaction.
#[test]
fn a_new_offer_after_a_kept_one_is_not_lost() {
    let mut w = world();
    w.friend_offers.carried = vec![kept(0x10, now() - 3600)];
    w.record_notification_history();
    offer(&mut w, 0x20);
    let ids = cards(&w);
    assert_eq!(ids.len(), 2, "the new offer shows");
    assert_eq!(w.waiting_friend_offers(), vec![JIN]);
    let saved = w.kept_friend_offers();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].tx, Uuid::from_u128(0x20));
    let out = w.answer_teleport_invite(ids[1], true);
    assert!(accepts(&out, 0x20), "{out:?}");
    assert!(w.waiting_friend_offers().is_empty());
    assert_eq!(answer_of(&w, ids[0]), Answer::Accepted);
}

/// An offline copy delivered after a kept offer shown again: its
/// transaction, or with none its date, tells the same offer (shown once)
/// from a new one made while we were away (shown).
#[test]
fn an_offer_made_offline_after_a_kept_one_is_not_lost() {
    let now = now();
    let first = Kept {
        received: now - 3600,
        ..kept(0x10, now - 3600)
    };
    // (kept sent time, offline copy's transaction and date, cards shown)
    let cases = [
        (now - 3600, 0, now - 60, 2),
        (now - 3600, 0, now - 3600, 1),
        (now - 3600, 0x10, now - 60, 1),
        // this computer's clock an hour fast: the grid's receipt time decides
        (now, 0, now - 1800, 2),
        (now - 3600, 0x20, now - 3600, 2),
    ];
    for (sent, tx, timestamp, shown) in cases {
        let mut w = world();
        w.friend_offers.carried = vec![Kept { sent, ..first.clone() }];
        w.record_notification_history();
        offline_offer(&mut w, tx, timestamp);
        assert_eq!(cards(&w).len(), shown, "sent {sent}, tx {tx}, dated {timestamp}");
    }
}

/// Anti-spam counts live messages only: one from the resident just before
/// does not make the kept offer, shown again, the blocked one.
#[test]
fn a_kept_offer_is_not_dropped_by_anti_spam() {
    let mut w = world();
    w.anti_spam.settings.enabled = true;
    w.anti_spam.settings.amount = 1;
    w.friend_offers.carried = vec![kept(0x10, now() - 3600)];
    friend_im(&mut w, 0, 0, false, 0);
    w.record_notification_history();
    assert_eq!(cards(&w).len(), 1);
    assert_eq!(w.kept_friend_offers()[0].tx, Uuid::from_u128(0x10));
}

/// A kept offer first received offline has no receipt time: an offline copy
/// is compared with its send time (the grid's clock).
#[test]
fn a_kept_offline_offer_is_compared_with_its_send_time() {
    let now = now();
    // its own date again, then another offer a minute later
    for (timestamp, shown) in [(now - 3600, 1), (now - 3600 + 60, 2), (now - 60, 2)] {
        let mut w = world();
        w.friend_offers.carried = vec![kept(0x10, now - 3600)];
        w.record_notification_history();
        offline_offer(&mut w, 0, timestamp);
        assert_eq!(cards(&w).len(), shown, "dated {}", i64::from(timestamp) - i64::from(now));
    }
}

/// A kept offer received online, then a new offer made while we were away
/// (no transaction): accepting the kept card answers the newest through the
/// offline capability, naming the resident.
#[test]
fn accepting_a_kept_card_answers_a_newer_offline_offer_by_capability() {
    let mut w = world();
    let now = now();
    w.friend_offers.carried = vec![Kept {
        received: now - 3600,
        ..kept(0x10, now - 3600)
    }];
    w.record_notification_history();
    offline_offer(&mut w, 0, now - 60);
    let ids = cards(&w);
    assert_eq!(ids.len(), 2);
    let out = w.answer_teleport_invite(ids[0], true);
    assert!(
        matches!(&out[..], [NetCommand::AnswerOfflineFriendship { from, accept: true, .. }] if *from == JIN),
        "{out:?}"
    );
    assert!(w.waiting_friend_offers().is_empty());
}

/// Two offers from one resident, the OLDER card accepted: the newest
/// offer's transaction is the one answered, both cards read "Accepted", and
/// nothing waits any more.
#[test]
fn accepting_the_older_card_answers_the_newest_offer() {
    let mut w = world();
    offer(&mut w, 0x10);
    offer(&mut w, 0x20);
    let ids = cards(&w);
    let out = w.answer_teleport_invite(ids[0], true);
    assert!(accepts(&out, 0x20), "{out:?}");
    assert_eq!(answer_of(&w, ids[0]), Answer::Accepted);
    assert_eq!(answer_of(&w, ids[1]), Answer::Accepted);
    assert!(w.waiting_friend_offers().is_empty());
    assert!(w.notifications.list.is_empty());
}

/// The older of two offers accepted from its entry under the bell (or the
/// middle of the view): the newest offer's transaction is answered, and the
/// history shows both entries as answered, the clicked one included.
#[test]
fn accepting_the_older_entry_answers_the_newest_offer() {
    let mut w = world();
    offer(&mut w, 0x10);
    offer(&mut w, 0x20);
    w.record_notification_history();
    let older = w.notifications.list[0].id;
    let (out, _) = w.respond_notification(older, Response::Accept);
    assert!(accepts(&out, 0x20), "{out:?}");
    assert!(cards(&w).iter().all(|id| answer_of(&w, *id) == Answer::Accepted));
    let gone = w.notifications.take_departures();
    assert_eq!(gone.len(), 2, "{gone:?}");
    assert!(gone.iter().all(|e| e.outcome == Outcome::Answered), "{gone:?}");
}

/// Three offers from one resident, the middle one accepted: every card reads
/// "Accepted" and every entry shows as answered in the history.
#[test]
fn every_card_of_a_resident_accepted_reads_accepted() {
    let mut w = world();
    offer(&mut w, 0x10);
    offer(&mut w, 0x20);
    offer(&mut w, 0x30);
    w.record_notification_history();
    let ids = cards(&w);
    let out = w.answer_teleport_invite(ids[1], true);
    assert!(accepts(&out, 0x30), "{out:?}");
    for id in ids {
        assert_eq!(answer_of(&w, id), Answer::Accepted);
    }
    let gone = w.notifications.take_departures();
    assert_eq!(gone.len(), 3, "{gone:?}");
    assert!(gone.iter().all(|e| e.outcome == Outcome::Answered), "{gone:?}");
}

/// Declining the older card refuses only that offer: the newer one still
/// waits, and the exit dialog still names the resident.
#[test]
fn declining_the_older_card_leaves_the_newer_offer_waiting() {
    let mut w = world();
    offer(&mut w, 0x10);
    offer(&mut w, 0x20);
    let ids = cards(&w);
    let out = w.answer_teleport_invite(ids[0], false);
    assert!(
        matches!(&out[..], [NetCommand::DeclineFriendship { transaction }] if *transaction == Uuid::from_u128(0x10)),
        "{out:?}"
    );
    assert_eq!(answer_of(&w, ids[0]), Answer::Declined);
    assert_eq!(answer_of(&w, ids[1]), Answer::Pending);
    assert_eq!(w.waiting_friend_offers(), vec![JIN]);
}

/// The resident accepts our own offer while theirs waits: theirs closes,
/// with nothing sent, and the exit dialog names no one.
#[test]
fn their_acceptance_of_our_offer_closes_their_waiting_offer() {
    let mut w = world();
    offer(&mut w, 0x10);
    friend_im(&mut w, im::FRIENDSHIP_ACCEPTED, 0x30, false, 0);
    assert!(w.social.is_friend(&JIN));
    assert_eq!(answer_of(&w, cards(&w)[0]), Answer::Accepted);
    assert!(!w.notifications.list.iter().any(|n| matches!(n.data, Data::Friend { .. })));
    assert!(w.waiting_friend_offers().is_empty());
    assert!(w.kept_friend_offers().is_empty());
}

/// The kept offers are per grid: an account id is the same on the main and
/// the beta grid, and an offer is answered only where it was made.
#[test]
fn the_kept_offers_are_per_grid() {
    assert_ne!(file_name("agni"), file_name("aditi"));
    let w = world();
    let dir = w.root.join("account");
    let path = dir.join(file_name("agni"));
    save(&path, vec![kept(0x10, now())]);
    crate::saves::wait_for(&path, std::time::Duration::from_secs(10));
    assert_eq!(load(&path).expect("read").len(), 1);
    assert!(load(&dir.join(file_name("aditi"))).expect("read").is_empty());
}

/// Two offers from one resident left waiting in a session: the next login
/// shows the newest.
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

/// A file there but not readable is not written over; once it reads, its
/// offers come back. Another account's file is not held back.
#[test]
fn a_file_that_cannot_be_read_is_not_written_over() {
    let mut other = world();
    offer(&mut other, 0x10);
    let kept = other.kept_friend_offers();
    let mut w = world();
    let path = w.root.join("account").join(file_name("agni"));
    // a folder in its place: reading it fails, and not as a missing file
    std::fs::create_dir_all(&path).expect("folder");
    let loaded = load(&path);
    assert!(loaded.is_err());
    w.carry_friend_offers(&path, loaded);
    assert!(!w.friend_offers_file_read(&path));
    assert!(w.friend_offers_file_read(&path.with_file_name(file_name("aditi"))));
    std::fs::remove_dir(&path).expect("remove");
    save(&path, kept.clone());
    crate::saves::wait_for(&path, std::time::Duration::from_secs(10));
    assert!(w.friend_offers_file_read(&path));
    assert_eq!(w.kept_friend_offers(), kept);
}

/// An offer delivered again and declined while the file could not be read
/// does not come back once it reads; a newer one of the file does.
#[test]
fn an_offer_declined_before_the_file_reads_does_not_come_back() {
    for (tx, comes_back) in [(0x10, false), (0x20, true)] {
        let mut other = world();
        offer(&mut other, tx);
        let kept = other.kept_friend_offers();
        let mut w = world();
        let path = w.root.join("account").join(file_name("agni"));
        std::fs::create_dir_all(&path).expect("folder");
        let loaded = load(&path);
        w.carry_friend_offers(&path, loaded);
        offer(&mut w, 0x10);
        let card = cards(&w)[0];
        w.answer_friendship_card(card, false);
        std::fs::remove_dir(&path).expect("remove");
        save(&path, kept);
        crate::saves::wait_for(&path, std::time::Duration::from_secs(10));
        assert!(w.friend_offers_file_read(&path));
        assert_eq!(!w.kept_friend_offers().is_empty(), comes_back);
    }
}

/// A restored offer declined before the server's copy arrives stays
/// declined; a new offer of the same resident still shows.
#[test]
fn a_late_copy_of_a_declined_kept_offer_stays_declined() {
    let mut w = world();
    let sent = now() - 3600;
    w.friend_offers.carried = vec![Kept {
        received: sent,
        ..kept(0x10, sent)
    }];
    w.record_notification_history();
    let card = cards(&w)[0];
    w.answer_teleport_invite(card, false);
    offer(&mut w, 0x10);
    offline_offer(&mut w, 0x10, sent);
    assert_eq!(cards(&w).len(), 1);
    assert!(w.kept_friend_offers().is_empty());
    offer(&mut w, 0x20);
    assert_eq!(cards(&w).len(), 2);
}

/// A copy without a transaction shown while the file could not be read is
/// answered with the kept offer's transaction once it reads.
#[test]
fn a_copy_shown_before_the_file_reads_takes_the_kept_transaction() {
    let mut w = world();
    let sent = now() - 3600;
    let path = w.root.join("account").join(file_name("agni"));
    std::fs::create_dir_all(&path).expect("folder");
    let loaded = load(&path);
    w.carry_friend_offers(&path, loaded);
    offline_offer(&mut w, 0, sent);
    std::fs::remove_dir(&path).expect("remove");
    save(
        &path,
        vec![Kept {
            received: sent,
            ..kept(0x10, sent)
        }],
    );
    crate::saves::wait_for(&path, std::time::Duration::from_secs(10));
    assert!(w.friend_offers_file_read(&path));
    assert_eq!(cards(&w).len(), 1);
    let card = cards(&w)[0];
    let out = w.answer_teleport_invite(card, true);
    assert!(accepts(&out, 0x10), "{out:?}");
}

/// A damaged file that cannot be set aside is not taken for no file.
#[test]
fn a_damaged_file_that_cannot_be_set_aside_is_an_error() {
    let w = world();
    let path = w.root.join("account").join(file_name("agni"));
    std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
    std::fs::write(&path, b"not json").expect("write");
    // a folder with a file in it where it would be set aside
    let aside = damaged_name(&path);
    std::fs::create_dir(&aside).expect("folder");
    std::fs::write(aside.join("x"), b"x").expect("write");
    assert!(load(&path).is_err());
    assert_eq!(std::fs::read(&path).expect("still there"), b"not json");
}

/// A failed save of another account is tried again while in the world; the
/// session's own file is written from the world.
#[test]
fn a_failed_save_of_another_account_is_retried_in_world() {
    let (a, b) = (Path::new("a"), Path::new("b"));
    assert!(retries_alone(a, Some(b), Some(false), RETRY_AFTER));
    assert!(retries_alone(a, None, Some(false), RETRY_AFTER));
    assert!(!retries_alone(b, Some(b), Some(false), RETRY_AFTER));
    assert!(!retries_alone(a, Some(b), Some(true), RETRY_AFTER));
}
