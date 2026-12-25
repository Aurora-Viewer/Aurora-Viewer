// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/fsassetblacklist.h
//     Copyright (C) 2012, Wolfspirit Magic
//     Copyright (C) 2016, Ansariel Hiller
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llmutelist.cpp, newview/llmutelist.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llblocklist.cpp
//     Copyright (C) 2012, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llviewermenu.cpp
//     Copyright (C) 2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! The partial blocks kept on this PC, seen as one with the block list
//! (an Aurora addition: no reference viewer lists them together).
//!
//! A resident can be blocked in part outside the block list (LLMuteList,
//! indra/newview/llmutelist.cpp): their particles by a local particle
//! filter (`particle_filters`), and their worn, rezzed or gesture sounds by
//! the asset blacklist's sound categories (`derender`,
//! FSAssetBlacklist::eBlacklistFlag). The menus that set
//! them and People › Blocked show both kinds as one: a part is "blocked"
//! when the block list or a local block covers it, it is listed in
//! People › Blocked either way, and it can always be switched off, whichever
//! of the two holds it.

use super::World;
use super::derender::Kind;
use super::mutes::{Mute, MuteType, flag};
use std::collections::BTreeSet;
use uuid::Uuid;

/// The asset blacklist's sound categories of an owner, the bits `derender`
/// keeps: WORN, REZZED and GESTURE of FSAssetBlacklist::eBlacklistFlag
/// (Firestorm, indra/newview/fsassetblacklist.h).
pub const SOUND_WORN: u8 = 1;
pub const SOUND_REZZED: u8 = 2;
pub const SOUND_GESTURE: u8 = 4;
pub const SOUND_ALL: u8 = 7;

/// One part of a resident that a local block can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Particles,
    /// One sound category (SOUND_WORN, SOUND_REZZED or SOUND_GESTURE).
    Sound(u8),
}

/// The residents whose particles are filtered here: a copy of the setting
/// (`Settings::particle_filters`), kept by the application every frame so
/// that the world can list them; and with them the residents the asset
/// blacklist holds sounds of, as one list made again only when one of the
/// two changed (`World::follow_local_blocks`): a frame that draws
/// People › Blocked never reads the whole blacklist.
#[derive(Debug, Default)]
pub struct ParticleOwners {
    pub owners: BTreeSet<Uuid>,
    /// Every resident with a local block, of particles or of sounds.
    listed: Vec<Uuid>,
    /// What `listed` was made from: the asset blacklist's generation, and
    /// our own id (never listed).
    seen: Option<(u64, Uuid)>,
}

impl ParticleOwners {
    /// Follow the setting. True when the owners changed.
    fn follow(&mut self, filters: &super::particle_filters::ParticleFilters) -> bool {
        let changed = !filters.same_owners(&self.owners);
        if changed {
            self.owners = filters.owners().collect();
        }
        changed
    }
}

/// What the local blocks hold of one resident.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Local {
    pub particles: bool,
    /// SOUND_* bits.
    pub sounds: u8,
}

/// What switching a sound category off takes: the block list's sounds part
/// goes when it was what covered the category (it covers the three at
/// once), and the two other categories are then kept by local blocks.
/// Returns (remove the block list's sounds part, the local categories after).
pub fn sound_off(list_covers: bool, local: u8, category: u8) -> (bool, u8) {
    if list_covers {
        (true, SOUND_ALL & !category)
    } else {
        (false, local & SOUND_ALL & !category)
    }
}

impl World {
    /// Follow the particle filters and the asset blacklist: every frame,
    /// and right after a change that is read back at once.
    pub fn follow_local_blocks(&mut self, filters: &super::particle_filters::ParticleFilters) {
        let changed = self.particle_owners.follow(filters);
        let seen = Some((self.derender.generation, self.agent_id));
        if !changed && self.particle_owners.seen == seen {
            return;
        }
        let mut ids = self.particle_owners.owners.clone();
        ids.extend(
            self.derender
                .entries()
                .filter(|(_, e)| matches!(e.kind, Kind::Sound(flags) if flags & SOUND_ALL != 0))
                .map(|(id, _)| *id),
        );
        ids.remove(&Uuid::nil());
        ids.remove(&self.agent_id);
        self.particle_owners.listed = ids.into_iter().collect();
        self.particle_owners.seen = seen;
    }

