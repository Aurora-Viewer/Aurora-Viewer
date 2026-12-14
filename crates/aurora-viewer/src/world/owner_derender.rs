// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Second Life viewer] newview/llviewerobject.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] scripts/messages/message_template.msg
//     no copyright line in its header
//   [Firestorm] newview/fsassetblacklist.cpp, newview/fsassetblacklist.h
//     Copyright (C) 2012, Wolfspirit Magic
//     Copyright (C) 2016, Ansariel Hiller
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! "Derender everything they own": one entry that keeps every object a
//! resident owns out of the world, those rezzed later included. Made for the
//! griefers who rez objects by the hundred, where "Derender & blacklist" one
//! object at a time cannot keep up, and new copies keep coming.
//!
//! Neither Firestorm nor Alchemy has it: their derender (FSAssetBlacklist,
//! derenderObject) takes one object or one avatar. It reuses their derender
//! machinery here (world/derender.rs): what an owner rule hides is kept
//! with its last update and put back at once when the rule goes.
//!
//! The owner is not in an object's update: the simulator fills OwnerID only
//! for an object that plays a sound or emits particles ("only set if non-null
//! sound", ObjectUpdate in the Second Life viewer's message_template.msg;
//! LLViewerObject::processUpdateMessage). So while a rule exists, each new
//! root object's properties are read the way Area Search reads them
//! (ObjectSelect / ObjectDeselect in packets, app/owner_derender.rs), and the
//! object leaves the world once its owner matches. Until that reply (a
//! round trip) it shows. An object already known to be the owner's (seen
//! before a teleport or a relog of the session) is hidden on arrival.
//!
//! The rules are kept in a file of their own, not in `asset_blacklist.xml`:
//! that file holds one entry per UUID in Firestorm's format, and the owner's
//! UUID can already be there for their avatar or their sounds.

use super::derender::{Entry, Kind, Restore};
use super::objects::ObjKey;
use aurora_llsd::Llsd;
use aurora_net::RegionHandle;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use uuid::Uuid;

/// The account's file, next to `asset_blacklist.xml`.
pub const FILE: &str = "aurora_owner_derender.xml";

/// What the objects an owner rule hides are kept under (`Hidden::by`): the
/// owner's UUID masked, so that removing their avatar's own derender entry
/// does not bring their objects back, nor the other way round.
const SALT: Uuid = Uuid::from_u128(0x6f77_6e65_725f_6465_7265_6e64_6572_0001);

pub fn hider(owner: Uuid) -> Uuid {
    Uuid::from_u128(owner.as_u128() ^ SALT.as_u128())
}

pub fn owner_of_hider(by: Uuid) -> Uuid {
    hider(by)
}

/// Objects whose owner is remembered: past this many, the memory starts
/// again (a busy region over a long session, temporary spam).
const KNOWN_MAX: usize = 100_000;

/// The lists whose write was refused: tried again, once more at exit
/// (`derender::save_before_exit`), and read from here by a login meanwhile.
pub(super) static OWED: crate::save_retry::OwedFiles = crate::save_retry::OwedFiles::new("aurora-owner-derender", "owner derender list");

#[derive(Default)]
pub struct OwnerRules {
    rules: HashMap<Uuid, Entry>,
    /// The owner of every object read (its properties, or an update that
    /// named it): a new rule finds its objects here without reading the
    /// world again, and they are hidden on arrival when they come again.
    known: HashMap<Uuid, Uuid>,
    /// Objects whose owner was asked for and not answered yet.
    asking: HashSet<Uuid>,
    /// Seats RLVa's `@unsit` held when a rule found them: kept in the world
    /// whole, also through their next updates, until the rules change.
    spared: HashSet<Uuid>,
    /// Root objects to read the owner of, taken by the app.
    lookups: Vec<(ObjKey, Uuid)>,
    path: Option<PathBuf>,
}

