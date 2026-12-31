// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/llmutelist.cpp, newview/llmutelist.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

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
    /// On: a local block. The third kind of sounds blocked on a resident
    /// whose block list entry lets their sounds through gives the entry its
    /// sounds part back instead (`World::sounds_back_on_list`).
    /// Off: the local block goes, and the block list's part with it when
    /// the list covered it (LLMuteList::remove with that flag,
    /// indra/newview/llmutelist.cpp); the list has one part for all sounds,
    /// so the two other kinds are then kept by local blocks.
    ///
    /// A sound kind is not switched for a resident the asset blacklist
    /// holds as derendered: it has one entry for an id and could keep no
    /// kind of theirs, so taking the list's part would unblock the three.
    /// The user is told, and nothing changes.
    pub(super) fn set_partial_block(&mut self, id: Uuid, part: Part, on: bool) {
        if id.is_nil() || id == self.world.agent_id {
            return;
        }
        self.world.follow_local_blocks(&self.settings.particle_filters);
        if matches!(part, Part::Sound(_)) && !self.world.derender.can_hold_sounds(&id) {
            self.world
                .system_message(aurora_i18n::tr!("people-blocked-sounds-derendered").to_owned());
            return;
        }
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
            (Part::Sound(category), true) => {
                self.set_owner_sound_block(id, category, true);
                if let Err(e) = self.world.sounds_back_on_list(id) {
                    self.world.system_message(e);
                }
            }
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
        self.world.follow_local_blocks(&self.settings.particle_filters);
    }

    /// "Unblock" in People › Blocked, or the unblock that sending an IM
    /// makes: nothing of the resident stays blocked on this PC either.
    pub(super) fn clear_local_blocks(&mut self, id: Uuid) {
        let local = self.world.clear_local_blocks(&mut self.settings.particle_filters, id);
        let ghost = self.clear_never_fully_render(id);
        if local || ghost {
            self.settings.save();
        }
    }

    /// "Block" of a resident, ticked or unticked, from a menu, a profile, a
    /// conversation or a link (`World::toggle_block_resident`).
    pub(super) fn toggle_block_resident(&mut self, id: Uuid) {
        let name = self.world.legacy_name(&id).unwrap_or_else(|| self.world.social.name_of(&id));
        let was_blocked = self.world.mutes.is_muted_id(&id);
        match self.world.toggle_block_resident(&mut self.settings.particle_filters, id, &name) {
            Ok(local) => {
                let unblocked = was_blocked && !self.world.mutes.is_muted_id(&id);
                let ghost = unblocked && self.clear_never_fully_render(id);
                if local || ghost {
                    self.settings.save();
                }
            }
            Err(e) => self.world.system_message(e),
        }
    }

    fn clear_never_fully_render(&mut self, id: Uuid) -> bool {
        super::avatar_render_settings::clear_never_fully_render(&mut self.settings, id)
    }

    /// AURORA_DEMO_PEOPLE=blocked-parts: a resident blocked in part on this
    /// PC only. A session entry of the asset blacklist, never written to
    /// its file, added once: after the arrival, which clears the session's
    /// entries, and never again, so that its row can be switched.
    pub(super) fn demo_local_blocks(&mut self) {
        use std::sync::atomic::{AtomicBool, Ordering};
        static SEEDED: AtomicBool = AtomicBool::new(false);
        if SEEDED.load(Ordering::Relaxed) || !self.in_world() {
            return;
        }
        SEEDED.store(true, Ordering::Relaxed);
        let Some((id, name, sounds)) = crate::demo::people::local_blocks() else {
            return;
        };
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
