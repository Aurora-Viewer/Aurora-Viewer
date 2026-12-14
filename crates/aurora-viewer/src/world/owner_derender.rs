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

/// Objects whose owner was read and did not match, kept to ask once: past
/// this many, the set starts again (a busy region over a long session).
const CHECKED_MAX: usize = 100_000;

#[derive(Default)]
pub struct OwnerRules {
    rules: HashMap<Uuid, Entry>,
    /// Objects found to belong to a rule's owner: hidden on arrival when
    /// they come again (another region, after a teleport).
    owned: HashMap<Uuid, Uuid>,
    /// Objects whose owner was read (or asked for): not asked again.
    checked: HashSet<Uuid>,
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
        let bytes = match std::fs::read(&path) {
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
            if let Some(dir) = path.parent()
                && let Err(e) = std::fs::create_dir_all(dir)
            {
                log::warn!("owner derender list not saved: {e}");
                return;
            }
            if let Err(e) = crate::atomic_file::publish(&path, &xml) {
                log::warn!("owner derender list not saved: {e}");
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

    /// A rule made again takes the new name, date and permanence. Every
    /// object is read again: one read before may belong to this owner.
    pub(super) fn add(&mut self, owner: Uuid, entry: Entry) {
        let save = entry.permanent || self.rules.get(&owner).is_some_and(|e| e.permanent);
        self.rules.insert(owner, entry);
        self.checked.clear();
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
        if !gone.is_empty() {
            self.owned.retain(|_, owner| !gone.contains(owner));
        }
        if save {
            self.save();
        }
        gone
    }

    pub(super) fn temporary(&self) -> Vec<Uuid> {
        self.rules.iter().filter(|(_, e)| !e.permanent).map(|(id, _)| *id).collect()
    }

    /// The rule's owner of this object, when it is known: the update's
    /// OwnerID (sound or particles), or what its properties said before.
    pub(super) fn owner_of(&self, object: &Uuid, update_owner: Uuid) -> Option<Uuid> {
        let owner = if update_owner.is_nil() {
            *self.owned.get(object)?
        } else {
            update_owner
        };
        self.rules.contains_key(&owner).then_some(owner)
    }

    /// A root object whose owner is not known yet: asked once.
    pub(super) fn want_owner(&mut self, key: ObjKey, object: Uuid) {
        if self.rules.is_empty() || !self.checked.insert(object) {
            return;
        }
        if self.checked.len() > CHECKED_MAX {
            self.checked.clear();
        }
        self.lookups.push((key, object));
    }

    /// An object's owner came (ObjectProperties or ObjectPropertiesFamily):
    /// whether a rule hides it.
    pub(super) fn note_owner(&mut self, object: Uuid, owner: Uuid) -> bool {
        self.checked.insert(object);
        if owner.is_nil() || !self.rules.contains_key(&owner) {
            return false;
        }
        self.owned.insert(object, owner);
        true
    }

    /// The objects to read the owner of, taken by the app.
    pub fn take_lookups(&mut self) -> Vec<(ObjKey, Uuid)> {
        std::mem::take(&mut self.lookups)
    }
}

impl super::World {
    /// "Derender everything they own": the rule is listed, and every root
    /// object of theirs in the world leaves it; those whose owner is not
    /// known yet are read (`OwnerRules::take_lookups`). Never our own
    /// objects. Returns true when our avatar sat on one and was taken off.
    pub fn derender_owner(&mut self, owner: Uuid, entry: Entry) -> bool {
        if owner == self.agent_id || owner.is_nil() {
            return false;
        }
        self.derender.owners.add(owner, entry);
        self.derender.generation = self.derender.generation.wrapping_add(1);
        let mut out = Vec::new();
        for (idx, o) in self.objects.iter() {
            if o.parent_id != 0 || o.is_avatar() {
                continue;
            }
            let found = self.derender.owners.owner_of(&o.full_id, o.owner_id);
            if found == Some(owner) {
                out.push(idx);
            } else if found.is_none() {
                self.derender.owners.want_owner(o.key, o.full_id);
            }
        }
        log::info!("owner derender {owner}: {} objects known to be theirs", out.len());
        self.take_out_owned(out, owner)
    }

    /// Indices shift as objects leave: take them out by UUID.
    fn take_out_owned(&mut self, idxs: Vec<usize>, owner: Uuid) -> bool {
        let ids: Vec<Uuid> = idxs.into_iter().filter_map(|i| self.objects.get(i).map(|o| o.full_id)).collect();
        let mut unseated = false;
        for id in ids {
            if let Some(idx) = self.objects.index_of_uuid(&id) {
                unseated |= self.take_out(idx, hider(owner));
            }
        }
        unseated
    }

    /// Owner rules removed (the Asset blacklist window): what they hid
    /// comes back.
    pub fn underender_owners(&mut self, owners: &[Uuid]) {
        let mut restore = Restore::default();
        self.derender.drop_owner_rules(owners, &mut restore);
        self.put_back(restore);
    }

    /// Properties of objects (any reader's): the root objects of a rule's
    /// owner leave the world. Returns true when our avatar sat on one.
    pub fn on_owner_properties(&mut self, props: &[aurora_net::build::ObjectProps]) -> bool {
        if self.derender.owners.is_empty() {
            return false;
        }
        let mut unseated = false;
        for p in props {
            if !self.derender.owners.note_owner(p.object_id, p.owner_id) {
                continue;
            }
            let Some(idx) = self.objects.index_of_uuid(&p.object_id) else {
                continue;
            };
            if self.objects.get(idx).is_some_and(|o| o.parent_id == 0 && !o.is_avatar()) {
                unseated |= self.take_out(idx, hider(p.owner_id));
            }
        }
        unseated
    }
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
    fn an_object_is_asked_for_once_and_again_after_a_new_rule() {
        let mut rules = OwnerRules::default();
        let key = ObjKey { region: 1, local_id: 5 };
        let object = Uuid::from_u128(10);
        // no rule: nothing is read
        rules.want_owner(key, object);
        assert!(rules.take_lookups().is_empty());
        rules.add(Uuid::from_u128(1), entry("A", false));
        rules.want_owner(key, object);
        rules.want_owner(key, object);
        assert_eq!(rules.take_lookups(), vec![(key, object)]);
        // another owner's rule: it may be theirs
        rules.add(Uuid::from_u128(2), entry("B", false));
        rules.want_owner(key, object);
        assert_eq!(rules.take_lookups().len(), 1);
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