    /// The local blocks of a resident.
    pub fn local_blocks(&self, id: &Uuid) -> Local {
        Local {
            particles: self.particle_owners.owners.contains(id),
            sounds: self.derender.owner_sound_flags(*id),
        }
    }

    /// The block list covers this resident's particles.
    pub fn list_blocks_particles(&self, id: &Uuid) -> bool {
        !id.is_nil() && self.mutes.is_muted(id, "", flag::PARTICLES)
    }

    /// The block list covers this resident's sounds (the three categories).
    pub fn list_blocks_sounds(&self, id: &Uuid) -> bool {
        !id.is_nil() && self.mutes.sounds_muted(id)
    }

    /// A part is blocked, by the block list or by a local block.
    pub fn part_blocked(&self, id: &Uuid, part: Part) -> bool {
        let local = self.local_blocks(id);
        match part {
            Part::Particles => local.particles || self.list_blocks_particles(id),
            Part::Sound(category) => local.sounds & category != 0 || self.list_blocks_sounds(id),
        }
    }

    /// The sound categories blocked, by either (SOUND_* bits).
    pub fn sounds_blocked_mask(&self, id: &Uuid) -> u8 {
        if self.list_blocks_sounds(id) {
            SOUND_ALL
        } else {
            self.local_blocks(id).sounds
        }
    }

    /// The residents People › Blocked lists that the block list does not
    /// have (as of `follow_local_blocks`).
    fn local_only_ids(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.particle_owners
            .listed
            .iter()
            .copied()
            .filter(|id| self.mutes.get(id).is_none())
    }

    /// How many entries People › Blocked lists (`blocked_entries`).
    pub fn blocked_count(&self) -> usize {
        self.mutes.entries().len() + self.local_only_ids().count()
    }

    /// People › Blocked: the block list's entries and one for each resident
    /// who has local blocks only, by name (LLMuteList::getMutes). Such an
    /// entry is not on the block list: its flags say that the list blocks
    /// nothing of them (`flag::ALL`, a set flag meaning "not blocked").
    pub fn blocked_entries(&self) -> Vec<Mute> {
        let mut entries = self.mutes.entries();
        let listed = entries.len();
        entries.extend(self.local_only_ids().map(|id| Mute {
            id,
            name: self.local_block_name(&id),
            kind: MuteType::Agent,
            flags: flag::ALL,
        }));
        if entries.len() > listed {
            entries.sort_by_key(|m| m.name.to_uppercase());
        }
        entries
    }

    /// The name a resident with local blocks only is listed under.
    ///
    /// LLBlockList (indra/newview/llblocklist.cpp) names its residents
    /// whatever `@shownames`, but they are on the block list, which
    /// `@shownames` keeps a hidden resident off (Block is greyed). A local
    /// block can be made on someone `@shownames` hides, and its row would
    /// tell who they are: it carries their stand-in until they can be
    /// named. Else the name cache's name, asked for when it is missing,
    /// and until it comes the one the asset blacklist kept.
    fn local_block_name(&self, id: &Uuid) -> String {
        if !self.rlva_can_name(*id) {
            return self.rlva_anonymous(*id).display_name.clone();
        }
        if let Some(name) = self.resident_block_name(id).or_else(|| self.legacy_name(id)) {
            return name;
        }
        self.social.avatar_names.want(id);
        self.derender.owner_sound_name(id).unwrap_or_default().to_owned()
    }

