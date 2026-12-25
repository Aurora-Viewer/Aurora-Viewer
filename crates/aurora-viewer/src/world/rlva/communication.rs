// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsfloaterim.cpp, newview/fsfloaterim.h,
//   newview/llavataractions.cpp, newview/llavataractions.h,
//   newview/llfloaterimsession.cpp, newview/llfloaterimsession.h,
//   newview/llgroupactions.cpp, newview/llgroupactions.h,
//   newview/llimprocessing.cpp, newview/llimprocessing.h,
//   newview/llimview.cpp, newview/llviewermessage.cpp
//     Copyright (C) 2010-2018, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/rlvactions.cpp, newview/rlvactions.h, newview/rlvcommon.cpp
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   newview/rlvhandler.cpp
//     Copyright (c) 2009-2018, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! RLV communication filtering from LLIMProcessing::processNewMessage,
//! LLViewerChatterBoxInvitation::post and LLFloaterIMSession::sendMsg
//! (llimprocessing.cpp, llimview.cpp, llfloaterimsession.cpp, LGPL 2.1).
use super::super::World;
use super::legacy_strings::{Remote, remote};
use aurora_net::{InstantMessage, NetCommand};
use std::borrow::Cow;
use uuid::Uuid;

#[derive(PartialEq, Eq)]
pub(crate) enum Received {
    Original,
    Masked,
}

impl World {
    /// RlvActions::canStartIM: existing resident and group/conference
    /// sessions remain usable, including a session still being initialized.
    /// Unjoined login previews do not grant an existing-session exception.
    pub fn rlva_can_start_im(&self, recipient: Uuid) -> bool {
        self.rlva_allows_im("startim", recipient)
            || (!self.groups.restoring.contains(&recipient)
                && (self.social.has_session(&recipient) || self.groups.sessions.contains_key(&recipient)))
    }

    pub(crate) fn rlva_start_ims(&mut self, recipients: &[Uuid]) -> bool {
        let Some(blocked) = recipients.iter().copied().find(|recipient| !self.rlva_can_start_im(*recipient)) else {
            return true;
        };
        // LLAvatarActions::startIM / startCall / startConference /
        // startAdhocCall and LLGroupActions::startIM / startCall
        // (llavataractions.cpp, llgroupactions.cpp): UISndInvalidOp and
        // RlvUtil::notifyBlocked with blocked_startim, the resident's or the
        // group's link as [RECIPIENT], or blocked_startconf, which is given
        // no [RECIPIENT] and shows it as written.
        self.ui_sounds.push(crate::ui_sound::UiSound::InvalidOp);
        // (one resident is an ordinary conversation or call: startIM, startCall)
        let text = if recipients.len() > 1 {
            aurora_i18n::tr!("rlva-blocked-start-conference").to_owned()
        } else {
            let link = if self.groups.is_member(&blocked) || self.groups.sessions.get(&blocked).is_some_and(|s| s.group) {
                format!("secondlife:///app/group/{blocked}/about")
            } else {
                format!("secondlife:///app/agent/{blocked}/completename")
            };
            aurora_i18n::tr!("rlva-blocked-start-im", recipient = link)
        };
        self.system_notice(text, crate::world::notice_topics::Topic::Warning);
        false
    }

    /// A refusal is an IM_BUSY_AUTO_RESPONSE with the supplied conversation
    /// UUID, not a normal IM, teleport decline or arbitrary permission bypass.
    pub(crate) fn rlva_busy_reply(&mut self, to: Uuid, session: Uuid, message: &str) {
        if self.rlva.enabled() && !to.is_nil() && self.rlva.out.len() < 256 {
            self.rlva.out.push(NetCommand::SendImDialog {
                to,
                dialog: 20,
                id: session,
                message: message.into(),
                bucket: vec![0],
            });
        }
    }

