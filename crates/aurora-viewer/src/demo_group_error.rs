//! `AURORA_DEMO_GROUP_ERROR=kept|late|lost`: the group chat service fails on
//! our messages (`world::sent_copies`). At the 10th second in world we write
//! in the Aurora Builders chat; the demo server answers that line, and any
//! typed there afterwards, with a failed "message" event and a generic code,
//! and with its copy of the message as the grid sends one: before the error
//! (`kept`), 5 seconds after it (`late`) or never (`lost`).

use super::{DEMO_AGENT, DEMO_GROUP1};
use crate::world::World;
use crate::world::groups::dialog;
use aurora_net::NetEvent;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Kept,
    Late,
    Lost,
}

fn mode() -> Option<Mode> {
    static MODE: OnceLock<Option<Mode>> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("AURORA_DEMO_GROUP_ERROR").ok()?.as_str() {
        "kept" => Some(Mode::Kept),
        "late" => Some(Mode::Late),
        "lost" => Some(Mode::Lost),
        _ => None,
    })
}

/// The copies of `late`, each with its time.
static LATE: Mutex<Vec<(Instant, NetEvent)>> = Mutex::new(Vec::new());

/// The demo server's answer to a line of ours in the Aurora Builders chat.
pub fn reply(session: Uuid, text: &str) -> Vec<NetEvent> {
    let Some(mode) = mode().filter(|_| session == DEMO_GROUP1) else {
        return Vec::new();
    };
    let copy = NetEvent::InstantMessage(aurora_net::InstantMessage {
        from_agent_id: DEMO_AGENT,
        from_name: "Aurora Demo".into(),
        to_agent_id: DEMO_AGENT,
        dialog: dialog::SESSION_SEND,
        session_id: session,
        message: text.to_owned(),
        offline: false,
        from_group: false,
        binary_bucket: Vec::new(),
        timestamp: 0,
    });
    let error = NetEvent::SessionError {
        session,
        event: "message".into(),
        error: "generic".into(),
    };
    match mode {
        Mode::Kept => vec![copy, error],
        Mode::Late => {
            if let Ok(mut late) = LATE.lock() {
                late.push((Instant::now() + Duration::from_secs(5), copy));
            }
            vec![error]
        }
        Mode::Lost => vec![error],
    }
}

/// Every frame in world: our line at the 10th second, then the late copies.
pub fn frame(world: &mut World) {
    static START: OnceLock<Instant> = OnceLock::new();
    static SAID: OnceLock<()> = OnceLock::new();
    if mode().is_none() {
        return;
    }
    let now = Instant::now();
    if now.duration_since(*START.get_or_init(|| now)) >= Duration::from_secs(10) && SAID.set(()).is_ok() {
        world.start_group_chat(DEMO_GROUP1, false);
        world.send_session_im(DEMO_GROUP1, aurora_i18n::tr!("demo-group-error-message"));
    }
    let due: Vec<NetEvent> = match LATE.lock() {
        Ok(mut late) => late.extract_if(.., |(at, _)| *at <= now).map(|(_, copy)| copy).collect(),
        Err(_) => Vec::new(),
    };
    for copy in due {
        world.apply(copy);
    }
}
