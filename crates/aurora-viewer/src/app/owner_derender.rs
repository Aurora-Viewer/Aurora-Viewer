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
//! once.
use super::*;
use crate::world::derender::{Entry, Kind};
use crate::world::objects::ObjKey;
use aurora_net::build::{BuildCmd, ObjectProps};
use std::collections::HashMap;
use std::time::Duration;
use uuid::Uuid;

/// Area Search's packet and in-flight limits (FSAreaSearch's).
const PACKET: usize = 254;
const IN_FLIGHT: usize = PACKET * 3;
/// A read with no reply by then is given up (and not counted in flight).
const TIMEOUT: Duration = Duration::from_secs(30);
/// An object menu's owner not known yet: its properties are awaited this long.
const PENDING_FOR: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(super) struct Reads {
    /// Objects whose properties were asked for, and when.
    asked: HashMap<Uuid, (ObjKey, Instant)>,
    /// Waiting for lack of room in flight.
    queue: Vec<(ObjKey, Uuid)>,
    /// "Derender everything they own" asked on an object whose owner was not
    /// known: done when its properties come.
    pending: Vec<(Uuid, bool, Instant)>,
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
    pub(super) fn derender_owner_of(&mut self, id: Uuid, permanent: bool) {
        let w = &self.world;
        let idx = w.objects.index_of_uuid(&id);
        let is_object = idx.and_then(|i| w.objects.get(i)).is_some_and(|o| !o.is_avatar());
        if !is_object {
            self.derender_owner(id, permanent);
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
        if owner.is_nil() || owner == self.world.agent_id {
            log::info!("owner derender {owner} refused: nil or our own");
            return;
        }
        let name = self.world.legacy_name(&owner).unwrap_or_else(|| self.world.social.name_of(&owner));
        let entry = Entry {
            name,
            region: String::new(),
            kind: Kind::Resident,
            date: crate::world::derender::now_secs(),
            permanent,
        };
        log::info!("owner derender {owner} (permanent: {permanent})");
        if self.world.derender_owner(owner, entry) {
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
                // a group-deeded object is owned by its group: not a resident
                if p.owner_id == p.group_id && !p.group_id.is_nil() {
                    log::info!("owner derender on {object} refused: group-owned");
                } else {
                    self.derender_owner(p.owner_id, permanent);
                }
            } else if now.saturating_duration_since(at) < PENDING_FOR {
                self.owner_reads.pending.push((object, permanent, at));
            }
        }
        if self.world.on_owner_properties(props) {
            self.send(NetCommand::OneShotControl(control::STAND_UP));
        }
    }

    /// Each frame while a rule exists: the owners of new root objects asked
    /// for, at most a packet per region and `IN_FLIGHT` per region.
    pub(super) fn send_owner_lookups(&mut self, now: Instant) {
        let lookups = self.world.derender.owners.take_lookups();
        let reads = &mut self.owner_reads;
        reads.queue.extend(lookups);
        reads.asked.retain(|_, (_, at)| now.saturating_duration_since(*at) < TIMEOUT);
        if reads.queue.is_empty() {
            return;
        }
        if self.world.derender.owners.is_empty() {
            reads.queue.clear();
            return;
        }
        let mut in_flight = HashMap::<_, usize>::new();
        for (key, _) in reads.asked.values() {
            *in_flight.entry(key.region).or_default() += 1;
        }
        let mut packets = HashMap::<aurora_net::RegionHandle, Vec<u32>>::new();
        let mut left = Vec::new();
        for (key, id) in std::mem::take(&mut reads.queue) {
            // gone, or another object under that key now
            if self
                .world
                .objects
                .index_of(&key)
                .and_then(|i| self.world.objects.get(i))
                .is_none_or(|o| o.full_id != id)
            {
                continue;
            }
            let count = in_flight.entry(key.region).or_default();
            let packet = packets.entry(key.region).or_default();
            if *count >= IN_FLIGHT || packet.len() >= PACKET {
                left.push((key, id));
                continue;
            }
            packet.push(key.local_id);
            *count += 1;
            reads.asked.insert(id, (key, now));
        }
        reads.queue = left;
        // what the build tools hold selected stays selected
        let kept: HashSet<ObjKey> = self
            .build
            .highlighted(&self.world)
            .into_iter()
            .chain(self.inspect_prims())
            .filter_map(|(i, _)| self.world.objects.get(i).map(|o| o.key))
            .collect();
        for (handle, local_ids) in packets.into_iter().filter(|(_, ids)| !ids.is_empty()) {
            log::debug!("owner derender: reading {} owners", local_ids.len());
            let deselect: Vec<u32> = local_ids
                .iter()
                .copied()
                .filter(|local_id| {
                    !kept.contains(&ObjKey {
                        region: handle,
                        local_id: *local_id,
                    })
                })
                .collect();
            self.send(NetCommand::Build(BuildCmd::Select { handle, local_ids }));
            if !deselect.is_empty() {
                self.send(NetCommand::Build(BuildCmd::Deselect {
                    handle,
                    local_ids: deselect,
                }));
            }
        }
    }
}