    pub(crate) fn rlva_receive_im(&mut self, message: &mut InstantMessage) -> Received {
        if !self.rlva.enabled() {
            return Received::Original;
        }
        match message.dialog {
            // LLIMProcessing::processNewMessage (llimprocessing.cpp): a null
            // sender is a system message, shown before canReceiveIM is asked
            0 if !message.offline
                && !message.from_agent_id.is_nil()
                && !crate::world::mutes::is_linden(&message.from_name)
                && !self.rlva_allows_im("recvim", message.from_agent_id) =>
            {
                self.rlva_busy_reply(message.from_agent_id, message.session_id, remote(Remote::BlockedReceiveIm));
                message.message = aurora_i18n::tr!("rlva-im-blocked-receive").into();
                Received::Masked
            }
            // IM_SESSION_SEND in processNewMessage does not filter existing
            // sessions. The invitation handler separately checks group UUIDs
            // and censors a conference's initiating message.
            _ => Received::Original,
        }
    }

    pub(crate) fn rlva_can_send_session(&self, id: Uuid) -> bool {
        if !self.rlva.enabled() || (!self.rlva.has("sendim") && self.rlva.rules_for("sendimto", Uuid::nil()).next().is_none()) {
            return true;
        }
        if self.groups.is_member(&id) || self.groups.sessions.get(&id).is_some_and(|session| session.group) {
            return self.rlva_allows_im("sendim", id);
        }
        self.groups.sessions.get(&id).is_some_and(|session| {
            session
                .participants
                .iter()
                .chain(&session.unconfirmed_invitees)
                .filter(|participant| **participant != self.agent_id)
                .all(|participant| self.rlva_allows_im("sendim", *participant))
        })
    }

