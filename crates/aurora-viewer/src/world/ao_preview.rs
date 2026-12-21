// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llpreviewanim.cpp, newview/llpreviewanim.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The AO window's preview: a client-only copy of our avatar and of what it
//! wears (made as the animation editor's mirror is, mirror.rs; its worn
//! copies give its skeleton our rigged meshes' joint positions, without
//! their lights) that plays the animation the window previews. It is drawn
//! nowhere (the scene leaves it out of every view,
//! `Scene::sync_photo_isolation`); its joints pose our outfit on the
//! preview's stage, the 3D view of Inspect (`object_stage`,
//! app/ao_preview.rs).
//!
//! The import window's animation preview makes a second copy the same way
//! (`CopySlot::Import`): it plays the animation being imported on our
//! outfit, at the preview's own clock, on the import window's stage.
//!
//! Nothing about either is sent to the region, and no one else sees them.
//! Firestorm has no such preview: it plays an animation on the avatar
//! itself (LLPreviewAnim's "Play Locally") or on a dummy avatar
//! (LLFloaterBvhPreview).

use super::*;

/// Which of our two preview copies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopySlot {
    /// The AO window's.
    Ao,
    /// The import window's animation preview.
    Import,
}

impl CopySlot {
    /// The copy's local ids, clear of the mirror's (0xFFF0_0000), the
    /// mannequins' (0xFFF1_0000…), the avatar cache's (0xFFE0_0000…) and
    /// each other's.
    fn first_local(self) -> u32 {
        match self {
            Self::Ao => 0xFFF3_0000,
            Self::Import => 0xFFF4_0000,
        }
    }

    fn salt(self) -> u128 {
        match self {
            Self::Ao => 0x616f_7072_6576_0000_0000_0000_0000_0003,
            Self::Import => 0x616f_7072_6576_0000_0000_0000_0000_0004,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Ao => "AO preview",
            Self::Import => "import preview",
        }
    }
}
/// How far we may walk before the copy follows (metres): it stays in range,
/// where the scene poses avatars.
const FOLLOW: f32 = 8.0;
/// How long what we wear has to stay the same before the copy is dressed
/// again: attachments arrive one by one after a login or a teleport, and
/// each would otherwise make the whole copy again.
const DRESS_SETTLE: std::time::Duration = std::time::Duration::from_millis(1500);

#[derive(Debug, Clone)]
pub struct AoPreview {
    pub id: Uuid,
    root: ObjKey,
    /// Where it was put, to follow us.
    at: Vec3,
    /// What we wore when it was made: an outfit change makes it again, so
    /// that its joints stay those of what we wear.
    worn: Vec<Uuid>,
    /// What we wear now, when it differs from `worn`, and since when.
    dressing: Option<(Vec<Uuid>, Instant)>,
    /// The previewed animations with their priorities, and their animations
    /// started when they were chosen (or at the start they were given).
    assets: Vec<(Uuid, i32)>,
    started: Option<Instant>,
    previewed: Vec<PlayingAnimation>,
    /// The preview's own clock (the animation it follows, its start, the
    /// moment shown), for the import window's player.
    clock: Option<(Uuid, Instant, Instant)>,
    /// What it plays: ours (`base`) with the previewed entry laid over.
    animations: Vec<PlayingAnimation>,
}

fn copy_id(slot: CopySlot, agent: Uuid) -> Uuid {
    Uuid::from_u128(agent.as_u128() ^ slot.salt())
}

impl World {
    fn copy(&self, slot: CopySlot) -> &Option<AoPreview> {
        match slot {
            CopySlot::Ao => &self.ao_preview,
            CopySlot::Import => &self.import_preview,
        }
    }

    fn copy_mut(&mut self, slot: CopySlot) -> &mut Option<AoPreview> {
        match slot {
            CopySlot::Ao => &mut self.ao_preview,
            CopySlot::Import => &mut self.import_preview,
        }
    }

