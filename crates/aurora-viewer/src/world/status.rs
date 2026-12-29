// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/lggcontactsets.cpp, newview/lggcontactsets.h
//     Copyright (C) 2011 Greg Hendrickson (LordGregGreg Back)
//     originally LGPL 2.1 or later
//   newview/llagent.cpp, newview/llagent.h, llcharacter/llanimationstates.cpp,
//   newview/llappviewer.cpp, newview/llappviewer.h,
//   newview/llavatarpropertiesprocessor.cpp,
//   newview/llavatarpropertiesprocessor.h, newview/llimprocessing.cpp,
//   newview/llimprocessing.h, newview/llimview.cpp,
//   newview/llviewercontrol.cpp, newview/llviewermessage.cpp
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Arrehn Oberlander (FS:AO, quit or sit when away,
//     invisible status), Ansariel Hiller (FS:Ansariel, sit on away fix,
//     global online status, one auto reply per conversation, empty auto
//     replies not sent), PanteraPolnocy
//     (FS:PP, teleport and friendship requests refused, away autoresponse,
//     friends' offers kept, ad-hoc chats ignored) and Tonya Souther (FS:TS,
//     separate autoresponses)
//   newview/rlvhandler.cpp
//     Copyright (c) 2009-2018, Kitty Barnett
//     originally LGPL 2.1
//   newview/skins/default/xui/en/strings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Online status and automatic responses, after Firestorm (originally LGPL 2.1):
//! Communicate > Online status (away, do not disturb, autorespond to
//! everyone / to non-friends, reject teleports, group invitations and
//! friendship requests) and Preferences > Privacy > Autoresponse
//! (llimprocessing.cpp, LLIMProcessing::getAutoresponseTextForAvatar,
//! send_rejecting_tp_offers_message, LLAgent::setAFK / setDoNotDisturb).
//! "Invisible" is Firestorm's button of the friends list that hides our
//! online status from every friend (GlobalOnlineStatusToggle,
//! applyGlobalOnlineStatusChange in llviewercontrol.cpp), moved to the
//! status choices at the human's request.

use super::contact_sets::ResponseMode;
use super::notifications::im as d;
use super::social::{Friend, Social, rights};
use super::{ChatKind, ChatLine, Origin, World};
use aurora_llsd::{Llsd, llsd_map};
use aurora_net::{InstantMessage, NetCommand, control};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};
use uuid::Uuid;

/// The "Invisible" status of the account, kept between sessions like
/// Firestorm's per-account GlobalOnlineStatusToggle.
pub const INVISIBLE_FILE: &str = "invisible.xml";

/// IM_DO_NOT_DISTURB_AUTO_RESPONSE.
pub const AUTO_RESPONSE: u8 = 20;
/// ANIM_AGENT_AWAY / ANIM_AGENT_DO_NOT_DISTURB (llanimationstates.cpp).
pub const ANIM_AWAY: Uuid = Uuid::from_u128(0xfd037134_85d4_f241_72c6_4f42164fedee);
pub const ANIM_DO_NOT_DISTURB: Uuid = Uuid::from_u128(0xefcf670c_2d18_8128_973a_034ebc806b67);

/// Modes of the "Online status" menu. Away and do not disturb last
/// for the session; the others are kept like Firestorm's per-account
/// settings (in `AutoResponse`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StatusModes {
    pub away: bool,
    pub dnd: bool,
    /// Our online status is hidden from every friend.
    pub invisible: bool,
    pub autorespond: bool,
    pub autorespond_nonfriends: bool,
    pub reject_teleports: bool,
    pub reject_group_invites: bool,
    pub reject_friendship: bool,
    /// Ad hoc conferences: FSIgnoreAdHocSessions, FSReportIgnoredAdHocSession,
    /// FSDontIgnoreAdHocFromFriends.
    pub ignore_adhoc: bool,
    pub report_ignored_adhoc: bool,
    pub adhoc_from_friends: bool,
}

/// Texts and options (DoNotDisturbModeResponse, FSAutorespondModeResponse...).
/// Most are per account, like the Legacy Viewer's; which ones and where they
/// are kept: settings/autoresponse_account.rs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoResponse {
    pub autorespond: bool,
    pub autorespond_nonfriends: bool,
    pub reject_teleports: bool,
    pub reject_group_invites: bool,
    pub reject_friendship: bool,
    pub ignore_adhoc: bool,
    pub report_ignored_adhoc: bool,
    pub adhoc_from_friends: bool,
    /// Do not disturb answers with its text (on). None of the reference
    /// viewers has this switch: there, the text has to be deleted, and typed
    /// again later.
    pub send_dnd: bool,
    pub dnd_text: String,
    pub autorespond_text: String,
    pub nonfriends_text: String,
    /// FSSendAwayAvatarResponse.
    pub send_away: bool,
    pub away_text: String,
    /// FSSendMutedAvatarResponse: answer blocked residents' IMs.
    pub send_muted: bool,
    pub muted_text: String,
    pub reject_teleports_text: String,
    /// FSDontRejectTeleportOffersFromFriends.
    pub dont_reject_friends_teleports: bool,
    pub reject_friendship_text: String,
    /// AFKTimeout in minutes (0 = never away automatically).
    pub away_after_minutes: u32,
    /// AvatarSitOnAway: sit on the ground when going away (off).
    pub sit_when_away: bool,
    /// QuitAfterSecondsOfAFK in minutes: quit the viewer after being away
    /// this long (0 = never, the default).
    pub quit_after_away_minutes: u32,
    /// "Only friends and groups can call or IM me" (VoiceCallsFriendsOnly,
    /// per account, off).
    pub friends_only: bool,
}

/// A response text with nothing to say: it is never sent. Firestorm's
/// LLIMProcessing::sendAutoresponseTextForAvatar (indra/newview/
/// llimprocessing.cpp) stops at an empty text for the modes; the Second Life
/// viewer and Alchemy send it, an empty message that tells its reader nothing.
/// Visible difference: here it holds for every automatic response (refused
/// offers and blocked residents too), and for spaces alone.
pub(super) fn is_blank(text: &str) -> bool {
    text.trim().is_empty()
}

impl Default for AutoResponse {
    fn default() -> Self {
        // The Legacy Viewer's defaults (strings.xml) without their [APP_NAME]: a
        // text sent to other residents names no software unless its user wrote
        // it there (Linden Lab's policy on third-party viewers, 2.j)
        AutoResponse {
            autorespond: false,
            autorespond_nonfriends: false,
            reject_teleports: false,
            reject_group_invites: false,
            reject_friendship: false,
            ignore_adhoc: false,
            report_ignored_adhoc: false,
            adhoc_from_friends: false,
            send_dnd: true,
            dnd_text: aurora_i18n::tr!("world-status-this-resident-has-enabled-do-not-disturb-and-will").into(),
            autorespond_text: aurora_i18n::tr!("world-status-auto-reply-mode").into(),
            nonfriends_text: aurora_i18n::tr!("world-status-auto-reply-mode").into(),
            send_away: false,
            away_text: aurora_i18n::tr!("world-status-the-resident-you-messaged-is-away-your-message-will").into(),
            send_muted: false,
            muted_text: aurora_i18n::tr!("world-status-the-resident-you-messaged-has-blocked-all-messages-from").into(),
            reject_teleports_text: aurora_i18n::tr!("world-status-auto-reply-rejects-teleports").into(),
            dont_reject_friends_teleports: false,
            reject_friendship_text: aurora_i18n::tr!("world-status-auto-reply-rejects-friendship").into(),
            away_after_minutes: 0,
            sit_when_away: false,
            quit_after_away_minutes: 0,
            friends_only: false,
        }
    }
}