    pub(crate) fn rlva_outgoing_im_text<'a>(&self, to: Uuid, session: bool, message: &'a str) -> Cow<'a, str> {
        let allowed = if session {
            self.rlva_can_send_session(to)
        } else {
            self.rlva_allows_im("sendim", to)
        };
        if allowed {
            Cow::Borrowed(message)
        } else {
            Cow::Borrowed(remote(Remote::BlockedSendIm))
        }
    }

    /// The true result authorizes only the replacement text this function
    /// installs, at the user's common send boundary. Never forward the source.
    pub fn rlva_prepare_outgoing_im(&self, command: &mut NetCommand) -> bool {
        let (to, session, message) = match command {
            NetCommand::SendIm { to, message } => (*to, false, message),
            NetCommand::SendImDialog { to, dialog, message, .. } if matches!(*dialog, 0 | 17) => (*to, *dialog == 17, message),
            _ => return false,
        };
        let allowed = if session {
            self.rlva_can_send_session(to)
        } else {
            self.rlva_allows_im("sendim", to)
        };
        if !allowed {
            *message = remote(Remote::BlockedSendIm).into();
        }
        !allowed
    }

    /// An IM whose text was settled when it was written: it leaves as it is,
    /// once. The Legacy Viewer sends these past every RLVa check: the lines
    /// FSFloaterIM::sendMsg queued for a session not started yet
    /// (mQueuedMsgsForInit, fsfloaterim.cpp, sent by
    /// sessionInitReplyReceived as they were decided), and send_simple_im's
    /// automatic answers (llviewermessage.cpp).
    pub(crate) fn rlva_send_as_decided(&mut self, to: Uuid, dialog: u8, message: &str) {
        if self.rlva.enabled() && self.rlva.im.decided.len() < 256 {
            self.rlva.im.decided.push((to, dialog, message.to_owned()));
        }
    }

    /// `command` is one `rlva_send_as_decided` settled: it is no longer.
    pub(crate) fn rlva_take_decided(&mut self, command: &NetCommand) -> bool {
        let NetCommand::SendImDialog { to, dialog, message, .. } = command else {
            return false;
        };
        let decided = &mut self.rlva.im.decided;
        match decided.iter().position(|(t, d, m)| t == to && d == dialog && m == message) {
            Some(at) => {
                decided.remove(at);
                true
            }
            None => false,
        }
    }

    /// send_lures (llviewermessage.cpp): a teleport offer to anyone we may not
    /// start or send an IM to goes with the generic hidden text instead of
    /// the invitation and our SLURL. The offer itself still goes. So does a
    /// teleport request (LLAvatarActions::teleport_request_callback,
    /// llavataractions.cpp), its message hidden the same way.
    pub(crate) fn rlva_filter_lure(&self, command: &mut NetCommand) {
        if !self.rlva.enabled() {
            return;
        }
        let blocked = |id: &Uuid| !self.rlva_can_start_im(*id) || !self.rlva_allows_im("sendim", *id);
        match command {
            NetCommand::OfferTeleport { to, message } if to.iter().any(blocked) => {
                *message = remote(Remote::HiddenGeneric).into();
            }
            NetCommand::SendImDialog {
                to,
                dialog: super::super::notifications::im::TELEPORT_REQUEST,
                message,
                ..
            } if blocked(to) => {
                *message = remote(Remote::HiddenGeneric).into();
            }
            _ => {}
        }
    }

    /// LLIMProcessing::processNewMessage (llimprocessing.cpp): an offer or
    /// a request is censored under @recvim from its sender or @showloc; a
    /// god's lure (IM_GODLIKE_LURE_USER) never is.
    pub(crate) fn rlva_teleport_message(&self, message: &str, sender: Uuid, godlike: bool) -> String {
        if !godlike && (!self.rlva_allows_im("recvim", sender) || self.rlva.has("showloc")) {
            aurora_i18n::tr!("rlva-hidden-generic").into()
        } else {
            message.replace('\r', "")
        }
    }

    pub(crate) fn rlva_teleport_dnd(&mut self, sender: Uuid) {
        if self.status.dnd
            && let Some(text) = self.dnd_response_to(&sender)
        {
            self.auto_im(sender, Uuid::nil(), &text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::rlva::Boundary;
    use aurora_net::{ChatMessage, ChatSourceType, ChatType, NetEvent, SessionInvite};
    const PERSON: Uuid = Uuid::from_u128(0x726c766170657273);
    const ISSUER: Uuid = Uuid::from_u128(0x726c766169737375);
    const SESSION: Uuid = Uuid::from_u128(0x726c766173657373);

    fn world() -> World {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(99);
        world.rlva.configure(true);
        world
    }
    fn restrict(world: &mut World, message: &str) {
        world.apply(NetEvent::Chat(ChatMessage {
            from_name: "Controller".into(),
            source_id: ISSUER,
            owner_id: world.agent_id,
            source_type: ChatSourceType::Object,
            chat_type: ChatType::OwnerSay,
            region: None,
            position: glam::Vec3::ZERO,
            message: message.into(),
        }));
    }
    fn im(world: &World, dialog: u8) -> InstantMessage {
        InstantMessage {
            from_agent_id: PERSON,
            from_name: "Test Resident".into(),
            to_agent_id: world.agent_id,
            dialog,
            session_id: SESSION,
            message: "Private payload".into(),
            offline: false,
            from_group: false,
            binary_bucket: vec![],
            timestamp: 0,
        }
    }
    fn last(world: &World, session: Uuid) -> &str {
        &world
            .social
            .ims
            .iter()
            .find(|im| im.other == session)
            .unwrap()
            .lines
            .back()
            .unwrap()
            .text
    }

    #[test]
    fn rlva_received_im_masks_local_content_and_sends_the_native_busy_reply_in_the_same_session() {
        let mut world = world();
        restrict(&mut world, "@recvim=n,sendim=n");
        world.apply(NetEvent::InstantMessage(im(&world, 0)));
        assert_eq!(last(&world, PERSON), aurora_i18n::tr!("rlva-im-blocked-receive"));
        assert!(
            matches!(&world.rlva.out[..], [NetCommand::SendImDialog { to: PERSON, dialog: 20, id: SESSION, message, bucket }] if message == remote(Remote::BlockedReceiveIm) && bucket == &[0])
        );
        world.rlva.out.clear();
        let mut offline = im(&world, 0);
        offline.offline = true;
        world.apply(NetEvent::InstantMessage(offline));
        assert!(last(&world, PERSON).contains("Private payload") && world.rlva.out.is_empty());
        let mut staff = im(&world, 0);
        staff.from_name = "Test Linden".into();
        world.apply(NetEvent::InstantMessage(staff));
        assert_eq!(last(&world, PERSON), "Private payload");
        assert!(world.rlva.out.is_empty());
        let mut typing = im(&world, 41);
        typing.message.clear();
        world.apply(NetEvent::InstantMessage(typing));
        assert!(
            world.social.is_typing(&PERSON),
            "typing notices are distinct from restricted message content"
        );
    }

    #[test]
    fn rlva_outgoing_im_substitutes_both_the_local_line_and_wire_text_without_releasing_a_lock() {
        let mut world = world();
        restrict(&mut world, "@sendim=n");
        world.own_im(PERSON, "Do not disclose");
        assert_eq!(last(&world, PERSON), remote(Remote::BlockedSendIm));
        let mut command = NetCommand::SendIm {
            to: PERSON,
            message: "Do not disclose".into(),
        };
        assert!(world.rlva_prepare_outgoing_im(&mut command));
        assert!(matches!(&command, NetCommand::SendIm { message, .. } if message == remote(Remote::BlockedSendIm)));
        assert!(
            !world.rlva_allows_command(&command, Uuid::nil()),
            "the narrow replacement route never grants general send permission"
        );
        restrict(&mut world, &format!("@sendim:{PERSON}=n"));
        let mut permitted = NetCommand::SendIm {
            to: PERSON,
            message: "Permitted".into(),
        };
        assert!(!world.rlva_prepare_outgoing_im(&mut permitted));
        assert!(world.rlva_allows_command(&permitted, Uuid::nil()));
        assert!(world.rlva_allows_command(
            &NetCommand::SendImDialog {
                to: PERSON,
                dialog: 41,
                id: SESSION,
                message: String::new(),
                bucket: vec![]
            },
            Uuid::nil()
        ));
    }

    #[test]
    fn rlva_never_filters_conference_text_queued_before_the_start_reply() {
        let other = Uuid::from_u128(77);
        let unexpected = Uuid::from_u128(78);
        for when in ["before typing", "at ack", "on new participant", "at dispatch"] {
            let mut w = world();
            w.start_text_conference(vec![PERSON, other]);
            let temp = w.social.focus_im.unwrap();
            if when == "before typing" {
                restrict(&mut w, &format!("@sendimto:{other}=n"));
            }
            w.send_session_im(temp, "private draft");
            assert!(
                !w.groups
                    .out
                    .iter()
                    .any(|cmd| matches!(cmd, NetCommand::SendImDialog { dialog: 17, .. }))
            );
            if when == "before typing" {
                restrict(&mut w, &format!("@sendimto:{other}=y"));
            } else if when == "at ack" {
                restrict(&mut w, &format!("@sendimto:{other}=n"));
            } else if when == "on new participant" {
                restrict(&mut w, &format!("@sendimto:{unexpected}=n"));
            }
            w.apply(NetEvent::SessionStarted {
                temp_session: temp,
                session: SESSION,
                success: true,
                error: String::new(),
                agents: vec![aurora_net::SessionAgent {
                    agent: unexpected,
                    present: Some(true),
                    moderator: None,
                    text_muted: None,
                    entered: false,
                }],
            });
            if when == "at dispatch" {
                restrict(&mut w, &format!("@sendimto:{other}=n"));
            }
            let mut delivered = w
                .groups
                .take_commands()
                .into_iter()
                .filter(|cmd| matches!(cmd, NetCommand::SendImDialog { dialog: 17, .. }));
            let mut command = delivered.next().unwrap();
            // FSFloaterIM::sendMsg decides the text when the line is queued,
            // against a speaker list still empty before init (even with an
            // invitee already refused); sessionInitReplyReceived sends it
            // with no check again
            assert_eq!(w.rlva_send_boundary(&mut command, Uuid::nil()), Boundary::Send, "{when}");
            assert!(
                matches!(&command, NetCommand::SendImDialog { to, id, message, .. } if *to == SESSION && *id == SESSION && message == "private draft"),
                "{when}: {command:?}"
            );
            assert!(delivered.next().is_none());
        }
    }

    #[test]
    fn rlva_conference_messages_check_the_sender_on_receive_and_every_participant_on_send() {
        let mut world = world();
        restrict(&mut world, "@recvim=n,sendim=n");
        world.apply(NetEvent::SessionInvite(SessionInvite {
            session: SESSION,
            from: PERSON,
            from_name: "Test Resident".into(),
            message: "First private payload".into(),
            session_name: "Test conference".into(),
            offline: false,
            timestamp: 0,
        }));
        assert_eq!(last(&world, SESSION), aurora_i18n::tr!("rlva-im-blocked-receive"));
        assert!(world.groups.sessions.get(&SESSION).unwrap().participants.contains(&PERSON));
        assert!(!world.rlva_can_send_session(SESSION));
        // Existing session traffic is not filtered again by IM_SESSION_SEND.
        world.apply(NetEvent::InstantMessage(im(&world, 17)));
        assert_eq!(last(&world, SESSION), "Private payload");
        restrict(&mut world, &format!("@sendim:{PERSON}=n,recvim:{PERSON}=n"));
        assert!(world.rlva_can_send_session(SESSION));
        world.apply(NetEvent::InstantMessage(im(&world, 17)));
        assert_eq!(last(&world, SESSION), "Private payload");
        world
            .groups
            .sessions
            .get_mut(&SESSION)
            .unwrap()
            .participants
            .insert(Uuid::from_u128(123));
        assert!(!world.rlva_can_send_session(SESSION));
        world.send_session_im(SESSION, "Do not disclose");
        assert_eq!(last(&world, SESSION), remote(Remote::BlockedSendIm));
        assert!(
            matches!(world.groups.out.last(), Some(NetCommand::SendImDialog { dialog: 17, message, .. }) if message == remote(Remote::BlockedSendIm))
        );
        let group = Uuid::from_u128(55);
        world.groups.groups.push(aurora_net::GroupMembership {
            id: group,
            name: "Test group".into(),
            insignia: Uuid::nil(),
            powers: 0,
            accept_notices: false,
            list_in_profile: false,
            contribution: 0,
        });
        world.apply(NetEvent::SessionInvite(SessionInvite {
            session: group,
            from: PERSON,
            from_name: "Test Resident".into(),
            message: "Hidden group text".into(),
            session_name: "Test group".into(),
            offline: false,
            timestamp: 0,
        }));
        assert!(
            !world.groups.sessions.contains_key(&group),
            "a sender exception does not authorize a group invitation"
        );
    }

    #[test]
    fn rlva_refused_teleport_offers_reply_busy_and_allowed_invitation_text_obeys_receive_and_location_privacy() {
        let mut world = world();
        restrict(&mut world, "@tplure=n,tprequest=n");
        world.apply(NetEvent::InstantMessage(im(&world, 22)));
        world.apply(NetEvent::InstantMessage(im(&world, 26)));
        assert!(world.teleport_invites.list.is_empty());
        assert_eq!(world.rlva.out.len(), 2);
        assert!(world.rlva.out.iter().all(|command| matches!(command, NetCommand::SendImDialog { dialog: 20, id, message, .. } if id.is_nil() && message == remote(Remote::BlockedTeleport))));
        assert!(
            world.teleport_invites.take_commands().is_empty(),
            "RLVa refusal is not a native user decline"
        );
        restrict(&mut world, "@clear,recvim=n");
        world.apply(NetEvent::InstantMessage(im(&world, 22)));
        assert_eq!(
            world.teleport_invites.list.last().unwrap().message,
            aurora_i18n::tr!("rlva-hidden-generic")
        );
        restrict(&mut world, "@clear,showloc=n");
        world.apply(NetEvent::InstantMessage(im(&world, 26)));
        assert_eq!(
            world.teleport_invites.list.last().unwrap().message,
            aurora_i18n::tr!("rlva-hidden-generic")
        );
        world.rlva.configure(false);
        world.apply(NetEvent::InstantMessage(im(&world, 26)));
        assert_eq!(world.teleport_invites.list.last().unwrap().message, "Private payload");
    }

    #[test]
    fn reply_by_text_checks_startim_before_reopening_a_closed_session() {
        let mut world = world();
        world.calls.voice_enabled = true;
        let invite = aurora_net::VoiceInvite {
            session: SESSION,
            session_name: String::new(),
            from: PERSON,
            from_name: "Resident".into(),
            p2p: true,
            voice: Default::default(),
        };
        world.apply(NetEvent::VoiceInvite(invite));
        assert!(world.social.has_session(&PERSON), "the incoming invitation was shown");
        world.leave_session(PERSON);
        restrict(&mut world, "@startim=n");
        world.answer_call_invite(SESSION, crate::world::calls::InviteAnswer::Text);
        assert!(!world.social.has_session(&PERSON));
        assert!(world.social.focus_im.is_none());
        assert!(world.calls.invites.is_empty(), "the response still dismisses the invitation");
    }

    #[test]
    fn rlva_startim_checks_all_conference_members_and_group_ids_before_changing_an_existing_call() {
        let mut world = world();
        let other = Uuid::from_u128(123);
        let group = Uuid::from_u128(55);
        world.groups.groups.push(aurora_net::GroupMembership {
            id: group,
            name: "Test group".into(),
            insignia: Uuid::nil(),
            powers: 0,
            accept_notices: false,
            list_in_profile: false,
            contribution: 0,
        });
        restrict(&mut world, "@startim=n");
        world.start_text_conference(vec![PERSON]);
        world.start_group_chat(group, false);
        world.start_call(PERSON);
        assert!(world.social.ims.is_empty() && world.groups.sessions.is_empty() && world.groups.out.is_empty());
        assert!(world.calls.active.is_none());
        restrict(&mut world, &format!("@startim:{PERSON}=n"));
        world.start_call(PERSON);
        assert!(world.calls.active.as_ref().unwrap().p2p());
        world.groups.out.clear();
        world.start_conference(vec![PERSON, other]);
        world.start_text_conference(vec![PERSON, other]);
        world.start_call(group);
        assert_eq!(world.calls.active.as_ref().unwrap().conversation(), PERSON);
        assert!(world.calls.conferences.is_empty() && world.groups.out.is_empty());
        restrict(
            &mut world,
            &format!("@startim:{PERSON}=y,startimto:{PERSON}=n,startim:{other}=n,startim:{group}=n"),
        );
        assert!(world.rlva_can_start_im(PERSON), "a real open session overrides startimto too");
        world.start_text_conference(vec![PERSON, other]);
        assert_eq!(world.calls.conferences.len(), 1);
        world.start_group_chat(group, false);
        restrict(&mut world, &format!("@startim:{group}=y,startimto:{group}=n"));
        world.groups.out.clear();
        world.start_call(group);
        assert_eq!(
            world.calls.active.as_ref().unwrap().kind,
            super::super::super::calls::CallKind::Group
        );
        assert!(world.rlva_can_start_im(group), "a group being initialized is already open");
    }

    #[test]
    fn rlva_autoresponses_do_not_disclose_custom_text_for_blocked_or_staff_messages() {
        let mut world = world();
        world.status.cfg.autorespond = true;
        world.status.cfg.autorespond_text = "Personal automatic response".into();
        restrict(&mut world, "@recvim=n");
        let mut staff = im(&world, 0);
        staff.from_name = "Test Linden".into();
        world.apply(NetEvent::InstantMessage(staff));
        assert_eq!(last(&world, PERSON), "Private payload");
        assert!(world.groups.out.is_empty() && world.rlva.out.is_empty());
        world.leave_session(PERSON);
        world.apply(NetEvent::InstantMessage(im(&world, 0)));
        assert_eq!(last(&world, PERSON), aurora_i18n::tr!("rlva-im-blocked-receive"));
        assert!(world.groups.out.is_empty());
    }

    #[test]
    fn rlva_teleport_offer_hides_its_message_when_a_recipient_is_im_blocked() {
        let mut world = world();
        let other = Uuid::from_u128(123);
        let offer = |to: Vec<Uuid>| NetCommand::OfferTeleport {
            to,
            message: "Join me\r\nsecondlife://Region/1/2/3".into(),
        };
        let text = |command: NetCommand| match command {
            NetCommand::OfferTeleport { message, .. } => message,
            _ => unreachable!(),
        };
        let filtered = |world: &World, to: Vec<Uuid>| {
            let mut command = offer(to);
            world.rlva_filter_lure(&mut command);
            text(command)
        };
        let hidden = remote(Remote::HiddenGeneric);
        assert_eq!(filtered(&world, vec![PERSON, other]), text(offer(vec![])));
        restrict(&mut world, &format!("@startim=n,startim:{PERSON}=n"));
        assert_eq!(filtered(&world, vec![PERSON]), text(offer(vec![])));
        assert_eq!(filtered(&world, vec![PERSON, other]), hidden, "one blocked recipient is enough");
        restrict(&mut world, &format!("@clear,sendimto:{PERSON}=n"));
        assert_eq!(filtered(&world, vec![PERSON]), hidden);
        world.rlva.configure(false);
        assert_eq!(filtered(&world, vec![PERSON]), text(offer(vec![])));
    }

    #[test]
    fn rlva_sendchat_hides_public_chat_dialogs_and_refuses_their_answers() {
        let mut world = world();
        let dialog = |channel, n: u128| NetEvent::ScriptDialog {
            sender: "127.0.0.1:13000".parse().unwrap(),
            object_id: Uuid::from_u128(0x6469_0000 + n),
            object_name: "Dialog object".into(),
            owner_name: "Test Resident".into(),
            owner_id: Uuid::nil(),
            message: "Choose".into(),
            channel,
            buttons: vec!["Yes".into()],
        };
        let reply = |channel| NetCommand::ScriptDialogReply {
            sender: None,
            object_id: ISSUER,
            channel,
            index: 0,
            label: "Yes".into(),
        };
        restrict(&mut world, "@sendchat=n");
        let shown = world.notifications.list.len();
        world.apply(dialog(0, 1));
        assert_eq!(world.notifications.list.len(), shown, "not shown at all");
        assert_eq!(world.chat.back().unwrap().text, aurora_i18n::tr!("rlva-blocked-script-dialog"));
        assert!(!world.rlva_allows_command(&reply(0), Uuid::nil()));
        world.apply(dialog(-7, 2));
        assert_eq!(world.notifications.list.len(), shown + 1, "other channels are not public chat");
        assert!(world.rlva_allows_command(&reply(-7), Uuid::nil()));
        restrict(&mut world, "@clear");
        world.apply(dialog(0, 3));
        assert_eq!(world.notifications.list.len(), shown + 2);
        assert!(world.rlva_allows_command(&reply(0), Uuid::nil()));
    }

    #[test]
    fn rlva_forced_teleport_acceptance_overrides_status_rejection_but_still_obeys_locks_and_reports_dnd() {
        use crate::world::teleport_invites::Answer;
        let mut world = world();
        world.status.cfg.reject_teleports = true;
        world.status.dnd = true;
        restrict(&mut world, "@accepttp=n,accepttprequest=n");
        world.apply(NetEvent::InstantMessage(im(&world, 22)));
        assert_eq!(world.teleport_invites.list.last().unwrap().answer, Answer::Accepted);
        assert!(matches!(
            world.teleport_invites.take_commands().as_slice(),
            [NetCommand::AcceptLure { godlike: false, .. }]
        ));
        assert_eq!(world.groups.out.len(), 1);
        assert!(
            matches!(&world.groups.out[0], NetCommand::SendImDialog { dialog: 20, message, .. } if message == &world.status.cfg.dnd_text)
        );
        world.groups.out.clear();
        world.apply(NetEvent::InstantMessage(im(&world, 26)));
        assert_eq!(world.teleport_invites.list.last().unwrap().answer, Answer::Accepted);
        assert!(matches!(
            world.teleport_invites.take_commands().as_slice(),
            [NetCommand::OfferTeleport { .. }]
        ));
        restrict(&mut world, "@tplure=n,tprequest=n");
        let count = world.teleport_invites.list.len();
        world.apply(NetEvent::InstantMessage(im(&world, 22)));
        world.apply(NetEvent::InstantMessage(im(&world, 26)));
        assert_eq!(world.teleport_invites.list.len(), count);
        assert_eq!(world.rlva.out.len(), 2);
        assert!(world.teleport_invites.take_commands().is_empty());
    }

    /// LLAvatarActions::teleport_request_callback (llavataractions.cpp): a
    /// teleport request to a resident we may not start or send an IM to
    /// keeps going, its message hidden.
    #[test]
    fn rlva_teleport_request_message_is_hidden_from_an_im_blocked_resident() {
        let mut world = world();
        let filtered = |world: &World| {
            let mut command = NetCommand::SendImDialog {
                to: PERSON,
                dialog: crate::world::notifications::im::TELEPORT_REQUEST,
                id: Uuid::nil(),
                message: "Let me in".into(),
                bucket: vec![],
            };
            world.rlva_filter_lure(&mut command);
            match command {
                NetCommand::SendImDialog { message, .. } => message,
                _ => unreachable!(),
            }
        };
        assert_eq!(filtered(&world), "Let me in");
        restrict(&mut world, "@sendim=n");
        assert_eq!(filtered(&world), remote(Remote::HiddenGeneric));
        restrict(&mut world, "@clear,startim=n");
        assert_eq!(filtered(&world), remote(Remote::HiddenGeneric));
        world.own_im(PERSON, "hello");
        assert_eq!(filtered(&world), "Let me in", "an open conversation lets @startim through");
    }

    /// FSFloaterIM::addP2PSessionParticipants (fsfloaterim.cpp) closes the
    /// conversation before LLAvatarActions::startConference checks
    /// canStartIM: the open conversation no longer excepts the resident,
    /// and a refused conference leaves it closed.
    #[test]
    fn rlva_refused_conversion_to_a_conference_leaves_the_conversation_closed() {
        let mut world = world();
        let other = Uuid::from_u128(123);
        world.own_im(PERSON, "hello");
        restrict(&mut world, &format!("@startim=n,startim:{other}=n"));
        assert!(world.rlva_can_start_im(PERSON), "open for now");
        world.convert_to_conference(PERSON, vec![other]);
        assert!(!world.social.has_session(&PERSON));
        assert!(world.calls.conferences.is_empty());
        assert_eq!(world.chat.back().unwrap().text, aurora_i18n::tr!("rlva-blocked-start-conference"));
    }

    /// LLIMProcessing::processNewMessage (llimprocessing.cpp): an IM with a
    /// null sender is a system message, never masked by @recvim.
    #[test]
    fn rlva_recvim_leaves_system_messages_alone() {
        let mut world = world();
        restrict(&mut world, "@recvim=n");
        let mut system = im(&world, 0);
        system.from_agent_id = Uuid::nil();
        system.from_name = "Second Life".into();
        assert!(matches!(world.rlva_receive_im(&mut system), Received::Original));
        assert_eq!(system.message, "Private payload");
        assert!(world.rlva.out.is_empty(), "no busy reply either");
    }

    /// LLAvatarActions::startIM / startConference and LLGroupActions::
    /// startIM: blocked_startim with the resident's or group's link, or
    /// blocked_startconf as written.
    #[test]
    fn rlva_startim_refusal_names_the_resident_the_group_or_the_conference() {
        let mut world = world();
        let other = Uuid::from_u128(123);
        let group = Uuid::from_u128(55);
        world.groups.groups.push(aurora_net::GroupMembership {
            id: group,
            name: "Test group".into(),
            insignia: Uuid::nil(),
            powers: 0,
            accept_notices: false,
            list_in_profile: false,
            contribution: 0,
        });
        restrict(&mut world, "@startim=n");
        assert!(!world.rlva_start_ims(&[PERSON]));
        let resident = format!("secondlife:///app/agent/{PERSON}/completename");
        assert_eq!(
            world.chat.back().unwrap().text,
            aurora_i18n::tr!("rlva-blocked-start-im", recipient = resident)
        );
        assert!(!world.rlva_start_ims(&[group]));
        let link = format!("secondlife:///app/group/{group}/about");
        assert_eq!(
            world.chat.back().unwrap().text,
            aurora_i18n::tr!("rlva-blocked-start-im", recipient = link)
        );
        assert!(!world.rlva_start_ims(&[PERSON, other]));
        assert_eq!(world.chat.back().unwrap().text, aurora_i18n::tr!("rlva-blocked-start-conference"));
    }

    /// callback_script_dialog (llviewermessage.cpp): under @sendchat the
    /// answer of a channel 0 dialog is dropped with no notice.
    #[test]
    fn rlva_sendchat_drops_a_channel_zero_dialog_answer_silently() {
        let mut world = world();
        let reply = |channel| NetCommand::ScriptDialogReply {
            sender: None,
            object_id: ISSUER,
            channel,
            index: 0,
            label: "Yes".into(),
        };
        restrict(&mut world, "@sendchat=n");
        assert_eq!(world.rlva_send_boundary(&mut reply(0), Uuid::nil()), Boundary::Dropped);
        assert_eq!(world.rlva_send_boundary(&mut reply(-7), Uuid::nil()), Boundary::Send);
        restrict(&mut world, "@clear");
        assert_eq!(world.rlva_send_boundary(&mut reply(0), Uuid::nil()), Boundary::Send);
    }
}
