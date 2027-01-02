// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llchatservicehistory.cpp
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llviewermessage.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/skins/default/xui/en/notifications.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! How a stored Chat Service row of an offer or of an automatic response
//! reads in a conversation and in the History window (#4891).
//!
//! The service keeps the raw body of every IM dialog a direct history
//! holds (`persisted_direct_dialog`): an inventory offer's item name, a
//! teleport offer's invitation followed by the SLURL its sender's viewer
//! appends (send_lures, indra/newview/llviewermessage.cpp), a teleport
//! request's or a friendship offer's message, an automatic response
//! without its prefix. The LL viewer 26.5 shows that body as an ordinary
//! IM (serviceMessage, llchatservicehistory.cpp). Aurora words such a row
//! like the line it shows or logs for the live offer (`teleport_invites`,
//! `inventory_offers`, `World::teleport_offer_sent`): matched plaintext
//! copies are reconciled individually (#5728), and otherwise the rows
//! would read as words the resident typed. Deliberately more than the
//! LL viewer shows. Ordinary IMs (dialog 0) and group invitations (3, from
//! a group, not the resident) read as they are.

use crate::world::chat_log::service::message::HistoryMessage;
use crate::world::inventory_offers::{item_label, kind_label};
use crate::world::notifications::im;
use crate::world::status::AUTO_RESPONSE;
use crate::world::teleport_invites::agent_link;
use aurora_net::chat_service::HistoryRow;
use uuid::Uuid;

/// How a stored row reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Presented {
    /// A notice of the viewer, a system line, with this text.
    Notice(String),
    /// Its sender's line, with this text: an automatic response after its
    /// "(auto-response)" prefix, as `World::on_status_im` shows it live.
    Line(String),
}

/// How `m` reads when it is not an ordinary message: `None` for a row of
/// dialog 0 or 3, a plaintext line, or a row of ours whose resident is not
/// known (`peer`). `agent`: who we are, for the offers we sent.
pub fn present(m: &HistoryMessage, agent: Uuid, peer: Option<Uuid>) -> Option<Presented> {
    let dialog = u8::try_from(m.dialog?).ok()?;
    let sender = m.from_id.unwrap_or_default();
    let ours = !agent.is_nil() && sender == agent;
    if dialog == AUTO_RESPONSE {
        return Some(Presented::Line(aurora_i18n::tr!(
            "world-status-auto-response",
            value0 = m.message.clone()
        )));
    }
    let to = if ours { Some(agent_link(peer?)) } else { None };
    let from = agent_link(sender);
    let text = match dialog {
        im::LURE_USER => {
            let (message, place) = split_lure(&m.message);
            let head = match to {
                Some(to) => with_message(aurora_i18n::tr!("common-teleport-offer-sent", name = to), &message),
                None => aurora_i18n::tr!("world-teleport-invites-offer-received", name = from, message = message)
                    .trim_end()
                    .to_owned(),
            };
            match place {
                // the chat shows a place link by its region and position
                Some(place) => format!("{head}\n{}", aurora_i18n::tr!("world-teleport-invites-place", place = place)),
                None => head,
            }
        }
        im::TELEPORT_REQUEST => {
            let message = m.message.replace('\r', "");
            match to {
                Some(to) => with_message(aurora_i18n::tr!("chat-service-teleport-request-sent", name = to), &message),
                None => aurora_i18n::tr!("world-teleport-invites-request-received", name = from, message = message)
                    .trim_end()
                    .to_owned(),
            }
        }
        im::INVENTORY_OFFERED => {
            let item = item_label(&m.message);
            match to {
                // the row does not say whether an item or a folder left
                Some(to) => aurora_i18n::tr!("chat-service-inventory-offer-sent", name = to, item = item),
                None => aurora_i18n::tr!("world-mod-gives-you", from = from, what = item),
            }
        }
        im::FRIENDSHIP_OFFERED => {
            let message = m.message.replace('\r', "");
            match to {
                Some(to) => with_message(aurora_i18n::tr!("chat-service-friendship-offer-sent", name = to), &message),
                None => with_message(aurora_i18n::tr!("world-mod-offers-you-friendship", from = from), &message),
            }
        }
        _ => return None,
    };
    Some(Presented::Notice(text))
}