/// "Invisible": no friend sees us online. The right lives on the server,
/// one friend at a time (GrantUserRights); unlike Firestorm, which gives it
/// back to every friend, the friends who had it are remembered, so that
/// leaving the status restores exactly what it took.
#[derive(Debug, Default)]
pub struct Invisible {
    pub on: bool,
    /// Friends who saw us online when the status was set.
    restore: Vec<Uuid>,
    /// After leaving the status: the friends given the right back whose
    /// grant the server has not confirmed yet. Kept on disk so that a crash,
    /// a lost connection or a logout before the answers does not leave them
    /// hidden for good: the next login gives the right back to those the
    /// buddy list still shows hidden. Empty while the status is on.
    give_back: Vec<Uuid>,
    /// Since when a confirmed give-back has left `give_back` without the
    /// file being written: one write per GIVE_BACK_SAVE_DELAY at most, not
    /// one per friend as the server's answers arrive.
    confirmed_unsaved: Option<Instant>,
    path: Option<PathBuf>,
}

/// How long confirmed give-backs wait to be written together. Writing them
/// late is harmless: a friend still listed at the next login whom the buddy
/// list shows online again is dropped without a grant.
const GIVE_BACK_SAVE_DELAY: Duration = Duration::from_secs(1);

impl Invisible {
    /// The status the account was left in, kept until it is left like the
    /// Legacy Viewer's per-account GlobalOnlineStatusToggle, whatever the
    /// buddy list of the login says: `Status::resume_invisible` hides again
    /// the remembered friends it still shows us to. (The status used to be
    /// dropped as soon as one of them saw us online, which left all the
    /// others hidden under "Available".)
    pub fn load(path: PathBuf) -> Invisible {
        let saved = std::fs::read(&path).ok().and_then(|b| aurora_llsd::from_xml(&b).ok());
        let ids = |key: &str| -> Vec<Uuid> {
            saved
                .as_ref()
                .map(|v| v[key].as_array().iter().map(Llsd::as_uuid).filter(|id| !id.is_nil()).collect())
                .unwrap_or_default()
        };
        let (restore, give_back) = (ids("restore"), ids("give_back"));
        let on = saved.as_ref().is_some_and(|v| v["invisible"].as_bool());
        // the status on wins: nothing is given back while it is
        Invisible {
            on,
            restore: if on { restore } else { Vec::new() },
            give_back: if on { Vec::new() } else { give_back },
            confirmed_unsaved: None,
            path: Some(path),
        }
    }

    fn save(&mut self) {
        self.confirmed_unsaved = None;
        let Some(path) = &self.path else {
            return;
        };
        let list = |ids: &[Uuid]| -> Vec<Llsd> { ids.iter().copied().map(Llsd::from).collect() };
        let state = llsd_map! {
            "invisible" => self.on,
            "restore" => list(&self.restore),
            "give_back" => list(&self.give_back),
        };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(path, aurora_llsd::to_xml(&state)) {
            log::warn!("invisible status not saved ({e}): {}", path.display());
        }
    }
}

/// The friend may see us online.
fn sees_us(f: &Friend) -> bool {
    f.rights_given & rights::ONLINE_STATUS != 0
}

/// The right to see us online, taken from or given back to one friend
/// (LLAvatarPropertiesProcessor::sendFriendRights): the other rights stay
/// as they are, as in applyGlobalOnlineStatusChange. True when it changed.
fn show_online_to(social: &mut Social, out: &mut Vec<NetCommand>, friend: Uuid, visible: bool) -> bool {
    let Some(f) = social.friends.iter_mut().find(|f| f.id == friend) else {
        return false;
    };
    let given = if visible {
        f.rights_given | rights::ONLINE_STATUS
    } else {
        f.rights_given & !rights::ONLINE_STATUS
    };
    let changed = given != f.rights_given;
    if changed {
        f.rights_given = given;
        out.push(NetCommand::GrantUserRights { friend, rights: given });
    }
    changed
}

/// Runtime status.
#[derive(Debug, Default)]
pub struct Status {
    pub away: bool,
    /// When away started (LLAgent's gAwayTimer), for the quit after a long
    /// time away.
    pub away_since: Option<Instant>,
    /// We sat down because we went away (LLAgent::mIsAfkSitting): coming
    /// back stands us up again.
    afk_sitting: bool,
    pub dnd: bool,
    pub invisible: Invisible,
    /// Copy of the settings (refreshed by the app).
    pub cfg: AutoResponse,
}

impl Status {
    pub fn modes(&self) -> StatusModes {
        StatusModes {
            away: self.away,
            dnd: self.dnd,
            invisible: self.invisible.on,
            autorespond: self.cfg.autorespond,
            autorespond_nonfriends: self.cfg.autorespond_nonfriends,
            reject_teleports: self.cfg.reject_teleports,
            reject_group_invites: self.cfg.reject_group_invites,
            reject_friendship: self.cfg.reject_friendship,
            ignore_adhoc: self.cfg.ignore_adhoc,
            report_ignored_adhoc: self.cfg.report_ignored_adhoc,
            adhoc_from_friends: self.cfg.adhoc_from_friends,
        }
    }

    /// A friendship made while invisible: the server lets a new friend see
    /// us online, so the right is taken back at once and remembered.
    pub(super) fn hide_from_new_friend(&mut self, social: &mut Social, out: &mut Vec<NetCommand>, friend: Uuid) {
        if !self.invisible.on || self.invisible.restore.contains(&friend) {
            return;
        }
        show_online_to(social, out, friend, false);
        self.invisible.restore.push(friend);
        self.invisible.save();
    }

    /// At login, while invisible: a remembered friend whom the buddy list
    /// still shows us to (a right not applied before we left, or given back
    /// from another viewer) is hidden again, so that the status says what
    /// the friends see. The number of friends hidden again.
    pub(super) fn resume_invisible(&mut self, social: &mut Social, out: &mut Vec<NetCommand>) -> usize {
        if !self.invisible.on {
            return 0;
        }
        self.invisible
            .restore
            .iter()
            .filter(|id| show_online_to(social, out, **id, false))
            .count()
    }

    /// At login, with the status off: the friends whose right was given back
    /// when it was left, and whom the buddy list still shows hidden (the
    /// viewer stopped before the server applied it), get it back now. Those
    /// who see us already, or are no longer friends, leave the list. The
    /// number of friends given the right back.
    pub(super) fn resume_give_back(&mut self, social: &mut Social, out: &mut Vec<NetCommand>) -> usize {
        if self.invisible.on || self.invisible.give_back.is_empty() {
            return 0;
        }
        let before = self.invisible.give_back.len();
        let mut given = 0;
        self.invisible.give_back.retain(|id| {
            let hidden = social.friends.get(id).is_some_and(|f| !sees_us(f));
            if hidden {
                // stays listed until the server confirms it
                show_online_to(social, out, *id, true);
                given += 1;
            }
            hidden
        });
        if given > 0 || self.invisible.give_back.len() != before {
            self.invisible.save();
        }
        given
    }

    /// The server's word on the rights we give `friend` (ChangeUserRights):
    /// a give-back it shows applied is done. Written to disk by
    /// `save_confirmed`, a batch at a time.
    pub(super) fn rights_confirmed(&mut self, friend: Uuid, given: i32, now: Instant) {
        if given & rights::ONLINE_STATUS == 0 {
            return;
        }
        if let Some(i) = self.invisible.give_back.iter().position(|id| *id == friend) {
            self.invisible.give_back.remove(i);
            self.invisible.confirmed_unsaved.get_or_insert(now);
        }
    }