impl OwnerRules {
    pub fn load(path: PathBuf) -> Self {
        let mut list = OwnerRules {
            path: Some(path.clone()),
            ..OwnerRules::default()
        };
        crate::saves::wait_for(&path, crate::saves::BEFORE_READ);
        // a list whose last write was refused is read from memory
        let bytes = match OWED.owed(&path).map_or_else(|| std::fs::read(&path), Ok) {
            Ok(bytes) => bytes,
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    log::warn!("owner derender list not read: {e}");
                }
                return list;
            }
        };
        let data = match aurora_llsd::from_xml(&bytes) {
            Ok(data) => data,
            Err(e) => {
                log::warn!("owner derender list unreadable: {e:?}");
                return list;
            }
        };
        for (key, value) in data.as_map().into_iter().flatten() {
            let Ok(owner) = Uuid::parse_str(key) else {
                continue;
            };
            if owner.is_nil() {
                continue;
            }
            list.rules.insert(
                owner,
                Entry {
                    name: value.get("name").as_str().to_owned(),
                    region: String::new(),
                    kind: Kind::Resident,
                    date: super::derender::parse_date(value.get("date").as_str()),
                    permanent: true,
                },
            );
        }
        log::info!("owner derender: {} owners", list.rules.len());
        list
    }

    fn save(&self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let mut map = aurora_llsd::Map::new();
        for (owner, e) in self.rules.iter().filter(|(_, e)| e.permanent) {
            let mut data = aurora_llsd::Map::new();
            data.insert("name".into(), Llsd::from(e.name.as_str()));
            data.insert("date".into(), Llsd::from(super::derender::format_date(e.date)));
            map.insert(owner.to_string(), Llsd::Map(data));
        }
        let xml = aurora_llsd::to_xml(&Llsd::Map(map));
        crate::saves::replace(path.clone(), move || {
            if let Err(e) = OWED.write(&path, xml) {
                log::warn!("owner derender list not saved ({e}); kept, tried again later");
            }
        });
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    pub fn contains(&self, owner: &Uuid) -> bool {
        self.rules.contains_key(owner)
    }

    /// The rules, for the Asset blacklist window.
    pub fn entries(&self) -> impl Iterator<Item = (&Uuid, &Entry)> {
        self.rules.iter()
    }

    /// Rules listed before their owner's name came.
    pub fn unnamed(&self) -> Vec<Uuid> {
        self.rules.iter().filter(|(_, e)| e.name.is_empty()).map(|(id, _)| *id).collect()
    }

    /// Whether the name changed.
    pub fn rename(&mut self, owner: &Uuid, name: &str) -> bool {
        let Some(e) = self.rules.get_mut(owner).filter(|e| !name.is_empty() && e.name != name) else {
            return false;
        };
        e.name = name.to_owned();
        if e.permanent {
            self.save();
        }
        true
    }

    /// A rule made again takes the new name (unless the new one is not
    /// known yet), date and permanence.
    pub(crate) fn add(&mut self, owner: Uuid, mut entry: Entry) {
        let old = self.rules.get(&owner);
        let save = entry.permanent || old.is_some_and(|e| e.permanent);
        if entry.name.is_empty()
            && let Some(old) = old
        {
            entry.name.clone_from(&old.name);
        }
        self.rules.insert(owner, entry);
        // a seat spared before is looked at again (`take_out_owned`)
        self.spared.clear();
        if save {
            self.save();
        }
    }

    pub(super) fn remove(&mut self, owners: &[Uuid]) -> Vec<Uuid> {
        let mut save = false;
        let mut gone = Vec::new();
        for owner in owners {
            if let Some(e) = self.rules.remove(owner) {
                save |= e.permanent;
                gone.push(*owner);
            }
        }
        if self.rules.is_empty() {
            // nothing more to read
            self.lookups.clear();
            self.asking.clear();
            self.spared.clear();
        }
        if save {
            self.save();
        }
        gone
    }

    pub(super) fn temporary(&self) -> Vec<Uuid> {
        self.rules.iter().filter(|(_, e)| !e.permanent).map(|(id, _)| *id).collect()
    }

    /// The object's owner, as far as it is known: the update's OwnerID
    /// (sound or particles), or what its properties said before.
    pub(super) fn known_owner(&self, object: &Uuid, update_owner: Uuid) -> Option<Uuid> {
        if update_owner.is_nil() {
            self.known.get(object).copied()
        } else {
            Some(update_owner)
        }
    }

    /// The rule's owner of this object, when its owner is known and ruled.
    pub(super) fn owner_of(&self, object: &Uuid, update_owner: Uuid) -> Option<Uuid> {
        if self.spared.contains(object) {
            return None;
        }
        self.known_owner(object, update_owner)
            .filter(|owner| self.rules.contains_key(owner))
    }

    /// A root object whose owner is not known yet: asked once, until
    /// answered or given up (`gave_up`).
    pub(super) fn want_owner(&mut self, key: ObjKey, object: Uuid) {
        if self.rules.is_empty() || self.known.contains_key(&object) || !self.asking.insert(object) {
            return;
        }
        self.lookups.push((key, object));
    }

    /// The object went before its read was sent: asked again if it comes
    /// back.
    pub fn gave_up(&mut self, object: &Uuid) {
        self.asking.remove(object);
    }

    /// An object's owner came (ObjectProperties, ObjectPropertiesFamily, or
    /// an update that names it): whether a rule hides it. A group-deeded
    /// object's owner is its group, remembered too (never a rule's, and not
    /// read again).
    pub(super) fn note_owner(&mut self, object: Uuid, owner: Uuid) -> bool {
        self.asking.remove(&object);
        if owner.is_nil() {
            return false;
        }
        if self.known.len() >= KNOWN_MAX && !self.known.contains_key(&object) {
            self.known.clear();
        }
        self.known.insert(object, owner);
        self.rules.contains_key(&owner)
    }

    /// A seat kept in the world whatever its owner's rule (`spared`).
    pub(super) fn spare(&mut self, object: Uuid) {
        self.spared.insert(object);
    }

    /// The objects to read the owner of, taken by the app.
    pub fn take_lookups(&mut self) -> Vec<(ObjKey, Uuid)> {
        std::mem::take(&mut self.lookups)
    }
}