    /// The name a block list entry is made under from a row of local blocks
    /// only (its voice, text or object sounds ticked in People › Blocked):
    /// the resident's own, once the name cache has it, as
    /// `object_owner_block` waits for it. None until then, for an id that
    /// is no resident's (the group of a group-owned object), and while
    /// `@shownames` hides them: the entry would name them, and Block is
    /// greyed then (enable_object_mute, indra/newview/llviewermenu.cpp).
    /// None as well until the server's block list came: the resident may be
    /// on it, and an entry made without knowing it is sent whole, over the
    /// parts that one blocks (a cached copy, or a list that a block made
    /// here opened, does not say).
    pub fn list_name_of_local(&self, id: &Uuid) -> Option<String> {
        if id.is_nil() || !self.rlva_can_name(*id) || !self.mutes.is_loaded_from_server() {
            return None;
        }
        let name = self.resident_block_name(id);
        if name.is_none() {
            self.social.avatar_names.want(id);
        }
        name
    }

    /// "Unblock" on a row of People › Blocked. A row of local blocks only
    /// is not on the block list: nothing is taken from the list for it,
    /// least of all a by-name block that reads the same
    /// (LLMuteList::remove falls back on the name,
    /// indra/newview/llmutelist.cpp).
    pub fn unblock_row(&mut self, id: Uuid, name: &str) {
        if id.is_nil() || self.mutes.get(&id).is_some() {
            self.unblock(id, name, 0);
        }
    }

    /// The way back from `sound_off`: once local blocks hold the three
    /// sound kinds of a resident whose block list entry lets their sounds
    /// through, the entry takes its sounds part back (LLMuteList::add with
    /// that flag, indra/newview/llmutelist.cpp) and the local blocks go.
    /// Else the server's entry would stay without it, on every other PC
    /// too, while each kind reads as blocked here. Nothing for a resident
    /// who is not on the block list: a local block never puts them on it.
    /// When the list refuses, the local blocks stay.
    pub fn sounds_back_on_list(&mut self, id: Uuid) -> Result<(), String> {
        if self.local_blocks(&id).sounds != SOUND_ALL {
            return Ok(());
        }
        // a set flag means "not blocked"
        let entry = self.mutes.get(&id).filter(|m| m.flags & flag::OBJECT_SOUNDS != 0);
        let Some((name, kind)) = entry.map(|m| (m.name.clone(), m.kind)) else {
            return Ok(());
        };
        self.block_flags(id, &name, kind, flag::OBJECT_SOUNDS)?;
        self.derender.remove_rows(&[super::derender::RowId { id, flag: SOUND_ALL }]);
        Ok(())
    }

    /// Lift every local block of a resident: their particle filter and
    /// their three sound kinds. Another kind of entry of the asset
    /// blacklist (a derendered resident) is not a block and stays. Returns
    /// whether the particle filters changed, for the caller to save them.
    pub fn clear_local_blocks(&mut self, filters: &mut super::particle_filters::ParticleFilters, id: Uuid) -> bool {
        if id.is_nil() {
            return false;
        }
        let changed = filters.set(id, true, false);
        self.derender.remove_rows(&[super::derender::RowId { id, flag: SOUND_ALL }]);
        self.follow_local_blocks(filters);
        changed
    }

    /// "Block" of a resident's menu, profile, conversation or link, ticked
    /// or unticked. Unticked, nothing of the resident stays blocked: the
    /// block list entry goes (LLMuteList::remove, Second Life viewer,
    /// indra/newview/llmutelist.cpp) and the local blocks with it, as
    /// "Unblock" of People › Blocked does. Firestorm keeps its asset
    /// blacklist entries after an unblock; here the four partial rows sit
    /// under Block in the same menu, and rows left ticked beside an unticked
    /// Block read as a block that did not lift. Returns whether the
    /// particle filters changed, for the caller to save them.
    pub fn toggle_block_resident(
        &mut self,
        filters: &mut super::particle_filters::ParticleFilters,
        id: Uuid,
        name: &str,
    ) -> Result<bool, String> {
        let was_blocked = self.mutes.is_muted_id(&id);
        self.toggle_block_avatar(id, name)?;
        Ok(was_blocked && self.clear_local_blocks(filters, id))
    }
}