    /// Writes the give-backs confirmed since the last write, once they have
    /// waited GIVE_BACK_SAVE_DELAY, or at once with `force` (logout).
    pub fn save_confirmed(&mut self, now: Instant, force: bool) {
        if let Some(since) = self.invisible.confirmed_unsaved
            && (force || now.duration_since(since) >= GIVE_BACK_SAVE_DELAY)
        {
            self.invisible.save();
        }
    }

    /// The right to see us online given back by hand to a remembered friend
    /// while invisible (Contacts, profile, menus): the user's choice for
    /// that friend, which the status no longer touches, neither at login nor
    /// when it is left.
    pub(super) fn rights_set_by_hand(&mut self, friend: Uuid, given: i32) {
        // after leaving the status, an edit by hand that hides the friend is
        // the user's choice: the next login no longer gives the right back.
        // One that keeps the right (another box changed) still waits behind
        // the hide in flight, so the friend stays listed until confirmed.
        if given & rights::ONLINE_STATUS == 0
            && let Some(i) = self.invisible.give_back.iter().position(|id| *id == friend)
        {
            self.invisible.give_back.remove(i);
            self.invisible.save();
        }
        if !self.invisible.on || given & rights::ONLINE_STATUS == 0 {
            return;
        }
        let before = self.invisible.restore.len();
        self.invisible.restore.retain(|id| *id != friend);
        if self.invisible.restore.len() != before {
            self.invisible.save();
        }
    }

    /// Some automatic response mode is on (getAutoresponseTextForAvatar):
    /// its global text, and the mode a contact set may answer with its own
    /// (none for the away response). Do not disturb with its response off
    /// answers nothing: no other mode steps in.
    fn response_for(&self, friend: bool) -> Option<(Option<ResponseMode>, &str)> {
        let c = &self.cfg;
        if self.dnd {
            c.send_dnd.then_some((Some(ResponseMode::Busy), c.dnd_text.as_str()))
        } else if c.autorespond_nonfriends && !friend {
            Some((Some(ResponseMode::NonFriends), &c.nonfriends_text))
        } else if c.autorespond {
            Some((Some(ResponseMode::Autorespond), &c.autorespond_text))
        } else if self.away && c.send_away {
            Some((None, &c.away_text))
        } else {
            None
        }
    }
}

impl World {
    pub(super) fn is_friend(&self, id: &Uuid) -> bool {
        self.social.friends.has(id)
    }

    /// The automatic response `from` gets, if any: the text of their
    /// smallest contact set that has its own for the mode, else the global
    /// one (getAutoresponseTextForAvatar, getAutoresponseForFriend). None
    /// when that text is blank.
    ///
    /// RLVa @sendim changes none of it: LLIMProcessing::
    /// getAutoresponseTextForAvatar (indra/newview/llimprocessing.cpp) and
    /// LGGContactSets::getAutoresponseForFriend (indra/newview/
    /// lggcontactsets.cpp) never test it, and the response leaves as an
    /// IM_DO_NOT_DISTURB_AUTO_RESPONSE packed outside the IM path the
    /// restriction filters. RlvBehaviourToggleHandler<RLV_BHVR_SENDIM>
    /// (indra/newview/rlvhandler.cpp) only hides the global do not disturb
    /// text from the settings editor, and Preferences greys its field.
    pub(super) fn response_to(&self, from: &Uuid) -> Option<String> {
        let (mode, text) = self.status.response_for(self.is_friend(from))?;
        let own = mode.and_then(|m| self.contact_sets.response_for(from, m));
        Some(own.unwrap_or(text)).filter(|t| !is_blank(t)).map(str::to_owned)
    }

    /// The do not disturb response `from` gets (send_do_not_disturb_message,
    /// indra/newview/llviewermessage.cpp, asks getAutoresponseTextForAvatar
    /// in the BUSY mode only): their set's own text under @sendim too. None
    /// when the response is off or blank.
    pub(super) fn dnd_response_to(&self, from: &Uuid) -> Option<String> {
        if !self.status.cfg.send_dnd {
            return None;
        }
        let own = self.contact_sets.response_for(from, ResponseMode::Busy);
        Some(own.unwrap_or(&self.status.cfg.dnd_text))
            .filter(|t| !is_blank(t))
            .map(str::to_owned)
    }

    /// Sends an automatic response; a blank one is not sent.
    pub(super) fn auto_im(&mut self, to: Uuid, session: Uuid, text: &str) {
        if is_blank(text) {
            return;
        }
        self.groups.out.push(NetCommand::SendImDialog {
            to,
            dialog: AUTO_RESPONSE,
            id: session,
            message: text.to_owned(),
            bucket: Vec::new(),
        });
    }

    /// Away (LLAgent::setAFK / clearAFK): the "away" animation; the AWAY
    /// control flag is added to the agent updates by the app. With "Sit
    /// when away" (AvatarSitOnAway) the avatar sits on the ground when it
    /// goes away standing, and stands up when it comes back; an avatar that
    /// was already sitting stays seated.
    pub fn set_away(&mut self, on: bool) {
        if self.status.away == on {
            return;
        }
        self.status.away = on;
        self.groups.out.push(NetCommand::AgentAnimation {
            anim: ANIM_AWAY,
            start: on,
        });
        if on {
            self.status.away_since = Some(Instant::now());
            // LLAgent::setAFK (llagent.cpp): no sit under @sit, so nothing
            // is asked that the send would refuse with a notice
            if self.status.cfg.sit_when_away && !self.agent.is_sitting() && !self.rlva.has("sit") {
                self.groups.out.push(NetCommand::OneShotControl(control::SIT_ON_GROUND));
                self.status.afk_sitting = true;
            }
        } else {
            self.status.away_since = None;
            // LLAgent::clearAFK: the avatar stays seated under @unsit
            if std::mem::take(&mut self.status.afk_sitting)
                && self.status.cfg.sit_when_away
                && self.agent.ground_sit
                && !self.rlva.has("unsit")
            {
                self.groups.out.push(NetCommand::OneShotControl(control::STAND_UP));
            }
        }
    }

    /// QuitAfterSecondsOfAFK: away for longer than the setting, the viewer
    /// quits (LLAppViewer::idle). The Legacy Viewer restarts its away timer
    /// on every idle frame, so its check seldom fires after an automatic
    /// away; here the time counts from the moment we went away, whatever
    /// made us away.
    pub fn away_too_long(&self, now: Instant) -> bool {
        let limit = self.status.cfg.quit_after_away_minutes as u64 * 60;
        limit > 0 && self.status.away_since.is_some_and(|t| now.duration_since(t).as_secs() >= limit)
    }

    /// Do not disturb (LLAgent::setDoNotDisturb).
    pub fn set_dnd(&mut self, on: bool) {
        if self.status.dnd != on {
            self.status.dnd = on;
            self.groups.out.push(NetCommand::AgentAnimation {
                anim: ANIM_DO_NOT_DISTURB,
                start: on,
            });
        }
    }

    /// "Invisible" (applyGlobalOnlineStatusChange): one GrantUserRights
    /// per friend, which the servers take a while to apply. Firestorm asks
    /// for a confirmation because it cannot undo it; here leaving the
    /// status gives the right back to the friends who had it, and to them
    /// only.
    pub fn set_invisible(&mut self, on: bool) {
        if self.status.invisible.on == on {
            return;
        }
        let friends: Vec<Uuid> = if on {
            self.social.friends.iter().filter(|f| sees_us(f)).map(|f| f.id).collect()
        } else {
            std::mem::take(&mut self.status.invisible.restore)
        };
        // (a remembered friend may be gone, or see us again already)
        let changed: Vec<Uuid> = friends
            .iter()
            .copied()
            .filter(|id| show_online_to(&mut self.social, &mut self.groups.out, *id, !on))
            .collect();
        let count = changed.len();
        // leaving: the give-backs are remembered until the server confirms
        // them; coming back: nothing may be given back while invisible
        self.status.invisible.give_back = if on { Vec::new() } else { changed };
        let text = if on {
            aurora_i18n::tr!("world-status-invisible-on", count = count)
        } else {
            aurora_i18n::tr!("world-status-invisible-off", count = count)
        };
        if on {
            self.status.invisible.restore = friends;
        }
        self.status.invisible.on = on;
        self.status.invisible.save();
        self.system_message(text);
    }

