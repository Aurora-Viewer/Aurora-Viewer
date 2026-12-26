// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llviewerobject.cpp, newview/llviewerobject.h,
//   newview/llvoavatar.cpp, newview/llvoavatar.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The bake an avatar shows: the last one that had pixels, until the new
//! one has its own. After LLVOAvatar::updateBakedTextures (use_lkg_baked_layer,
//! mLastTextureID) and onBakedTextureLoaded / useBakedTexture
//! (indra/newview/llvoavatar.cpp, originally LGPL 2.1): a new bake waits
//! for its first pixels behind the last good one, so a rebake (an outfit
//! change, a body applier, an alpha toggled by a script) never shows the
//! body grey (or, with the rez effect, as its grid) while it downloads.
//!
//! The new bake is held (`TextureStreamer::acquire`) so that it downloads
//! and counts for the avatar's loading (`loading.rs` only counts a bake
//! something uses); once it has pixels the world builds the avatar and
//! what shows its bakes again (`World::refresh_bakes`), with it.

use super::{Scene, avatar};
use crate::scene::textures::TexSource;
use aurora_render::Renderer;
use std::collections::HashMap;
use uuid::Uuid;

/// Priority of a bake held back (as the bakes of an avatar loading,
/// `loading.rs`).
const HELD_PIXELS: f32 = 512.0;

#[derive(Default)]
pub struct ShownBakes {
    /// What each bake slot of an avatar shows, by (avatar, texture-entry index).
    shown: HashMap<(Uuid, usize), Uuid>,
    /// New bakes loading behind the shown ones, held, and whether the
    /// world was asked to build their avatar again (once they have pixels).
    pending: HashMap<(Uuid, usize), (Uuid, bool)>,
    /// Holds to let go next frame, once the faces built again hold the
    /// bake themselves.
    release: Vec<Uuid>,
}

/// Whether a bake has nothing to wait for: none, the default or the
/// invisible one (never downloaded).
fn nothing_to_load(id: &Uuid) -> bool {
    id.is_nil() || *id == avatar::IMG_DEFAULT_AVATAR || *id == avatar::IMG_INVISIBLE
}

/// The bake to show: the new one, unless it has no pixels yet while the
/// one shown so far has.
fn pick(new: Uuid, shown: Option<Uuid>, new_ready: bool, shown_ready: bool) -> Uuid {
    match shown {
        Some(old) if old != new && !new_ready && shown_ready && !nothing_to_load(&old) => old,
        _ => new,
    }
}

/// Whether a held bake's avatar is to be built again now: once, when the
/// bake is ready (it has pixels, or none are coming). One that waits again
/// before that build swaps it in, because video memory dropped its write
/// (a streamed bake loads again, `send_again_entries`; a demo bake is made
/// again, `note_lost_local`), asks again once it is ready again, or the
/// avatar would keep the old bake.
fn ask_refresh(ready: bool, asked: &mut bool) -> bool {
    if ready {
        !std::mem::replace(asked, true)
    } else {
        *asked = false;
        false
    }
}

/// The bake a worn face shows for its channel, or `None` when the wearer has
/// none there: no texture, the default avatar texture or `IMG_DEFAULT`
/// (LLVOAvatar::isTextureDefined). A channel no worn layer fills (the skirt
/// without a skirt, the left arm, left leg and aux channels without a
/// Universal) comes as the default avatar texture, which has no pixels to
/// draw.
fn defined_bake(bake: Option<Uuid>) -> Option<Uuid> {
    bake.filter(|t| !t.is_nil() && *t != avatar::IMG_DEFAULT_AVATAR && *t != aurora_prim::te::IMG_DEFAULT)
}

impl Scene {
    /// LLViewerObject::updateTEMaterialTextures resolves every PBR channel
    /// per wearer. Ground objects, HUDs and animesh keep the placeholder.
    ///
    /// A channel without a bake shows the flat grey `IMG_DEFAULT`, as
    /// LLViewerObject::getBakedTextureForMagicId does (Second Life viewer,
    /// indra/newview/llviewerobject.cpp): the face stays visible, so the
    /// wearer sees a layer is missing, instead of vanishing. A bake that
    /// never comes (a missing asset) turns to the same grey once it is
    /// unavailable (`TextureStreamer::show_unavailable`).
    pub(super) fn face_texture(
        &mut self,
        renderer: &mut Renderer,
        world: &crate::world::World,
        asset: Uuid,
        wearer: Option<(Uuid, usize)>,
    ) -> (Uuid, TexSource) {
        if let Some((slot, bake)) = avatar::bake_slot_for(&asset)
            && let Some((id, index)) = wearer
        {
            return match defined_bake(self.shown_bake(renderer, world, index, slot)) {
                Some(texture) => (texture, world.bake_source(id, bake, texture)),
                None => (aurora_prim::te::IMG_DEFAULT, TexSource::Asset),
            };
        }
        (asset, TexSource::Asset)
    }

