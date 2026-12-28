// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/fspanelface.cpp, newview/fspanelface.h
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2024, Zi Ree@Second Life
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llpanelface.cpp, newview/llpanelface.h,
//   [Second Life viewer] newview/lltexturectrl.cpp, newview/lltooldraganddrop.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The alpha mode stored in a face's Blinn-Phong material follows the picture
//! the face is given (LLPanelFace::onSelectTexture, llpanelface.cpp, and
//! FSPanelFace's, fspanelface.cpp): Alpha blending for one with an alpha
//! channel, None for one without, on OK, not in the live preview nor on
//! Cancel. A face without a stored material needs none: it is drawn by its
//! picture's format already.
//!
//! On purpose, unlike the reference viewers (the picker's OK and a drop:
//! lltexturectrl.cpp, lltooldraganddrop.cpp):
//! - Masking and Emissive mask stay when the new picture has an alpha
//!   channel, and so does a None chosen on a picture with an alpha channel,
//!   in this session or on one known to have it already: somebody chose it.
//! - A local picture, confirmed with OK too, changes no stored mode: the
//!   region keeps the picture it has.
//! - A picture still loading is waited for, instead of counting as one
//!   without alpha.
//! - A picture dropped on a face or on the Diffuse slot counts as chosen, and
//!   so does the last one tried when the picker closes or turns to another
//!   face or channel without Cancel.
//! - The picture the face already had, confirmed again, changes nothing.
//! - A material with other values of its own (a repeat, an offset) is kept on
//!   a face without a normal or specular map, as in the panel's other edits.

use super::{Env, texture::Sel};
use crate::build::BuildTool;
use crate::scene::{
    Scene,
    legacy_mat::{LegacyMaterial, alpha_mode},
};
use crate::world::{World, objects::LocalTextureSlot};
use std::collections::btree_map::Entry;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Updates the simulator sent before it had the new picture can bring the one
/// before, or one only previewed, back for a round trip.
const LATE_UPDATE: Duration = Duration::from_secs(10);

/// A face given another picture, until that picture's format and the face's
/// stored material are known.
pub(super) struct NewPicture {
    to: Uuid,
    /// Whether the picture the stored mode was made for had an alpha channel;
    /// `None` when it was not loaded.
    had_alpha: Option<bool>,
    since: Instant,
}

/// The picture a face had when the user chose its alpha mode. Kept apart from
/// the face: a local picture can be removed again, and the texture store drops
/// the picture of the region under it after a while.
pub(super) struct ChosenOn {
    region: Uuid,
    /// The local picture over it, if there was one.
    local: Option<Uuid>,
    had_alpha: Option<bool>,
}

/// The mode of a stored material once its face has a picture with
/// (`has_alpha`) or without an alpha channel.
fn mode_for(stored: u8, had_alpha: Option<bool>, has_alpha: bool) -> u8 {
    match stored {
        _ if !has_alpha => alpha_mode::NONE,
        // the None of a picture without alpha, or of one not loaded: no choice
        alpha_mode::NONE if had_alpha != Some(true) => alpha_mode::BLEND,
        chosen => chosen,
    }
}

impl BuildTool {
    /// The picture the stored alpha mode of a face was made for, and whether
    /// it had an alpha channel: the one the region has (`picture`), or the
    /// local one shown over it when the user chose the mode there. A local
    /// picture alone changes no stored mode.
    pub(super) fn mode_picture(&self, world: &World, scene: &Scene, idx: usize, face: u8, picture: Uuid) -> (Uuid, Option<bool>) {
        let object = world.objects.get(idx);
        let chosen = object
            .and_then(|o| self.ui.modes_chosen.get(&(o.full_id, face)))
            .filter(|chosen| chosen.region == picture);
        // (a local picture removed since leaves its mode on the region's)
        let shown = object.and_then(|o| o.local_texture(face as usize, LocalTextureSlot::Diffuse));
        let from = chosen.and_then(|c| c.local).filter(|local| shown == Some(*local));
        let had_alpha = chosen.and_then(|c| c.had_alpha);
        let from = from.unwrap_or(picture);
        (from, had_alpha.or_else(|| scene.textures.picture_alpha(&from)))
    }

    /// The face's choice of picture is kept: `from` (`mode_picture`) became
    /// `to`. The same picture again, with none waited for, changes nothing:
    /// the memory of the mode chosen on it stays too.
    pub(super) fn picture_given(&mut self, object: Uuid, face: u8, from: Uuid, had_alpha: Option<bool>, to: Uuid) {
        let since = Instant::now();
        match self.ui.new_pictures.entry((object, face)) {
            // (the stored mode is still the one of the picture before both)
            Entry::Occupied(mut new) => (new.get_mut().to, new.get_mut().since) = (to, since),
            Entry::Vacant(new) if from != to => {
                new.insert(NewPicture { to, had_alpha, since });
            }
            Entry::Vacant(_) => return,
        }
        self.ui.modes_chosen.remove(&(object, face));
    }

    /// `picture_given` for faces changed in one go; `sel` as before it.
    pub(super) fn pictures_dropped(&mut self, scene: &Scene, world: &World, sel: &[Sel], to: Uuid) {
        for s in sel {
            if let Some(object) = world.objects.get(s.idx) {
                let (from, had_alpha) = self.mode_picture(world, scene, s.idx, s.face, s.te.texture);
                self.picture_given(object.full_id, s.face, from, had_alpha, to);
            }
        }
    }

