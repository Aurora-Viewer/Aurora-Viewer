//! The partial blocks kept on this PC, seen as one with the block list
//! (an Aurora addition: no reference viewer lists them together).
//!
//! A resident can be blocked in part outside the block list (LLMuteList):
//! their particles by a local particle filter (`particle_filters`), and
//! their worn, rezzed or gesture sounds by the asset blacklist's sound
//! categories (`derender`, FSAssetBlacklist's flags). The menus that set
//! them and People › Blocked show both kinds as one: a part is "blocked"
//! when the block list or a local block covers it, it is listed in
//! People › Blocked either way, and it can always be switched off, whichever
//! of the two holds it.

use super::World;
use super::derender::Kind;
use super::mutes::{Mute, MuteType, flag};
use std::collections::BTreeSet;
use uuid::Uuid;

/// The asset blacklist's sound categories of an owner (derender's flags).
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
/// that the world can list them.
#[derive(Debug, Default)]
pub struct ParticleOwners {
    pub owners: BTreeSet<Uuid>,
}

impl ParticleOwners {
    /// Follow the setting.
    pub fn follow(&mut self, filters: &super::particle_filters::ParticleFilters) {
        if !filters.same_owners(&self.owners) {
            self.owners = filters.owners().collect();
        }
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

    /// The residents with a local block, each once.
    pub fn locally_blocked(&self) -> BTreeSet<Uuid> {
        let mut ids = self.particle_owners.owners.clone();
        ids.extend(
            self.derender
                .entries()
                .filter(|(_, e)| matches!(e.kind, Kind::Sound(flags) if flags & SOUND_ALL != 0))
                .map(|(id, _)| *id),
        );
        ids.remove(&Uuid::nil());
        ids.remove(&self.agent_id);
        ids
    }

    /// People › Blocked: the block list's entries, then one for each
    /// resident who has local blocks only. Such an entry is not on the block
    /// list: its flags say that the list blocks nothing of them (`flag::ALL`,
    /// a set flag meaning "not blocked").
    pub fn blocked_entries(&self) -> Vec<Mute> {
        let mut entries = self.mutes.entries();
        for id in self.locally_blocked() {
            if self.mutes.get(&id).is_none() {
                entries.push(Mute {
                    id,
                    name: self.local_block_name(&id),
                    kind: MuteType::Agent,
                    flags: flag::ALL,
                });
            }
        }
        entries
    }

    /// The name a resident with local blocks only is listed under: the
    /// name cache's, else the one the asset blacklist kept. LLBlockList
    /// names its residents whatever `@shownames`.
    fn local_block_name(&self, id: &Uuid) -> String {
        self.legacy_name(id)
            .or_else(|| {
                self.derender
                    .entries()
                    .find(|(owner, e)| *owner == id && !e.name.is_empty())
                    .map(|(_, e)| e.name.clone())
            })
            .unwrap_or_default()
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
        w.particle_owners.follow(&filters);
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
    }
}
