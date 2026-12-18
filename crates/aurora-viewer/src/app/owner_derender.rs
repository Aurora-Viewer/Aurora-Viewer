// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/fsareasearch.cpp, newview/fsareasearch.h
//     Copyright (c) 2012 Techwolf Lupindo
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! "Derender everything they own" (world/owner_derender.rs): the menus'
//! action, and the reads of the owners of new objects while a rule exists,
//! ObjectSelect / ObjectDeselect in packets as Area Search reads them
//! (app/area_search.rs, FSAreaSearch::requestObjectProperties), each object
//! once (world/owner_memory.rs keeps them across sessions).
//!
//! Area Search reads when the user opens it; these reads also run on their
//! own, in every region reached while a rule is saved. So only the few
//! seconds after the user makes a rule go at Area Search's pace; the rest
//! is a trickle (`BACKGROUND_PACKET` objects per region every
//! `BACKGROUND_EVERY`), nearest objects first, to keep the load on the
//! simulator well below what opening Area Search costs.
use super::area_search::{IN_FLIGHT, PACKET, TIMEOUT, property_commands};
use super::*;
use crate::world::derender::{Entry, Kind};
use crate::world::objects::ObjKey;
use aurora_net::RegionHandle;
use aurora_net::build::ObjectProps;
use std::collections::HashMap;
use std::time::Duration;
use uuid::Uuid;

/// An object menu's owner not known yet: its properties are awaited this long.
const PENDING_FOR: Duration = Duration::from_secs(10);

/// After the user makes a rule, its owner's objects are read at Area
/// Search's pace (`PACKET`, `IN_FLIGHT`) this long.
const BURST_FOR: Duration = Duration::from_secs(15);

/// Otherwise at most this many objects per packet and in flight per
/// region…
const BACKGROUND_PACKET: usize = 32;

/// …and a packet per region this often: 64 objects a second at most, a
/// busy region's few thousand root objects in about a minute.
const BACKGROUND_EVERY: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(super) struct Reads {
    /// Objects whose properties were asked for, and when.
    asked: HashMap<Uuid, (ObjKey, Instant)>,
    /// Waiting for room in flight.
    queue: Vec<(ObjKey, Uuid)>,
    /// "Derender everything they own" asked on an object whose owner was not
    /// known: done when its properties come.
    pending: Vec<(Uuid, bool, Instant)>,
    /// Area Search's pace until then: the user just made a rule.
    burst_until: Option<Instant>,
    /// The next background packets, not before then.
    next_background: Option<Instant>,
}

impl Reads {
    /// One of our reads: its reply stays out of the build tools' cache, as
    /// Area Search's do.
    pub(super) fn expects(&self, id: &Uuid) -> bool {
        self.asked.contains_key(id)
    }
}

impl App {
    /// The menus' "Derender everything they own" on an avatar (the owner) or
    /// on an object (its owner, once known).
    pub(super) fn derender_owner_of(&mut self, id: Uuid, permanent: bool, object: bool) {
        let w = &self.world;
        let idx = w.objects.index_of_uuid(&id);
        if !object {
            self.derender_owner(id, permanent);
            return;
        }
        // gone between the menu and the click: no owner to name
        if idx.and_then(|i| w.objects.get(i)).is_none_or(|o| o.is_avatar()) {
            log::info!("owner derender on {id} refused: the object is gone");
            return;
        }
        let root = idx.map(|i| context_menu::linkset_root(w, i));
        let root_id = root.and_then(|i| w.objects.get(i)).map_or(id, |o| o.full_id);
        let props = self.build.props.get(&root_id).or_else(|| self.interactions.props.get(&root_id));
        // a group-deeded object is owned by its group: not a resident
        if props.is_some_and(|p| p.owner_id == p.group_id && !p.group_id.is_nil()) {
            log::info!("owner derender on {root_id} refused: group-owned");
            return;
        }
        let known = props
            .map(|p| p.owner_id)
            .or_else(|| root.and_then(|i| w.objects.get(i)).map(|o| o.owner_id))
            .filter(|o| !o.is_nil());
        match known {
            Some(owner) => self.derender_owner(owner, permanent),
            None => {
                if let Some(o) = root.and_then(|i| self.world.objects.get(i)) {
                    let handle = o.key.region;
                    self.send(NetCommand::RequestObjectProperties { handle, object: root_id });
                }
                self.owner_reads.pending.push((root_id, permanent, Instant::now()));
            }
        }
    }

