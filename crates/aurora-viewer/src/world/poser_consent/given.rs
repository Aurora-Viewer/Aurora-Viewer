//! Who may pose us: the residents whose posing request we accepted, for the
//! poser's "Can pose me" list. It is our side of the consent, kept by this
//! viewer alone: what we answered to a script dialog, on this computer.
//!
//! Nothing is asked of the other viewer, and nothing of ours is written on
//! the grid (AGENTS.md, "No data of our own in shared places"). Everything
//! comes from what any viewer shows us: the dialogs and the line their bridge
//! (`world/bridge/query.lsl`) sends us, known by its name, its owner and the
//! channel it answers on. A resident on another viewer has the same through
//! `who` and `stop` in nearby chat.
//!
//! The list follows what their bridge confirms, never what we pressed:
//! - the dialog on how to stop, after our Yes, is the permission given;
//! - the line said to us when posing stops is the permission taken back,
//!   whichever way (its Stop, `stop` in nearby chat, or our list's Stop).
//!
//! What it cannot know: a poser who removes us from their own list tells
//! nobody. Our Stop then stays without an answer, and the row says so.
use super::{
    CHAT_RANGE, World, distance, present,
    saved::{Permissions, Person},
};
use crate::world::{bridge, names::NameOptions};
use aurora_net::{ChatMessage, ChatSourceType, ChatType, NetCommand, NetEvent, bridge::query::POSE_STOP_CHANNEL};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use uuid::Uuid;

/// A dialog that comes this soon after our answer, or after our `who`, is
/// the reply to it.
const REPLY: Duration = Duration::from_secs(30);
/// Our Stop is not heard past this: their bridge says it at once.
const STOP_WAIT: Duration = Duration::from_secs(8);

/// The account's file on one grid (`grid` from `chat_log::grid_name`).
pub fn file_name(grid: &str) -> String {
    format!("posing_given-{grid}.json")
}

/// The channel their bridge hears its dialogs' buttons on (`query.lsl`,
/// POSE_DIALOG_CHANNEL): from the first seven hex digits of its key.
pub fn dialog_channel(bridge: Uuid) -> i32 {
    -0x4000_0000 - (bridge.as_u128() >> 100) as i32
}

/// A posing request on our screen.
struct Asked {
    object: Uuid,
    /// The label of "Yes, always", which bridges before 1.46 do not offer.
    always: Option<String>,
    no: String,
    /// Our Yes: "always" or not, and when.
    answered: Option<(bool, Instant)>,
}

/// The Stop button of the last dialog their bridge showed us, good while
/// they stay in the region.
struct StopButton {
    object: Uuid,
    label: String,
}

/// What can be done now about someone's permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// Their bridge's own Stop button takes it back.
    Here,
    /// `stop` in nearby chat does, for everyone near us at once.
    Near,
    /// In the region, too far to hear us.
    Far,
    /// Not in the region.
    Away,
    /// Our Stop went out.
    Stopping,
    /// Nothing came back; `near`: nearby chat is worth a try.
    NoAnswer { near: bool },
}

/// One row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: Uuid,
    pub name: String,
    /// When we said "Yes, always"; None for a permission that ends with this
    /// region.
    pub since: Option<i64>,
    pub standing: Standing,
}

#[derive(Default)]
pub struct Given {
    region: Option<u64>,
    /// Who we answered "Yes, always".
    pub saved: Permissions,
    /// Who may pose us in this region only, and their name.
    here: HashMap<Uuid, String>,
    asked: HashMap<Uuid, Asked>,
    buttons: HashMap<Uuid, StopButton>,
    /// Our last `who` in nearby chat.
    who: Option<Instant>,
    stopping: HashMap<Uuid, Instant>,
    /// Whose bridge spoke to us before we saw them, and when: on our arrival
    /// in a region its dialogs can come first.
    unseen: HashMap<Uuid, Instant>,
}

/// `id` is in our region, in sight or on the map.
fn in_region(world: &World, id: Uuid) -> bool {
    present(world, id)
        || world
            .main_region
            .and_then(|region| world.coarse.get(&region))
            .is_some_and(|positions| positions.iter().any(|(there, _)| *there == id))
}

/// `id` hears what we say in nearby chat.
fn near(world: &World, id: Uuid) -> bool {
    distance(world, id).is_some_and(|d| d <= CHAT_RANGE)
}