impl super::World {
    /// "Derender everything they own": the rule is listed; the root objects
    /// of theirs already known are returned, to take out (`take_out_owned`,
    /// after the app deselected them); those whose owner is not known yet
    /// are read (`OwnerRules::take_lookups`). Never our own.
    pub fn add_owner_rule(&mut self, owner: Uuid, entry: Entry) -> Vec<(Uuid, Uuid)> {
        if owner == self.agent_id || owner.is_nil() {
            return Vec::new();
        }
        self.derender.owners.add(owner, entry);
        self.derender.generation = self.derender.generation.wrapping_add(1);
        let found = self.owner_pass(None);
        log::info!("owner derender {owner}: {} objects known to be theirs", found.len());
        found
    }

    /// The root objects in the world (of one region, or all) whose owner a
    /// rule names, with that owner; those whose owner is not known yet are
    /// read. After a new rule, and for a parked region back in reach (its
    /// objects come back without going through the update filter).
    pub(super) fn owner_pass(&mut self, region: Option<RegionHandle>) -> Vec<(Uuid, Uuid)> {
        if self.derender.owners.is_empty() {
            return Vec::new();
        }
        let mut found = Vec::new();
        for (_, o) in self.objects.iter() {
            if o.parent_id != 0 || o.is_avatar() || region.is_some_and(|r| o.key.region != r) {
                continue;
            }
            // Blender Live's previews and the like: no simulator to ask
            if !self.regions.contains_key(&o.key.region) || never_ruled(o.update_flags) {
                continue;
            }
            match self.derender.owners.known_owner(&o.full_id, o.owner_id) {
                Some(owner) if self.derender.owners.contains(&owner) => found.push((o.full_id, owner)),
                Some(_) => {}
                None => self.derender.owners.want_owner(o.key, o.full_id),
            }
        }
        found
    }

    /// Owner rules removed (tests; the window goes through
    /// `remove_blacklist_rows`): what they hid comes back.
    #[cfg(test)]
    pub fn underender_owners(&mut self, owners: &[Uuid]) {
        let mut restore = Restore::default();
        self.derender.drop_owner_rules(owners, &mut restore);
        self.put_back(restore);
    }

    /// Properties of objects (any reader's): the root objects in the world
    /// of a rule's owner, with that owner, to take out (`take_out_owned`).
    pub fn owned_by_rules(&mut self, props: &[aurora_net::build::ObjectProps]) -> Vec<(Uuid, Uuid)> {
        let mut found = Vec::new();
        for p in props {
            if !self.derender.owners.note_owner(p.object_id, p.owner_id) {
                continue;
            }
            if self
                .objects
                .index_of_uuid(&p.object_id)
                .and_then(|i| self.objects.get(i))
                .is_some_and(|o| o.parent_id == 0 && !o.is_avatar())
            {
                found.push((p.object_id, p.owner_id));
            }
        }
        found
    }

    /// Whether `take_out_owned` keeps this object: the seat RLVa's `@unsit`
    /// holds stays whole (the app leaves its selection alone).
    pub fn owner_rule_spares(&self, id: &Uuid) -> bool {
        self.objects
            .index_of_uuid(id)
            .is_some_and(|idx| self.rlva_seat_derender(idx, false).is_some())
    }