    fn copies(&self) -> impl Iterator<Item = &AoPreview> {
        self.ao_preview.iter().chain(self.import_preview.iter())
    }

    /// Whether a preview copy is there (the scene leaves them out of every
    /// view).
    pub fn has_preview_copy(&self) -> bool {
        self.copies().next().is_some()
    }

    /// The AO preview copy's avatar id, while there is one.
    pub fn ao_preview(&self) -> Option<Uuid> {
        self.ao_preview.as_ref().map(|p| p.id)
    }

    /// The import window's preview copy's avatar id, while there is one.
    pub fn import_preview(&self) -> Option<Uuid> {
        self.import_preview.as_ref().map(|p| p.id)
    }

    /// Whether `id` is one of the preview copies (the AO's or the import
    /// window's).
    pub fn is_ao_preview(&self, id: &Uuid) -> bool {
        self.copies().any(|p| p.id == *id)
    }

    /// Whether the object at `idx` is a preview copy or worn by one.
    pub fn on_ao_preview(&self, idx: usize) -> bool {
        self.copies().next().is_some()
            && crate::ui::context::wearer(self, idx)
                .or_else(|| self.objects.get(idx).map(|o| o.full_id))
                .is_some_and(|id| self.is_ao_preview(&id))
    }

    /// What a copy plays, for `animations_of`.
    pub(super) fn ao_preview_animations(&self, id: &Uuid) -> Option<&[PlayingAnimation]> {
        self.copies().find(|p| p.id == *id).map(|p| p.animations.as_slice())
    }

    /// A copy's own clock, when it follows one (the import window's player).
    pub fn copy_clock(&self, id: &Uuid) -> Option<(Uuid, Instant, Instant)> {
        self.copies().find(|p| p.id == *id).and_then(|p| p.clock)
    }

    /// Make the copy (or keep it), where we stand and turned as we are, and
    /// have it play `base` (what we play ourselves that the preview keeps:
    /// face, tail, deformers, gestures) with `assets` over it, these from
    /// `now` when they change. It follows us once we walk away from it. None
    /// while our avatar is not in the world.
    pub fn update_ao_preview(&mut self, base: Vec<PlayingAnimation>, assets: &[Uuid], now: Instant) -> Option<Uuid> {
        let assets: Vec<_> = assets.iter().map(|&a| (a, 1)).collect();
        self.update_copy(CopySlot::Ao, base, &assets, None, None, now)
    }

    /// The import window's copy (made, kept and followed as the AO's): it
    /// plays `base` with `assets` (animation, priority) over it, all started
    /// at `start`, and poses them at the preview's `clock` (the animation it
    /// follows, its start, the moment shown).
    pub fn update_import_preview(
        &mut self,
        base: Vec<PlayingAnimation>,
        assets: &[(Uuid, i32)],
        start: Instant,
        clock: (Uuid, Instant, Instant),
        now: Instant,
    ) -> Option<Uuid> {
        self.update_copy(CopySlot::Import, base, assets, Some(start), Some(clock), now)
    }

    /// The import window's copy for a mesh worn on it: what we play
    /// ourselves that it keeps (`base`) and the pose menu's choice
    /// (`assets`), on no clock of its own.
    pub fn update_import_preview_still(&mut self, base: Vec<PlayingAnimation>, assets: &[(Uuid, i32)], now: Instant) -> Option<Uuid> {
        self.update_copy(CopySlot::Import, base, assets, None, None, now)
    }