/// Their name as it is, for the list while they are away: what RLVa hides is
/// hidden when it is drawn. `dialog`: the name their dialog came with.
fn full_name(world: &World, id: Uuid, dialog: &str) -> String {
    let known = world.social.avatar_names.raw(&id);
    known.map_or_else(|| dialog.to_owned(), |n| n.complete(&NameOptions::default()))
}

impl Given {
    /// What the grid sends us, before anything hides it: only what another
    /// resident's bridge says is read.
    pub fn heard(&mut self, world: &World, event: &NetEvent, now: Instant) {
        // our arrival may be in the same batch, with no frame since
        if self.region != world.main_region {
            self.enter(world);
        }
        match event {
            NetEvent::ScriptDialog {
                object_id,
                object_name,
                owner_name,
                owner_id,
                channel,
                buttons,
                ..
            } if object_name == bridge::NAME
                && !owner_id.is_nil()
                && *owner_id != world.agent_id
                && *channel == dialog_channel(*object_id) =>
            {
                if !in_region(world, *owner_id) {
                    self.unseen.insert(*owner_id, now);
                }
                match buttons.as_slice() {
                    [_, middle @ .., no] if middle.len() < 2 => {
                        let asked = Asked {
                            object: *object_id,
                            always: middle.first().cloned(),
                            no: no.clone(),
                            answered: None,
                        };
                        self.asked.insert(*owner_id, asked);
                    }
                    [stop] => {
                        let button = StopButton {
                            object: *object_id,
                            label: stop.clone(),
                        };
                        self.buttons.insert(*owner_id, button);
                        self.told(world, *owner_id, owner_name, now);
                    }
                    _ => {}
                }
            }
            NetEvent::Chat(chat) if self.is_stop(world, chat) => self.forget(chat.owner_id),
            _ => {}
        }
    }

    /// The only line a bridge says to another resident: posing stopped. A
    /// script error of theirs comes as a debug message.
    fn is_stop(&self, world: &World, chat: &ChatMessage) -> bool {
        chat.from_name == bridge::NAME
            && chat.source_type == ChatSourceType::Object
            && !chat.owner_id.is_nil()
            && chat.owner_id != world.agent_id
            && !matches!(
                chat.chat_type,
                ChatType::OwnerSay | ChatType::Debug | ChatType::StartTyping | ChatType::StopTyping
            )
    }

    /// The bridge of `owner` showed us a dialog with its Stop button alone:
    /// they may pose us.
    fn told(&mut self, world: &World, owner: Uuid, dialog_name: &str, now: Instant) {
        // whatever became of a Stop before: this button is good
        self.stopping.remove(&owner);
        let recent = |at: Instant| now.duration_since(at) < REPLY;
        let asked = self.asked.remove(&owner);
        let answered = asked.as_ref().and_then(|a| a.answered).filter(|(_, at)| recent(*at));
        let always = match answered {
            Some((always, _)) => always,
            None if self.saved.contains(owner) => return,
            // a request we did not see answered, or the reply to our `who`,
            // which does not say how long it lasts: for this region, at least
            None if asked.is_some() || self.who.is_some_and(recent) || self.here.contains_key(&owner) => false,
            // told of it out of the blue: their saved permission serves
            None => true,
        };
        let name = full_name(world, owner, dialog_name);
        if always {
            self.here.remove(&owner);
            self.saved.add(Person {
                id: owner,
                name,
                since: chrono::Utc::now().timestamp(),
            });
        } else {
            // (asked again, so they no longer had the saved one)
            self.saved.remove(owner);
            self.here.insert(owner, name);
        }
    }

    /// What leaves for the grid: our answer to a posing request, and our
    /// `who`.
    pub fn sent(&mut self, command: &NetCommand, now: Instant) {
        match command {
            NetCommand::ScriptDialogReply {
                object_id, channel, label, ..
            } if *channel == dialog_channel(*object_id) => {
                self.asked.retain(|_, asked| asked.object != *object_id || asked.no != *label);
                for asked in self.asked.values_mut().filter(|asked| asked.object == *object_id) {
                    asked.answered = Some((asked.always.as_deref() == Some(label), now));
                }
            }
            NetCommand::Chat { message, channel, .. } if *channel == POSE_STOP_CHANNEL && message.trim().eq_ignore_ascii_case("who") => {
                self.who = Some(now);
            }
            _ => {}
        }
    }