    /// Answer an IM from a blocked resident (FSSendMutedAvatarResponse),
    /// or with the do-not-disturb text when that option is off.
    pub(super) fn answer_blocked_im(&mut self, im: &InstantMessage) {
        if im.dialog != 0 || im.offline || im.to_agent_id.is_nil() {
            return;
        }
        if self.status.cfg.send_muted {
            let t = self.status.cfg.muted_text.clone();
            self.auto_im(im.from_agent_id, im.session_id, &t);
        } else if self.status.dnd
            && !self.social.has_session(&im.from_agent_id)
            && let Some(t) = self.dnd_response_to(&im.from_agent_id)
        {
            self.auto_im(im.from_agent_id, im.session_id, &t);
        }
    }

    /// Offers refused by the status modes (teleports, group invitations,
    /// friendship) and the automatic response to an offer. True when the
    /// IM was consumed.
    pub(super) fn on_status_im(&mut self, im: &InstantMessage) -> bool {
        let from = im.from_agent_id;
        if from.is_nil() || from == self.agent_id {
            return false;
        }
        let friend = self.is_friend(&from);
        match im.dialog {
            d::LURE_USER | d::TELEPORT_REQUEST => {
                // Forced acceptance overrides the user's rejection/status
                // modes (LLIMProcessing::processNewMessage). DnD is still
                // reported when the offer is actually accepted or blocked.
                if self
                    .rlva
                    .auto_accept(if im.dialog == d::LURE_USER { "accepttp" } else { "accepttprequest" }, from)
                {
                    return false;
                }
                let c = &self.status.cfg;
                if c.reject_teleports && !(c.dont_reject_friends_teleports && friend) {
                    // send_rejecting_tp_offers_message: answered, offer dropped
                    let t = c.reject_teleports_text.clone();
                    self.auto_im(from, im.session_id, &t);
                    return true;
                }
                if let Some(t) = self.response_to(&from) {
                    self.auto_im(from, Uuid::nil(), &t);
                }
                false
            }
            d::GROUP_INVITATION => self.status.cfg.reject_group_invites,
            d::FRIENDSHIP_OFFERED => {
                if self.status.cfg.reject_friendship {
                    let t = self.status.cfg.reject_friendship_text.clone();
                    self.auto_im(from, im.session_id, &t);
                    return true;
                }
                false
            }
            AUTO_RESPONSE => {
                // someone's automatic response, in their conversation
                self.social.auto_responded.insert(from);
                if !im.message.is_empty() {
                    if !im.from_name.is_empty() {
                        self.social.names.entry(from).or_insert_with(|| im.from_name.clone());
                    }
                    self.social.session_mut(from);
                    let line = ChatLine {
                        time: SystemTime::now(),
                        from: im.from_name.clone(),
                        text: aurora_i18n::tr!("world-status-auto-response", value0 = im.message.to_string()),
                        kind: ChatKind::Im,
                        source: from,
                        origin: Origin::Live,
                        blocked: false,
                        beyond_range: false,
                        speaker: Default::default(),
                        private_history: false,
                    };
                    let (line_time, line_text) = (line.time, line.text.clone());
                    self.conversation_push(from, line, true);
                    // captured like an ordinary incoming IM (the Legacy
                    // Viewer's LLIMProcessing::processNewMessage, case
                    // IM_DO_NOT_DISTURB_AUTO_RESPONSE, gives it to
                    // gIMMgr->addMessage like any IM): the service keeps
                    // dialog 20, and its copy, the raw body on the receipt
                    // clock, pairs with this line instead of coming back
                    // as a history line (#4691)
                    self.direct_incoming(from, line_time, &line_text, &im.message, false, im.timestamp);
                }
                true
            }
            _ => false,
        }
    }

    /// Before a 1:1 IM is shown: the automatic response to send when this
    /// message opens the conversation (old "do not disturb" behaviour: once
    /// per session).
    pub(super) fn autoresponse_due(&self, im: &InstantMessage) -> Option<String> {
        if im.dialog != 0 || im.offline || im.from_agent_id.is_nil() || im.to_agent_id.is_nil() || im.session_id.is_nil() {
            return None;
        }
        if self.social.has_session(&im.from_agent_id) {
            return None;
        }
        // LLIMMgr::addMessage / processNewMessage: receiving a staff IM
        // remains allowed under recvim; it must not disclose our auto reply.
        if !self.rlva_allows_im("recvim", im.from_agent_id) || super::mutes::is_linden(&im.from_name) {
            return None;
        }
        self.response_to(&im.from_agent_id)
    }

