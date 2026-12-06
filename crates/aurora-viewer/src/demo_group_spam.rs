//! AURORA_DEMO_GROUP_SPAM=1|off: Tess's group messages, some linking to a
//! region (`group_spam`), to watch the filter (on for every group this
//! run, `off` left off; `App`): every 5 s, in turn, spam into the open
//! Aurora Builders chat, a plain message there, and spam inviting into the
//! closed Plaza Market chat (Northern Wolves' chat is blocked in the demo).

use super::{DEMO_GROUP1, DEMO_GROUP3, DEMO_TESS};
use aurora_net::NetEvent;
use uuid::Uuid;

/// The first message's frame, once the demo's group chat is open.
const FIRST: u64 = 900;

/// Frames between two messages (5 s at 60 fps).
const EVERY: u64 = 300;

/// This frame's message, if one is due.
pub fn events(frame: u64, agent: Uuid) -> Option<NetEvent> {
    std::env::var_os("AURORA_DEMO_GROUP_SPAM")?;
    if frame < FIRST || !(frame - FIRST).is_multiple_of(EVERY) {
        return None;
    }

    let n = (frame - FIRST) / EVERY;
    // her name, as in the demo's other group messages (`snooze_message`)
    let tess = || String::from("Tess Touch");
    let im = |message: String| {
        NetEvent::InstantMessage(aurora_net::InstantMessage {
            from_agent_id: DEMO_TESS,
            from_name: tess(),
            to_agent_id: agent,
            dialog: 17,
            session_id: DEMO_GROUP1,
            message,
            offline: false,
            from_group: false,
            binary_bucket: b"Aurora Builders\0".to_vec(),
            timestamp: 0,
        })
    };
    Some(match n % 3 {
        0 => im(aurora_i18n::tr!("group-spam-demo-spam").into()),
        1 => im(aurora_i18n::tr!("group-spam-demo-plain").into()),
        _ => NetEvent::SessionInvite(aurora_net::SessionInvite {
            session: DEMO_GROUP3,
            from: DEMO_TESS,
            from_name: tess(),
            message: aurora_i18n::tr!("group-spam-demo-invite").into(),
            session_name: aurora_i18n::tr!("common-plaza-market").into(),
            offline: false,
            timestamp: 0,
        }),
    })
}