/// An entry of `blocked_entries` that is not on the block list.
pub fn local_only(m: &Mute) -> bool {
    m.kind == MuteType::Agent && m.flags & flag::ALL == flag::ALL
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::avatar::AvatarLibrary;
    use crate::world::derender::Entry;
    use std::sync::Arc;

    fn world() -> World {
        let mut w = World::new(Arc::new(AvatarLibrary::load()));
        w.agent_id = Uuid::from_u128(99);
        w.mutes.reset(w.agent_id);
        w
    }

    fn sound(w: &mut World, owner: Uuid, category: u8) {
        w.derender.set_sound_category(
            owner,
            category,
            true,
            Entry {
                name: "Jane Doe".into(),
                region: String::new(),
                kind: Kind::Sound(category),
                date: 0,
                permanent: false,
            },
        );
    }

    /// A full block covers the four parts; a local block covers its own
    /// alone; with a part of the block list switched off, the local blocks
    /// are what is left of it.
    #[test]
    fn a_part_is_blocked_by_the_block_list_or_by_a_local_block() {
        let mut w = world();
        let (jane, joe) = (Uuid::from_u128(1), Uuid::from_u128(2));
        assert!(!w.part_blocked(&jane, Part::Particles));
        w.block(jane, "Jane Doe", MuteType::Agent).expect("blocked");
        for part in [
            Part::Particles,
            Part::Sound(SOUND_WORN),
            Part::Sound(SOUND_REZZED),
            Part::Sound(SOUND_GESTURE),
        ] {
            assert!(w.part_blocked(&jane, part), "{part:?}");
        }
        assert_eq!(w.sounds_blocked_mask(&jane), SOUND_ALL);
        w.unblock(jane, "Jane Doe", flag::OBJECT_SOUNDS);
        assert!(!w.part_blocked(&jane, Part::Sound(SOUND_WORN)));
        assert!(w.part_blocked(&jane, Part::Particles));
        sound(&mut w, joe, SOUND_GESTURE);
        assert!(w.part_blocked(&joe, Part::Sound(SOUND_GESTURE)));
        assert!(!w.part_blocked(&joe, Part::Sound(SOUND_WORN)) && !w.part_blocked(&joe, Part::Particles));
        assert_eq!(w.sounds_blocked_mask(&joe), SOUND_GESTURE);
    }

    /// Switching one sound category off a full block keeps the two others,
    /// as local blocks; off a local block, it takes that one alone.
    #[test]
    fn a_sound_category_switched_off_keeps_the_two_others() {
        assert_eq!(sound_off(true, 0, SOUND_WORN), (true, SOUND_REZZED | SOUND_GESTURE));
        assert_eq!(sound_off(true, SOUND_WORN, SOUND_GESTURE), (true, SOUND_WORN | SOUND_REZZED));
        assert_eq!(sound_off(false, SOUND_WORN | SOUND_GESTURE, SOUND_WORN), (false, SOUND_GESTURE));
        assert_eq!(sound_off(false, 0, SOUND_REZZED), (false, 0));
    }

    /// People › Blocked lists a resident with local blocks only once, as an
    /// entry the block list blocks nothing of, and never twice one who is
    /// on the block list as well.
    #[test]
    fn a_resident_with_local_blocks_only_is_listed_once() {
        let mut w = world();
        let (jane, joe, me) = (Uuid::from_u128(1), Uuid::from_u128(2), w.agent_id);
        w.block(jane, "Jane Doe", MuteType::Agent).expect("blocked");
        sound(&mut w, jane, SOUND_WORN);
        sound(&mut w, joe, SOUND_WORN);
        sound(&mut w, joe, SOUND_GESTURE);
        let mut filters = crate::world::particle_filters::ParticleFilters::default();
        filters.set(joe, true, true);
        filters.set(me, true, true);
        // an object's own filter is not a resident's
        filters.set(Uuid::from_u128(7), false, true);
        w.follow_local_blocks(&filters);
        let entries = w.blocked_entries();
        assert_eq!(entries.len(), 2);
        let listed = |id: Uuid| entries.iter().find(|m| m.id == id).expect("listed");
        assert!(!local_only(listed(jane)));
        assert!(local_only(listed(joe)));
        assert_eq!(listed(joe).name, "Jane Doe", "the name the asset blacklist kept");
        assert_eq!(
            w.local_blocks(&joe),
            Local {
                particles: true,
                sounds: SOUND_WORN | SOUND_GESTURE
            }
        );
        assert_eq!(w.local_blocks(&Uuid::from_u128(3)), Local::default());
        assert_eq!(w.blocked_count(), 2);
    }

    fn follow(w: &mut World) {
        w.follow_local_blocks(&crate::world::particle_filters::ParticleFilters::default());
    }

    /// The list follows the asset blacklist as it changes, and stays one
    /// list by name: a resident with local blocks only is not left at its
    /// end.
    #[test]
    fn the_list_follows_the_asset_blacklist_and_stays_by_name() {
        let mut w = world();
        let (zed, joe) = (Uuid::from_u128(1), Uuid::from_u128(2));
        w.block(zed, "Zed Zulu", MuteType::Agent).expect("blocked");
        follow(&mut w);
        assert_eq!(w.blocked_count(), 1);
        sound(&mut w, joe, SOUND_WORN);
        follow(&mut w);
        let names: Vec<String> = w.blocked_entries().into_iter().map(|m| m.name).collect();
        assert_eq!(names, ["Jane Doe", "Zed Zulu"]);
        w.derender.set_sound_category(
            joe,
            SOUND_WORN,
            false,
            Entry {
                name: String::new(),
                region: String::new(),
                kind: Kind::Sound(SOUND_WORN),
                date: 0,
                permanent: false,
            },
        );
        follow(&mut w);
        assert_eq!(w.blocked_count(), 1);
        assert_eq!(w.blocked_entries().len(), 1);
    }

    /// While `@shownames` hides a resident, a row made of their local
    /// blocks carries their stand-in, and no block list entry can be made
    /// from it: both would name them.
    #[test]
    fn a_local_only_row_never_names_a_resident_shownames_hides() {
        let mut w = world();
        let joe = Uuid::from_u128(2);
        w.social.avatar_names.on_legacy(joe, "Joe", "Tester");
        sound(&mut w, joe, SOUND_WORN);
        follow(&mut w);
        w.mutes.on_server(aurora_net::MuteListSource::ServerEmpty, None);
        let name = |w: &World| w.blocked_entries().into_iter().find(|m| m.id == joe).expect("listed").name;
        assert!(name(&w).contains("Tester"), "{}", name(&w));
        assert!(w.list_name_of_local(&joe).is_some_and(|n| n.contains("Tester")));
        w.rlva.configure(true);
        w.apply(aurora_net::NetEvent::Chat(aurora_net::ChatMessage {
            from_name: "Fixture".into(),
            source_id: Uuid::from_u128(1),
            owner_id: w.agent_id,
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            region: None,
            position: glam::Vec3::ZERO,
            message: "@shownames=n".into(),
        }));
        w.refresh_rlva_privacy();
        assert!(!w.rlva_can_name(joe));
        assert!(!name(&w).contains("Tester"), "{}", name(&w));
        assert!(!name(&w).is_empty());
        assert_eq!(w.list_name_of_local(&joe), None);
    }

    /// A block list entry is made from a row of local blocks only once the
    /// name cache has the resident's own name: never under the name the
    /// asset blacklist kept, nor for an id the cache does not know.
    #[test]
    fn a_block_list_entry_from_a_local_row_waits_for_the_real_name() {
        let mut w = world();
        let joe = Uuid::from_u128(2);
        w.mutes.on_server(aurora_net::MuteListSource::ServerEmpty, None);
        sound(&mut w, joe, SOUND_WORN);
        follow(&mut w);
        assert_eq!(w.list_name_of_local(&joe), None);
        assert_eq!(w.list_name_of_local(&Uuid::nil()), None);
        w.social.avatar_names.on_legacy(joe, "Joe", "Tester");
        assert!(w.list_name_of_local(&joe).is_some_and(|n| n.contains("Tester")));
    }

    /// Nor before the server's block list came, a block made here meanwhile
    /// or not: the resident may be on it with other parts blocked, which an
    /// entry made from the row would let through.
    #[test]
    fn a_block_list_entry_from_a_local_row_waits_for_the_servers_list() {
        let mut w = world();
        let (jane, joe) = (Uuid::from_u128(1), Uuid::from_u128(2));
        w.social.avatar_names.on_legacy(joe, "Joe", "Tester");
        sound(&mut w, joe, SOUND_WORN);
        follow(&mut w);
        assert_eq!(w.list_name_of_local(&joe), None, "no list yet");
        w.block(jane, "Jane Doe", MuteType::Agent).expect("blocked");
        assert!(w.mutes.is_loaded());
        assert_eq!(w.list_name_of_local(&joe), None, "opened by a block made here");
        w.mutes.on_server(aurora_net::MuteListSource::File(String::new()), None);
        assert!(w.list_name_of_local(&joe).is_some());
    }

    /// "Unblock" on a row of local blocks only takes nothing from the block
    /// list: a by-name block that reads like the row stays.
    #[test]
    fn unblocking_a_local_only_row_leaves_a_by_name_block_of_the_same_name() {
        let mut w = world();
        let (jane, joe) = (Uuid::from_u128(1), Uuid::from_u128(2));
        w.block(Uuid::nil(), "Jane Doe", MuteType::ByName).expect("blocked by name");
        w.block(jane, "Jane Listed", MuteType::Agent).expect("blocked");
        sound(&mut w, joe, SOUND_WORN);
        follow(&mut w);
        assert_eq!(w.blocked_count(), 3);
        w.unblock_row(joe, "Jane Doe");
        assert!(w.mutes.is_muted(&Uuid::nil(), "Jane Doe", 0), "the by-name block stays");
        w.unblock_row(jane, "Jane Listed");
        assert!(w.mutes.get(&jane).is_none());
        w.unblock_row(Uuid::nil(), "Jane Doe");
        assert!(!w.mutes.is_muted(&Uuid::nil(), "Jane Doe", 0));
    }

    /// Block unticked in a resident's menu lifts the local blocks with the
    /// block list entry, those left by one sound kind unticked on a full
    /// block included; Block ticked leaves the local blocks as they are,
    /// and a derendered resident stays derendered.
    #[test]
    fn unblocking_from_a_menu_lifts_the_local_blocks_too() {
        let mut w = world();
        let (jane, joe) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let mut filters = crate::world::particle_filters::ParticleFilters::default();
        filters.set(jane, true, true);
        sound(&mut w, jane, SOUND_WORN);
        sound(&mut w, jane, SOUND_GESTURE);
        w.follow_local_blocks(&filters);

        // Block: the local blocks are untouched, nothing to save
        assert_eq!(w.toggle_block_resident(&mut filters, jane, "Jane Doe"), Ok(false));
        assert!(w.mutes.is_muted_id(&jane));
        assert_eq!(w.local_blocks(&jane).sounds, SOUND_WORN | SOUND_GESTURE);
        assert!(w.local_blocks(&jane).particles);

        // Unblock: nothing of the resident stays blocked
        assert_eq!(w.toggle_block_resident(&mut filters, jane, "Jane Doe"), Ok(true));
        assert!(!w.mutes.is_muted_id(&jane));
        assert_eq!(w.local_blocks(&jane), Local::default());
        assert!(!filters.owners().any(|id| id == jane));
        for part in [
            Part::Particles,
            Part::Sound(SOUND_WORN),
            Part::Sound(SOUND_REZZED),
            Part::Sound(SOUND_GESTURE),
        ] {
            assert!(!w.part_blocked(&jane, part));
        }
        assert_eq!(w.blocked_count(), 0);

        // a derendered resident is not a local block
        w.derender.add(
            joe,
            Entry {
                name: "Joe Doe".into(),
                region: String::new(),
                kind: Kind::Resident,
                date: 0,
                permanent: false,
            },
        );
        assert!(!w.clear_local_blocks(&mut filters, joe));
        assert!(!w.derender.can_hold_sounds(&joe), "still derendered");
        assert!(!w.clear_local_blocks(&mut filters, Uuid::nil()));
    }

    /// "Block gesture sounds" unticked on a full block: the entry keeps its
    /// other parts, and the resident's gestures are heard (their emitter,
    /// or its parent, is the resident). Their worn and rezzed sounds stay
    /// blocked, and so does an object blocked by itself.
    #[test]
    fn gesture_sounds_let_through_are_heard_while_the_rest_stays_blocked() {
        let mut w = world();
        let (jane, prim, asset) = (Uuid::from_u128(1), Uuid::from_u128(5), Uuid::from_u128(71));
        let heard = |w: &World, object: Uuid| !w.sound_blocked(&object, &jane) && !w.sound_blacklisted(asset, object, jane);
        assert!(heard(&w, jane));
        w.block(jane, "Jane Doe", MuteType::Agent).expect("blocked");
        assert!(!heard(&w, jane) && !heard(&w, prim), "a full block");

        let (list, keep) = sound_off(w.list_blocks_sounds(&jane), w.local_blocks(&jane).sounds, SOUND_GESTURE);
        assert!(list);
        w.unblock(jane, "Jane Doe", flag::OBJECT_SOUNDS);
        for kind in [SOUND_WORN, SOUND_REZZED] {
            assert!(keep & kind != 0);
            sound(&mut w, jane, kind);
        }
        assert!(w.mutes.is_muted_id(&jane), "the entry keeps its other parts");
        assert!(heard(&w, jane), "the gestures");
        assert!(!heard(&w, prim), "a worn or rezzed emitter");

        // ticked again: silent, by the local block alone, then by the
        // entry's sounds part once it has it back
        sound(&mut w, jane, SOUND_GESTURE);
        assert!(!heard(&w, jane));
        assert_eq!(w.sounds_back_on_list(jane), Ok(()));
        assert_eq!(w.local_blocks(&jane).sounds, 0);
        assert!(!heard(&w, jane) && !heard(&w, prim));

        // an object's own block does not depend on its owner's parts
        let thing = Uuid::from_u128(6);
        w.block(thing, "Thing", MuteType::Object).expect("blocked");
        w.unblock(thing, "Thing", flag::TEXT_CHAT);
        assert!(w.sound_blocked(&thing, &jane));
    }

    /// The three sound kinds blocked again one by one: the entry takes its
    /// sounds part back with the third, on the server too, and is a full
    /// block again with no local block beside it. Its other parts stay as
    /// they are, and a resident who is not on the list is not put on it.
    #[test]
    fn the_third_sound_kind_blocked_again_restores_the_entrys_sounds_part() {
        use aurora_net::NetCommand;
        let mut w = world();
        let (jane, joe, zed) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        w.block(jane, "Jane Doe", MuteType::Agent).expect("blocked");
        w.unblock(jane, "Jane Doe", flag::OBJECT_SOUNDS);
        w.take_social_commands();
        for kind in [SOUND_WORN, SOUND_REZZED] {
            sound(&mut w, jane, kind);
            assert_eq!(w.sounds_back_on_list(jane), Ok(()));
        }
        assert!(w.take_social_commands().is_empty(), "two kinds stay local blocks");
        assert_eq!(w.local_blocks(&jane).sounds, SOUND_WORN | SOUND_REZZED);

        sound(&mut w, jane, SOUND_GESTURE);
        assert_eq!(w.sounds_back_on_list(jane), Ok(()));
        assert!(matches!(
            &w.take_social_commands()[..],
            [NetCommand::UpdateMute { id, name, kind: 1, flags: 0 }] if *id == jane && name == "Jane Doe"
        ));
        assert!(w.list_blocks_sounds(&jane));
        assert_eq!(w.local_blocks(&jane), Local::default());
        assert_eq!(w.sounds_blocked_mask(&jane), SOUND_ALL);

        // a local block beside an entry that covers the sounds sends nothing
        for kind in [SOUND_WORN, SOUND_REZZED, SOUND_GESTURE] {
            sound(&mut w, jane, kind);
        }
        assert_eq!(w.sounds_back_on_list(jane), Ok(()));
        assert!(w.take_social_commands().is_empty());

        // an entry that blocks the voice alone: its text and particles are
        // still let through
        w.block_flags(zed, "Zed Zulu", MuteType::Agent, flag::VOICE_CHAT).expect("blocked");
        // and a resident with local blocks only
        for id in [zed, joe] {
            for kind in [SOUND_WORN, SOUND_REZZED, SOUND_GESTURE] {
                sound(&mut w, id, kind);
            }
            assert_eq!(w.sounds_back_on_list(id), Ok(()));
        }
        let flags = w.mutes.get(&zed).expect("listed").flags;
        assert_eq!(flags, flag::ALL & !(flag::VOICE_CHAT | flag::OBJECT_SOUNDS));
        assert!(w.mutes.get(&joe).is_none(), "never put on the list");
        assert_eq!(w.local_blocks(&joe).sounds, SOUND_ALL);
    }

    /// An IM sent to a blocked resident unblocks them: the entry alone
    /// gone, the sound kinds an unticked one left here would still be
    /// blocked, so the local blocks go with it.
    #[test]
    fn unblocking_after_a_sound_kind_was_let_through_needs_the_local_blocks_gone() {
        let mut w = world();
        let jane = Uuid::from_u128(1);
        let mut filters = crate::world::particle_filters::ParticleFilters::default();
        w.block(jane, "Jane Doe", MuteType::Agent).expect("blocked");
        w.unblock(jane, "Jane Doe", flag::OBJECT_SOUNDS);
        sound(&mut w, jane, SOUND_WORN);
        sound(&mut w, jane, SOUND_REZZED);
        w.unblock(jane, "Jane Doe", 0);
        w.follow_local_blocks(&filters);
        assert!(!w.mutes.is_muted_id(&jane));
        assert_eq!(w.blocked_count(), 1, "still listed, by the local blocks");
        assert!(!w.clear_local_blocks(&mut filters, jane), "no particle filter to save");
        assert_eq!(w.blocked_count(), 0);
        assert_eq!(w.sounds_blocked_mask(&jane), 0);
    }

    /// The sound categories of an owner cannot be kept beside another kind
    /// of entry of the same id (a derendered resident).
    #[test]
    fn a_derendered_resident_cannot_hold_sound_categories() {
        let mut w = world();
        let (jane, joe) = (Uuid::from_u128(1), Uuid::from_u128(2));
        w.derender.add(
            jane,
            Entry {
                name: "Jane Doe".into(),
                region: String::new(),
                kind: Kind::Resident,
                date: 0,
                permanent: false,
            },
        );
        sound(&mut w, joe, SOUND_WORN);
        assert!(!w.derender.can_hold_sounds(&jane));
        assert!(w.derender.can_hold_sounds(&joe));
        assert!(w.derender.can_hold_sounds(&Uuid::from_u128(3)));
        assert!(!w.derender.can_hold_sounds(&Uuid::nil()));
    }
}