    fn derender_owner(&mut self, owner: Uuid, permanent: bool) {
        if owner.is_nil() {
            log::info!("owner derender refused: no owner");
            return;
        }
        // our own objects: the narrower rule, temporary only (`Mine`)
        let permanent = permanent && owner != self.world.agent_id;
        // a name not known yet is filled in when it comes
        // (send_derender_requests)
        let name = self.world.legacy_name(&owner).unwrap_or_else(|| self.world.social.name_of(&owner));
        let name = if name == "…" {
            self.world.social.want_name(owner);
            String::new()
        } else {
            name
        };
        let entry = Entry {
            name,
            region: String::new(),
            kind: Kind::Resident,
            date: crate::world::derender::now_secs(),
            permanent,
        };
        log::info!("owner derender {owner} (permanent: {permanent})");
        self.owner_reads.burst_until = Some(Instant::now() + BURST_FOR);
        let found = self.world.add_owner_rule(owner, entry);
        self.take_out_owned(&found);
    }

    /// Their root objects leave the world, out of the build tools'
    /// selection first (deselectObjectOnly, as `derender_one`); a seat the
    /// rule spares keeps its selection.
    fn take_out_owned(&mut self, found: &[(Uuid, Uuid)]) {
        if found.is_empty() {
            return;
        }
        let keys: Vec<ObjKey> = found
            .iter()
            .filter(|(id, _)| !self.world.owner_rule_spares(id))
            .filter_map(|(id, _)| self.world.objects.index_of_uuid(id))
            .flat_map(|root| self.world.objects.subtree(root))
            .filter_map(|i| self.world.objects.get(i).map(|o| o.key))
            .filter(|k| self.build.is_selected(k))
            .collect();
        if !keys.is_empty() {
            self.build.deselect(&self.world, &keys);
            self.flush_build();
        }
        if self.world.take_out_owned(found) {
            // we sat on one: gAgent.standUp()
            self.send(NetCommand::OneShotControl(control::STAND_UP));
        }
    }

    /// Object properties came: an object menu's pending owner, and the
    /// objects of a rule's owner leave the world.
    pub(super) fn owner_derender_properties(&mut self, props: &[ObjectProps]) {
        for p in props {
            self.owner_reads.asked.remove(&p.object_id);
        }
        let now = Instant::now();
        let pending = std::mem::take(&mut self.owner_reads.pending);
        for (object, permanent, at) in pending {
            if let Some(p) = props.iter().find(|p| p.object_id == object) {
                if p.owner_id == p.group_id && !p.group_id.is_nil() {
                    log::info!("owner derender on {object} refused: group-owned");
                } else {
                    self.derender_owner(p.owner_id, permanent);
                }
            } else if now.saturating_duration_since(at) < PENDING_FOR {
                self.owner_reads.pending.push((object, permanent, at));
            }
        }
        let found = self.world.owned_by_rules(props);
        self.take_out_owned(&found);
    }

    /// The names of the rules listed before they came, a rule loaded
    /// without one included (every 0.5 s, with `send_derender_requests`).
    pub(super) fn name_owner_rules(&mut self) {
        for owner in self.world.derender.owners.unnamed() {
            let name = self.world.legacy_name(&owner).unwrap_or_else(|| self.world.social.name_of(&owner));
            if name == "…" {
                // asked once; a name already on its way is not asked again
                self.world.social.want_name(owner);
            } else if self.world.derender.owners.rename(&owner, &name) {
                self.world.derender.generation = self.world.derender.generation.wrapping_add(1);
            }
        }
    }

    /// Each frame while a rule exists: the owners of new root objects asked
    /// for, nearest first; at Area Search's pace (a packet and `IN_FLIGHT`
    /// per region) for `BURST_FOR` after the user made a rule, a trickle
    /// otherwise (`BACKGROUND_PACKET` every `BACKGROUND_EVERY`). A read with
    /// no reply in time is sent again; one whose object went first is asked
    /// again if it comes back.
    pub(super) fn send_owner_lookups(&mut self, now: Instant) {
        self.world.derender.owners.save_memory_if_due(now);
        let lookups = self.world.derender.owners.take_lookups();
        let reads = &mut self.owner_reads;
        reads.queue.extend(lookups);
        reads.asked.retain(|id, (key, at)| {
            let keep = now.saturating_duration_since(*at) < TIMEOUT;
            if !keep {
                // (the queue drops it below if it has gone)
                reads.queue.push((*key, *id));
            }
            keep
        });
        if self.world.derender.owners.is_empty() {
            // the last rule gone: replies come home as before
            reads.asked.clear();
            reads.queue.clear();
            return;
        }
        let burst = reads.burst_until.is_some_and(|until| now < until);
        if reads.queue.is_empty() || (!burst && reads.next_background.is_some_and(|next| now < next)) {
            return;
        }
        let pace = if burst {
            Pace {
                packet: PACKET,
                in_flight: IN_FLIGHT,
            }
        } else {
            Pace {
                packet: BACKGROUND_PACKET,
                in_flight: BACKGROUND_PACKET,
            }
        };
        let mut in_flight = HashMap::<RegionHandle, usize>::new();
        for (key, _) in reads.asked.values() {
            *in_flight.entry(key.region).or_default() += 1;
        }
        // gone, or another object under that key now: dropped; the others
        // nearest first
        let agent = self.world.agent_global();
        let mut lost = Vec::new();
        let mut queue = Vec::with_capacity(reads.queue.len());
        for (key, id) in std::mem::take(&mut reads.queue) {
            match self.world.objects.index_of(&key).and_then(|i| self.world.objects.get(i)) {
                Some(o) if o.full_id == id => {
                    let (x, y) = aurora_net::handle_to_origin(key.region);
                    let at = glam::DVec3::new(x as f64 + o.position.x as f64, y as f64 + o.position.y as f64, o.position.z as f64);
                    let distance = agent.map_or(0.0, |agent| at.distance(agent));
                    queue.push((distance, key, id));
                }
                _ => lost.push(id),
            }
        }
        queue.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (packets, left) = fill(queue.into_iter().map(|(_, key, id)| (key, id)), &mut in_flight, pace);
        reads.queue = left;
        for (key, id) in packets.values().flatten() {
            reads.asked.insert(*id, (*key, now));
        }
        for id in lost {
            self.world.derender.owners.gave_up(&id);
        }
        if packets.is_empty() {
            return;
        }
        if !burst {
            reads.next_background = Some(now + BACKGROUND_EVERY);
        }
        let packets: HashMap<RegionHandle, Vec<u32>> = packets
            .into_iter()
            .map(|(region, objects)| (region, objects.iter().map(|(key, _)| key.local_id).collect()))
            .collect();
        // what the build tools hold selected stays selected
        let kept: HashSet<ObjKey> = self
            .build
            .highlighted(&self.world)
            .into_iter()
            .chain(self.inspect_prims())
            .filter_map(|(i, _)| self.world.objects.get(i).map(|o| o.key))
            .collect();
        for command in property_commands(packets, &kept) {
            self.send(command);
        }
    }
}

