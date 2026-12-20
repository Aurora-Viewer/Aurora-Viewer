//! The partial blocks of a resident switched from a menu or from
//! People › Blocked (`world::partial_blocks`, an Aurora addition): a part
//! is always switched, whichever of the block list and the local blocks
//! holds it.

use super::App;
use crate::world::mutes::flag;
use crate::world::partial_blocks::{Part, SOUND_GESTURE, SOUND_REZZED, SOUND_WORN, sound_off};
use uuid::Uuid;

impl App {
    /// Block (`on`) or stop blocking one part of a resident.
    ///
    /// On: a local block.
    /// Off: the local block goes, and the block list's part with it when
    /// the list covered it (LLMuteList::remove with that flag); the list
    /// has one part for all sounds, so the two other kinds are then kept
    /// by local blocks.
    pub(super) fn set_partial_block(&mut self, id: Uuid, part: Part, on: bool) {
        if id.is_nil() || id == self.world.agent_id {
            return;
        }
        self.world.particle_owners.follow(&self.settings.particle_filters);
        let name = self.world.legacy_name(&id).unwrap_or_else(|| self.world.social.name_of(&id));
        match (part, on) {
            (Part::Particles, _) => {
                if self.settings.particle_filters.set(id, true, on) {
                    self.settings.save();
                }
                if !on && self.world.list_blocks_particles(&id) {
                    self.world.unblock(id, &name, flag::PARTICLES);
                }
            }
            (Part::Sound(category), true) => self.set_owner_sound_block(id, category, true),
            (Part::Sound(category), false) => {
                let (list, keep) = sound_off(self.world.list_blocks_sounds(&id), self.world.local_blocks(&id).sounds, category);
                if list {
                    self.world.unblock(id, &name, flag::OBJECT_SOUNDS);
                }
                for kind in [SOUND_WORN, SOUND_REZZED, SOUND_GESTURE] {
                    self.set_owner_sound_block(id, kind, keep & kind != 0);
                }
            }
        }
        self.world.particle_owners.follow(&self.settings.particle_filters);
    }

    /// "Unblock" in People › Blocked: nothing of the resident stays blocked
    /// on this PC either.
    pub(super) fn clear_local_blocks(&mut self, id: Uuid) {
        if id.is_nil() {
            return;
        }
        if self.settings.particle_filters.set(id, true, false) {
            self.settings.save();
        }
        for kind in [SOUND_WORN, SOUND_REZZED, SOUND_GESTURE] {
            self.set_owner_sound_block(id, kind, false);
        }
        self.world.particle_owners.follow(&self.settings.particle_filters);
    }
    /// AURORA_DEMO_PEOPLE=blocked-parts: a resident blocked in part on this
    /// PC only. A session entry of the asset blacklist, never written to
    /// its file, put back when an arrival cleared the session's entries.
    pub(super) fn demo_local_blocks(&mut self) {
        let Some((id, name, sounds)) = crate::demo::people::local_blocks() else {
            return;
        };
        if self.world.derender.owner_sound_flags(id) == sounds {
            return;
        }
        let entry = crate::world::derender::Entry {
            name,
            region: String::new(),
            kind: crate::world::derender::Kind::Sound(sounds),
            date: 0,
            permanent: false,
        };
        self.world.derender.add_sounds([(id, entry)]);
    }
}