    /// Take these root objects out of the world under their owner's rule.
    /// The seat RLVa's `@unsit` holds stays whole, also through its next
    /// updates: stricter than derenderObject, which keeps its root and takes
    /// the other prims (FSCommon::isObjectDerenderable), as an owner rule
    /// keeps no entry per prim to hide them by. Returns true when our avatar
    /// sat on one and was taken off.
    pub fn take_out_owned(&mut self, found: &[(Uuid, Uuid)]) -> bool {
        let mut unseated = false;
        for (id, owner) in found {
            if !self.derender.owners.contains(owner) {
                continue;
            }
            // rezzed roots only: never an attachment (its root hangs from an
            // avatar), a child prim or an avatar
            let Some(idx) = self
                .objects
                .index_of_uuid(id)
                .filter(|&i| self.objects.get(i).is_some_and(|o| o.parent_id == 0 && !o.is_avatar()))
            else {
                continue;
            };
            if self.owner_rule_spares(id) {
                log::info!("owner derender {id}: the seat held by @unsit stays");
                self.derender.owners.spare(*id);
                continue;
            }
            unseated |= self.take_out(idx, hider(*owner));
        }
        unseated
    }
}

/// An object no owner rule can name, from its update flags: ours or our
/// group's with the powers (OBJECT_YOU_OWNER), or deeded to a group
/// (OBJECT_GROUP_OWNED). Never read.
pub(super) fn never_ruled(update_flags: u32) -> bool {
    use crate::ui::context::flags::{OBJECT_GROUP_OWNED, OBJECT_YOU_OWNER};
    update_flags & (OBJECT_YOU_OWNER | OBJECT_GROUP_OWNED) != 0
}