    fn update_copy(
        &mut self,
        slot: CopySlot,
        base: Vec<PlayingAnimation>,
        assets: &[(Uuid, i32)],
        start: Option<Instant>,
        clock: Option<(Uuid, Instant, Instant)>,
        now: Instant,
    ) -> Option<Uuid> {
        let id = copy_id(slot, self.agent_id);
        let here = self.agent.position;
        let rotation = self.agent.body_rotation();
        let alive = self
            .copy(slot)
            .as_ref()
            .is_some_and(|p| self.objects.index_of_uuid(&p.id).is_some());
        let worn = self.own_worn();
        let moved = self.copy(slot).as_ref().is_none_or(|p| p.at.distance(here) > FOLLOW);
        // dressed again once what we wear has settled
        let mut dressed = false;
        if let Some(preview) = self.copy_mut(slot).as_mut() {
            if preview.worn == worn {
                preview.dressing = None;
            } else {
                match &preview.dressing {
                    Some((pending, since)) if *pending == worn => dressed = now.duration_since(*since) >= DRESS_SETTLE,
                    _ => preview.dressing = Some((worn.clone(), now)),
                }
            }
        }
        if dressed {
            // (what we took off would stay on it: made again from nothing)
            if let Some(old) = self.copy(slot) {
                self.kill_objects(old.root.region, &[old.root.local_id]);
            }
        }
        if !alive || moved || dressed {
            // (moved in place: `upsert_preview` keeps the objects there)
            let Some(root) = self.copy_own_avatar(id, slot.first_local(), here, rotation, false) else {
                // (no copy left behind that the next frame would take for ours)
                if dressed {
                    *self.copy_mut(slot) = None;
                }
                return None;
            };
            let old = self.copy_mut(slot).take();
            *self.copy_mut(slot) = Some(AoPreview {
                id,
                root,
                at: here,
                worn,
                dressing: None,
                assets: old.as_ref().map_or_else(Vec::new, |p| p.assets.clone()),
                started: old.as_ref().and_then(|p| p.started),
                clock: None,
                previewed: old.as_ref().map_or_else(Vec::new, |p| p.previewed.clone()),
                animations: old.map_or_else(Vec::new, |p| p.animations),
            });
            if !alive {
                log::info!("{}: a copy of our avatar plays the previewed animation", slot.name());
            }
        }
        let preview = self.copy_mut(slot).as_mut()?;
        if preview.assets != assets || (start.is_some() && preview.started != start) {
            preview.assets = assets.to_vec();
            preview.started = start;
            let at = start.unwrap_or(now);
            preview.previewed = assets
                .iter()
                .filter(|(a, _)| !a.is_nil())
                .map(|&(a, priority)| PlayingAnimation::from_signal(a, priority, at, None))
                .collect();
        }
        preview.clock = clock;
        // (the entry wins where both move the same joints at one priority:
        // it comes last)
        let mut animations: Vec<PlayingAnimation> = base
            .into_iter()
            .filter(|a| !preview.assets.iter().any(|(id, _)| *id == a.id))
            .collect();
        animations.extend(preview.previewed.iter().copied());
        preview.animations = animations;
        Some(id)
    }

    /// What our avatar wears, by id (the copy's signature).
    fn own_worn(&self) -> Vec<Uuid> {
        let Some(avatar) = self.objects.index_of_uuid(&self.agent_id).and_then(|i| self.objects.get(i)) else {
            return Vec::new();
        };
        let mut worn: Vec<Uuid> = self
            .objects
            .children_of(&avatar.key)
            .iter()
            .filter_map(|&i| self.objects.get(i))
            .filter(|o| !o.is_avatar() && !o.is_client_preview())
            .map(|o| o.full_id)
            .collect();
        worn.sort_unstable();
        worn
    }

    /// Take the AO copy away, with what it wears.
    pub fn remove_ao_preview(&mut self) {
        self.remove_copy(CopySlot::Ao);
    }

    /// Take the import window's copy away, with what it wears.
    pub fn remove_import_preview(&mut self) {
        self.remove_copy(CopySlot::Import);
    }

