// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/desktopnotifierlinux.cpp
//     Copyright (c) 2010 Discrete Dreamscape All rights reserved
//     3-clause BSD
//   newview/fscommon.cpp, newview/fscommon.h
//     Copyright (c) 2012 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//   newview/fskeywords.cpp, newview/fskeywords.h
//     Copyright (C) 2011, The Phoenix Firestorm Project, Inc.
//     originally LGPL 2.1 only
//     with changes by Kadah Coba (FS:KC, keyword alerts)
//   newview/app_settings/growl_notifications.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   newview/growlmanager.cpp
//     Copyright (c) 2010 Katharine Berry All rights reserved
//     3-clause BSD
//     with changes by Liny Odell (FS:LO, Firestorm port of Growl)
//   newview/growlnotifierwin.cpp
//     Copyright (c) 2009, Greg Hendrickson (LordGregGreg Back)
//     3-clause BSD
//   newview/llimprocessing.cpp, newview/llimprocessing.h,
//   newview/lltoastimpanel.cpp, newview/lltoastimpanel.h,
//   llwindow/llwindow.cpp, llwindow/llwindow.h
//     Copyright (C) 2010-2018, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Cinder Roxley (FS:CR, flash on messages and dialogs),
//     Kadah Coba (FS:KC, flash on object IMs), PanteraPolnocy (FS:PP, flash
//     on teleport requests) and Kitty Barnett (RLVa:KB, @shownames)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

// ----------------------------------------------------------------------------
// Notice of indra/newview/growlmanager.cpp, kept as its licence asks:
//
// Copyright (c) 2010 Katharine Berry All rights reserved.
//
// Redistribution and use in source and binary forms, with or
// without modification, are permitted provided that the following
// conditions are met:
//
//   1. Redistributions of source code must retain the above copyright
//      notice, this list of conditions and the following disclaimer.
//   2. Redistributions in binary form must reproduce the above
//      copyright notice, this list of conditions and the following
//      disclaimer in the documentation and/or other materials provided
//      with the distribution.
//   3. Neither the name Katharine Berry nor the names of any contributors
//      may be used to endorse or promote products derived from this
//      software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY KATHARINE BERRY AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO,
// THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR
// PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL KATHARINE BERRY OR CONTRIBUTORS
// BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF
// THE POSSIBILITY OF SUCH DAMAGE.
// ----------------------------------------------------------------------------

//! What asks for the user's attention while Aurora is in the background:
//! the taskbar flash of the messages (LLIMProcessing::processNewMessage →
//! LLWindow::flashIcon, FSFlashOnMessage / FSFlashOnObjectIM /
//! FSFlashOnScriptDialog, originally LGPL 2.1) and the system notifications
//! of the Legacy Viewer's Growl manager (growlmanager.cpp,
//! growl_notifications.xml, originally BSD-3-Clause: its notice is above and
//! in NOTICE.md). The world only records what happened; the app
//! decides from the settings, the focus and do not disturb
//! (`app/attention.rs`).

use super::{ChatKind, World};
use crate::ui_sound::{ImKind, ImMessage};
use uuid::Uuid;

/// Why the attention is asked: it picks the setting of the flash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// An instant message, a group chat or conference line, a notice sent
    /// as an IM (FSFlashOnMessage).
    Message,
    /// An offer sent as an IM: a teleport, a friendship, an object, a group
    /// invitation (FSFlashOnMessage, as a message).
    Offer,
    /// An object's llInstantMessage (FSFlashOnObjectIM, under FSFlashOnMessage).
    ObjectIm,
    /// A script dialog or text box (FSFlashOnScriptDialog).
    ScriptDialog,
    /// A line that mentions the agent (secondlife:///app/agent/<id>/mention).
    /// The Legacy Viewer flashes for it only when it is an IM; Aurora
    /// flashes for a mention in nearby chat too, with the message setting.
    Mention,
    /// A line that holds one of the keywords (FSKeywords::notify): its
    /// sound, told to the system, no flash of its own.
    Keyword,
    /// A friend came online (`true`) or went offline: told, never flashed
    /// (FriendOnlineOffline).
    Presence(bool),
    /// A notice that never flashes (a simulator alert, the region restart,
    /// whose alert flashes on its own…).
    Notice,
}

/// What a click on the system notification opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Open {
    /// The conversation of this session (a resident, a group, a conference).
    Conversation(Uuid),
    /// The nearby chat.
    NearbyChat,
    /// The list under the bell.
    Notifications,
    /// Only the window (the session has ended).
    Window,
}

/// The text of a system notification (GrowlManager::notify): its title, its
/// body as received (links still in; the app writes them as names).
#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub title: String,
    pub body: String,
    pub open: Open,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Attention {
    pub cause: Cause,
    /// None: a flash only (a group chat line, which the Legacy Viewer's
    /// Growl leaves out).
    pub notice: Option<Notice>,
}

impl World {
    /// Something to flash for and, with `notice`, to tell the system.
    pub(crate) fn ask_attention(&mut self, cause: Cause, notice: Option<Notice>) {
        self.attention.push(Attention { cause, notice });
    }