    /// The bake slot `te` of avatar `avatar_idx` as it is drawn
    /// (`World::bake_texture`, or the last one with pixels while the new
    /// one downloads).
    pub(super) fn shown_bake(
        &mut self,
        renderer: &mut Renderer,
        world: &crate::world::World,
        avatar_idx: usize,
        te: usize,
    ) -> Option<Uuid> {
        let new = world.bake_texture(avatar_idx, te)?;
        let id = world.objects.get(avatar_idx)?.full_id;
        let key = (id, te);
        let shown = self.shown_bakes.shown.get(&key).copied();
        let ready =
            |s: &Scene, t: &Uuid| nothing_to_load(t) || s.textures.is_loaded(t) || s.textures.is_local(t) || s.textures.is_unavailable(t);
        let new_ready = ready(self, &new);
        let shown_ready = shown.is_some_and(|t| self.textures.is_loaded(&t) || self.textures.is_local(&t));
        let pick = pick(new, shown, new_ready, shown_ready);
        if pick != new {
            if self.shown_bakes.pending.get(&key).map(|p| p.0) != Some(new) {
                let source = avatar::bake_name(te).map_or(TexSource::Asset, |b| world.bake_source(id, b, new));
                let _ = self.textures.acquire(renderer, new, source);
                if let Some((old, _)) = self.shown_bakes.pending.insert(key, (new, false)) {
                    self.textures.release(&old);
                }
            }
            return Some(pick);
        }
        self.shown_bakes.shown.insert(key, new);
        if let Some((held, _)) = self.shown_bakes.pending.remove(&key) {
            self.shown_bakes.release.push(held);
        }
        Some(new)
    }

    /// Once a frame, before the sync: the bakes held back that have pixels
    /// now are shown (their avatars are built again), those no longer
    /// wanted are let go.
    pub(super) fn update_shown_bakes(&mut self, world: &mut crate::world::World) {
        for t in std::mem::take(&mut self.shown_bakes.release) {
            self.textures.release(&t);
        }
        let mut refresh = Vec::new();
        let mut gone = Vec::new();
        for (&(avatar, te), (id, asked)) in self.shown_bakes.pending.iter_mut() {
            let current = world.objects.index_of_uuid(&avatar).and_then(|i| world.bake_texture(i, te));
            if current != Some(*id) {
                gone.push((avatar, te));
            } else {
                // (loaded, not coming, or a demo bake made after its page
                // was refused: the sync that builds the avatar swaps it in)
                let ready = self.textures.is_loaded(id) || self.textures.is_local(id) || self.textures.is_unavailable(id);
                if ask_refresh(ready, asked) {
                    refresh.push(avatar);
                }
                if !ready {
                    if avatar == world.agent_id {
                        self.textures.note_usage(id, HELD_PIXELS);
                    } else {
                        self.textures.note_remote_usage(id, HELD_PIXELS);
                    }
                }
            }
        }
        for key in gone {
            if let Some((t, _)) = self.shown_bakes.pending.remove(&key) {
                self.textures.release(&t);
            }
        }
        refresh.sort_unstable();
        refresh.dedup();
        for avatar in refresh {
            world.refresh_bakes(&avatar);
        }
        // (now and then: the avatars gone)
        if self.frame.is_multiple_of(120) {
            self.shown_bakes.shown.retain(|(a, _), _| world.objects.index_of_uuid(a).is_some());
        }
    }

    /// A bake of the avatar is held back behind the last good one.
    pub(super) fn holds_bake(&self, avatar: &Uuid) -> bool {
        self.shown_bakes.pending.keys().any(|(a, _)| a == avatar)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_bake_waits_behind_the_last_good_one() {
        let (old, new) = (Uuid::from_u128(1), Uuid::from_u128(2));
        // the first bake shows at once (nothing to keep)
        assert_eq!(pick(new, None, false, false), new);
        // a rebake loading: the last good one stays
        assert_eq!(pick(new, Some(old), false, true), old);
        // it has pixels: it shows
        assert_eq!(pick(new, Some(old), true, true), new);
        // the one shown had none either: nothing better to keep
        assert_eq!(pick(new, Some(old), false, false), new);
        // the same bake
        assert_eq!(pick(old, Some(old), false, true), old);
    }

    #[test]
    fn nothing_is_kept_behind_a_bake_with_nothing_to_load() {
        let new = Uuid::from_u128(2);
        // from the default or invisible bake: the new one, as it comes
        assert_eq!(pick(new, Some(avatar::IMG_DEFAULT_AVATAR), false, true), new);
        assert_eq!(pick(new, Some(avatar::IMG_INVISIBLE), false, true), new);
    }

    #[test]
    fn a_held_bake_waiting_again_asks_for_its_avatar_again() {
        let mut asked = false;
        // it has pixels: its avatar is built again, once
        assert!(ask_refresh(true, &mut asked));
        assert!(!ask_refresh(true, &mut asked));
        // its write dropped before that build swapped it in: it waits again
        assert!(!ask_refresh(false, &mut asked));
        // made again: the avatar is built again with it
        assert!(ask_refresh(true, &mut asked));
        assert!(!ask_refresh(true, &mut asked));
    }

    #[test]
    fn a_channel_without_a_bake_is_not_drawn_from_it() {
        let bake = Uuid::from_u128(2);
        assert_eq!(defined_bake(Some(bake)), Some(bake));
        // what face_texture replaces with the flat grey, as
        // getBakedTextureForMagicId does
        assert_eq!(defined_bake(None), None);
        assert_eq!(defined_bake(Some(Uuid::nil())), None);
        assert_eq!(defined_bake(Some(avatar::IMG_DEFAULT_AVATAR)), None);
        assert_eq!(defined_bake(Some(aurora_prim::te::IMG_DEFAULT)), None);
        // an alpha layer hiding the part is a bake: it stays invisible
        assert_eq!(defined_bake(Some(avatar::IMG_INVISIBLE)), Some(avatar::IMG_INVISIBLE));
    }
}
