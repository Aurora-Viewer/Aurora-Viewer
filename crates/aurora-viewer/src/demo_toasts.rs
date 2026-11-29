//! AURORA_DEMO_TOASTS: a friend going offline then online, two messages of
//! one resident, a group chat message, then the list under the bell (`1`:
//! the messages toast only, `bell`: they stay listed) and, with `click` /
//! `minimized`, a click on the resident's entry (the Conversations window
//! closed / minimized before it). The Conversations button flashes while
//! the window is closed, its bar while it is minimized. `emote`: the second
//! message and the group's are emotes ("/me …"), toasted as "Name …".
//! `display`: the reported case reproduced (#5248): the group message comes
//! from "surekthx Resident", whose chosen display name is "Rina Regular",
//! and Nova's too, so that the toasts show which of the two names they use.

use aurora_net::NetEvent;
use uuid::Uuid;

/// The scenario, if asked: `1`, `bell`, `click`, `minimized`, `emote` or
/// `display`.
pub fn mode() -> Option<String> {
    std::env::var("AURORA_DEMO_TOASTS").ok()
}

/// Frame at which the list under the bell opens.
pub const LIST_AT: u64 = 1100;
/// Frame of the click on the resident's entry (`click`, `minimized`).
pub const CLICK_AT: u64 = 1250;

/// The friend whose status changes (Orion in the demo).
fn friend() -> Uuid {
    Uuid::from_u128(0xD0D0_0000_0000_0000_0000_0000_0000_0000 | 102)
}

fn im(agent: Uuid, from: Uuid, name: &str, dialog: u8, session: Uuid, text: &str, bucket: &[u8]) -> NetEvent {
    NetEvent::InstantMessage(aurora_net::InstantMessage {
        from_agent_id: from,
        from_name: name.into(),
        to_agent_id: agent,
        dialog,
        session_id: session,
        message: text.into(),
        offline: false,
        from_group: false,
        binary_bucket: bucket.to_vec(),
        timestamp: 0,
    })
}

/// The events of `frame`.
pub fn events(frame: u64, agent: Uuid) -> Vec<NetEvent> {
    use super::{DEMO_GROUP1, DEMO_NOVA, DEMO_TESS};
    let emote = mode().as_deref() == Some("emote");
    let said = |plain: &str, as_emote: &str| if emote { format!("/me {as_emote}") } else { plain.to_owned() };
    match frame {
        // `display`: the names of the report, chosen by the residents
        // (surekthx Resident is now Rina Regular), so that a toast shows
        // which of the two it uses.
        500 if mode().as_deref() == Some("display") => vec![NetEvent::DisplayNames {
            names: vec![
                aurora_net::AvatarNameData {
                    id: DEMO_NOVA,
                    username: "nova.example".into(),
                    display_name: "Nova ✦ Example".into(),
                    legacy_first: "Nova".into(),
                    legacy_last: "Exemple".into(),
                    ..Default::default()
                },
                aurora_net::AvatarNameData {
                    id: DEMO_TESS,
                    username: "surekthx.resident".into(),
                    display_name: "Rina Regular".into(),
                    legacy_first: "surekthx".into(),
                    legacy_last: "Resident".into(),
                    ..Default::default()
                },
            ],
            bad_ids: Vec::new(),
            max_age: Some(3600),
        }],
        700 => vec![NetEvent::FriendsOnline {
            ids: vec![friend()],
            online: false,
        }],
        760 => vec![NetEvent::FriendsOnline {
            ids: vec![friend()],
            online: true,
        }],
        820 => vec![im(
            agent,
            DEMO_NOVA,
            "Nova Exemple",
            0,
            Uuid::nil(),
            aurora_i18n::tr!("demo-toast-hello"),
            b"",
        )],
        880 => vec![im(
            agent,
            DEMO_NOVA,
            "Nova Exemple",
            0,
            Uuid::nil(),
            &said(aurora_i18n::tr!("demo-toast-are-you-there"), aurora_i18n::tr!("demo-toast-emote")),
            b"",
        )],
        940 => {
            let display = mode().as_deref() == Some("display");
            let text = if display {
                aurora_i18n::tr!("demo-toast-conference-message").to_owned()
            } else {
                said(
                    aurora_i18n::tr!("demo-toast-group-message"),
                    aurora_i18n::tr!("demo-toast-group-emote"),
                )
            };
            vec![im(
                agent,
                DEMO_TESS,
                if display { "surekthx Resident" } else { "Tess Touch" },
                17,
                DEMO_GROUP1,
                &text,
                b"Aurora Builders\0",
            )]
        }
        _ => Vec::new(),
    }
}