    /// A conversation message: every one flashes; a resident's IM is told
    /// to the system with its sender and text (GrowlManager::onInstantMessage,
    /// P2P sessions only), a group chat or conference line only when it
    /// mentions the agent (the Legacy Viewer tells them on a keyword alert).
    pub fn message_attention(&mut self, m: &ImMessage) {
        let line = self
            .social
            .ims
            .iter()
            .find(|s| s.other == m.session)
            .and_then(|s| s.lines.back())
            // only what a resident wrote (no system lines, no objects)
            .filter(|l| l.kind == ChatKind::Im && !l.source.is_nil() && l.source != self.agent_id && !self.mutes.is_muted_id(&l.source));
        let open = Open::Conversation(m.session);
        let (cause, notice) = match line {
            Some(l) if m.kind == ImKind::Private => (
                Cause::Message,
                Some(Notice {
                    // named as its toast names it: GrowlManager::
                    // onAvatarNameCache looks the name up as the toast does
                    // (indra/newview/growlmanager.cpp)
                    title: self.sender_name(l),
                    body: strip_me(&l.text).to_owned(),
                    open,
                }),
            ),
            Some(l) if crate::ui::chat::mentions(&l.text, &self.agent_id) => (
                Cause::Mention,
                Some(Notice {
                    title: self.session_title(&m.session),
                    // named as its toast names it (`World::notice_sender`)
                    body: format!("{}: {}", self.notice_sender(m.kind, l), strip_me(&l.text)),
                    open,
                }),
            ),
            _ => (Cause::Message, None),
        };
        self.ask_attention(cause, notice);
    }

    /// A line that arrived, if it holds a keyword (FSKeywords::
    /// chatContainsKeyword then notify): the keyword sound and "Keyword
    /// alert" told to the system with the sender and the text. `local`: a
    /// nearby chat line (objects' IMs and the notices shown there
    /// included). Never for a blocked `sender` (FSKeywords::notify); the
    /// callers leave out our own lines and the debug channel. True when it
    /// alerted.
    pub(crate) fn keyword_alert(&mut self, sender: Uuid, from: &str, text: &str, local: bool, open: Open) -> bool {
        if !crate::keywords::matches(from, text, local) || self.mutes.is_muted_id(&sender) {
            return false;
        }
        // matched on the complete name, shown as chat names the sender
        let shown = self.chat_name(&sender, from);
        let from = &*shown;
        let body = emote_line(from, text).unwrap_or_else(|| format!("{from}: {text}"));
        let notice = Notice {
            title: aurora_i18n::tr!("world-keyword-alert").to_owned(),
            body,
            open,
        };
        self.ask_attention(Cause::Keyword, Some(notice));
        true
    }

    /// A system notification of the notification just pushed: its title
    /// and body (the Legacy list names it, growl_notifications.xml).
    ///
    /// The notice is not settled yet (`Notifications::settle`): what RLVa's
    /// `@shownames` and `@showloc` hide of it is rewritten here, as it will
    /// be in the list.
    pub(crate) fn notice_of(&self, id: u64, open: Open) -> Option<Notice> {
        let n = self.notifications.list.iter().find(|n| n.id == id)?;
        let text = self.notifications.text_of(n);
        let (title, body) = if n.kind.as_received() {
            (n.title.clone(), n.body.clone())
        } else {
            let filter = self.rlva_filter_in(text.names);
            let body = if text.rewritten {
                filter.apply(&n.body).into_owned()
            } else {
                n.body.clone()
            };
            (filter.apply(&n.title).into_owned(), body)
        };
        Some(Notice { title, body, open })
    }
}

/// The text of an emote without its "/me" (FSCommon::is_irc_me_prefix).
fn strip_me(text: &str) -> &str {
    match text.get(..3) {
        Some(p) if p.eq_ignore_ascii_case("/me") && text[3..].starts_with([' ', '\'']) => text[3..].trim_start(),
        _ => text,
    }
}

/// An emote as a toast reads it, "Name waves" (LLToastIMPanel, with
/// FSCommon::is_irc_me_prefix); None for any other line.
pub(crate) fn emote_line(from: &str, text: &str) -> Option<String> {
    (strip_me(text).len() != text.len()).then(|| format!("{from}{}", &text[3..]))
}

#[cfg(test)]
mod tests {
    use super::{emote_line, strip_me};

    #[test]
    fn an_emote_reads_with_its_sender() {
        assert_eq!(emote_line("Jane", "/me waves").as_deref(), Some("Jane waves"));
        assert_eq!(emote_line("Jane", "/me's here").as_deref(), Some("Jane's here"));
        assert_eq!(emote_line("Jane", "/meow"), None);
        assert_eq!(emote_line("Jane", "hello"), None);
    }

    #[test]
    fn an_emote_loses_its_me() {
        assert_eq!(strip_me("/me waves"), "waves");
        assert_eq!(strip_me("/me's here"), "'s here");
        assert_eq!(strip_me("/meow"), "/meow");
        assert_eq!(strip_me("hello"), "hello");
        assert_eq!(strip_me("/m"), "/m");
    }
}