    /// The Alpha mode control: the user's own choice, no longer changed by
    /// the picture chosen just before or shown in the open picker, only by
    /// one chosen after it.
    pub(super) fn set_alpha_mode(&mut self, env: &Env, world: &World, sel: &[Sel], mode: u8) {
        self.forget_new_pictures(world, sel);
        for s in sel {
            if let Some(object) = world.objects.get(s.idx) {
                let local = object.local_texture(s.face as usize, LocalTextureSlot::Diffuse);
                let chosen = ChosenOn {
                    region: s.te.texture,
                    local,
                    had_alpha: env.scene.textures.picture_alpha(&local.unwrap_or(s.te.texture)),
                };
                self.ui.modes_chosen.insert((object.full_id, s.face), chosen);
            }
        }
        if let Some(mut session) = self.ui.texture_edit.take() {
            session.alpha_mode_chosen(self, world, env.scene);
            self.ui.texture_edit = Some(session);
        }
        self.edit_legacy(env, world, sel, |m| m.diffuse_alpha_mode = mode);
    }

    /// The mode the faces are given now is the one wanted.
    pub(super) fn forget_new_pictures(&mut self, world: &World, sel: &[Sel]) {
        for s in sel {
            if let Some(object) = world.objects.get(s.idx) {
                self.ui.new_pictures.remove(&(object.full_id, s.face));
                self.ui.modes_chosen.remove(&(object.full_id, s.face));
            }
        }
    }

    /// Every frame: store the alpha mode of the faces given another picture,
    /// as soon as it is known. Runs with the Build window closed too: a
    /// picture may arrive after it.
    pub(in crate::build) fn follow_new_pictures(&mut self, world: &World, scene: &Scene) {
        if self.ui.new_pictures.is_empty() {
            return;
        }
        let mut puts = Vec::new();
        for ((object, face), new) in std::mem::take(&mut self.ui.new_pictures) {
            // (a picker still open on the face may bring the picture before back)
            if self
                .ui
                .texture_edit
                .as_ref()
                .is_some_and(|session| session.previews_diffuse(object, face))
            {
                self.ui.new_pictures.insert((object, face), new);
                continue;
            }
            let Some(idx) = world.objects.index_of_uuid(&object).filter(|idx| self.can_modify(world, *idx)) else {
                continue;
            };
            let te = world
                .objects
                .get(idx)
                .and_then(|o| o.te.as_ref())
                .and_then(|te| te.faces.get(face as usize));
            let Some(te) = te.copied() else { continue };
            if te.texture != new.to {
                if new.since.elapsed() < LATE_UPDATE {
                    self.ui.new_pictures.insert((object, face), new);
                }
                continue;
            }
            if scene.textures.is_unavailable(&te.texture) {
                continue;
            }
            // (a material just sent stands in for the face's own only until
            // the region gives the face another one)
            let sent = self.ui.legacy_pending.get(&(object, face));
            let material_loading = !te.material_id.is_nil()
                && scene.legacy_mats.peek(&te.material_id).is_none()
                && !sent.is_some_and(|(id, _)| *id == te.material_id);
            let Some(has_alpha) = scene.textures.picture_alpha(&te.texture).filter(|_| !material_loading) else {
                self.ui.new_pictures.insert((object, face), new);
                continue;
            };
            let Some(mut material) = self.stored_legacy(scene, world, idx, face, &te) else {
                continue;
            };
            let stored = material.diffuse_alpha_mode;
            material.diffuse_alpha_mode = mode_for(stored, new.had_alpha, has_alpha);
            // a material saying what its picture says anyway is removed, as
            // the panel's other edits do
            let plain = LegacyMaterial {
                diffuse_alpha_mode: scene.textures.default_alpha_mode(&te.texture),
                ..Default::default()
            };
            let local = world
                .objects
                .get(idx)
                .is_some_and(|o| o.local_texture(face as usize, LocalTextureSlot::Diffuse).is_some());
            let kept = material != plain || local;
            if kept && material.diffuse_alpha_mode == stored {
                continue;
            }
            puts.push((idx, face, kept.then_some(material)));
        }
        if !puts.is_empty() {
            self.legacy_put(world, puts);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{alpha_mode::*, mode_for};

    #[test]
    fn the_stored_mode_follows_the_picture_and_keeps_a_choice() {
        for (stored, had_alpha, has_alpha, mode, case) in [
            (NONE, Some(false), true, BLEND, "the None of a picture without alpha"),
            (NONE, None, true, BLEND, "the None of a picture that was not loaded"),
            (NONE, Some(true), true, NONE, "None chosen on a picture with alpha"),
            (MASK, Some(true), true, MASK, "masking"),
            (MASK, Some(false), true, MASK, "masking, over a picture without alpha"),
            (EMISSIVE, Some(true), true, EMISSIVE, "emissive mask"),
            (BLEND, Some(true), true, BLEND, "blending"),
            (NONE, Some(false), false, NONE, "no alpha before nor after"),
            (BLEND, Some(true), false, NONE, "blending, to a picture without alpha"),
            (MASK, Some(true), false, NONE, "masking, to a picture without alpha"),
            (EMISSIVE, Some(true), false, NONE, "emissive mask, to a picture without alpha"),
        ] {
            assert_eq!(mode_for(stored, had_alpha, has_alpha), mode, "{case}");
        }
    }
}