    fn remove_copy(&mut self, slot: CopySlot) {
        if let Some(preview) = self.copy_mut(slot).take() {
            self.kill_objects(preview.root.region, &[preview.root.local_id]);
            log::info!("{}: copy taken away", slot.name());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world_with_avatar() -> World {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let me = Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_0001);
        world.agent_id = me;
        let (handle, avatar) = crate::demo::events()
            .into_iter()
            .find_map(|ev| match ev {
                aurora_net::NetEvent::ObjectUpdates { handle, objects } => {
                    objects.into_iter().find(|o| o.full_id == me).map(|o| (handle, o))
                }
                _ => None,
            })
            .expect("demo contains our avatar");
        world.main_region = Some(handle);
        world.ensure_region(handle, (256, 256));
        world.apply(aurora_net::NetEvent::ObjectUpdates {
            handle,
            objects: vec![avatar],
        });
        world
    }

    #[test]
    fn the_copy_is_ours_local_plays_the_preview_and_goes() {
        let mut world = world_with_avatar();
        let now = Instant::now();
        let anim = Uuid::from_u128(0xA11);
        let gesture = PlayingAnimation::from_signal(Uuid::from_u128(0xF4CE), 1, now, None);
        let id = world.update_ao_preview(vec![gesture], &[anim], now).expect("a copy");
        let idx = world.objects.index_of_uuid(&id).expect("in the world's objects");
        assert!(world.on_ao_preview(idx));
        assert!(world.is_local_copy(&id), "a local copy: not on the radar, our appearance");
        assert_eq!(world.appearance_of(&id), world.agent_id);
        assert_eq!(
            world.animations_of(&id).iter().map(|a| a.id).collect::<Vec<_>>(),
            [gesture.id, anim],
            "what we play, the previewed entry over it"
        );
        let own = world.objects.index_of_uuid(&world.agent_id).expect("our avatar");
        assert!(!world.on_ao_preview(own), "our own avatar is not the copy");
        // the same entry: the animation keeps its start
        let start = world.animations_of(&id)[1];
        world.update_ao_preview(vec![gesture], &[anim], now + std::time::Duration::from_secs(2));
        assert_eq!(world.animations_of(&id)[1], start);
        world.remove_ao_preview();
        assert!(world.objects.index_of_uuid(&id).is_none());
        assert!(world.ao_preview().is_none());
    }

    #[test]
    fn the_import_copy_stands_beside_the_ao_one_on_its_own_clock() {
        let mut world = world_with_avatar();
        let now = Instant::now();
        let ao = world
            .update_ao_preview(Vec::new(), &[Uuid::from_u128(0xA11)], now)
            .expect("AO copy");
        let (stand, imported) = (Uuid::from_u128(0x57A4D), Uuid::from_u128(0x1A9));
        let start = now - std::time::Duration::from_secs(1);
        let clock = (imported, start, now);
        let copy = world
            .update_import_preview(Vec::new(), &[(stand, 0), (imported, 1)], start, clock, now)
            .expect("import copy");
        assert_ne!(ao, copy, "two copies, each its own avatar");
        assert!(world.is_ao_preview(&copy) && world.is_local_copy(&copy));
        assert_eq!(world.copy_clock(&copy), Some(clock), "posed at the player's clock");
        assert_eq!(world.copy_clock(&ao), None);
        let playing = world.animations_of(&copy).to_vec();
        assert_eq!(playing.iter().map(|a| a.id).collect::<Vec<_>>(), [stand, imported]);
        // a seek moves the player's start: the animations start again with it
        let later = now + std::time::Duration::from_millis(500);
        world.update_import_preview(Vec::new(), &[(stand, 0), (imported, 1)], later, (imported, later, later), later);
        assert_ne!(world.animations_of(&copy)[1], playing[1]);
        world.remove_import_preview();
        assert!(world.import_preview().is_none() && world.objects.index_of_uuid(&copy).is_none());
        assert_eq!(world.ao_preview(), Some(ao), "the AO copy stays");
        assert!(world.objects.index_of_uuid(&ao).is_some());
    }
}