impl super::derender::Derender {
    /// Owner rules removed: what they hid joins `restore`, to put back.
    pub(super) fn drop_owner_rules(&mut self, owners: &[Uuid], restore: &mut Restore) {
        let gone = self.owners.remove(owners);
        if gone.is_empty() {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        let hiders: Vec<Uuid> = gone.into_iter().map(hider).collect();
        let more = self.release(&hiders);
        restore.updates.extend(more.updates);
        for (region, ids) in more.requests {
            restore.requests.entry(region).or_default().extend(ids);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, permanent: bool) -> Entry {
        Entry {
            name: name.into(),
            region: String::new(),
            kind: Kind::Resident,
            date: 0,
            permanent,
        }
    }

    #[test]
    fn hider_is_its_own_inverse_and_never_the_owner() {
        let owner = Uuid::from_u128(0x1234);
        assert_ne!(hider(owner), owner);
        assert_eq!(owner_of_hider(hider(owner)), owner);
    }

    #[test]
    fn an_owner_is_known_from_the_update_or_from_properties() {
        let (owner, other, object) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(10));
        let mut rules = OwnerRules::default();
        rules.add(owner, entry("Troll", false));
        // a sound or particles: the update names the owner
        assert_eq!(rules.owner_of(&object, owner), Some(owner));
        assert_eq!(rules.owner_of(&object, other), None);
        // otherwise only once its properties came
        assert_eq!(rules.owner_of(&object, Uuid::nil()), None);
        assert!(!rules.note_owner(Uuid::from_u128(11), other));
        assert!(rules.note_owner(object, owner));
        assert_eq!(rules.owner_of(&object, Uuid::nil()), Some(owner));
        // the rule gone, nothing is hidden by it any more
        assert_eq!(rules.remove(&[owner]), vec![owner]);
        assert_eq!(rules.owner_of(&object, Uuid::nil()), None);
    }

    #[test]
    fn an_object_is_asked_for_once_a_new_rule_reads_nothing_again_and_a_lost_read_is_asked_again() {
        let mut rules = OwnerRules::default();
        let key = ObjKey { region: 1, local_id: 5 };
        let (object, a, b) = (Uuid::from_u128(10), Uuid::from_u128(1), Uuid::from_u128(2));
        // no rule: nothing is read
        rules.want_owner(key, object);
        assert!(rules.take_lookups().is_empty());
        rules.add(a, entry("A", false));
        rules.want_owner(key, object);
        rules.want_owner(key, object);
        assert_eq!(rules.take_lookups(), vec![(key, object)]);
        // its read lost: asked again
        rules.gave_up(&object);
        rules.want_owner(key, object);
        assert_eq!(rules.take_lookups(), vec![(key, object)]);
        // answered: B's, not ruled; B's rule later finds it without a read
        assert!(!rules.note_owner(object, b));
        rules.add(b, entry("B", false));
        rules.want_owner(key, object);
        assert!(rules.take_lookups().is_empty());
        assert_eq!(rules.owner_of(&object, Uuid::nil()), Some(b));
    }

    /// The demo's plaza with the spam cubes, owners not known yet.
    fn spam_world() -> (super::super::World, RegionHandle, Vec<ObjectUpdate>) {
        let (mut world, handle) = super::super::derender::tests_support::demo_world();
        let spam = crate::demo::owner_spam();
        let _ = world.apply(aurora_net::NetEvent::ObjectUpdates {
            handle,
            objects: spam.clone(),
        });
        (world, handle, spam)
    }

    fn props(ids: impl IntoIterator<Item = Uuid>, owner: Uuid) -> Vec<aurora_net::build::ObjectProps> {
        ids.into_iter()
            .map(|object_id| aurora_net::build::ObjectProps {
                object_id,
                owner_id: owner,
                full: true,
                ..Default::default()
            })
            .collect()
    }

    use aurora_net::objects::ObjectUpdate;

    #[test]
    fn a_rule_reads_the_owners_hides_what_matches_and_keeps_it_hidden_through_new_updates() {
        let wolf = crate::demo::DEMO_LOUP;
        let (mut world, handle, spam) = spam_world();
        let present = |w: &super::super::World, id: &Uuid| w.objects.index_of_uuid(id).is_some();
        // owners not known yet: nothing goes, every spam cube is read
        assert!(world.add_owner_rule(wolf, entry("Wolf", false)).is_empty());
        let asked: HashSet<Uuid> = world.derender.owners.take_lookups().into_iter().map(|(_, id)| id).collect();
        assert!(spam.iter().all(|o| asked.contains(&o.full_id)));
        // the replies: two are the wolf's, the rest someone else's
        let (theirs, others) = spam.split_at(2);
        let mut found = world.owned_by_rules(&props(theirs.iter().map(|o| o.full_id), wolf));
        found.extend(world.owned_by_rules(&props(others.iter().map(|o| o.full_id), Uuid::from_u128(77))));
        assert_eq!(found.len(), 2);
        assert!(!world.take_out_owned(&found));
        assert!(theirs.iter().all(|o| !present(&world, &o.full_id)));
        assert!(others.iter().all(|o| present(&world, &o.full_id)));
        // a later update of a hidden cube names no owner: it stays out,
        // also once its owner is forgotten (the memory's cap): the same
        // object under the same key is still the rule's
        let _ = world.apply(aurora_net::NetEvent::ObjectUpdates {
            handle,
            objects: vec![theirs[0].clone()],
        });
        assert!(!present(&world, &theirs[0].full_id));
        world.derender.owners.known.clear();
        let _ = world.apply(aurora_net::NetEvent::ObjectUpdates {
            handle,
            objects: vec![theirs[1].clone()],
        });
        assert!(!present(&world, &theirs[1].full_id));
        world.derender.owners.take_lookups();
        // another object under a hidden key is not the rule's until read
        let mut stranger = theirs[0].clone();
        stranger.full_id = Uuid::from_u128(0x57A1_6E12);
        let _ = world.apply(aurora_net::NetEvent::ObjectUpdates {
            handle,
            objects: vec![stranger.clone()],
        });
        assert!(present(&world, &stranger.full_id));
        // nothing else is read again but the stranger
        let again: Vec<Uuid> = world.derender.owners.take_lookups().into_iter().map(|(_, id)| id).collect();
        assert_eq!(again, vec![stranger.full_id]);
        // the rule gone, they come back (the first one's key now holds the
        // stranger, which stays the newer)
        world.underender_owners(&[wolf]);
        assert!(present(&world, &theirs[1].full_id));
    }

    #[test]
    fn an_attachment_of_the_owner_is_never_hidden_by_their_rule() {
        let wolf = crate::demo::DEMO_LOUP;
        let hat = crate::demo::wolf_hat();
        let (mut world, _, _) = spam_world();
        world.add_owner_rule(wolf, entry("Wolf", false));
        let found = world.owned_by_rules(&props([hat], wolf));
        assert!(found.is_empty());
        world.take_out_owned(&[(hat, wolf)]);
        assert!(world.objects.index_of_uuid(&hat).is_some());
        assert!(world.objects.index_of_uuid(&wolf).is_some());
    }

    #[test]
    fn a_group_deeded_object_is_read_once_and_never_hidden() {
        let wolf = crate::demo::DEMO_LOUP;
        let (mut world, handle, spam) = spam_world();
        world.add_owner_rule(wolf, entry("Wolf", false));
        world.derender.owners.take_lookups();
        let group = Uuid::from_u128(0x6409);
        let deeded = aurora_net::build::ObjectProps {
            object_id: spam[0].full_id,
            owner_id: group,
            group_id: group,
            full: true,
            ..Default::default()
        };
        assert!(world.owned_by_rules(&[deeded]).is_empty());
        // its next updates ask nothing more
        let _ = world.apply(aurora_net::NetEvent::ObjectUpdates {
            handle,
            objects: vec![spam[0].clone()],
        });
        assert!(world.derender.owners.take_lookups().is_empty());
        // nor is one that says so in its flags ever read
        let mut flagged = spam[1].clone();
        flagged.full_id = Uuid::from_u128(0x6410);
        flagged.local_id = 0x4F10_0000;
        flagged.update_flags |= crate::ui::context::flags::OBJECT_GROUP_OWNED;
        let _ = world.apply(aurora_net::NetEvent::ObjectUpdates {
            handle,
            objects: vec![flagged],
        });
        assert!(world.derender.owners.take_lookups().is_empty());
    }

    #[test]
    fn our_own_rezzes_are_never_read() {
        let (mut world, handle) = super::super::derender::tests_support::demo_world();
        world.add_owner_rule(crate::demo::DEMO_LOUP, entry("Wolf", false));
        world.derender.owners.take_lookups();
        let mut ours = crate::demo::owner_spam().remove(0);
        ours.update_flags |= crate::ui::context::flags::OBJECT_YOU_OWNER;
        let _ = world.apply(aurora_net::NetEvent::ObjectUpdates {
            handle,
            objects: vec![ours],
        });
        assert!(world.derender.owners.take_lookups().is_empty());
        // and no rule is made on ourselves
        let me = world.agent_id;
        assert!(world.add_owner_rule(me, entry("Me", false)).is_empty());
        assert!(!world.derender.owners.contains(&me));
    }

    #[test]
    fn the_owner_avatar_entry_and_their_rule_come_off_independently_in_either_order() {
        let wolf = crate::demo::DEMO_LOUP;
        for avatar_first in [true, false] {
            let (mut world, _, spam) = spam_world();
            let cube = spam[0].full_id;
            let present = |w: &super::super::World, id: &Uuid| w.objects.index_of_uuid(id).is_some();
            world.add_owner_rule(wolf, entry("Wolf", false));
            let found = world.owned_by_rules(&props([cube], wolf));
            world.take_out_owned(&found);
            world.derender(wolf, super::super::derender::tests_support::entry_for_tests(Kind::Resident, false));
            assert!(!present(&world, &cube) && !present(&world, &wolf));
            if avatar_first {
                world.underender(&[wolf]);
                assert!(present(&world, &wolf), "the avatar is back");
                assert!(!present(&world, &cube), "the rule still hides the cube");
                world.underender_owners(&[wolf]);
            } else {
                world.underender_owners(&[wolf]);
                assert!(present(&world, &cube), "the cube is back");
                assert!(!present(&world, &wolf), "the avatar entry still hides the wolf");
                world.underender(&[wolf]);
            }
            assert!(present(&world, &cube) && present(&world, &wolf));
        }
    }

    #[test]
    fn only_permanent_rules_are_saved_and_read_back() {
        let dir = std::env::temp_dir().join(format!("aurora-owner-derender-{}", std::process::id()));
        let path = dir.join(FILE);
        let _ = std::fs::remove_file(&path);
        let (kept, temporary) = (Uuid::from_u128(1), Uuid::from_u128(2));
        {
            let mut rules = OwnerRules::load(path.clone());
            rules.add(kept, entry("Kept", true));
            rules.add(temporary, entry("Gone", false));
            assert_eq!(rules.temporary(), vec![temporary]);
        }
        crate::saves::wait_for(&path, crate::saves::BEFORE_READ);
        let rules = OwnerRules::load(path.clone());
        assert!(rules.contains(&kept));
        assert!(!rules.contains(&temporary));
        assert_eq!(rules.entries().next().map(|(_, e)| e.name.as_str()), Some("Kept"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