    /// Send it and note it in the conversation (FIRE-5389).
    pub(super) fn send_autoresponse(&mut self, im: &InstantMessage, text: Option<String>) {
        let Some(text) = text else {
            return;
        };
        self.auto_im(im.from_agent_id, im.session_id, &text);
        self.social.session_mut(im.from_agent_id);
        let line = ChatLine {
            time: SystemTime::now(),
            from: String::new(),
            text: aurora_i18n::tr!("world-status-auto-reply-sent", text = text.to_string()),
            kind: ChatKind::System,
            source: Uuid::nil(),
            origin: Origin::Live,
            blocked: false,
            beyond_range: false,
            speaker: Default::default(),
            private_history: false,
        };
        self.conversation_push(im.from_agent_id, line, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn friend(n: u128, given: i32) -> Friend {
        Friend {
            id: Uuid::from_u128(n),
            online: false,
            rights_given: given,
            rights_has: 0,
        }
    }

    fn rights_sent(world: &mut World) -> Vec<(Uuid, i32)> {
        world
            .groups
            .take_commands()
            .into_iter()
            .filter_map(|c| match c {
                NetCommand::GrantUserRights { friend, rights } => Some((friend, rights)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn invisible_takes_the_online_right_and_gives_it_back_to_who_had_it() {
        let dir = std::env::temp_dir().join(format!("aurora-invisible-{}", Uuid::new_v4()));
        let path = dir.join(INVISIBLE_FILE);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        // online + map + modify, online only, map without online, nothing
        *world.social.friends = vec![friend(1, 7), friend(2, 1), friend(3, 2), friend(4, 0)];
        world.status.invisible = Invisible::load(path.clone());
        assert!(!world.status.invisible.on);
        let id = Uuid::from_u128;
        world.set_invisible(true);
        // the other rights are kept; who did not see us is left alone
        assert_eq!(rights_sent(&mut world), vec![(id(1), 6), (id(2), 0)]);
        assert!(world.status.modes().invisible);
        // a friendship made meanwhile is hidden too
        world.social.form_friendship(id(5));
        world.status.hide_from_new_friend(&mut world.social, &mut world.groups.out, id(5));
        assert_eq!(rights_sent(&mut world), vec![(id(5), 0)]);
        // the next session finds the status and who to give the right back to
        let again = Invisible::load(path.clone());
        assert!(again.on);
        assert_eq!(again.restore, vec![id(1), id(2), id(5)]);
        world.set_invisible(false);
        assert_eq!(rights_sent(&mut world), vec![(id(1), 7), (id(2), 1), (id(5), 1)]);
        assert!(!Invisible::load(path.clone()).on);
        // the login's buddy list still shows us to a remembered friend (a
        // right not applied, or given back from another viewer): the status
        // holds and that friend is hidden again, the others left alone
        world.set_invisible(true);
        rights_sent(&mut world);
        world.social.friends[0].rights_given = 7;
        world.status.invisible = Invisible::load(path.clone());
        assert!(world.status.modes().invisible);
        assert_eq!(world.status.resume_invisible(&mut world.social, &mut world.groups.out), 1);
        assert_eq!(rights_sent(&mut world), vec![(id(1), 6)]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_friend_shown_by_hand_while_invisible_is_left_to_the_user() {
        let dir = std::env::temp_dir().join(format!("aurora-invisible-{}", Uuid::new_v4()));
        let path = dir.join(INVISIBLE_FILE);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        *world.social.friends = vec![friend(1, 1), friend(2, 3)];
        world.status.invisible = Invisible::load(path.clone());
        let id = Uuid::from_u128;
        world.set_invisible(true);
        rights_sent(&mut world);
        // a map right changed by hand: still hidden, still remembered
        world.profile_command(&NetCommand::GrantUserRights { friend: id(2), rights: 0 });
        // the online right given back by hand to friend 1 (Contacts)
        world.profile_command(&NetCommand::GrantUserRights { friend: id(1), rights: 1 });
        assert_eq!(Invisible::load(path.clone()).restore, vec![id(2)]);
        // not hidden again at the next login, not touched when leaving
        world.status.invisible = Invisible::load(path);
        assert_eq!(world.status.resume_invisible(&mut world.social, &mut world.groups.out), 0);
        world.set_invisible(false);
        assert_eq!(rights_sent(&mut world), vec![(id(2), 1)]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_automatic_response_marks_its_sender_until_their_next_message() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let tess = Uuid::from_u128(7);
        let im = |dialog: u8, message: &str| InstantMessage {
            from_agent_id: tess,
            from_name: "Tess Touch".into(),
            // to us: to nobody, it would be a message to the whole region
            to_agent_id: Uuid::from_u128(1),
            dialog,
            session_id: Uuid::nil(),
            message: message.into(),
            offline: false,
            from_group: false,
            binary_bucket: Vec::new(),
            timestamp: 0,
        };
        world.on_im(im(AUTO_RESPONSE, "Busy"));
        assert!(world.social.auto_responded.contains(&tess));
        // her next ordinary message: the hint is gone
        world.on_im(im(0, "back!"));
        assert!(!world.social.auto_responded.contains(&tess));
    }

    fn sit_controls(world: &mut World) -> Vec<u32> {
        world
            .groups
            .take_commands()
            .into_iter()
            .filter_map(|c| match c {
                NetCommand::OneShotControl(flags) => Some(flags),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn sit_when_away_sits_a_standing_avatar_and_stands_it_up_on_return() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        // off: away only plays the animation
        world.set_away(true);
        world.set_away(false);
        assert!(sit_controls(&mut world).is_empty());
        world.status.cfg.sit_when_away = true;
        world.set_away(true);
        assert_eq!(sit_controls(&mut world), vec![control::SIT_ON_GROUND]);
        world.agent.ground_sit = true;
        world.set_away(false);
        assert_eq!(sit_controls(&mut world), vec![control::STAND_UP]);
        // already sitting: stays seated on the way back
        world.agent.ground_sit = true;
        world.set_away(true);
        world.set_away(false);
        assert!(sit_controls(&mut world).is_empty());
        // stood up meanwhile: nothing to stand up from
        world.agent.ground_sit = false;
        world.set_away(true);
        sit_controls(&mut world);
        world.set_away(false);
        assert!(sit_controls(&mut world).is_empty());
    }

    #[test]
    fn quit_after_away_counts_from_the_moment_away_started() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let now = Instant::now();
        world.set_away(true);
        assert!(!world.away_too_long(now + std::time::Duration::from_secs(3600)), "off by default");
        world.status.cfg.quit_after_away_minutes = 5;
        assert!(!world.away_too_long(now + std::time::Duration::from_secs(4 * 60)));
        assert!(world.away_too_long(now + std::time::Duration::from_secs(5 * 60 + 1)));
        world.set_away(false);
        assert!(!world.away_too_long(now + std::time::Duration::from_secs(3600)));
    }

    #[test]
    fn an_invitation_to_a_group_we_are_in_is_dropped_unless_asked_for() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let group = Uuid::from_u128(9);
        world.groups.groups.push(aurora_net::GroupMembership {
            id: group,
            name: "Builders".into(),
            insignia: Uuid::nil(),
            powers: 0,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        });
        let invite = |from: Uuid| InstantMessage {
            from_agent_id: from,
            from_name: "Builders".into(),
            to_agent_id: Uuid::nil(),
            dialog: d::GROUP_INVITATION,
            session_id: Uuid::from_u128(1),
            message: "Join us".into(),
            offline: false,
            from_group: true,
            // invite_bucket_t: no fee, no role
            binary_bucket: vec![0; 20],
            timestamp: 0,
        };
        let shown = |world: &World| world.notifications.list.len();
        world.on_im(invite(group));
        assert_eq!(shown(&world), 0, "already a member");
        assert!(world.attention.is_empty(), "nothing shown, nothing flashed");
        world.on_im(invite(Uuid::from_u128(8)));
        assert_eq!(shown(&world), 1, "another group");
        world.groups.show_joined_invitations = true;
        world.on_im(invite(group));
        assert_eq!(shown(&world), 2);
    }

    #[test]
    fn response_priority() {
        let mut s = Status::default();
        assert!(s.response_for(false).is_none());
        s.away = true;
        assert!(s.response_for(false).is_none(), "away answers only with the option");
        s.cfg.send_away = true;
        assert_eq!(s.response_for(false), Some((None, s.cfg.away_text.as_str())));
        s.cfg.autorespond_nonfriends = true;
        assert_eq!(
            s.response_for(false),
            Some((Some(ResponseMode::NonFriends), s.cfg.nonfriends_text.as_str()))
        );
        assert_eq!(s.response_for(true), Some((None, s.cfg.away_text.as_str())));
        s.dnd = true;
        assert_eq!(s.response_for(true), Some((Some(ResponseMode::Busy), s.cfg.dnd_text.as_str())));
        // its response off: no other mode answers in its place
        s.cfg.autorespond = true;
        s.cfg.send_dnd = false;
        assert_eq!((s.response_for(true), s.response_for(false)), (None, None));
        s.dnd = false;
        assert!(s.response_for(true).is_some(), "the switch is do not disturb's alone");
    }

    fn incoming(dialog: u8, from: Uuid) -> InstantMessage {
        InstantMessage {
            from_agent_id: from,
            from_name: "Tess Touch".into(),
            to_agent_id: Uuid::from_u128(1),
            dialog,
            session_id: Uuid::from_u128(5),
            message: "hello".into(),
            offline: false,
            from_group: false,
            binary_bucket: Vec::new(),
            timestamp: 0,
        }
    }

    /// The automatic responses queued since the last call.
    fn replies(world: &mut World) -> Vec<String> {
        world
            .groups
            .take_commands()
            .into_iter()
            .filter_map(|c| match c {
                NetCommand::SendImDialog {
                    dialog: AUTO_RESPONSE,
                    message,
                    ..
                } => Some(message),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_blank_response_is_never_sent() {
        let tess = Uuid::from_u128(7);
        type Setup = fn(&mut World, &str);
        let modes: [Setup; 4] = [
            |w, t| {
                w.status.dnd = true;
                w.status.cfg.dnd_text = t.into();
            },
            |w, t| {
                w.status.cfg.autorespond = true;
                w.status.cfg.autorespond_text = t.into();
            },
            |w, t| {
                w.status.cfg.autorespond_nonfriends = true;
                w.status.cfg.nonfriends_text = t.into();
            },
            |w, t| {
                w.status.away = true;
                w.status.cfg.send_away = true;
                w.status.cfg.away_text = t.into();
            },
        ];
        for (i, setup) in modes.into_iter().enumerate() {
            for (text, sent) in [("Later", 1), ("", 0), (" \n ", 0)] {
                let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
                world.agent_id = Uuid::from_u128(1);
                setup(&mut world, text);
                world.on_im(incoming(0, tess));
                assert_eq!(replies(&mut world).len(), sent, "mode {i}, {text:?}");
                let lines = &world.social.ims.iter().find(|s| s.other == tess).expect("her conversation").lines;
                assert_eq!(lines.len(), 1 + sent, "no line for a reply not sent: mode {i}, {text:?}");
            }
        }
    }

    /// The offers are still refused, and a blocked resident still ignored,
    /// when the text that says so is blank.
    #[test]
    fn a_blank_text_still_refuses_the_offers() {
        let tess = Uuid::from_u128(7);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(1);
        let c = &mut world.status.cfg;
        c.reject_teleports = true;
        c.reject_friendship = true;
        c.send_muted = true;
        for blank in [false, true] {
            if blank {
                let c = &mut world.status.cfg;
                for text in [&mut c.reject_teleports_text, &mut c.reject_friendship_text, &mut c.muted_text] {
                    text.clear();
                }
            }
            for dialog in [d::LURE_USER, d::TELEPORT_REQUEST, d::FRIENDSHIP_OFFERED] {
                assert!(world.on_status_im(&incoming(dialog, tess)), "refused: {dialog}, {blank}");
                assert_eq!(replies(&mut world).is_empty(), blank, "{dialog}");
            }
            world.answer_blocked_im(&incoming(0, tess));
            assert_eq!(replies(&mut world).is_empty(), blank, "blocked");
        }
    }

    #[test]
    fn do_not_disturb_answers_nobody_with_its_response_off() {
        let tess = Uuid::from_u128(7);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(1);
        world.status.dnd = true;
        for on in [true, false] {
            world.status.cfg.send_dnd = on;
            world.on_status_im(&incoming(d::LURE_USER, tess));
            world.answer_blocked_im(&incoming(0, tess));
            world.calling_card_declined(tess);
            world.rlva_teleport_dnd(tess);
            assert_eq!(replies(&mut world).len(), if on { 4 } else { 0 });
        }
        assert!(!world.status.cfg.dnd_text.is_empty(), "the text is kept");
        world.on_im(incoming(0, tess));
        assert!(replies(&mut world).is_empty());
    }

    /// getAutoresponseTextForAvatar: a member of a set with its own text for
    /// the mode gets it, anyone else the global text; the away response has
    /// no set text. RLVa @sendim changes none of them: the Legacy Viewer
    /// tests it neither there nor in send_do_not_disturb_message.
    #[test]
    fn a_contact_set_answers_its_members_with_its_own_text() {
        use crate::world::contact_sets::SetResponse;
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(99);
        let (member, other) = (Uuid::from_u128(7), Uuid::from_u128(8));
        let sets = &mut world.contact_sets;
        sets.add_set("Close");
        sets.add_to_set(&[member], "Close", |_| true);
        for (mode, text) in [
            (ResponseMode::Busy, "Busy, close"),
            (ResponseMode::Autorespond, "Auto, close"),
            (ResponseMode::NonFriends, "Hello, close"),
        ] {
            let response = SetResponse {
                enabled: true,
                text: text.into(),
            };
            sets.set_response("Close", mode, response);
        }
        assert_eq!(world.response_to(&member), None, "no mode on");
        world.status.away = true;
        world.status.cfg.send_away = true;
        assert_eq!(world.response_to(&member), Some(world.status.cfg.away_text.clone()));
        world.status.cfg.autorespond = true;
        assert_eq!(world.response_to(&member).as_deref(), Some("Auto, close"));
        assert_eq!(world.response_to(&other), Some(world.status.cfg.autorespond_text.clone()));
        world.status.cfg.autorespond_nonfriends = true;
        assert_eq!(world.response_to(&member).as_deref(), Some("Hello, close"));
        world.status.dnd = true;
        assert_eq!(world.response_to(&member).as_deref(), Some("Busy, close"));
        assert_eq!(world.dnd_response_to(&member).as_deref(), Some("Busy, close"));
        assert_eq!(world.dnd_response_to(&other), Some(world.status.cfg.dnd_text.clone()));
        world.rlva.configure(true);
        world.apply(aurora_net::NetEvent::Chat(aurora_net::ChatMessage {
            from_name: "Controller".into(),
            source_id: Uuid::from_u128(0x5e),
            owner_id: world.agent_id,
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            region: None,
            position: glam::Vec3::ZERO,
            message: "@sendim=n".into(),
        }));
        assert!(world.rlva.has("sendim"));
        assert_eq!(world.dnd_response_to(&member).as_deref(), Some("Busy, close"));
        assert_eq!(world.dnd_response_to(&other), Some(world.status.cfg.dnd_text.clone()));
        assert_eq!(world.response_to(&member).as_deref(), Some("Busy, close"));
        // the switch covers the sets' own texts, under @sendim too
        world.status.cfg.send_dnd = false;
        for id in [&member, &other] {
            assert_eq!((world.dnd_response_to(id), world.response_to(id)), (None, None));
        }
        world.status.cfg.send_dnd = true;
        // a blank global text silences it for who has no text of their own
        let text = std::mem::take(&mut world.status.cfg.dnd_text);
        assert_eq!((world.dnd_response_to(&other), world.response_to(&other)), (None, None));
        assert_eq!(world.dnd_response_to(&member).as_deref(), Some("Busy, close"));
        world.status.cfg.dnd_text = text;
        world.status.dnd = false;
        assert_eq!(world.response_to(&member).as_deref(), Some("Hello, close"));
        world.status.cfg.autorespond_nonfriends = false;
        assert_eq!(world.response_to(&member).as_deref(), Some("Auto, close"));
        assert_eq!(world.response_to(&other), Some(world.status.cfg.autorespond_text.clone()));
    }

    /// The grants that reach the wire: what `App::send_from` lets through
    /// the friend rights gate (friend_rights.rs) out of the queued commands.
    fn on_the_wire(world: &mut World, now: Instant) -> Vec<(Uuid, i32)> {
        let mut wire = Vec::new();
        for cmd in world.take_social_commands() {
            if let NetCommand::GrantUserRights { friend, rights } = cmd
                && world.social.rights_sync.send(friend, rights, now)
            {
                wire.push((friend, rights));
            }
        }
        wire
    }

    /// The server's ChangeUserRights about the rights we give `friend`.
    fn answer(world: &mut World, friend: Uuid, rights: i32) {
        world.apply(aurora_net::NetEvent::UserRights {
            agent: world.agent_id,
            rights: vec![(friend, rights)],
        });
    }

    fn given(world: &World, friend: Uuid) -> i32 {
        world.social.friends.get(&friend).map_or(-1, |f| f.rights_given)
    }

    fn invisible_world(friends: Vec<Friend>) -> (World, PathBuf) {
        let dir = std::env::temp_dir().join(format!("aurora-invisible-{}", Uuid::new_v4()));
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        *world.social.friends = friends;
        world.status.invisible = Invisible::load(dir.join(INVISIBLE_FILE));
        (world, dir)
    }

    #[test]
    fn leaving_invisible_before_the_server_answers_gives_every_right_back() {
        let (mut world, dir) = invisible_world(vec![friend(1, 7), friend(2, 1), friend(3, 0)]);
        let id = Uuid::from_u128;
        let t = Instant::now();
        world.set_invisible(true);
        assert_eq!(on_the_wire(&mut world, t), vec![(id(1), 6), (id(2), 0)]);
        // back to available at once, both grants still in flight: nothing
        // new leaves yet, and the list already shows the rights as they were
        world.set_invisible(false);
        assert!(on_the_wire(&mut world, t).is_empty());
        assert_eq!((given(&world, id(1)), given(&world, id(2))), (7, 1));
        // each answer to the hide frees the grant that gives the right back
        answer(&mut world, id(1), 6);
        answer(&mut world, id(2), 0);
        assert_eq!(
            (given(&world, id(1)), given(&world, id(2))),
            (7, 1),
            "an old answer never hides them again"
        );
        assert_eq!(on_the_wire(&mut world, t), vec![(id(1), 7), (id(2), 1)]);
        answer(&mut world, id(1), 7);
        answer(&mut world, id(2), 1);
        assert_eq!((given(&world, id(1)), given(&world, id(2)), given(&world, id(3))), (7, 1, 0));
        assert!(on_the_wire(&mut world, t).is_empty());
        assert!(!world.status.invisible.on);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_online_right_the_server_gives_a_new_friend_stays_hidden_while_invisible() {
        let (mut world, dir) = invisible_world(Vec::new());
        let id = Uuid::from_u128;
        let t = Instant::now();
        world.set_invisible(true);
        // a friendship made meanwhile: the server shows us online to the
        // new friend, and the viewer takes the right back at once
        world.social.form_friendship(id(5));
        world.status.hide_from_new_friend(&mut world.social, &mut world.groups.out, id(5));
        assert_eq!(on_the_wire(&mut world, t), vec![(id(5), 0)]);
        // the server's own ChangeUserRights (the right it just gave) reaches
        // us before the answer to our hide: the list must not show us online
        answer(&mut world, id(5), 1);
        assert_eq!(given(&world, id(5)), 0);
        answer(&mut world, id(5), 0);
        assert_eq!(given(&world, id(5)), 0);
        // leaving the status gives the right back to the new friend
        world.set_invisible(false);
        assert_eq!(on_the_wire(&mut world, t), vec![(id(5), 1)]);
        answer(&mut world, id(5), 1);
        assert_eq!(given(&world, id(5)), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_right_given_back_by_hand_while_the_hide_is_in_flight_is_kept() {
        let (mut world, dir) = invisible_world(vec![friend(1, 7)]);
        let id = Uuid::from_u128;
        let t = Instant::now();
        world.set_invisible(true);
        assert_eq!(on_the_wire(&mut world, t), vec![(id(1), 6)]);
        // Contacts: the online box ticked again before the answer
        let cmd = NetCommand::GrantUserRights { friend: id(1), rights: 7 };
        world.profile_command(&cmd);
        world.groups.out.push(cmd);
        assert!(on_the_wire(&mut world, t).is_empty());
        answer(&mut world, id(1), 6);
        assert_eq!(given(&world, id(1)), 7);
        assert_eq!(on_the_wire(&mut world, t), vec![(id(1), 7)]);
        answer(&mut world, id(1), 7);
        // the user's choice for that friend: the status no longer touches it
        world.set_invisible(false);
        assert!(on_the_wire(&mut world, t).is_empty());
        assert_eq!(given(&world, id(1)), 7);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_hide_that_is_never_answered_still_reaches_the_server_after_the_timeout() {
        let (mut world, dir) = invisible_world(vec![friend(1, 7)]);
        let id = Uuid::from_u128;
        let t = Instant::now();
        world.set_invisible(true);
        assert_eq!(on_the_wire(&mut world, t), vec![(id(1), 6)]);
        world.set_invisible(false);
        assert!(on_the_wire(&mut world, t).is_empty());
        // no answer at all: after the timeout the newest choice leaves
        world.expire_rights_grants(t + super::super::friend_rights::ANSWER_TIMEOUT);
        assert_eq!(
            on_the_wire(&mut world, t + super::super::friend_rights::ANSWER_TIMEOUT),
            vec![(id(1), 7)]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Leaving Invisible saves "nobody to restore" at once, while the give-backs
    /// wait behind the hides in flight: a logout then must still send them.
    #[test]
    fn leaving_invisible_then_logging_out_still_gives_the_rights_back() {
        let (mut world, dir) = invisible_world(vec![friend(1, 7), friend(2, 1)]);
        let id = Uuid::from_u128;
        let t = Instant::now();
        world.set_invisible(true);
        assert_eq!(on_the_wire(&mut world, t), vec![(id(1), 6), (id(2), 0)]);
        world.set_invisible(false);
        assert!(on_the_wire(&mut world, t).is_empty());
        // the logout takes what waits (the app sends it before Logout)
        let mut waiting = world.social.rights_sync.take_waiting();
        waiting.sort();
        assert_eq!(waiting, vec![(id(1), 7), (id(2), 1)]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The next login: the saved status and the buddy list the server sends.
    fn next_login(dir: &std::path::Path, friends: Vec<Friend>) -> (Status, Social, Vec<NetCommand>) {
        let mut social = Social::default();
        social.friends = friends.into();
        let status = Status {
            invisible: Invisible::load(dir.join(INVISIBLE_FILE)),
            ..Status::default()
        };
        (status, social, Vec::new())
    }

    fn grants(out: &[NetCommand]) -> Vec<(Uuid, i32)> {
        out.iter()
            .filter_map(|c| match c {
                NetCommand::GrantUserRights { friend, rights } => Some((*friend, *rights)),
                _ => None,
            })
            .collect()
    }

    /// The viewer dies (crash, power, killed) after leaving Invisible, before
    /// the give-backs reach the server: the next login gives them back.
    #[test]
    fn a_crash_after_leaving_invisible_gives_the_rights_back_at_the_next_login() {
        let (mut world, dir) = invisible_world(vec![friend(1, 7), friend(2, 1), friend(3, 2)]);
        let id = Uuid::from_u128;
        let t = Instant::now();
        world.set_invisible(true);
        on_the_wire(&mut world, t);
        world.set_invisible(false);
        assert!(on_the_wire(&mut world, t).is_empty());
        // crash: nothing more leaves. The server applied the hides only.
        let (mut status, mut social, mut out) = next_login(&dir, vec![friend(1, 6), friend(2, 0), friend(3, 2)]);
        assert!(!status.invisible.on);
        assert_eq!(status.resume_invisible(&mut social, &mut out), 0);
        assert_eq!(status.resume_give_back(&mut social, &mut out), 2);
        assert_eq!(grants(&out), vec![(id(1), 7), (id(2), 1)]);
        // the server confirms one, then the viewer dies again: the other is
        // still given back at the login after
        status.rights_confirmed(id(1), 7, Instant::now());
        let (mut status, mut social, mut out) = next_login(&dir, vec![friend(1, 7), friend(2, 0), friend(3, 2)]);
        assert_eq!(status.resume_give_back(&mut social, &mut out), 1);
        assert_eq!(grants(&out), vec![(id(2), 1)]);
        // confirmed: nothing is left to give back
        status.rights_confirmed(id(2), 1, Instant::now());
        let (mut status, mut social, mut out) = next_login(&dir, vec![friend(1, 7), friend(2, 1), friend(3, 2)]);
        assert_eq!(status.resume_give_back(&mut social, &mut out), 0);
        assert!(out.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A normal session: the server's answers clear the list, so a later
    /// login touches nobody, even a friend hidden since from another viewer.
    #[test]
    fn confirmed_give_backs_are_never_sent_again() {
        let (mut world, dir) = invisible_world(vec![friend(1, 7), friend(2, 1)]);
        let id = Uuid::from_u128;
        let t = Instant::now();
        world.set_invisible(true);
        on_the_wire(&mut world, t);
        world.set_invisible(false);
        answer(&mut world, id(1), 6);
        answer(&mut world, id(2), 0);
        assert_eq!(on_the_wire(&mut world, t), vec![(id(1), 7), (id(2), 1)]);
        answer(&mut world, id(1), 7);
        answer(&mut world, id(2), 1);
        // the logout writes the confirmations (App::send_waiting_rights)
        world.status.save_confirmed(t, true);
        let (mut status, mut social, mut out) = next_login(&dir, vec![friend(1, 6), friend(2, 0)]);
        assert_eq!(status.resume_give_back(&mut social, &mut out), 0);
        assert!(out.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Invisible wins: left, then set again before the answers, then the
    /// viewer dies. The next login hides, and never gives a right back.
    #[test]
    fn invisible_set_again_before_a_crash_gives_nothing_back_at_login() {
        let (mut world, dir) = invisible_world(vec![friend(1, 7), friend(2, 1)]);
        let id = Uuid::from_u128;
        let t = Instant::now();
        world.set_invisible(true);
        on_the_wire(&mut world, t);
        world.set_invisible(false);
        world.set_invisible(true);
        assert!(on_the_wire(&mut world, t).is_empty());
        // the server may hold either state: friend 1 visible, friend 2 hidden
        let (mut status, mut social, mut out) = next_login(&dir, vec![friend(1, 7), friend(2, 0)]);
        assert!(status.invisible.on);
        assert_eq!(status.resume_give_back(&mut social, &mut out), 0);
        assert_eq!(status.resume_invisible(&mut social, &mut out), 1);
        assert_eq!(grants(&out), vec![(id(1), 6)]);
        // and leaving later still gives both their right back
        assert_eq!(status.invisible.restore, vec![id(1), id(2)]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A friend edited by hand after leaving: the login leaves them alone.
    #[test]
    fn a_give_back_changed_by_hand_is_not_sent_again_at_login() {
        let (mut world, dir) = invisible_world(vec![friend(1, 7), friend(2, 1)]);
        let id = Uuid::from_u128;
        let t = Instant::now();
        world.set_invisible(true);
        on_the_wire(&mut world, t);
        world.set_invisible(false);
        // the user hides friend 1 again in Contacts, then the viewer dies
        world.profile_command(&NetCommand::GrantUserRights { friend: id(1), rights: 6 });
        let (mut status, mut social, mut out) = next_login(&dir, vec![friend(1, 6), friend(2, 0)]);
        assert_eq!(status.resume_give_back(&mut social, &mut out), 1);
        assert_eq!(grants(&out), vec![(id(2), 1)]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// At login: a friend who already sees us, or is no longer a friend,
    /// leaves the list without a grant.
    #[test]
    fn the_login_drops_give_backs_already_applied_or_for_former_friends() {
        let (mut world, dir) = invisible_world(vec![friend(1, 7), friend(2, 1), friend(3, 1)]);
        let id = Uuid::from_u128;
        let t = Instant::now();
        world.set_invisible(true);
        on_the_wire(&mut world, t);
        world.set_invisible(false);
        // friend 1 applied, friend 2 no longer a friend, friend 3 hidden
        let (mut status, mut social, mut out) = next_login(&dir, vec![friend(1, 7), friend(3, 0)]);
        assert_eq!(status.resume_give_back(&mut social, &mut out), 1);
        assert_eq!(grants(&out), vec![(id(3), 1)]);
        assert_eq!(status.invisible.give_back, vec![id(3)]);
        assert_eq!(Invisible::load(dir.join(INVISIBLE_FILE)).give_back, vec![id(3)]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A status saved on is never mixed with a give-back list.
    #[test]
    fn a_saved_give_back_list_is_ignored_while_invisible() {
        let dir = std::env::temp_dir().join(format!("aurora-invisible-{}", Uuid::new_v4()));
        let path = dir.join(INVISIBLE_FILE);
        let _ = std::fs::create_dir_all(&dir);
        let id = Uuid::from_u128;
        let state = llsd_map! {
            "invisible" => true,
            "restore" => vec![Llsd::from(id(1))],
            "give_back" => vec![Llsd::from(id(2))],
        };
        std::fs::write(&path, aurora_llsd::to_xml(&state)).expect("test file");
        let loaded = Invisible::load(path);
        assert!(loaded.on);
        assert_eq!(loaded.restore, vec![id(1)]);
        assert!(loaded.give_back.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// While invisible and online: a hide the server never answers is sent
    /// once more, so the friend does not keep seeing us online.
    #[test]
    fn a_lost_hide_is_sent_once_more_while_invisible() {
        let (mut world, dir) = invisible_world(vec![friend(1, 7)]);
        let id = Uuid::from_u128;
        let t = Instant::now();
        let later = t + super::super::friend_rights::ANSWER_TIMEOUT;
        world.set_invisible(true);
        assert_eq!(on_the_wire(&mut world, t), vec![(id(1), 6)]);
        world.expire_rights_grants(later);
        assert_eq!(on_the_wire(&mut world, later), vec![(id(1), 6)]);
        answer(&mut world, id(1), 6);
        assert_eq!(given(&world, id(1)), 6);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// After leaving: a change by hand that keeps the online right (another
    /// box) waits behind the hide in flight like the give-back, so a crash
    /// then still gives the right back at the next login.
    #[test]
    fn a_hand_edit_that_keeps_the_online_right_stays_a_give_back() {
        let (mut world, dir) = invisible_world(vec![friend(1, 7)]);
        let id = Uuid::from_u128;
        let t = Instant::now();
        world.set_invisible(true);
        on_the_wire(&mut world, t);
        world.set_invisible(false);
        // the map right taken off by hand, the online right kept: 7 -> 5
        let cmd = NetCommand::GrantUserRights { friend: id(1), rights: 5 };
        world.profile_command(&cmd);
        world.groups.out.push(cmd);
        assert!(on_the_wire(&mut world, t).is_empty(), "it waits behind the hide");
        // crash: the server holds the hide
        let (mut status, mut social, mut out) = next_login(&dir, vec![friend(1, 6)]);
        assert_eq!(status.resume_give_back(&mut social, &mut out), 1);
        assert_eq!(grants(&out), vec![(id(1), 7)]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The confirmations of a large friend list are written together, not
    /// once per friend, and a logout writes what is left at once.
    #[test]
    fn confirmed_give_backs_are_written_in_one_batch() {
        let (mut world, dir) = invisible_world((1..=50).map(|i| friend(i, 1)).collect());
        let t = Instant::now();
        world.set_invisible(true);
        on_the_wire(&mut world, t);
        world.set_invisible(false);
        assert!(on_the_wire(&mut world, t).is_empty());
        for i in 1..=50 {
            answer(&mut world, Uuid::from_u128(i), 0);
        }
        on_the_wire(&mut world, t);
        let file = || Invisible::load(dir.join(INVISIBLE_FILE)).give_back.len();
        let now = Instant::now();
        for i in 1..=50 {
            world.status.rights_confirmed(Uuid::from_u128(i), 1, now);
        }
        assert!(world.status.invisible.give_back.is_empty());
        assert_eq!(file(), 50, "nothing written yet");
        world.status.save_confirmed(now + GIVE_BACK_SAVE_DELAY / 2, false);
        assert_eq!(file(), 50, "still within the delay");
        world.status.save_confirmed(now + GIVE_BACK_SAVE_DELAY, false);
        assert_eq!(file(), 0, "one write for the whole batch");
        // a logout writes at once
        world.set_invisible(true);
        world.set_invisible(false);
        world.status.rights_confirmed(Uuid::from_u128(1), 1, now);
        world.status.save_confirmed(now, true);
        assert_eq!(file(), 49);
        let _ = std::fs::remove_dir_all(dir);
    }
}
