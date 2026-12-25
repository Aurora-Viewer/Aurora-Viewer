// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llmessage/llinstantmessage.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! AURORA_DEMO_FRIEND_PROMPT: the friendship offer in the middle of the view
//! (#465), turned on for the run without saving it. Orion, who stands in the
//! plaza, offers friendship with a message; with `queue`, `next`, `later`
//! and `decline` Nova and Tess, who are elsewhere, ask after them. `sent`: we
//! ask Orion instead, who accepts. `card`: the first is put off, then the
//! conversation opens on its card. The offers still waiting at the end of the
//! run are kept for the next one, which shows them again
//! (`world/friend_offers.rs`); `kept` sends no new offer, to see only those.

use aurora_net::NetEvent;
use uuid::Uuid;

/// The scenario, if asked.
pub fn mode() -> Option<String> {
    std::env::var("AURORA_DEMO_FRIEND_PROMPT")
        .ok()
        .filter(|m| !m.is_empty() && m != "0")
}

pub const FIRST_AT: u64 = 700;
/// Frame at which the first offer is answered.
pub const ANSWER_AT: u64 = 1100;
/// Frame at which Orion accepts our offer.
const ACCEPTED_AT: u64 = 900;

/// IM_FRIENDSHIP_ACCEPTED: `from` takes the friendship we offered.
fn accepted(agent: Uuid, from: Uuid, name: &str) -> NetEvent {
    let mut event = offer(agent, from, name, 4, "");
    if let NetEvent::InstantMessage(im) = &mut event {
        im.dialog = crate::world::notifications::im::FRIENDSHIP_ACCEPTED;
    }
    event
}

/// IM_FRIENDSHIP_OFFERED (llinstantmessage.h): its session id is the
/// transaction the answer carries.
fn offer(agent: Uuid, from: Uuid, name: &str, tx: u128, text: &str) -> NetEvent {
    NetEvent::InstantMessage(aurora_net::InstantMessage {
        from_agent_id: from,
        from_name: name.into(),
        to_agent_id: agent,
        dialog: crate::world::notifications::im::FRIENDSHIP_OFFERED,
        session_id: Uuid::from_u128(0xF41E_0000_0000_0000_0000_0000_0000_0000 | tx),
        message: text.into(),
        offline: false,
        from_group: false,
        binary_bucket: Vec::new(),
        timestamp: 0,
    })
}

/// Who asks first: a resident of the plaza, to be seen when they do.
pub const ORION: Uuid = crate::demo::DEMO_LOUP;
/// Residents who are not friends yet. The demo's display names follow the
/// last byte of the id: 4 is "Nova ♪", 7 "Tess ✨".
pub const NOVA: Uuid = Uuid::from_u128(0xF41E_0000_0000_0000_0000_0000_0000_0004);
pub const TESS: Uuid = Uuid::from_u128(0xF41E_0000_0000_0000_0000_0000_0000_0007);

/// The events of `frame`, at 60 frames a second.
pub fn events(mode: &str, frame: u64, agent: Uuid) -> Vec<NetEvent> {
    let several = matches!(mode, "queue" | "next" | "later" | "decline");
    let hello = aurora_i18n::tr!("demo-friend-prompt-message");
    match frame {
        _ if mode == "kept" => Vec::new(),
        FIRST_AT if mode == "sent" => Vec::new(),
        ACCEPTED_AT if mode == "sent" => vec![accepted(agent, ORION, "Orion Example")],
        FIRST_AT => vec![offer(agent, ORION, "Orion Example", 1, hello)],
        860 if several => vec![offer(agent, NOVA, "Nova Example", 2, hello)],
        900 if several => vec![offer(agent, TESS, "Tess Touch", 3, "")],
        _ => Vec::new(),
    }
}