    /// We are in another region: nothing of the last one holds.
    fn enter(&mut self, world: &World) {
        self.region = world.main_region;
        self.here.clear();
        self.asked.clear();
        self.buttons.clear();
        self.stopping.clear();
        self.unseen.clear();
    }

    /// `id` is in our region, as far as we know.
    fn is_here(&self, world: &World, id: Uuid) -> bool {
        in_region(world, id) || self.unseen.contains_key(&id)
    }

    /// Each frame: what holds in one region ends with it, ours or theirs. A
    /// teleport alone ends nothing: inside the region, or failed, it leaves the
    /// poser where they are, with our consent.
    pub fn sync(&mut self, world: &World, now: Instant) {
        if self.region != world.main_region {
            self.enter(world);
        }
        self.unseen
            .retain(|id, at| !in_region(world, *id) && now.duration_since(*at) < REPLY);
        let unseen = &self.unseen;
        let here = |id: &Uuid| in_region(world, *id) || unseen.contains_key(id);
        // a bridge worn again has another key: its old Stop button is no use
        // once they left, even if they come back
        self.here.retain(|id, _| here(id));
        self.asked.retain(|id, _| here(id));
        self.buttons.retain(|id, _| here(id));
        self.stopping.retain(|id, _| here(id));
    }

    fn standing(&self, world: &World, id: Uuid, now: Instant) -> Standing {
        if !self.is_here(world, id) {
            return Standing::Away;
        }
        match self.stopping.get(&id) {
            Some(at) if now.duration_since(*at) < STOP_WAIT => Standing::Stopping,
            Some(_) => Standing::NoAnswer { near: near(world, id) },
            None => self.way(world, id),
        }
    }

    /// How their bridge would hear our Stop now.
    fn way(&self, world: &World, id: Uuid) -> Standing {
        if self.buttons.contains_key(&id) {
            Standing::Here
        } else if near(world, id) {
            Standing::Near
        } else {
            Standing::Far
        }
    }

    pub fn is_empty(&self) -> bool {
        self.saved.people().is_empty() && self.here.is_empty()
    }

    /// Everyone who may pose us: those of the region first, then the latest.
    pub fn entries(&self, world: &World, now: Instant) -> Vec<Entry> {
        let mut entries: Vec<Entry> = self
            .here
            .iter()
            .map(|(id, name)| (*id, name, None))
            .chain(self.saved.people().iter().map(|p| (p.id, &p.name, Some(p.since))))
            .map(|(id, name, since)| Entry {
                id,
                name: name.clone(),
                since,
                standing: self.standing(world, id, now),
            })
            .collect();
        entries.sort_by_key(|e| (e.standing == Standing::Away, std::cmp::Reverse(e.since.unwrap_or(i64::MAX)), e.id));
        entries
    }

    /// Take our permission back from `id`: the command to send, or None when
    /// they would not hear it. The row goes once their bridge confirms it.
    pub fn stop(&mut self, world: &World, id: Uuid, now: Instant) -> Option<NetCommand> {
        if !self.is_here(world, id) {
            return None;
        }
        if self.stopping.contains_key(&id) {
            // it went unanswered: that button may be a bridge's worn before
            self.buttons.remove(&id);
        }
        let command = match self.way(world, id) {
            // as if we pressed Stop in the dialog, which we were shown
            Standing::Here => {
                let button = self.buttons.get(&id)?;
                NetCommand::ScriptDialogReply {
                    sender: None,
                    object_id: button.object,
                    channel: dialog_channel(button.object),
                    index: 0,
                    label: button.label.clone(),
                }
            }
            // as if we typed it
            Standing::Near => NetCommand::Chat {
                message: "stop".into(),
                channel: POSE_STOP_CHANNEL,
                chat_type: ChatType::Normal,
            },
            _ => return None,
        };
        self.stopping.insert(id, now);
        Some(command)
    }

    /// `id` off the list: posing stopped, or we no longer want the row.
    pub fn forget(&mut self, id: Uuid) {
        self.saved.remove(id);
        self.here.remove(&id);
        self.stopping.remove(&id);
    }
}