/// Exact local transcript forms of a stored offer or automatic response.
/// The service keeps the wire body, not the notice logged by Aurora. Do
/// not let an offer consume an ordinary IM with the same wire body.
/// The received inventory notice includes its asset kind, which the
/// service does not store; enumerate only the existing log formats.
pub fn transcript_copies(row: &HistoryRow, agent: Uuid, peer: Uuid) -> Vec<(Uuid, String)> {
    let Ok(dialog) = u8::try_from(row.dialog) else {
        return Vec::new();
    };
    if dialog == AUTO_RESPONSE {
        let text = aurora_i18n::tr!("world-status-auto-response", value0 = row.message.clone());
        let normalized = text
            .split('\n')
            .map(|part| part.strip_suffix('\r').unwrap_or(part))
            .collect::<Vec<_>>()
            .join("\n");
        return vec![(row.from_id, normalized.trim_end_matches('\n').to_owned())];
    }
    if !matches!(
        dialog,
        im::LURE_USER | im::TELEPORT_REQUEST | im::INVENTORY_OFFERED | im::FRIENDSHIP_OFFERED
    ) {
        return Vec::new();
    }
    let ours = row.from_id == agent;
    let sender = Uuid::nil();
    let message = row.message.replace('\r', "");
    let notices = match (dialog, ours) {
        (im::LURE_USER, true) => vec![aurora_i18n::tr!("common-teleport-offer-sent", name = agent_link(peer))],
        (im::LURE_USER, false) => vec![aurora_i18n::tr!(
            "world-teleport-invites-offer-received",
            name = agent_link(row.from_id),
            message = message
        )],
        (im::TELEPORT_REQUEST, false) => vec![aurora_i18n::tr!(
            "world-teleport-invites-request-received",
            name = agent_link(row.from_id),
            message = message
        )],
        (im::FRIENDSHIP_OFFERED, false) => vec![
            format!(
                "{}\n{message}",
                aurora_i18n::tr!("world-mod-offers-you-friendship", from = agent_link(row.from_id))
            )
            .trim_end()
            .to_owned(),
        ],
        (im::INVENTORY_OFFERED, true) => {
            let item = item_label(&row.message);
            vec![
                aurora_i18n::tr!("world-inventory-offers-item-sent", item = item.clone()),
                aurora_i18n::tr!("world-inventory-offers-folder-sent", item = item),
            ]
        }
        (im::INVENTORY_OFFERED, false) => [0, 1, 2, 3, 5, 6, 7, 8, 10, 13, 20, 21, 49, 56, 57, -1]
            .into_iter()
            .map(|kind| {
                aurora_i18n::tr!(
                    "world-inventory-offers-received",
                    name = agent_link(row.from_id),
                    kind = kind_label(kind).to_lowercase(),
                    item = row.message.clone()
                )
            })
            .collect(),
        _ => Vec::new(),
    };
    notices
        .into_iter()
        .map(|text| (sender, text.trim_end_matches('\n').to_owned()))
        .collect()
}

/// A notice's title, then the resident's message on the lines below, as a
/// card puts them (`World::add_card`).
fn with_message(title: String, message: &str) -> String {
    if message.trim().is_empty() {
        title
    } else {
        format!("{title}\n{message}")
    }
}

