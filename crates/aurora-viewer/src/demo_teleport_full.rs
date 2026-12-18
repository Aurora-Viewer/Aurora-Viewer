//! `AURORA_DEMO_TELEPORT_FULL[=<cap>]` (40 by default): a full neighbour
//! for "Wait for a spot" (`world/teleport_wait.rs`). A teleport to another
//! region is refused as a full region does (AlertInfo `FullRegionTryAgain`)
//! for 90 s after the first refusal; the map shows `cap` avatars there, one
//! fewer after 45 s and two fewer after 90 s. A wait therefore sends one
//! teleport that is still refused (the map lags behind the region), learns
//! the lower count, and gets in with the next one.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The refused region and when it first refused.
static FULL: Mutex<Option<((u16, u16), Instant)>> = Mutex::new(None);

const STEP: Duration = Duration::from_secs(45);

fn cap() -> Option<u8> {
    let value = std::env::var("AURORA_DEMO_TELEPORT_FULL").ok()?;
    Some(value.trim().parse().ok().filter(|c| *c >= 2).unwrap_or(40))
}

/// Whether a teleport to `grid` is refused for a full region now.
pub fn refuse(grid: (u16, u16), now: Instant) -> bool {
    if cap().is_none() {
        return false;
    }
    let Ok(mut full) = FULL.lock() else {
        return false;
    };
    let since = match *full {
        Some((g, since)) if g == grid => since,
        _ => {
            *full = Some((grid, now));
            now
        }
    };
    now.duration_since(since) < STEP * 2
}

/// The map's avatar count of `grid`, while it is the full region.
pub fn agents(grid: (u16, u16), now: Instant) -> Option<u8> {
    let cap = cap()?;
    let full = FULL.lock().ok()?;
    let (g, since) = (*full)?;
    if g != grid {
        return None;
    }
    let steps = (now.duration_since(since).as_secs() / STEP.as_secs()).min(2) as u8;
    Some(cap - steps)
}

/// The simulator's TeleportFailed for a full region.
pub fn failure() -> aurora_net::NetEvent {
    aurora_net::NetEvent::TeleportFailed {
        reason: "The region you are attempting to enter is currently full.".into(),
        code: Some("FullRegionTryAgain".into()),
        region: String::new(),
    }
}