/// How many objects a region's packet and its reads in flight may hold.
#[derive(Clone, Copy)]
struct Pace {
    packet: usize,
    in_flight: usize,
}

/// The reads to send now, in queue order (nearest first): a packet per
/// region at most, within `pace`; the others wait.
fn fill(
    queue: impl IntoIterator<Item = (ObjKey, Uuid)>,
    in_flight: &mut HashMap<RegionHandle, usize>,
    pace: Pace,
) -> (HashMap<RegionHandle, Vec<(ObjKey, Uuid)>>, Vec<(ObjKey, Uuid)>) {
    let mut packets = HashMap::<RegionHandle, Vec<(ObjKey, Uuid)>>::new();
    let mut left = Vec::new();
    for (key, id) in queue {
        let count = in_flight.entry(key.region).or_default();
        let packet = packets.entry(key.region).or_default();
        if *count >= pace.in_flight || packet.len() >= pace.packet {
            left.push((key, id));
            continue;
        }
        packet.push((key, id));
        *count += 1;
    }
    packets.retain(|_, objects| !objects.is_empty());
    (packets, left)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue(region: RegionHandle, n: u32) -> Vec<(ObjKey, Uuid)> {
        (0..n)
            .map(|i| {
                (
                    ObjKey { region, local_id: i },
                    Uuid::from_u128(u128::from(region) << 32 | u128::from(i)),
                )
            })
            .collect()
    }

    #[test]
    fn background_reads_trickle_and_keep_the_queue_order() {
        let background = Pace {
            packet: BACKGROUND_PACKET,
            in_flight: BACKGROUND_PACKET,
        };
        let mut in_flight = HashMap::new();
        let all: Vec<_> = queue(1, 100).into_iter().chain(queue(2, 10)).collect();
        let (packets, left) = fill(all.clone(), &mut in_flight, background);
        // the nearest 32 of the first region, all 10 of the second
        assert_eq!(packets[&1], all[..BACKGROUND_PACKET]);
        assert_eq!(packets[&2].len(), 10);
        assert_eq!(left, all[BACKGROUND_PACKET..100]);
        // their replies not in yet: nothing more for the first region
        let (packets, left) = fill(left, &mut in_flight, background);
        assert!(packets.is_empty());
        assert_eq!(left.len(), 100 - BACKGROUND_PACKET);
    }

    #[test]
    fn a_new_rule_reads_at_area_search_pace() {
        let burst = Pace {
            packet: PACKET,
            in_flight: IN_FLIGHT,
        };
        let mut in_flight = HashMap::new();
        let (packets, left) = fill(queue(1, 1000), &mut in_flight, burst);
        assert_eq!(packets[&1].len(), PACKET);
        assert_eq!(left.len(), 1000 - PACKET);
        // the next frames fill the rest of IN_FLIGHT, a packet each
        let (_, left) = fill(left, &mut in_flight, burst);
        let (_, left) = fill(left, &mut in_flight, burst);
        let (packets, left) = fill(left, &mut in_flight, burst);
        assert!(packets.is_empty());
        assert_eq!(left.len(), 1000 - IN_FLIGHT);
    }
}