/// A teleport offer's body as its sender's viewer sends it (send_lures,
/// llviewermessage.cpp): the invitation, then "\r\n" and the SLURL of where
/// the sender stands, which the invitation alone lacks. The invitation
/// without its carriage returns, as the live line shows it
/// (`World::rlva_teleport_message`), and the SLURL, when the last line is
/// one.
fn split_lure(body: &str) -> (String, Option<&str>) {
    let (message, last) = body.rsplit_once('\n').unwrap_or(("", body));
    let place = last.trim();
    if !place.is_empty() && crate::slurl::place_link(place).is_some() {
        (message.replace('\r', ""), Some(place))
    } else {
        (body.replace('\r', ""), None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: Uuid = Uuid::from_u128(1);
    const JANE: Uuid = Uuid::from_u128(2);
    const SLURL: &str = "http://maps.secondlife.com/secondlife/Ahern/128/64/22";

    fn row(from: Uuid, dialog: u8, text: &str) -> HistoryMessage {
        HistoryMessage {
            from: "Jane Doe".into(),
            from_id: Some(from),
            message: text.into(),
            msg_id: Some(String::new()),
            dialog: Some(dialog.into()),
            ..HistoryMessage::default()
        }
    }

    fn notice(from: Uuid, dialog: u8, text: &str) -> String {
        match present(&row(from, dialog, text), ME, Some(JANE)) {
            Some(Presented::Notice(text)) => text,
            other => panic!("not a notice: {other:?}"),
        }
    }

    #[test]
    fn a_teleport_offer_reads_as_one_with_its_place() {
        let text = notice(JANE, im::LURE_USER, &format!("Live music now\r\n{SLURL}"));
        let expected = aurora_i18n::tr!(
            "world-teleport-invites-offer-received",
            name = agent_link(JANE),
            message = "Live music now"
        );
        let place = aurora_i18n::tr!("world-teleport-invites-place", place = SLURL);
        assert_eq!(text, format!("{expected}\n{place}"));
        // ours: to whom, the invitation, then where we stood
        let text = notice(ME, im::LURE_USER, &format!("come\r\n{SLURL}"));
        let sent = aurora_i18n::tr!("common-teleport-offer-sent", name = agent_link(JANE));
        assert_eq!(text, format!("{sent}\ncome\n{place}"));
        // without an invitation, or without a place
        assert_eq!(notice(ME, im::LURE_USER, &format!("\r\n{SLURL}")), format!("{sent}\n{place}"));
        assert_eq!(notice(ME, im::LURE_USER, "no place here"), format!("{sent}\nno place here"));
    }

    #[test]
    fn requests_items_and_friendship_read_as_offers_both_ways() {
        let request = aurora_i18n::tr!(
            "world-teleport-invites-request-received",
            name = agent_link(JANE),
            message = "let me in"
        );
        assert_eq!(notice(JANE, im::TELEPORT_REQUEST, "let me in"), request.trim_end());
        let sent = aurora_i18n::tr!("chat-service-teleport-request-sent", name = agent_link(JANE));
        assert_eq!(notice(ME, im::TELEPORT_REQUEST, ""), sent);
        let given = aurora_i18n::tr!("world-mod-gives-you", from = agent_link(JANE), what = item_label("Club Notecard"));
        assert_eq!(notice(JANE, im::INVENTORY_OFFERED, "Club Notecard"), given);
        let offered = aurora_i18n::tr!(
            "chat-service-inventory-offer-sent",
            name = agent_link(JANE),
            item = item_label("Outfits")
        );
        assert_eq!(notice(ME, im::INVENTORY_OFFERED, "Outfits"), offered);
        let friendship = aurora_i18n::tr!("world-mod-offers-you-friendship", from = agent_link(JANE));
        assert_eq!(
            notice(JANE, im::FRIENDSHIP_OFFERED, "be my friend"),
            format!("{friendship}\nbe my friend")
        );
        let ours = aurora_i18n::tr!("chat-service-friendship-offer-sent", name = agent_link(JANE));
        assert_eq!(notice(ME, im::FRIENDSHIP_OFFERED, ""), ours);
    }

    #[test]
    fn an_automatic_response_gets_its_prefix_and_an_ordinary_im_reads_as_it_is() {
        let expected = aurora_i18n::tr!("world-status-auto-response", value0 = "Busy");
        assert_eq!(
            present(&row(JANE, AUTO_RESPONSE, "Busy"), ME, Some(JANE)),
            Some(Presented::Line(expected))
        );
        assert_eq!(present(&row(JANE, 0, "Busy"), ME, Some(JANE)), None);
        assert_eq!(present(&row(JANE, im::GROUP_INVITATION, "Join us"), ME, Some(JANE)), None);
        // a plaintext line has no dialog
        let line = HistoryMessage {
            dialog: None,
            ..row(JANE, 0, "Busy")
        };
        assert_eq!(present(&line, ME, Some(JANE)), None);
        // one of ours whose resident is not known reads as it is
        assert_eq!(present(&row(ME, im::LURE_USER, "come"), ME, None), None);
    }
}
