//! Vulpex's share of the worn bridge: the Combat 2.0 reports and the tactical
//! pings the bridge relays, kept out of Aurora's `world/bridge.rs` so that a
//! sync with Aurora only meets the one-line hooks there.
//!
//! A child module of `world::bridge` (attached with `#[path]`), so it reads
//! the bridge's private state directly.

use super::*;

/// The bridge's owner-say tags that carry Vulpex traffic, hidden from chat
/// like Aurora's own `PRIVATE_TAGS`.
pub(super) const TAGS: [&str; 2] = ["<auroraCombat>", "<auroraTactical>"];

/// Most tactical pings kept between two frames: the rest wait in the
/// bridge's own queue.
const TACTICAL_QUEUE: usize = 32;

/// The Vulpex traffic received from the current worn bridge.
#[derive(Default)]
pub(crate) struct Traffic {
    /// Validated Combat 2.0 reports. They never reach the nearby-chat
    /// transcript as raw object protocol.
    combat: crate::combat::wire::Inbox,
    /// Tactical pings relayed by the bridge: sender and payload.
    pub(crate) tactical: Vec<(Uuid, String)>,
}

impl Bridge {
    /// Drain reports received since the application last handled network events.
    pub fn take_combat_events(&mut self) -> Vec<crate::combat::Event> {
        self.vulpex.combat.drain()
    }
    pub fn take_combat_loss(&mut self) -> u64 {
        self.vulpex.combat.take_loss()
    }
    pub fn clear_combat(&mut self) {
        self.vulpex.combat = Default::default();
    }

    /// An owner-say line of the current worn bridge: keep its Combat report
    /// or tactical ping, when the bridge is ready and worn in the main region.
    pub(super) fn vulpex_chat(&mut self, world: &World, chat: &ChatMessage) {
        let tactical = chat.message.starts_with("<auroraTactical>");
        let combat = chat.message.starts_with("<auroraCombat>");
        if !(tactical || combat)
            || !self.available()
            || !world
                .worn_attachment(&self.item)
                .and_then(|i| world.objects.get(i))
                .is_some_and(|o| o.full_id == chat.source_id && Some(o.key.region) == world.main_region)
        {
            return;
        }
        if tactical
            && let Some(body) = chat
                .message
                .strip_prefix("<auroraTactical>")
                .and_then(|s| s.strip_suffix("</auroraTactical>"))
            && let Some((sender, payload)) = body.split_once('|')
            && let Ok(sender) = Uuid::parse_str(sender)
            && self.vulpex.tactical.len() < TACTICAL_QUEUE
        {
            self.vulpex.tactical.push((sender, payload.to_owned()));
        }
        if combat
            && let Some(line) = chat
                .message
                .strip_prefix("<auroraCombat>")
                .and_then(|line| line.strip_suffix("</auroraCombat>"))
        {
            self.vulpex.combat.receive(line);
        }
    }
}
