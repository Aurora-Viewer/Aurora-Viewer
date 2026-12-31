// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fspanelface.cpp, newview/fspanelface.h
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2024, Zi Ree@Second Life
//     originally LGPL 2.1 only
//   newview/llpanelface.cpp, newview/llpanelface.h, newview/llselectmgr.cpp,
//   newview/llselectmgr.h, newview/lltexturectrl.cpp, newview/lltexturectrl.h,
//   newview/llvovolume.cpp, newview/llvovolume.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llinventorypanel.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLTextureCtrl TEXTURE_CHANGE / SELECT / CANCEL and LLSelectMgr's saved
//! textures (Firestorm lltexturectrl.cpp / llselectmgr.cpp, LGPL 2.1).
//! A live picker owns its original faces and can restore mixed selections.

use super::{Env, PickTarget, texture::Sel};
use crate::build::{BuildTool, edits::Extra, materials::GltfUpdate};
use crate::scene::legacy_mat::LegacyMaterial;
use crate::theme::Palette;
use crate::world::{
    World,
    inventory::actions as rules,
    objects::{LocalAppearance, LocalTextureSlot, ObjKey},
};
use aurora_assets::material::PbrOverride;
use aurora_prim::te::TextureFace;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use uuid::Uuid;

impl PickTarget {
    fn local_slot(self) -> Option<LocalTextureSlot> {
        Some(match self {
            Self::Diffuse => LocalTextureSlot::Diffuse,
            Self::PbrMaterial => LocalTextureSlot::Material,
            Self::Normal => LocalTextureSlot::Normal,
            Self::Specular => LocalTextureSlot::Specular,
            Self::PbrMap(channel) => LocalTextureSlot::Pbr(channel),
            Self::Sculpt => return None,
            Self::LightTexture => LocalTextureSlot::Light,
        })
    }
}

enum Original {
    Diffuse {
        picture: Uuid,
        /// The picture the stored alpha mode was made for (`mode_picture`),
        /// and whether it had an alpha channel (if it was loaded).
        mode_picture: Uuid,
        had_alpha: Option<bool>,
    },
    Legacy(Option<LegacyMaterial>),
    Material {
        asset: Uuid,
        over: PbrOverride,
    },
    Map(Uuid),
    Sculpt(Uuid),
    Light(Option<aurora_prim::extra::LightImageParams>),
}

struct Saved {
    object: Uuid,
    face: u8,
    original: Original,
    local: Option<LocalAppearance>,
    /// For a PBR map, what the face shows: its override's texture, else its
    /// base material's (`texture::pbr_maps_shown`); `None` while unknown.
    /// `original` keeps the override alone, which is what Cancel restores.
    map_shown: Option<Uuid>,
    /// The face's Blinn-Phong material was not loaded when the picker took
    /// the face: `original` is not known yet, and nothing can be previewed.
    material_loading: bool,
}

pub(super) struct Session {
    generation: u64,
    target: PickTarget,
    selection: Vec<ObjKey>,
    faces: HashMap<ObjKey, Vec<u8>>,
    linked: bool,
    saved: Vec<Saved>,
    last_preview: Option<Uuid>,
    remote_changed: bool,
    /// The last choice sent to the simulator (a local file never is), none
    /// since the Alpha mode control was used.
    given: Option<Uuid>,
}

impl Session {
    /// See `FloaterState::follow_rekeyed`.
    pub(super) fn follow_rekeyed(&mut self, pairs: &[(ObjKey, ObjKey)]) {
        crate::build::rekey_all(&mut self.selection, pairs);
        crate::build::rekey_map(&mut self.faces, pairs);
    }

    pub(super) fn previews_diffuse(&self, object: Uuid, face: u8) -> bool {
        self.target == PickTarget::Diffuse && self.saved.iter().any(|saved| (saved.object, saved.face) == (object, face))
    }

    /// The Alpha mode control was used on these faces: the mode is made for
    /// the pictures they show now, and only a later choice changes it.
    pub(super) fn alpha_mode_chosen(&mut self, tool: &BuildTool, world: &World, scene: &crate::scene::Scene) {
        self.given = None;
        for saved in &mut self.saved {
            if let Original::Diffuse {
                mode_picture, had_alpha, ..
            } = &mut saved.original
                && let Some(idx) = world.objects.index_of_uuid(&saved.object)
                && let Some(te) = world.objects.get(idx).and_then(|o| o.te.as_ref())
            {
                let picture = te.face(saved.face as usize).texture;
                (*mode_picture, *had_alpha) = tool.mode_picture(world, scene, idx, saved.face, picture);
            }
        }
    }

    fn capture(tool: &mut BuildTool, world: &World, env: &Env, target: PickTarget) -> Self {
        let mut saved = Vec::new();
        for s in super::texture::selected(tool, world) {
            let Some(object) = world.objects.get(s.idx) else { continue };
            let mut map_shown = None;
            let legacy = matches!(target, PickTarget::Normal | PickTarget::Specular);
            let material_loading = legacy && tool.material_loading(env.scene, world, s.idx, s.face, &s.te);
            let original = match target {
                PickTarget::Diffuse => {
                    let (mode_picture, had_alpha) = tool.mode_picture(world, env.scene, s.idx, s.face, s.te.texture);
                    Original::Diffuse {
                        picture: s.te.texture,
                        mode_picture,
                        had_alpha,
                    }
                }
                PickTarget::Normal | PickTarget::Specular => Original::Legacy(tool.face_legacy(env, world, s.idx, s.face, &s.te)),
                PickTarget::PbrMaterial => Original::Material {
                    asset: BuildTool::gltf_asset(world, s.idx, s.face).unwrap_or_default(),
                    over: BuildTool::gltf_override(world, s.idx, s.face),
                },
                PickTarget::PbrMap(i) => {
                    if BuildTool::gltf_asset(world, s.idx, s.face).is_none() {
                        continue;
                    }
                    map_shown = super::texture::pbr_maps_shown(world, env, s.idx, s.face).map(|shown| shown[i]);
                    Original::Map(BuildTool::gltf_override(world, s.idx, s.face).textures[i])
                }
                PickTarget::Sculpt => {
                    let Some(sculpt) = object.extra.sculpt else { continue };
                    Original::Sculpt(sculpt.texture)
                }
                PickTarget::LightTexture => Original::Light(object.extra.light_image),
            };
            saved.push(Saved {
                object: object.full_id,
                face: if target == PickTarget::LightTexture { 0 } else { s.face },
                original,
                local: object.local_appearance(if target == PickTarget::LightTexture { 0 } else { s.face as usize }),
                map_shown,
                material_loading,
            });
            // Object parameters, unlike texture entries, affect one prim.
            if matches!(target, PickTarget::Sculpt | PickTarget::LightTexture) {
                break;
            }
        }
        Self {
            generation: tool.ui.picker.generation,
            target,
            selection: tool.selection.clone(),
            faces: tool.faces.clone(),
            linked: tool.selection_linked,
            saved,
            last_preview: None,
            remote_changed: false,
            given: None,
        }
    }

    /// The value the picker shows for these faces: the first one's.
    fn current(&self) -> Uuid {
        self.saved.first().and_then(|saved| self.value(saved)).unwrap_or_default()
    }

    /// The faces do not all hold the picker's value: its control is
    /// tentative, and what it shows is only the first face's
    /// (LLPanelFace::updateUI's `setTentative(!identical_diffuse)` and its
    /// normal, specular and PBR counterparts, indra/newview/llpanelface.cpp).
    fn mixed(&self) -> bool {
        let Some((first, others)) = self.saved.split_first() else {
            return false;
        };
        let current = self.value(first);
        // A value still unknown (a PBR material that is loading) is no match.
        others.iter().any(|saved| current.is_none() || self.value(saved) != current)
    }

    /// The value of this picker's control on one face; `None` while unknown.
    fn value(&self, saved: &Saved) -> Option<Uuid> {
        if let Some(slot) = self.target.local_slot()
            && let Some(texture) = saved.local.and_then(|appearance| appearance.texture(slot))
        {
            return Some(texture);
        }
        Some(match &saved.original {
            Original::Map(_) => return saved.map_shown,
            Original::Diffuse { picture: id, .. } | Original::Sculpt(id) => *id,
            Original::Material { asset, .. } => *asset,
            Original::Legacy(material) => material
                .as_ref()
                .map(|m| {
                    if self.target == PickTarget::Normal {
                        m.normal_map
                    } else {
                        m.specular_map
                    }
                })
                .unwrap_or_default(),
            Original::Light(light) => light.map(|l| l.texture).unwrap_or_default(),
        })
    }

    fn resolve(&self, tool: &BuildTool, world: &World) -> Vec<Sel> {
        self.saved
            .iter()
            .filter_map(|saved| {
                let idx = world.objects.index_of_uuid(&saved.object)?;
                if !tool.can_modify(world, idx) {
                    return None;
                }
                let te = *world.objects.get(idx)?.te.as_ref()?.faces.get(saved.face as usize)?;
                Some(Sel { idx, face: saved.face, te })
            })
            .collect()
    }
}

impl BuildTool {
    /// Removing a file also retires rollback and pending bindings to it.
    pub fn forget_local_picker_asset(&mut self, id: Uuid) {
        self.ui.picker.forget_local_asset(id);
        for (_, _, appearance) in &mut self.local_appearance_changes {
            *appearance = appearance.and_then(|value| value.retain(|entry| entry != id));
        }
        if let Some(session) = &mut self.ui.texture_edit {
            for saved in &mut session.saved {
                saved.local = saved.local.and_then(|value| value.retain(|entry| entry != id));
            }
        }
    }

    /// Global local-appearance removal also retires the picker's rollback
    /// copies, so a later Cancel cannot resurrect the removed applications.
    pub fn forget_local_picker_appearances(&mut self) {
        self.local_appearance_changes.clear();
        if let Some(session) = &mut self.ui.texture_edit {
            for saved in &mut session.saved {
                saved.local = None;
            }
        }
    }

    /// Retire rollback copies of expired faces while preserving the picker's
    /// other original local appearances.
    pub fn forget_expired_local_picker_appearances(
        &mut self,
        expired: &HashSet<(Uuid, Option<u8>)>,
        remaining: &HashMap<(Uuid, Option<u8>), LocalAppearance>,
    ) {
        if expired.is_empty() {
            return;
        }
        if let Some(session) = &mut self.ui.texture_edit {
            for saved in &mut session.saved {
                if expired.contains(&(saved.object, None)) || expired.contains(&(saved.object, Some(saved.face))) {
                    let live = remaining
                        .get(&(saved.object, Some(saved.face)))
                        .or_else(|| remaining.get(&(saved.object, None)));
                    if saved.local.as_ref() != live {
                        saved.local = None;
                    }
                }
            }
        }
    }

    fn set_local_picker_appearance(&mut self, world: &mut World, sel: &[Sel], appearance: Option<LocalAppearance>) {
        for s in sel {
            let Some(object) = world.objects.get_mut(s.idx) else { continue };
            if object.local_appearance(s.face as usize) == appearance {
                continue;
            }
            // Split a whole-object binding before editing one face, keeping
            // every other face unchanged and recording the equivalent links.
            if let Some(all) = object.render.local_appearance.remove(&None) {
                self.local_appearance_changes.push((object.full_id, None, None));
                for face in 0..object.te.as_ref().map_or(0, |te| te.faces.len()).min(256) {
                    let value = *object.render.local_appearance.entry(Some(face as u8)).or_insert(all);
                    self.local_appearance_changes.push((object.full_id, Some(face as u8), Some(value)));
                }
            }
            match appearance {
                Some(value) => {
                    object.render.local_appearance.insert(Some(s.face), value);
                }
                None => {
                    object.render.local_appearance.remove(&Some(s.face));
                }
            }
            object.material_dirty = true;
            object.render.needs_records = true;
            self.local_appearance_changes.push((object.full_id, Some(s.face), appearance));
        }
    }

    pub(super) fn set_diffuse(&mut self, world: &mut World, sel: &[Sel], mut edit: impl FnMut(&Sel, &mut TextureFace)) {
        let mut changed = HashSet::new();
        for s in sel {
            if !self.can_modify(world, s.idx) {
                continue;
            }
            let Some(object) = world.objects.get_mut(s.idx) else { continue };
            let Some(mut te) = object.te.as_deref().cloned() else { continue };
            let Some(face) = te.faces.get_mut(s.face as usize) else { continue };
            let before = *face;
            edit(s, face);
            if *face != before {
                object.te = Some(Arc::new(te));
                object.material_dirty = true;
                object.render.needs_records = true;
                changed.insert(s.idx);
            }
        }
        for idx in changed {
            self.send_te(world, idx);
        }
    }

    fn preview_texture(&mut self, world: &mut World, env: &mut Env, id: Uuid) {
        let Some(mut session) = self.ui.texture_edit.take() else { return };
        self.save_loaded_materials(world, env, &mut session);
        if session.last_preview != Some(id) {
            let sel = session.resolve(self, world);
            if self.picture_must_wait(env.scene, world, session.target, id, &sel) {
                self.ui.texture_edit = Some(session);
                return;
            }
        }
        // OK after a preview confirms it without sending it a second time.
        if session.last_preview != Some(id) {
            let sel = session.resolve(self, world);
            if let Some((_, material)) = world.local_assets.get(&id) {
                if *material == matches!(session.target, PickTarget::PbrMaterial)
                    && let Some(slot) = session.target.local_slot()
                {
                    self.set_local_picker_channel(world, &sel, slot, Some(id));
                    session.last_preview = Some(id);
                }
            } else {
                if let Some(slot) = session.target.local_slot() {
                    self.set_local_picker_channel(world, &sel, slot, None);
                }
                if session.target == PickTarget::LightTexture
                    && let Some(s) = sel.first()
                    && let Some(saved) = session.saved.first_mut()
                    && let Original::Light(Some(original)) = &mut saved.original
                {
                    // Keep the projection settings across None -> another
                    // texture in the same dialog, as LLVOVolume retains its
                    // parameter block when PARAMS_LIGHT_IMAGE is disabled.
                    if let Some(current) = world.objects.get(s.idx).and_then(|o| o.extra.light_image) {
                        original.params = current.params;
                    }
                    self.set_extra(
                        world,
                        s.idx,
                        Extra::LightImage((!id.is_nil()).then_some(aurora_prim::extra::LightImageParams { texture: id, ..*original })),
                    );
                } else {
                    self.apply_texture(world, env, session.target, id, &sel);
                }
                session.last_preview = Some(id);
                session.remote_changed = true;
                session.given = Some(id);
            }
        }
        self.ui.texture_edit = Some(session);
    }

    /// A Normal or Specular picture for a face whose material is loading.
    /// Asked before `admit_item` takes the picture out of the inventory. One
    /// from the disk changes no material.
    pub(super) fn picture_must_wait(
        &mut self,
        scene: &crate::scene::Scene,
        world: &World,
        target: PickTarget,
        id: Uuid,
        sel: &[Sel],
    ) -> bool {
        matches!(target, PickTarget::Normal | PickTarget::Specular)
            && !world.local_assets.contains_key(&id)
            && self.edit_must_wait(scene, world, sel)
    }

    /// The materials that have arrived since the picker took the faces.
    fn save_loaded_materials(&mut self, world: &World, env: &Env, session: &mut Session) {
        for saved in session.saved.iter_mut().filter(|saved| saved.material_loading) {
            let Some(idx) = world.objects.index_of_uuid(&saved.object) else {
                continue;
            };
            let te = world.objects.get(idx).and_then(|o| o.te.as_ref());
            let Some(te) = te.and_then(|te| te.faces.get(saved.face as usize)).copied() else {
                continue;
            };
            if !self.material_loading(env.scene, world, idx, saved.face, &te) {
                saved.original = Original::Legacy(self.face_legacy(env, world, idx, saved.face, &te));
                saved.material_loading = false;
            }
        }
    }

    /// A picker choice (OK, or a live one) with the inventory item behind it:
    /// the item's rules first, once per choice. The picker's own filter
    /// (`texture_drop::picker_takes`), checked again here: a greyed-out row
    /// is never applied, whichever way it was chosen (Firestorm's
    /// list cannot select it). Then `admit_item`.
    fn apply_choice(&mut self, world: &mut World, env: &mut Env, id: Uuid, item: Option<Uuid>) {
        if let Some(item) = item
            && let Some(session) = &self.ui.texture_edit
            && session.last_preview != Some(id)
        {
            let target = session.target;
            let sel = session.resolve(self, world);
            if self.picture_must_wait(env.scene, world, target, id, &sel) {
                return;
            }
            if !super::texture::texture_drop::picker_takes(world, &sel, target, item) {
                world.system_notice(
                    aurora_i18n::tr!("build-ui-texture-drop-restricted"),
                    crate::world::notice_topics::Topic::Items,
                );
                return;
            }
            if let Err(text) = self.admit_item(world, item, &admit_targets(target, &sel)) {
                world.system_notice(text, crate::world::notice_topics::Topic::Items);
                return;
            }
        }
        self.preview_texture(world, env, id);
    }

    fn set_local_picker_channel(&mut self, world: &mut World, sel: &[Sel], slot: LocalTextureSlot, texture: Option<Uuid>) {
        for s in sel {
            let current = world.objects.get(s.idx).and_then(|object| object.local_appearance(s.face as usize));
            let appearance = LocalAppearance::with_texture(current, slot, texture);
            self.set_local_picker_appearance(world, std::slice::from_ref(s), appearance);
        }
    }

    pub(super) fn cancel_texture_picker(&mut self, world: &mut World, env: &mut Env) {
        self.ui.picker.open = false;
        self.ui.pick_target = None;
        self.restore_texture_preview(world, env);
    }

    pub(in crate::build) fn dismiss_texture_picker(&mut self) {
        self.ui.picker.open = false;
        self.ui.pick_target = None;
        self.keep_texture_preview();
    }

    /// The picker lets go of its faces without a Cancel: they keep the last
    /// choice, which was sent already (a local file is not). Their stored
    /// alpha mode is to follow the last diffuse picture sent
    /// (`alpha_follow`), unless the user set it after that one.
    fn keep_texture_preview(&mut self) {
        let Some(session) = self.ui.texture_edit.take() else { return };
        let Some(to) = session.given else { return };
        for saved in session.saved {
            if let Original::Diffuse {
                mode_picture, had_alpha, ..
            } = saved.original
            {
                self.picture_given(saved.object, saved.face, mode_picture, had_alpha, to);
            }
        }
    }

    /// The selection changed under an open picker. LLTextureCtrl keeps it
    /// open (LLPanelFace refresh, setImageAssetID): the faces already
    /// previewed keep their choice, which was sent, and a later Cancel
    /// restores only the new faces, saved again on selection. Nothing left to
    /// edit disables the control, and closeDependentFloater closes the picker
    /// without a cancel (indra/newview/lltexturectrl.cpp).
    fn follow_texture_selection(&mut self, world: &World, env: &Env) {
        self.keep_texture_preview();
        let Some(target) = self.ui.pick_target else { return };
        let session = Session::capture(self, world, env, target);
        if session.saved.is_empty() {
            self.ui.picker.open = false;
            self.ui.pick_target = None;
            return;
        }
        self.ui.picker.follow(session.current());
        self.ui.picker.set_tentative(session.mixed());
        self.ui.texture_edit = Some(session);
    }

    fn restore_texture_preview(&mut self, world: &mut World, env: &mut Env) {
        let Some(session) = self.ui.texture_edit.take() else { return };
        if session.last_preview.is_none() {
            return;
        }
        if let Some(slot) = session.target.local_slot() {
            for s in session.resolve(self, world) {
                let object = world.objects.get(s.idx).map(|object| object.full_id);
                if let Some(saved) = session
                    .saved
                    .iter()
                    .find(|saved| Some(saved.object) == object && saved.face == s.face)
                {
                    let current = world.objects.get(s.idx).and_then(|object| object.local_appearance(s.face as usize));
                    let appearance = LocalAppearance::restore(current, slot, saved.local);
                    self.set_local_picker_appearance(world, std::slice::from_ref(&s), appearance);
                }
            }
        }
        if !session.remote_changed {
            return;
        }
        if session.target == PickTarget::Diffuse {
            let originals: HashMap<_, _> = session
                .saved
                .iter()
                .filter_map(|saved| {
                    if let Original::Diffuse { picture, .. } = saved.original {
                        world.objects.index_of_uuid(&saved.object).map(|idx| ((idx, saved.face), picture))
                    } else {
                        None
                    }
                })
                .collect();
            let sel = session.resolve(self, world);
            self.set_diffuse(world, &sel, |s, face| {
                if let Some(id) = originals.get(&(s.idx, s.face)) {
                    face.texture = *id;
                }
            });
            return;
        }
        let mut gltf = Vec::new();
        let mut legacy = Vec::new();
        let mut textures = HashSet::new();
        for saved in &session.saved {
            let Some(idx) = world.objects.index_of_uuid(&saved.object) else {
                continue;
            };
            if !self.can_modify(world, idx) {
                continue;
            }
            let Some(te) = world
                .objects
                .get(idx)
                .and_then(|o| o.te.as_ref())
                .and_then(|te| te.faces.get(saved.face as usize))
                .copied()
            else {
                continue;
            };
            match &saved.original {
                Original::Diffuse { .. } => {}
                Original::Legacy(original) => {
                    if saved.material_loading {
                        continue;
                    }
                    if self.material_loading(env.scene, world, idx, saved.face, &te) {
                        self.say_material_left();
                        continue;
                    }
                    let current = self.face_legacy(env, world, idx, saved.face, &te);
                    let default = super::texture::default_legacy(env, &te);
                    let mut material = current.clone().unwrap_or_else(|| default.clone());
                    let old = original.clone().unwrap_or_else(|| default.clone());
                    if session.target == PickTarget::Normal {
                        material.normal_map = old.normal_map;
                    } else {
                        material.specular_map = old.specular_map;
                    }
                    // Remove a preview-created material, keeping unrelated edits.
                    let material = if original.is_none() && material == default {
                        None
                    } else {
                        Some(material)
                    };
                    if current != material {
                        self.ui
                            .legacy_pending
                            .insert((saved.object, saved.face), (te.material_id, material.clone()));
                        legacy.push((idx, saved.face, material));
                    }
                }
                Original::Material { asset, over } => {
                    gltf.push(GltfUpdate {
                        object: idx,
                        face: saved.face,
                        asset: Some(*asset),
                        over: Some(over.clone()),
                    });
                    textures.insert(idx);
                }
                Original::Map(texture) => {
                    let PickTarget::PbrMap(channel) = session.target else { continue };
                    if BuildTool::gltf_asset(world, idx, saved.face).is_some() {
                        let mut over = BuildTool::gltf_override(world, idx, saved.face);
                        if over.textures[channel] != *texture {
                            over.textures[channel] = *texture;
                            gltf.push(GltfUpdate {
                                object: idx,
                                face: saved.face,
                                asset: None,
                                over: Some(over),
                            });
                        }
                    }
                }
                Original::Sculpt(texture) => {
                    if let Some(mut sculpt) = world.objects.get(idx).and_then(|o| o.extra.sculpt)
                        && sculpt.texture != *texture
                    {
                        sculpt.texture = *texture;
                        self.set_extra(world, idx, Extra::Sculpt(Some(sculpt)));
                    }
                }
                Original::Light(original) => {
                    let current = world.objects.get(idx).and_then(|o| o.extra.light_image);
                    let restored = original.map(|original| aurora_prim::extra::LightImageParams {
                        texture: original.texture,
                        // Clearing removes the parameter block; Cancel must
                        // recover its settings as well as its texture.
                        ..current.unwrap_or(original)
                    });
                    if current != restored {
                        self.set_extra(world, idx, Extra::LightImage(restored));
                    }
                }
            }
        }
        if !gltf.is_empty() {
            self.gltf_update(world, gltf);
        }
        for idx in textures {
            self.send_te(world, idx);
        }
        if !legacy.is_empty() {
            self.legacy_put(world, legacy);
        }
    }
}

pub(super) fn show(ctx: &egui::Context, p: &Palette, tool: &mut BuildTool, world: &mut World, env: &mut Env) {
    let reopened = tool
        .ui
        .texture_edit
        .as_ref()
        .is_some_and(|s| s.generation != tool.ui.picker.generation);
    let changed = tool
        .ui
        .texture_edit
        .as_ref()
        .is_some_and(|s| s.selection != tool.selection || s.faces != tool.faces || s.linked != tool.selection_linked);
    if reopened {
        // Switching controls keeps the edits already applied to the old target.
        tool.keep_texture_preview();
    } else if !tool.ui.picker.open {
        tool.dismiss_texture_picker();
    } else if changed {
        tool.follow_texture_selection(world, env);
    }
    if tool.ui.picker.open
        && tool.ui.texture_edit.is_none()
        && let Some(target) = tool.ui.pick_target
    {
        let session = Session::capture(tool, world, env, target);
        // A control can still expose its simulator value while a local file
        // overrides it. Reopening must keep that file selected in the picker.
        if let Some(slot) = target.local_slot()
            && let Some(id) = session
                .saved
                .first()
                .and_then(|saved| saved.local)
                .and_then(|value| value.texture(slot))
        {
            tool.ui.picker.follow(id);
        }
        tool.ui.picker.set_tentative(session.mixed());
        tool.ui.texture_edit = Some(session);
    }
    tool.ui.picker.allow_local = tool.ui.pick_target.and_then(PickTarget::local_slot).is_some();
    if let Some(target) = tool.ui.pick_target {
        // per frame while a build picker is open: the selected faces only
        let sel = super::texture::selected(tool, world);
        let owned = owned_and_not_for_sale(tool, world, &admit_targets(target, &sel));
        let picker = &mut tool.ui.picker;
        picker.required_permissions = super::texture::texture_drop::picker_permissions(world, &sel, target);
        picker.drop_permissions = rules::COPY | rules::TRANSFER;
        picker.owned_target = owned;
    }
    tool.ui.picker.prepare_material_preview(ctx, env.scene);
    let accepted = tool.ui.picker.show(ctx, p, world, env.images);
    if let Some(id) = accepted {
        let item = tool.ui.picker.chosen_item(id);
        tool.apply_choice(world, env, id, item);
        tool.keep_texture_preview();
        tool.ui.pick_target = None;
    } else if !tool.ui.picker.open {
        if tool.ui.picker.cancelled() {
            tool.cancel_texture_picker(world, env);
        } else {
            tool.dismiss_texture_picker();
        }
    } else if let Some(id) = tool.ui.picker.take_preview() {
        let item = tool.ui.picker.chosen_item(id);
        tool.apply_choice(world, env, id, item);
    }
}

/// The prims a choice for `target` goes on: the first one for the sculpt
/// map and the projector (one object's parameter), every selected one else.
pub(super) fn admit_targets(target: PickTarget, sel: &[Sel]) -> Vec<usize> {
    match target {
        PickTarget::Sculpt | PickTarget::LightTexture => sel.first().map(|s| s.idx).into_iter().collect(),
        _ => sel.iter().map(|s| s.idx).collect(),
    }
}

/// FSPanelFace::onTextureSelectionChanged's `is_object_owner && not_for_sale`
/// over the roots of `objects`; unknown properties count as for sale.
fn owned_and_not_for_sale(tool: &BuildTool, world: &World, objects: &[usize]) -> bool {
    !objects.is_empty()
        && objects.iter().all(|&idx| {
            world.objects.get(crate::build::root_of(world, idx)).is_some_and(|root| {
                root.update_flags & crate::ui::context::flags::OBJECT_YOU_OWNER != 0
                    && tool.props.get(&root.full_id).is_some_and(|p| p.sale_type == 0)
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::inventory::{FetchState, Folder};
    use aurora_net::{
        NetCommand,
        build::BuildCmd,
        inventory::{InvFolder, InvItem},
    };

    fn fixture(test: impl FnOnce(&mut World, &mut BuildTool, &mut Env, &[usize])) {
        let avatars = Arc::new(crate::scene::avatar::AvatarLibrary::load());
        let mut world = World::new(avatars.clone());
        world.agent_id = crate::demo::DEMO_AGENT;
        world.inventory.owner = world.agent_id;
        for event in crate::demo::events() {
            if matches!(event, aurora_net::NetEvent::ObjectUpdates { .. }) {
                world.apply(event);
            }
        }
        let prims: Vec<_> = world
            .objects
            .iter()
            .filter(|(_, o)| matches!(o.key.local_id, 118 | 119))
            .map(|(i, _)| i)
            .collect();
        let mut tool = BuildTool::default();
        for (n, &idx) in prims.iter().enumerate() {
            let o = world.objects.get_mut(idx).unwrap();
            o.owner_id = world.agent_id;
            o.update_flags |= crate::ui::context::flags::OBJECT_MODIFY;
            let mut te = o.te.as_deref().unwrap().clone();
            te.faces[0].texture = Uuid::from_u128(100 + n as u128);
            o.te = Some(Arc::new(te));
            tool.selection.push(o.key);
            tool.faces.insert(o.key, vec![0]);
        }
        let mut scene = crate::scene::Scene::new(std::env::temp_dir(), avatars);
        let images = HashMap::new();
        let mut media = crate::media::MediaManager::default();
        let mut env = Env {
            images: &images,
            media: &mut media,
            scene: &mut scene,
            zoom_fraction: 0.0,
            property_lines: &mut false,
            demo: true,
        };
        test(&mut world, &mut tool, &mut env, &prims);
    }

    fn open(tool: &mut BuildTool, world: &World, env: &Env, target: PickTarget) {
        tool.ui.picker.open_with_defaults("Texture", Uuid::from_u128(100), None, false);
        tool.ui.pick_target = Some(target);
        tool.ui.texture_edit = Some(Session::capture(tool, world, env, target));
    }

    fn texture(world: &World, idx: usize, face: usize) -> Uuid {
        world.objects.get(idx).unwrap().te.as_ref().unwrap().faces[face].texture
    }

    fn set_texture(world: &mut World, idx: usize, face: usize, id: Uuid) {
        let o = world.objects.get_mut(idx).unwrap();
        let mut te = o.te.as_deref().unwrap().clone();
        te.faces[face].texture = id;
        o.te = Some(Arc::new(te));
    }

    /// The picker opened from a swatch, as the Texture tab does: `show`
    /// captures the session at the next frame.
    fn open_from_swatch(tool: &mut BuildTool, target: PickTarget, current: Uuid) {
        if target == PickTarget::PbrMaterial {
            tool.ui.picker.open_materials("Material", current);
        } else {
            tool.ui.picker.open_with_defaults("Texture", current, None, true);
        }
        tool.ui.pick_target = Some(target);
        tool.ui.texture_edit = None;
    }

    /// Over the photo mode, Escape is the open picker's before the
    /// selection's: it is its Cancel, which gives the texture back.
    #[test]
    fn escape_over_the_photo_mode_cancels_the_picker() {
        fixture(|world, tool, env, prims| {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            tool.open = true;
            tool.ui.over_photo = true;
            let before = texture(world, prims[0], 0);
            open_from_swatch(tool, PickTarget::Diffuse, before);
            settle(&ctx, tool, world, env, 0.0);
            assert!(super::super::asks(&ctx, tool), "Escape is the picker's");
            // a choice shown at once on the object, not confirmed
            tool.apply_choice(world, env, Uuid::from_u128(777), None);
            assert_ne!(texture(world, prims[0], 0), before);
            let selection = tool.selection.clone();
            let mut settings = crate::build::BuildSettings::default();
            let p = crate::theme::Theme::default().palette();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))),
                    time: Some(5.0),
                    events: vec![egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |_| {
                    super::super::shortcuts(&ctx, tool, world, &mut settings);
                    show(&ctx, &p, tool, world, env);
                },
            );
            output.textures_delta.clear();
            assert!(!tool.ui.picker.open);
            assert_eq!(texture(world, prims[0], 0), before, "given back");
            assert!(tool.open);
            assert_eq!(tool.selection, selection);
            assert!(!super::super::asks(&ctx, tool), "the next Escape clears the selection");
        });
    }

    /// Escape and a click on another swatch in one frame: the picker that
    /// opens is not the one that was cancelled.
    #[test]
    fn a_picker_opened_after_a_cancel_stays_open() {
        fixture(|world, tool, env, prims| {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let current = texture(world, prims[0], 0);
            open_from_swatch(tool, PickTarget::Diffuse, current);
            settle(&ctx, tool, world, env, 0.0);
            tool.ui.picker.ask_cancel();
            open_from_swatch(tool, PickTarget::Diffuse, current);
            settle(&ctx, tool, world, env, 5.0);
            assert!(tool.ui.picker.open);
        });
    }

    /// A dialog over the picker ("Save material as") keeps its Escape.
    #[test]
    fn escape_under_a_dialog_leaves_the_picker_open() {
        fixture(|world, tool, env, prims| {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            tool.open = true;
            tool.ui.over_photo = true;
            let current = texture(world, prims[0], 0);
            open_from_swatch(tool, PickTarget::Diffuse, current);
            settle(&ctx, tool, world, env, 0.0);
            let mut settings = crate::build::BuildSettings::default();
            let p = crate::theme::Theme::default().palette();
            for (n, escape) in [false, false, true].into_iter().enumerate() {
                let key = egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                };
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))),
                    time: Some(5.0 + n as f64),
                    events: if escape { vec![key] } else { Vec::new() },
                    ..Default::default()
                };
                crate::ui::login::test_output(ctx.run_ui(input, |_| {
                    super::super::shortcuts(&ctx, tool, world, &mut settings);
                    show(&ctx, &p, tool, world, env);
                    crate::ui::widgets::Modal::new(egui::Id::unique("over_the_picker")).show(&ctx, |ui| ui.label("Save as"));
                }));
            }
            assert!(tool.ui.picker.open);
        });
    }

    fn settle(ctx: &egui::Context, tool: &mut BuildTool, world: &mut World, env: &mut Env, time: f64) -> HashMap<String, egui::Pos2> {
        let mut positions = HashMap::new();
        for i in 0..10 {
            positions = frame(ctx, tool, world, env, time + i as f64 / 60.0, vec![]);
        }
        positions
    }

    /// What OK could change on face 0 of `idx`, for every picker of the tab.
    fn face_state(world: &World, tool: &BuildTool, idx: usize) -> (Uuid, Option<Uuid>, PbrOverride, Option<LegacyMaterial>) {
        let o = world.objects.get(idx).unwrap();
        (
            texture(world, idx, 0),
            BuildTool::gltf_asset(world, idx, 0),
            BuildTool::gltf_override(world, idx, 0),
            tool.ui.legacy_pending.get(&(o.full_id, 0)).and_then(|(_, m)| m.clone()),
        )
    }

    #[test]
    fn ok_waits_for_a_choice_while_the_selected_faces_differ() {
        // LLFloaterTexturePicker::draw: Select is off while the control is
        // tentative. The value shown is the first face's, not a choice.
        fixture(|world, tool, env, prims| {
            for (n, &idx) in prims.iter().enumerate() {
                let n = n as u128;
                let o = world.objects.get_mut(idx).unwrap();
                o.extra.render_materials.push((0, Uuid::from_u128(300 + n)));
                world.gltf_overrides.insert(
                    o.key,
                    Arc::from(vec![(
                        0,
                        PbrOverride {
                            textures: [Uuid::from_u128(400 + n); 4],
                            ..Default::default()
                        },
                    )]),
                );
                tool.ui.legacy_pending.insert(
                    (o.full_id, 0),
                    (
                        o.te.as_ref().unwrap().faces[0].material_id,
                        Some(LegacyMaterial {
                            normal_map: Uuid::from_u128(800 + n),
                            specular_map: Uuid::from_u128(810 + n),
                            ..Default::default()
                        }),
                    ),
                );
            }
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let before: Vec<_> = prims.iter().map(|&idx| face_state(world, tool, idx)).collect();
            assert_ne!(before[0], before[1]);
            for (step, (target, current)) in [
                (PickTarget::Diffuse, texture(world, prims[0], 0)),
                (PickTarget::Normal, Uuid::from_u128(800)),
                (PickTarget::Specular, Uuid::from_u128(810)),
                (PickTarget::PbrMaterial, Uuid::from_u128(300)),
                (PickTarget::PbrMap(0), Uuid::from_u128(400)),
                (PickTarget::PbrMap(3), Uuid::from_u128(400)),
            ]
            .into_iter()
            .enumerate()
            {
                let time = step as f64 * 10.0;
                open_from_swatch(tool, target, current);
                let positions = settle(&ctx, tool, world, env, time);
                assert!(tool.ui.picker.tentative(), "{target:?}");
                assert!(
                    positions.contains_key(aurora_i18n::tr!("build-ui-common-multiple")),
                    "{target:?}: the preview says Multiple"
                );
                click(&ctx, tool, world, env, time + 1.0, positions[aurora_i18n::tr!("common-ok")]);
                assert!(tool.ui.picker.open, "{target:?}: OK is greyed out");
                for (&idx, state) in prims.iter().zip(&before) {
                    assert_eq!(&face_state(world, tool, idx), state, "{target:?}");
                }
                tool.dismiss_texture_picker();
            }
        });
    }

    #[test]
    fn a_pbr_map_picker_compares_what_the_faces_show() {
        // LLSelectedTEGetmatId::apply compares the map of each face's base
        // material under its override, not the overrides alone.
        use crate::build::ui::texture::{pbr_maps_mixed, pbr_maps_shown};
        fixture(|world, tool, env, prims| {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let maps = [Uuid::from_u128(520), Uuid::from_u128(521)];
            let material = |map: Uuid| aurora_assets::material::PbrMaterial {
                base_color_texture: Some(map),
                ..Default::default()
            };
            let assets: Vec<_> = (0..prims.len() as u128).map(|n| Uuid::from_u128(500 + n)).collect();
            for (n, &idx) in prims.iter().enumerate() {
                world.objects.get_mut(idx).unwrap().extra.render_materials.push((0, assets[n]));
                env.scene.materials.insert(assets[n], material(maps[n]));
            }
            let shown = |world: &World, env: &Env| -> Vec<_> { prims.iter().map(|&idx| pbr_maps_shown(world, env, idx, 0)).collect() };
            let tentative = |tool: &mut BuildTool, world: &mut World, env: &mut Env, time: f64| {
                let first = super::super::texture::selected(tool, world)[0];
                let current = pbr_maps_shown(world, env, first.idx, first.face).map_or(Uuid::nil(), |maps| maps[0]);
                open_from_swatch(tool, PickTarget::PbrMap(0), current);
                let positions = settle(&ctx, tool, world, env, time);
                let tentative = tool.ui.picker.tentative();
                if tentative {
                    click(&ctx, tool, world, env, time + 1.0, positions[aurora_i18n::tr!("common-ok")]);
                    assert!(tool.ui.picker.open, "OK is greyed out");
                }
                tool.dismiss_texture_picker();
                tentative
            };

            // No override anywhere, two base materials with different maps.
            assert_eq!(pbr_maps_mixed(shown(world, env)), [true, false, false, false]);
            assert!(tentative(tool, world, env, 0.0));
            for &idx in prims {
                assert_eq!(
                    BuildTool::gltf_override(world, idx, 0),
                    PbrOverride::default(),
                    "nothing was written"
                );
            }

            // The same map in both base materials: one value to confirm.
            env.scene.materials.insert(assets[1], material(maps[0]));
            assert_eq!(pbr_maps_mixed(shown(world, env)), [false; 4]);
            assert!(!tentative(tool, world, env, 10.0));

            // An override on one face makes them differ again; removing a map too.
            let key = world.objects.get(prims[1]).unwrap().key;
            for (n, over) in [maps[1], aurora_assets::material::OVERRIDE_NULL_UUID].into_iter().enumerate() {
                world.gltf_overrides.insert(
                    key,
                    Arc::from(vec![(
                        0,
                        PbrOverride {
                            textures: [over, Uuid::nil(), Uuid::nil(), Uuid::nil()],
                            ..Default::default()
                        },
                    )]),
                );
                assert_eq!(pbr_maps_mixed(shown(world, env)), [true, false, false, false]);
                // each frame later than the last one: egui's input history asserts it
                assert!(tentative(tool, world, env, 20.0 + 5.0 * n as f64));
            }
            world.gltf_overrides.remove(&key);

            // A material still loading is no match, whatever it will hold.
            world.objects.get_mut(prims[1]).unwrap().extra.render_materials = vec![(0, Uuid::from_u128(599))];
            assert_eq!(pbr_maps_mixed(shown(world, env)), [true; 4]);
            assert!(tentative(tool, world, env, 30.0));
            // One face alone is never tentative, loaded or not.
            assert_eq!(pbr_maps_mixed([None]), [false; 4]);
        });
    }

    #[test]
    fn a_choice_ends_the_tentative_state_and_ok_confirms_it() {
        fixture(|world, tool, env, prims| {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            open_from_swatch(tool, PickTarget::Diffuse, texture(world, prims[0], 0));
            let positions = settle(&ctx, tool, world, env, 0.0);
            assert!(tool.ui.picker.tentative());
            click(&ctx, tool, world, env, 1.0, positions[aurora_i18n::tr!("common-blank")]);
            assert!(!tool.ui.picker.tentative());
            for &idx in prims {
                assert_eq!(texture(world, idx, 0), aurora_prim::te::BLANK_TEXTURE);
            }
            let positions = frame(&ctx, tool, world, env, 2.0, vec![]);
            assert!(!positions.contains_key(aurora_i18n::tr!("build-ui-common-multiple")));
            click(&ctx, tool, world, env, 3.0, positions[aurora_i18n::tr!("common-ok")]);
            assert!(!tool.ui.picker.open);
        });
    }

    #[test]
    fn ok_confirms_the_value_shared_by_every_selected_face() {
        fixture(|world, tool, env, prims| {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let shared = texture(world, prims[0], 0);
            set_texture(world, prims[1], 0, shared);
            open_from_swatch(tool, PickTarget::Diffuse, shared);
            let positions = settle(&ctx, tool, world, env, 0.0);
            assert!(!tool.ui.picker.tentative());
            click(&ctx, tool, world, env, 1.0, positions[aurora_i18n::tr!("common-ok")]);
            assert!(!tool.ui.picker.open);
            for &idx in prims {
                assert_eq!(texture(world, idx, 0), shared);
            }
        });
    }

    #[test]
    fn a_face_added_under_the_open_picker_makes_it_tentative() {
        // LLPanelFace refreshes its controls when the selection changes:
        // setImageAssetID then setTentative on the open floater.
        fixture(|world, tool, env, prims| {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let before: Vec<_> = prims.iter().map(|&idx| texture(world, idx, 0)).collect();
            let (selection, faces) = (tool.selection.clone(), tool.faces.clone());
            let one = |tool: &mut BuildTool| {
                tool.selection.truncate(1);
                tool.faces.retain(|key, _| *key == selection[0]);
            };
            one(tool);
            let first = super::super::texture::selected(tool, world)[0].te.texture;
            open_from_swatch(tool, PickTarget::Diffuse, first);
            settle(&ctx, tool, world, env, 0.0);
            assert!(!tool.ui.picker.tentative(), "one face is never tentative");
            tool.selection = selection.clone();
            tool.faces = faces.clone();
            let positions = settle(&ctx, tool, world, env, 1.0);
            assert!(tool.ui.picker.open && tool.ui.picker.tentative());
            click(&ctx, tool, world, env, 2.0, positions[aurora_i18n::tr!("common-ok")]);
            assert!(tool.ui.picker.open);
            for (&idx, &texture_before) in prims.iter().zip(&before) {
                assert_eq!(texture(world, idx, 0), texture_before);
            }
            one(tool);
            settle(&ctx, tool, world, env, 3.0);
            assert!(tool.ui.picker.open && !tool.ui.picker.tentative());
        });
    }

    #[test]
    fn a_click_under_a_tentative_picker_applies_the_item_and_enables_ok() {
        // LLFloaterTexturePicker::onSelectionChange: a click on an inventory
        // item ends the tentative state, applies the item when it may be
        // previewed, and OK (draw: `!getTentative()`) takes it.
        use crate::world::inventory::actions;
        for owner_mask in [actions::FULL, actions::COPY | actions::MODIFY, actions::MODIFY | actions::TRANSFER] {
            fixture(|world, tool, env, prims| {
                let (root, item, asset) = (Uuid::from_u128(10), Uuid::from_u128(11), Uuid::from_u128(12));
                world.inventory.root = root;
                world.inventory.folders.insert(
                    root,
                    Folder {
                        info: InvFolder {
                            id: root,
                            name: "Textures".into(),
                            ..Default::default()
                        },
                        children: vec![],
                        items: vec![item],
                        state: FetchState::Fetched,
                        library: false,
                    },
                );
                world.inventory.items.insert(
                    item,
                    InvItem {
                        id: item,
                        parent: root,
                        asset_id: asset,
                        inv_type: 0,
                        name: "A texture".into(),
                        owner: world.agent_id,
                        owner_mask,
                        ..Default::default()
                    },
                );
                for &idx in prims {
                    let o = world.objects.get_mut(idx).unwrap();
                    o.update_flags |= crate::ui::context::flags::OBJECT_YOU_OWNER;
                    let object = o.full_id;
                    tool.props.insert(
                        object,
                        aurora_net::build::ObjectProps {
                            object_id: object,
                            full: true,
                            ..Default::default()
                        },
                    );
                    tool.contents_ready(world, idx);
                    tool.on_task_inventory(world, object, Some(1), Vec::new());
                }
                let ctx = egui::Context::default();
                crate::theme::Theme::default().apply(&ctx, 1.0);
                let before: Vec<_> = prims.iter().map(|&idx| texture(world, idx, 0)).collect();
                let first = super::super::texture::selected(tool, world)[0].te.texture;
                open_from_swatch(tool, PickTarget::Diffuse, first);
                let positions = settle(&ctx, tool, world, env, 0.0);
                assert!(tool.ui.picker.tentative(), "the faces differ");
                click(&ctx, tool, world, env, 1.0, positions["A texture"]);
                assert!(tool.ui.picker.open && !tool.ui.picker.tentative());
                let copyable = owner_mask & actions::COPY != 0;
                for (&idx, &texture_before) in prims.iter().zip(&before) {
                    let expected = if copyable { asset } else { texture_before };
                    assert_eq!(
                        texture(world, idx, 0),
                        expected,
                        "mask {owner_mask:#x}: a click applies a copyable item"
                    );
                }
                let positions = settle(&ctx, tool, world, env, 2.0);
                assert!(
                    !tool.ui.picker.tentative(),
                    "mask {owner_mask:#x}: still a choice after the preview"
                );
                click(&ctx, tool, world, env, 3.0, positions[aurora_i18n::tr!("common-ok")]);
                if copyable {
                    assert!(!tool.ui.picker.open, "mask {owner_mask:#x}: OK takes the choice");
                    for &idx in prims {
                        assert_eq!(texture(world, idx, 0), asset);
                    }
                } else {
                    // a no-copy item cannot go on several objects
                    // (LLSelectMgr::selectionSetImage)
                    for (&idx, &texture_before) in prims.iter().zip(&before) {
                        assert_eq!(texture(world, idx, 0), texture_before);
                    }
                }
            });
        }
    }

    /// The fixture's prims with a base material on face 0 and the maps 400
    /// and 401 in its override, on objects the agent owns and does not sell
    /// (their contents listed), and one inventory texture of the map 400
    /// with `owner_mask`.
    fn pbr_map_faces(world: &mut World, tool: &mut BuildTool, prims: &[usize], owner_mask: u32) -> Uuid {
        use crate::world::inventory::actions;
        let (root, item) = (Uuid::from_u128(10), Uuid::from_u128(11));
        world.inventory.root = root;
        world.inventory.folders.insert(
            root,
            Folder {
                info: InvFolder {
                    id: root,
                    name: "Textures".into(),
                    ..Default::default()
                },
                children: vec![],
                items: vec![item],
                state: FetchState::Fetched,
                library: false,
            },
        );
        world.inventory.items.insert(
            item,
            InvItem {
                id: item,
                parent: root,
                asset_id: Uuid::from_u128(400),
                inv_type: 0,
                name: "A map".into(),
                owner: world.agent_id,
                base_mask: actions::FULL,
                owner_mask,
                ..Default::default()
            },
        );
        for (n, &idx) in prims.iter().enumerate() {
            let o = world.objects.get_mut(idx).unwrap();
            o.update_flags |= crate::ui::context::flags::OBJECT_YOU_OWNER;
            o.extra.render_materials.push((0, Uuid::from_u128(300 + n as u128)));
            let (key, object) = (o.key, o.full_id);
            world.gltf_overrides.insert(
                key,
                Arc::from(vec![(
                    0,
                    PbrOverride {
                        textures: [Uuid::from_u128(400 + n as u128); 4],
                        ..Default::default()
                    },
                )]),
            );
            tool.props.insert(
                object,
                aurora_net::build::ObjectProps {
                    object_id: object,
                    full: true,
                    ..Default::default()
                },
            );
            tool.contents_ready(world, idx);
            tool.on_task_inventory(world, object, Some(1), Vec::new());
        }
        item
    }

    #[test]
    fn a_pbr_map_picker_on_faces_that_differ_never_confirms_a_greyed_out_map() {
        // FSPanelFace::postBuild filters the PBR map swatches to copy and
        // transfer, and LLInventoryPanel::setSelectionByID selects only an
        // item that passes that filter: the picker opened on faces whose maps
        // differ stays tentative, OK off, while the first face's map is held
        // only by an item the filter greys out.
        use crate::world::inventory::actions;
        let (copy, modify, transfer) = (actions::COPY, actions::MODIFY, actions::TRANSFER);
        for (owner_mask, taken) in [
            (actions::FULL, true),
            (copy | transfer, true),
            (copy | modify, false),
            (modify | transfer, false),
        ] {
            fixture(|world, tool, env, prims| {
                let item = pbr_map_faces(world, tool, prims, owner_mask);
                let map = Uuid::from_u128(400);
                let ctx = egui::Context::default();
                crate::theme::Theme::default().apply(&ctx, 1.0);
                let before: Vec<_> = prims.iter().map(|&idx| BuildTool::gltf_override(world, idx, 0)).collect();
                assert_ne!(before[0], before[1]);
                open_from_swatch(tool, PickTarget::PbrMap(0), map);
                let positions = settle(&ctx, tool, world, env, 0.0);
                assert_eq!(tool.ui.picker.tentative(), !taken, "mask {owner_mask:#x}");
                click(&ctx, tool, world, env, 1.0, positions[aurora_i18n::tr!("common-ok")]);
                if taken {
                    assert!(!tool.ui.picker.open, "mask {owner_mask:#x}: OK takes the highlighted map");
                    for &idx in prims {
                        assert_eq!(BuildTool::gltf_override(world, idx, 0).textures[0], map);
                    }
                } else {
                    assert!(tool.ui.picker.open, "mask {owner_mask:#x}: OK is greyed out");
                    for (&idx, over) in prims.iter().zip(&before) {
                        assert_eq!(&BuildTool::gltf_override(world, idx, 0), over, "mask {owner_mask:#x}");
                    }
                    assert!(world.inventory.items.contains_key(&item));
                }
            });
        }
    }

    #[test]
    fn a_picker_choice_is_checked_again_with_the_picker_filter() {
        // Whichever way a picker choice was made, the item behind it goes on
        // the faces only if the picker would take it (`picker_takes`): one
        // rule for the greyed-out rows and for what is applied.
        use crate::world::inventory::actions;
        let (copy, modify, transfer) = (actions::COPY, actions::MODIFY, actions::TRANSFER);
        for (owner_mask, taken) in [
            (actions::FULL, true),
            (copy | transfer, true),
            (copy | modify, false),
            (modify | transfer, false),
        ] {
            fixture(|world, tool, env, prims| {
                let item = pbr_map_faces(world, tool, prims, owner_mask);
                let map = Uuid::from_u128(400);
                // one object, map 401: a no-copy item could go on it
                let idx = prims[1];
                tool.selection = vec![world.objects.get(idx).unwrap().key];
                open(tool, world, env, PickTarget::PbrMap(0));
                let before = BuildTool::gltf_override(world, idx, 0);
                tool.apply_choice(world, env, map, Some(item));
                let after = BuildTool::gltf_override(world, idx, 0);
                if taken {
                    assert_eq!(after.textures[0], map, "mask {owner_mask:#x}");
                } else {
                    assert_eq!(after, before, "mask {owner_mask:#x}: the map stays");
                    assert!(world.inventory.items.contains_key(&item), "mask {owner_mask:#x}: the item stays");
                }
                tool.dismiss_texture_picker();
            });
        }
    }

    #[test]
    fn faces_picked_by_all_invert_or_a_face_button_under_the_open_picker_make_it_tentative() {
        // The face buttons pick faces in every edit mode, and All / Invert
        // pick many at once: under an open picker, the faces they bring in
        // are compared like any other selection change, and OK waits for a
        // choice once they differ (LLFloaterTexturePicker::draw).
        use crate::build::{EditMode, Tool};
        fixture(|world, tool, env, prims| {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            tool.open = true;
            tool.tool = Tool::Edit;
            let all_faces = |world: &World| -> Vec<Uuid> {
                prims
                    .iter()
                    .flat_map(|&idx| world.objects.get(idx).unwrap().te.as_ref().unwrap().faces.iter().map(|f| f.texture))
                    .collect()
            };
            let before = all_faces(world);
            let selection = tool.selection.clone();
            let mut time = 0.0;
            type Pick = fn(&mut BuildTool, &mut World);
            let picks: [(&str, Pick); 3] = [
                ("all", |tool, world| tool.select_all_faces(world)),
                ("invert", |tool, world| tool.invert_faces(world)),
                ("face button with Ctrl+Shift", |tool, world| tool.pick_face_button(world, 0, true)),
            ];
            for mode in [EditMode::Move, EditMode::Face] {
                for (name, pick) in picks {
                    tool.edit_mode = mode;
                    tool.selection = selection.clone();
                    tool.selection_linked = false;
                    // face 0 of the first prim alone; the second stays
                    // selected with no face, as a face button leaves it
                    tool.faces.clear();
                    tool.faces.insert(selection[0], vec![0]);
                    tool.faces.insert(selection[1], Vec::new());
                    let first = super::super::texture::selected(tool, world)[0].te.texture;
                    open_from_swatch(tool, PickTarget::Diffuse, first);
                    settle(&ctx, tool, world, env, time);
                    assert!(!tool.ui.picker.tentative(), "{name} in {mode:?}: one face is never tentative");
                    pick(tool, world);
                    let positions = settle(&ctx, tool, world, env, time + 1.0);
                    assert!(tool.ui.picker.open && tool.ui.picker.tentative(), "{name} in {mode:?}");
                    click(&ctx, tool, world, env, time + 2.0, positions[aurora_i18n::tr!("common-ok")]);
                    assert!(tool.ui.picker.open, "{name} in {mode:?}: OK waits for a choice");
                    assert_eq!(all_faces(world), before, "{name} in {mode:?}: no face took the first one's texture");
                    tool.cancel_texture_picker(world, env);
                    time += 3.0;
                }
            }
        });
    }

    #[test]
    fn local_picker_choices_and_cancel_never_send_local_ids_to_the_simulator() {
        use crate::world::objects::LocalAppearance;
        fixture(|world, tool, env, prims| {
            let id = Uuid::from_u128(901);
            let original: Vec<_> = prims.iter().map(|idx| texture(world, *idx, 0)).collect();
            for (material, target, appearance) in [
                (false, PickTarget::Diffuse, LocalAppearance::Texture(id)),
                (true, PickTarget::PbrMaterial, LocalAppearance::Material(id)),
            ] {
                world.local_assets.insert(id, ("Local fixture".into(), material));
                open(tool, world, env, target);
                tool.out.clear();
                tool.preview_texture(world, env, id);
                assert!(tool.out.is_empty(), "a local preview must not enqueue network edits");
                for (&idx, &texture) in prims.iter().zip(&original) {
                    let object = world.objects.get(idx).unwrap();
                    assert_eq!(object.local_appearance(0), Some(appearance));
                    assert_eq!(object.te.as_ref().unwrap().faces[0].texture, texture);
                    assert!(object.extra.render_materials.is_empty());
                    assert_eq!(object.local_appearance(1), None);
                }
                tool.cancel_texture_picker(world, env);
                assert!(tool.out.is_empty(), "cancelling a local choice must stay local");
                for &idx in prims {
                    assert_eq!(world.objects.get(idx).unwrap().local_appearance(0), None);
                }
            }
        });
    }

    #[test]
    fn local_normal_specular_and_pbr_maps_coexist_without_network_edits() {
        fixture(|world, tool, env, prims| {
            let diffuse = Uuid::from_u128(930);
            for &idx in prims {
                let object = world.objects.get_mut(idx).unwrap();
                object.extra.render_materials = vec![(0, Uuid::from_u128(931))];
                object.render.local_appearance.insert(Some(0), LocalAppearance::Texture(diffuse));
            }
            for (channel, target) in [
                PickTarget::Normal,
                PickTarget::Specular,
                PickTarget::PbrMap(0),
                PickTarget::PbrMap(1),
                PickTarget::PbrMap(2),
                PickTarget::PbrMap(3),
            ]
            .into_iter()
            .enumerate()
            {
                let id = Uuid::from_u128(940 + channel as u128);
                world.local_assets.insert(id, ("Local channel".into(), false));
                let before: Vec<_> = prims
                    .iter()
                    .map(|&idx| world.objects.get(idx).unwrap().local_appearance(0))
                    .collect();
                open(tool, world, env, target);
                tool.out.clear();
                tool.preview_texture(world, env, id);
                assert!(tool.out.is_empty());
                for &idx in prims {
                    let object = world.objects.get(idx).unwrap();
                    assert_eq!(object.local_texture(0, target.local_slot().unwrap()), Some(id));
                    assert_eq!(object.local_texture(0, LocalTextureSlot::Diffuse), Some(diffuse));
                    assert_eq!(object.local_appearance(1), None);
                    assert_ne!(object.te.as_ref().unwrap().faces[0].texture, id);
                    assert!(!world.gltf_overrides.contains_key(&object.key));
                }
                tool.cancel_texture_picker(world, env);
                assert!(tool.out.is_empty());
                for (&idx, &original) in prims.iter().zip(&before) {
                    assert_eq!(world.objects.get(idx).unwrap().local_appearance(0), original);
                }
                // Keep this channel and open the next, as OK/closing does.
                open(tool, world, env, target);
                tool.preview_texture(world, env, id);
                tool.dismiss_texture_picker();
            }
        });
    }

    #[test]
    fn local_projector_preview_keeps_server_parameters_and_cancel_restores() {
        fixture(|world, tool, env, prims| {
            let id = Uuid::from_u128(960);
            world.local_assets.insert(id, ("Local projector".into(), false));
            open(tool, world, env, PickTarget::LightTexture);
            tool.out.clear();
            let idx = prims[0];
            let original = world.objects.get(idx).unwrap().extra.light_image;
            tool.preview_texture(world, env, id);
            let object = world.objects.get(idx).unwrap();
            assert_eq!(object.visual_light_image().unwrap().texture, id);
            assert_eq!(object.extra.light_image, original);
            assert!(tool.out.is_empty());
            tool.cancel_texture_picker(world, env);
            assert_eq!(world.objects.get(idx).unwrap().visual_light_image(), original);
            assert!(tool.out.is_empty());
        });
    }

    #[test]
    fn removing_a_local_file_retires_only_its_channel_from_picker_rollback() {
        fixture(|world, tool, env, prims| {
            let diffuse = Uuid::from_u128(970);
            let normal = Uuid::from_u128(971);
            let preview = Uuid::from_u128(972);
            world.local_assets.insert(preview, ("Local normal".into(), false));
            let original =
                LocalAppearance::with_texture(Some(LocalAppearance::Texture(diffuse)), LocalTextureSlot::Normal, Some(normal)).unwrap();
            for &idx in prims {
                world
                    .objects
                    .get_mut(idx)
                    .unwrap()
                    .render
                    .local_appearance
                    .insert(Some(0), original);
            }
            open(tool, world, env, PickTarget::Normal);
            tool.out.clear();
            tool.preview_texture(world, env, preview);
            tool.forget_local_picker_asset(normal);
            tool.cancel_texture_picker(world, env);
            for &idx in prims {
                assert_eq!(
                    world.objects.get(idx).unwrap().local_appearance(0),
                    Some(LocalAppearance::Texture(diffuse))
                );
            }
            assert!(tool.out.is_empty());
        });
    }

    #[test]
    fn global_local_removal_retires_picker_rollback_without_network_edits() {
        fixture(|world, tool, env, prims| {
            let original = LocalAppearance::Texture(Uuid::from_u128(990));
            let preview = Uuid::from_u128(991);
            world.local_assets.insert(preview, ("Local preview".into(), false));
            for &idx in prims {
                world
                    .objects
                    .get_mut(idx)
                    .expect("object")
                    .render
                    .local_appearance
                    .insert(Some(0), original);
            }
            open(tool, world, env, PickTarget::Diffuse);
            tool.out.clear();
            tool.preview_texture(world, env, preview);
            tool.forget_local_picker_appearances();
            for &idx in prims {
                world.objects.get_mut(idx).expect("object").render.local_appearance.clear();
            }
            tool.cancel_texture_picker(world, env);
            assert!(tool.out.is_empty());
            assert!(tool.local_appearance_changes.iter().all(|(_, _, value)| value.is_none()));
            for &idx in prims {
                assert!(world.objects.get(idx).expect("object").render.local_appearance.is_empty());
            }
        });
    }

    #[test]
    fn expiration_retires_only_affected_picker_rollback_faces_without_network_edits() {
        fixture(|world, tool, env, prims| {
            let original = LocalAppearance::Texture(Uuid::from_u128(992));
            let object = world.objects.get(prims[0]).expect("first object").full_id;
            for expired_face in [None, Some(0)] {
                for &idx in prims {
                    world
                        .objects
                        .get_mut(idx)
                        .expect("object")
                        .render
                        .local_appearance
                        .insert(Some(0), original);
                }
                open(tool, world, env, PickTarget::Diffuse);
                tool.out.clear();
                tool.forget_expired_local_picker_appearances(&HashSet::from([(object, expired_face)]), &HashMap::new());
                world
                    .objects
                    .get_mut(prims[0])
                    .expect("first object")
                    .render
                    .local_appearance
                    .clear();
                tool.cancel_texture_picker(world, env);
                assert!(tool.out.is_empty());
                assert_eq!(world.objects.get(prims[0]).expect("expired object").local_appearance(0), None);
                for &idx in &prims[1..] {
                    assert_eq!(
                        world.objects.get(idx).expect("unexpired object").local_appearance(0),
                        Some(original)
                    );
                }
            }
            world
                .objects
                .get_mut(prims[0])
                .expect("object")
                .render
                .local_appearance
                .insert(Some(0), original);
            open(tool, world, env, PickTarget::Diffuse);
            tool.forget_expired_local_picker_appearances(&HashSet::from([(object, None)]), &HashMap::from([((object, Some(0)), original)]));
            tool.cancel_texture_picker(world, env);
            assert_eq!(world.objects.get(prims[0]).expect("newer face").local_appearance(0), Some(original));
        });
    }

    #[test]
    fn local_face_choices_keep_other_faces_and_cancel_restores_existing_local_bindings() {
        fixture(|world, tool, env, prims| {
            let old = LocalAppearance::Texture(Uuid::from_u128(902));
            let id = Uuid::from_u128(903);
            world.local_assets.insert(id, ("Local fixture".into(), false));
            for &idx in prims {
                world.objects.get_mut(idx).unwrap().render.local_appearance.insert(None, old);
            }
            open(tool, world, env, PickTarget::Diffuse);
            tool.out.clear();
            tool.preview_texture(world, env, id);
            for &idx in prims {
                let object = world.objects.get(idx).unwrap();
                assert_eq!(object.local_appearance(0), Some(LocalAppearance::Texture(id)));
                assert_eq!(object.local_appearance(1), Some(old));
            }
            tool.preview_texture(world, env, aurora_prim::te::BLANK_TEXTURE);
            for &idx in prims {
                let object = world.objects.get(idx).unwrap();
                assert_eq!(object.local_appearance(0), None);
                assert_eq!(object.local_appearance(1), Some(old));
                assert_eq!(texture(world, idx, 0), aurora_prim::te::BLANK_TEXTURE);
            }
            tool.cancel_texture_picker(world, env);
            let mut links = HashMap::new();
            for (object, face, appearance) in tool.local_appearance_changes.drain(..) {
                if let Some(appearance) = appearance {
                    links.insert((object, face), appearance);
                } else {
                    links.remove(&(object, face));
                }
            }
            for &idx in prims {
                let object = world.objects.get(idx).unwrap();
                assert_eq!(object.local_appearance(0), Some(old));
                assert_eq!(object.local_appearance(1), Some(old));
                assert_eq!(links[&(object.full_id, Some(0))], old);
                assert_eq!(links[&(object.full_id, Some(1))], old);
            }
        });
    }

    #[test]
    fn clicking_a_local_picker_row_previews_and_ok_keeps_its_client_only_binding() {
        fixture(|world, tool, env, prims| {
            let id = Uuid::from_u128(904);
            world.local_assets.insert(id, ("Local fixture".into(), false));
            open(tool, world, env, PickTarget::Diffuse);
            let ctx = egui::Context::default();
            let mut positions = HashMap::new();
            for i in 0..10 {
                positions = frame(&ctx, tool, world, env, i as f64 / 60.0, vec![]);
            }
            click(&ctx, tool, world, env, 0.5, positions[aurora_i18n::tr!("picker-local-tab")]);
            positions = frame(&ctx, tool, world, env, 0.75, vec![]);
            tool.out.clear();
            click(&ctx, tool, world, env, 1.0, positions["Local fixture"]);
            assert!(tool.ui.picker.open);
            for &idx in prims {
                assert_eq!(
                    world.objects.get(idx).unwrap().local_appearance(0),
                    Some(LocalAppearance::Texture(id))
                );
            }
            let changes = tool.local_appearance_changes.len();
            let positions = frame(&ctx, tool, world, env, 2.0, vec![]);
            click(&ctx, tool, world, env, 3.0, positions[aurora_i18n::tr!("common-ok")]);
            assert!(!tool.ui.picker.open);
            assert!(tool.out.is_empty());
            assert_eq!(tool.local_appearance_changes.len(), changes);
        });
    }

    #[test]
    fn previews_apply_to_all_original_faces_once_and_cancel_preserves_other_edits() {
        fixture(|world, tool, env, prims| {
            open(tool, world, env, PickTarget::Diffuse);
            let unselected = texture(world, prims[0], 1);
            let preview = Uuid::from_u128(900);
            tool.preview_texture(world, env, preview);
            for &idx in prims {
                assert_eq!(texture(world, idx, 0), preview);
            }
            assert_eq!(texture(world, prims[0], 1), unselected);
            assert_eq!(
                tool.out
                    .iter()
                    .filter(|c| matches!(c, NetCommand::Build(BuildCmd::SetTextures { .. })))
                    .count(),
                2
            );
            let sent = tool.out.len();
            tool.preview_texture(world, env, preview);
            assert_eq!(tool.out.len(), sent);
            tool.edit_faces(world, |face, _, _| {
                face.color[3] = 0.42;
                face.offset_s = 0.7;
            });
            // The dialog must never write to this later selection on Cancel.
            tool.selection.clear();
            tool.faces.clear();
            tool.cancel_texture_picker(world, env);
            for (n, &idx) in prims.iter().enumerate() {
                assert_eq!(texture(world, idx, 0), Uuid::from_u128(100 + n as u128));
                let te = world.objects.get(idx).unwrap().te.as_ref().unwrap();
                assert_eq!(te.faces[0].color[3], 0.42);
                assert_eq!(te.faces[0].offset_s, 0.7);
            }
        });
    }

    #[test]
    fn cancel_restores_pbr_assets_overrides_maps_and_legacy_without_losing_unrelated_map_edits() {
        fixture(|world, tool, env, prims| {
            for (n, &idx) in prims.iter().enumerate() {
                let o = world.objects.get_mut(idx).unwrap();
                o.extra.render_materials.push((0, Uuid::from_u128(300 + n as u128)));
                world.gltf_overrides.insert(
                    o.key,
                    Arc::from(vec![(
                        0,
                        PbrOverride {
                            textures: [Uuid::from_u128(400 + n as u128); 4],
                            roughness_factor: Some(0.3),
                            ..Default::default()
                        },
                    )]),
                );
            }
            let original: Vec<_> = prims
                .iter()
                .map(|&idx| (BuildTool::gltf_asset(world, idx, 0), BuildTool::gltf_override(world, idx, 0)))
                .collect();
            open(tool, world, env, PickTarget::PbrMaterial);
            tool.preview_texture(world, env, Uuid::from_u128(500));
            tool.cancel_texture_picker(world, env);
            for (&idx, (asset, over)) in prims.iter().zip(&original) {
                assert_eq!(BuildTool::gltf_asset(world, idx, 0), *asset);
                assert_eq!(BuildTool::gltf_override(world, idx, 0), *over);
            }
            open(tool, world, env, PickTarget::PbrMap(0));
            tool.preview_texture(world, env, Uuid::nil());
            for &idx in prims {
                let mut over = BuildTool::gltf_override(world, idx, 0);
                over.textures[3] = Uuid::from_u128(700);
                tool.gltf_update(
                    world,
                    vec![GltfUpdate {
                        object: idx,
                        face: 0,
                        asset: None,
                        over: Some(over),
                    }],
                );
            }
            tool.cancel_texture_picker(world, env);
            for (&idx, (_, original)) in prims.iter().zip(&original) {
                let over = BuildTool::gltf_override(world, idx, 0);
                assert_eq!(over.textures[0], original.textures[0]);
                assert_eq!(over.textures[3], Uuid::from_u128(700));
                assert_eq!(over.roughness_factor, original.roughness_factor);
            }
            for &idx in prims {
                let o = world.objects.get(idx).unwrap();
                tool.ui.legacy_pending.insert(
                    (o.full_id, 0),
                    (
                        o.te.as_ref().unwrap().faces[0].material_id,
                        Some(LegacyMaterial {
                            normal_map: Uuid::from_u128(800),
                            ..Default::default()
                        }),
                    ),
                );
            }
            open(tool, world, env, PickTarget::Normal);
            tool.preview_texture(world, env, Uuid::from_u128(801));
            for pending in tool.ui.legacy_pending.values_mut() {
                pending.1.as_mut().unwrap().specular_map = Uuid::from_u128(802);
            }
            tool.cancel_texture_picker(world, env);
            for &idx in prims {
                let o = world.objects.get(idx).unwrap();
                let material = tool.face_legacy(env, world, idx, 0, &o.te.as_ref().unwrap().faces[0]).unwrap();
                assert_eq!(material.normal_map, Uuid::from_u128(800));
                assert_eq!(material.specular_map, Uuid::from_u128(802));
            }
        });
    }

    #[test]
    fn cancel_restores_sculpt_and_light_texture_and_removes_a_preview_created_legacy_material() {
        fixture(|world, tool, env, prims| {
            tool.selection.truncate(1);
            let idx = prims[0];
            world.objects.get_mut(idx).unwrap().extra.sculpt = Some(crate::build::edits::SCULPT_DEFAULT);
            open(tool, world, env, PickTarget::Sculpt);
            tool.preview_texture(world, env, Uuid::from_u128(900));
            assert_eq!(world.objects.get(idx).unwrap().extra.sculpt.unwrap().texture, Uuid::from_u128(900));
            tool.cancel_texture_picker(world, env);
            assert_eq!(
                world.objects.get(idx).unwrap().extra.sculpt.unwrap(),
                crate::build::edits::SCULPT_DEFAULT
            );
            world.objects.get_mut(idx).unwrap().extra.light_image = None;
            open(tool, world, env, PickTarget::LightTexture);
            tool.preview_texture(world, env, Uuid::from_u128(901));
            assert!(world.objects.get(idx).unwrap().extra.light_image.is_some());
            tool.cancel_texture_picker(world, env);
            assert!(world.objects.get(idx).unwrap().extra.light_image.is_none());
            let original = aurora_prim::extra::LightImageParams {
                texture: Uuid::from_u128(902),
                ..crate::build::edits::LIGHT_IMAGE_DEFAULT
            };
            world.objects.get_mut(idx).unwrap().extra.light_image = Some(original);
            open(tool, world, env, PickTarget::LightTexture);
            tool.preview_texture(world, env, Uuid::from_u128(903));
            world.objects.get_mut(idx).unwrap().extra.light_image.as_mut().unwrap().params.y = 0.25;
            tool.cancel_texture_picker(world, env);
            let restored = world.objects.get(idx).unwrap().extra.light_image.unwrap();
            assert_eq!(restored.texture, original.texture);
            assert_eq!(restored.params.y, 0.25);
            let o = world.objects.get_mut(idx).unwrap();
            let mut te = o.te.as_deref().unwrap().clone();
            te.faces[0].material_id = Uuid::nil();
            o.te = Some(Arc::new(te));
            open(tool, world, env, PickTarget::Specular);
            tool.preview_texture(world, env, Uuid::from_u128(904));
            tool.cancel_texture_picker(world, env);
            let o = world.objects.get(idx).unwrap();
            assert!(tool.face_legacy(env, world, idx, 0, &o.te.as_ref().unwrap().faces[0]).is_none());
            open(tool, world, env, PickTarget::Specular);
            tool.preview_texture(world, env, Uuid::from_u128(905));
            for pending in tool.ui.legacy_pending.values_mut() {
                pending.1.as_mut().unwrap().normal_st[0] = 2.5;
            }
            tool.cancel_texture_picker(world, env);
            let o = world.objects.get(idx).unwrap();
            let material = tool.face_legacy(env, world, idx, 0, &o.te.as_ref().unwrap().faces[0]).unwrap();
            assert!(material.normal_map.is_nil() && material.specular_map.is_nil());
            assert_eq!(material.normal_st[0], 2.5);
        });
    }

    fn frame(
        ctx: &egui::Context,
        tool: &mut BuildTool,
        world: &mut World,
        env: &mut Env,
        time: f64,
        events: Vec<egui::Event>,
    ) -> HashMap<String, egui::Pos2> {
        let p = crate::theme::Theme::default().palette();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))),
                time: Some(time),
                events,
                ..Default::default()
            },
            |_| show(ctx, &p, tool, world, env),
        );
        output.textures_delta.clear();
        output
            .shapes
            .into_iter()
            .filter_map(|s| {
                if let egui::Shape::Text(t) = s.shape {
                    Some((t.galley.text().to_owned(), t.pos + t.galley.size() * 0.5))
                } else {
                    None
                }
            })
            .collect()
    }

    fn click(ctx: &egui::Context, tool: &mut BuildTool, world: &mut World, env: &mut Env, time: f64, pos: egui::Pos2) {
        for (step, pressed) in [true, false].into_iter().enumerate() {
            frame(
                ctx,
                tool,
                world,
                env,
                time + step as f64 / 60.0,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
    }

    /// The faces' stored materials: a repeat of 3 for the normal map, one of
    /// `modes` and a cutoff of 40; and pictures with and without an alpha
    /// channel.
    fn store_modes(world: &mut World, env: &mut Env, prims: &[usize], modes: &[u8]) {
        for (n, (&idx, &mode)) in prims.iter().zip(modes).enumerate() {
            let id = Uuid::from_u128(700 + n as u128);
            env.scene.legacy_mats.insert(
                id,
                LegacyMaterial {
                    normal_st: [3.0, 1.0, 0.0, 0.0],
                    diffuse_alpha_mode: mode,
                    alpha_cutoff: 40,
                    ..Default::default()
                },
            );
            let o = world.objects.get_mut(idx).unwrap();
            Arc::make_mut(o.te.as_mut().unwrap()).faces[0].material_id = id;
        }
        for id in [100, 101, OPAQUE.as_u128()] {
            picture(env, Uuid::from_u128(id), false);
        }
        picture(env, HOLES, true);
        picture(env, LEAVES, true);
    }

    const OPAQUE: Uuid = Uuid::from_u128(801);
    const HOLES: Uuid = Uuid::from_u128(802);
    const LEAVES: Uuid = Uuid::from_u128(803);

    /// A picture arrives.
    fn picture(env: &mut Env, id: Uuid, alpha: bool) {
        use crate::scene::jobs::AlphaKind;
        let kind = if alpha { AlphaKind::Mask } else { AlphaKind::Opaque };
        env.scene.textures.alpha_channel_by_slot.resize(2, false);
        env.scene.textures.register_local_image(id, u32::from(alpha), kind, alpha);
    }

    /// One frame of the app, the Build window closed.
    fn update(tool: &mut BuildTool, world: &mut World, env: &Env) {
        let settings = crate::build::BuildSettings::default();
        tool.update(world, &settings, Some(env.scene), (0.0, 0.0), false, crate::build::Mods::default());
    }

    fn modes(tool: &mut BuildTool, world: &World, env: &Env, prims: &[usize]) -> Vec<Option<u8>> {
        prims
            .iter()
            .map(|&idx| {
                let te = *world.objects.get(idx).unwrap().te.as_ref().unwrap().face(0);
                tool.face_legacy(env, world, idx, 0, &te).map(|m| m.diffuse_alpha_mode)
            })
            .collect()
    }

    /// The alpha modes in the materials sent since the last call (`None`: a
    /// material removed).
    fn modes_sent(tool: &mut BuildTool) -> Vec<Option<i32>> {
        tool.out
            .drain(..)
            .filter_map(|command| match command {
                NetCommand::Build(BuildCmd::Cap { cap, body, .. }) if cap == "RenderMaterials" => {
                    crate::scene::legacy_mat::unzip_llsd(body.get("Zipped").as_binary())
                }
                _ => None,
            })
            .flat_map(|body| {
                let faces = body.get("FullMaterialsPerFace").as_array().to_vec();
                faces.into_iter().map(|face| {
                    let material = face.get("Material");
                    material.as_map().map(|_| material.get("DiffuseAlphaMode").as_i32())
                })
            })
            .collect()
    }

    #[test]
    fn the_stored_alpha_mode_follows_a_picture_confirmed_with_ok() {
        use crate::scene::legacy_mat::alpha_mode::{BLEND, NONE};
        // FSPanelFace::onSelectTexture: on OK, not while the picker previews
        fixture(|world, tool, env, prims| {
            store_modes(world, env, prims, &[NONE, NONE]);
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            for (time, button, expected) in [(0.0, "common-cancel", NONE), (10.0, "common-ok", BLEND)] {
                open(tool, world, env, PickTarget::Diffuse);
                settle(&ctx, tool, world, env, time);
                tool.preview_texture(world, env, HOLES);
                tool.ui.picker.follow(HOLES);
                update(tool, world, env);
                assert_eq!(modes(tool, world, env, prims), [Some(NONE); 2], "live preview");
                let positions = settle(&ctx, tool, world, env, time + 1.0);
                let label = if button == "common-ok" {
                    aurora_i18n::tr!("common-ok")
                } else {
                    aurora_i18n::tr!("common-cancel")
                };
                click(&ctx, tool, world, env, time + 2.0, positions[label]);
                assert!(!tool.ui.picker.open);
                update(tool, world, env);
                assert_eq!(modes(tool, world, env, prims), [Some(expected); 2], "{button}");
            }
            assert_eq!(modes_sent(tool), [Some(i32::from(BLEND)); 2], "sent once per face");
            update(tool, world, env);
            assert_eq!(modes_sent(tool), []);
        });
    }

    #[test]
    fn a_new_picture_keeps_the_alpha_mode_somebody_chose() {
        use crate::scene::legacy_mat::alpha_mode::{BLEND, EMISSIVE, MASK, NONE};
        for (stored, from, to, expected) in [
            (MASK, HOLES, LEAVES, MASK),
            (EMISSIVE, HOLES, LEAVES, EMISSIVE),
            (NONE, HOLES, LEAVES, NONE),
            (NONE, OPAQUE, LEAVES, BLEND),
            (BLEND, HOLES, OPAQUE, NONE),
            (MASK, HOLES, OPAQUE, NONE),
            (MASK, HOLES, aurora_prim::te::BLANK_TEXTURE, NONE),
        ] {
            fixture(|world, tool, env, prims| {
                store_modes(world, env, prims, &[stored, NONE]);
                set_texture(world, prims[0], 0, from);
                set_texture(world, prims[1], 0, OPAQUE);
                open(tool, world, env, PickTarget::Diffuse);
                tool.preview_texture(world, env, to);
                tool.dismiss_texture_picker();
                update(tool, world, env);
                let te = *world.objects.get(prims[0]).unwrap().te.as_ref().unwrap().face(0);
                let material = tool.face_legacy(env, world, prims[0], 0, &te).unwrap();
                assert_eq!(material.diffuse_alpha_mode, expected, "{stored} from {from} to {to}");
                assert_eq!((material.alpha_cutoff, material.normal_st[0]), (40, 3.0));
                // each face by its own picture and mode
                let other = if to == LEAVES { BLEND } else { NONE };
                assert_eq!(modes(tool, world, env, &prims[1..]), [Some(other)]);
            });
        }
    }

    #[test]
    fn the_alpha_mode_waits_for_a_picture_that_is_loading() {
        use crate::scene::legacy_mat::alpha_mode::{BLEND, MASK, NONE};
        fixture(|world, tool, env, prims| {
            store_modes(world, env, prims, &[NONE, MASK]);
            let loading = Uuid::from_u128(810);
            open(tool, world, env, PickTarget::Diffuse);
            tool.preview_texture(world, env, loading);
            tool.dismiss_texture_picker();
            update(tool, world, env);
            assert_eq!(modes(tool, world, env, prims), [Some(NONE), Some(MASK)]);
            // updates sent before the simulator had the new picture: the one
            // before, and another one
            for late in [Uuid::from_u128(100), LEAVES] {
                set_texture(world, prims[0], 0, late);
                update(tool, world, env);
            }
            set_texture(world, prims[0], 0, loading);
            picture(env, loading, true);
            update(tool, world, env);
            assert_eq!(modes(tool, world, env, prims), [Some(BLEND), Some(MASK)]);
            assert_eq!(modes_sent(tool), [Some(i32::from(BLEND))]);
        });
    }

    #[test]
    fn the_alpha_mode_is_stored_when_the_open_picker_moves_to_another_face() {
        use crate::scene::legacy_mat::alpha_mode::{BLEND, NONE};
        fixture(|world, tool, env, prims| {
            store_modes(world, env, prims, &[NONE, NONE]);
            let both = std::mem::take(&mut tool.selection);
            tool.selection = both[..1].to_vec();
            open(tool, world, env, PickTarget::Diffuse);
            tool.preview_texture(world, env, HOLES);
            tool.selection = both[1..].to_vec();
            tool.follow_texture_selection(world, env);
            update(tool, world, env);
            assert!(tool.ui.picker.open);
            assert_eq!(modes(tool, world, env, prims), [Some(BLEND), Some(NONE)]);
        });
    }

    #[test]
    fn a_picture_confirmed_unchanged_leaves_the_alpha_mode() {
        use crate::scene::legacy_mat::alpha_mode::{MASK, NONE};
        fixture(|world, tool, env, prims| {
            store_modes(world, env, prims, &[MASK, NONE]);
            let loading = Uuid::from_u128(810);
            set_texture(world, prims[1], 0, loading);
            for (n, own) in [(0, Uuid::from_u128(100)), (1, loading)] {
                let both = tool.selection.clone();
                tool.selection = vec![both[n]];
                open(tool, world, env, PickTarget::Diffuse);
                tool.preview_texture(world, env, LEAVES);
                tool.preview_texture(world, env, own);
                tool.dismiss_texture_picker();
                tool.selection = both;
            }
            picture(env, loading, true);
            update(tool, world, env);
            assert_eq!(modes(tool, world, env, prims), [Some(MASK), Some(NONE)]);
            assert_eq!(modes_sent(tool), []);
        });
    }

    #[test]
    fn the_alpha_mode_control_wins_over_the_picture_being_chosen() {
        use crate::scene::legacy_mat::alpha_mode::NONE;
        for picker_open in [true, false] {
            fixture(|world, tool, env, prims| {
                store_modes(world, env, prims, &[NONE, NONE]);
                open(tool, world, env, PickTarget::Diffuse);
                tool.preview_texture(world, env, HOLES);
                if !picker_open {
                    tool.dismiss_texture_picker();
                }
                let sel = super::super::texture::selected(tool, world);
                tool.set_alpha_mode(env, world, &sel, NONE);
                tool.dismiss_texture_picker();
                update(tool, world, env);
                assert_eq!(modes(tool, world, env, prims), [Some(NONE); 2], "picker open: {picker_open}");
            });
        }
    }

    #[test]
    fn a_dropped_picture_sets_the_alpha_mode_and_a_plain_face_sends_nothing() {
        use crate::scene::legacy_mat::alpha_mode::{BLEND, NONE};
        fixture(|world, tool, env, prims| {
            store_modes(world, env, prims, &[NONE]);
            let plain = world.objects.get_mut(prims[1]).unwrap();
            Arc::make_mut(plain.te.as_mut().unwrap()).faces[0].material_id = Uuid::nil();
            for &idx in prims {
                tool.apply_inventory_surface_with(world, env, idx, &[0], HOLES, false, false, true);
            }
            update(tool, world, env);
            assert_eq!(modes(tool, world, env, prims), [Some(BLEND), None]);
            assert_eq!(modes_sent(tool), [Some(i32::from(BLEND))]);
        });
    }

    #[test]
    fn a_material_left_with_only_the_pictures_own_mode_is_removed() {
        use crate::scene::legacy_mat::alpha_mode::NONE;
        fixture(|world, tool, env, prims| {
            store_modes(world, env, prims, &[NONE, NONE]);
            for id in [700, 701] {
                let material = LegacyMaterial {
                    diffuse_alpha_mode: NONE,
                    ..Default::default()
                };
                env.scene.legacy_mats.insert(Uuid::from_u128(id), material);
            }
            open(tool, world, env, PickTarget::Diffuse);
            tool.preview_texture(world, env, HOLES);
            tool.dismiss_texture_picker();
            update(tool, world, env);
            assert_eq!(modes_sent(tool), [None; 2]);
            assert_eq!(modes(tool, world, env, prims), [None; 2], "drawn by the picture's format");
        });
    }

    #[test]
    fn a_material_an_opaque_picture_makes_redundant_is_removed() {
        use crate::scene::legacy_mat::alpha_mode::NONE;
        // None chosen on a picture with alpha: the first face's material
        // holds nothing else, the second one's a repeat
        fixture(|world, tool, env, prims| {
            store_modes(world, env, prims, &[NONE, NONE]);
            let only_the_mode = LegacyMaterial {
                diffuse_alpha_mode: NONE,
                ..Default::default()
            };
            env.scene.legacy_mats.insert(Uuid::from_u128(700), only_the_mode);
            for &idx in prims {
                set_texture(world, idx, 0, HOLES);
            }
            for (to, sent, left) in [(LEAVES, vec![], Some(NONE)), (OPAQUE, vec![None], None)] {
                open(tool, world, env, PickTarget::Diffuse);
                tool.preview_texture(world, env, to);
                tool.dismiss_texture_picker();
                update(tool, world, env);
                assert_eq!(modes_sent(tool), sent, "{to}");
                assert_eq!(modes(tool, world, env, prims), [left, Some(NONE)], "{to}");
            }
        });
    }

    /// A picture from the disk with an alpha channel, shown on the faces.
    fn show_local(tool: &mut BuildTool, world: &mut World, env: &mut Env) {
        let local = Uuid::from_u128(820);
        world.local_assets.insert(local, ("Local leaves".into(), false));
        picture(env, local, true);
        open(tool, world, env, PickTarget::Diffuse);
        tool.preview_texture(world, env, local);
    }

    #[test]
    fn a_none_chosen_over_a_local_picture_stays_and_one_left_from_the_region_does_not() {
        use crate::scene::legacy_mat::alpha_mode::{BLEND, NONE};
        for chosen in [true, false] {
            for (picker_open, dropped) in [(true, false), (false, false), (false, true)] {
                fixture(|world, tool, env, prims| {
                    store_modes(world, env, prims, &[NONE, NONE]);
                    show_local(tool, world, env);
                    if !picker_open {
                        tool.dismiss_texture_picker();
                    }
                    if chosen {
                        let sel = super::super::texture::selected(tool, world);
                        tool.set_alpha_mode(env, world, &sel, BLEND);
                        tool.set_alpha_mode(env, world, &sel, NONE);
                    }
                    if dropped {
                        for &idx in prims {
                            tool.apply_inventory_surface_with(world, env, idx, &[0], HOLES, false, false, true);
                        }
                    } else {
                        if !picker_open {
                            open(tool, world, env, PickTarget::Diffuse);
                        }
                        tool.preview_texture(world, env, HOLES);
                        tool.dismiss_texture_picker();
                    }
                    update(tool, world, env);
                    let expected = if chosen { NONE } else { BLEND };
                    let case = format!("chosen {chosen}, picker open {picker_open}, dropped {dropped}");
                    assert_eq!(modes(tool, world, env, prims), [Some(expected); 2], "{case}");
                });
            }
        }
    }

    #[test]
    fn a_none_chosen_by_hand_outlives_the_picture_it_was_chosen_on() {
        use crate::scene::legacy_mat::alpha_mode::{BLEND, NONE};
        // the local copy removed from its list before the uploaded one is
        // chosen, or the region's picture dropped by the texture store
        for local in [true, false] {
            fixture(|world, tool, env, prims| {
                store_modes(world, env, prims, &[BLEND, BLEND]);
                if local {
                    show_local(tool, world, env);
                    tool.dismiss_texture_picker();
                } else {
                    for &idx in prims {
                        set_texture(world, idx, 0, HOLES);
                    }
                }
                let sel = super::super::texture::selected(tool, world);
                tool.set_alpha_mode(env, world, &sel, NONE);
                for &idx in prims {
                    world.objects.get_mut(idx).unwrap().render.local_appearance.clear();
                }
                let gone = if local { Uuid::from_u128(820) } else { HOLES };
                env.scene.textures.unregister_local(&gone);
                assert_eq!(env.scene.textures.picture_alpha(&gone), None);
                open(tool, world, env, PickTarget::Diffuse);
                tool.preview_texture(world, env, LEAVES);
                tool.dismiss_texture_picker();
                update(tool, world, env);
                assert_eq!(modes(tool, world, env, prims), [Some(NONE); 2], "local: {local}");
            });
        }
    }

    #[test]
    fn a_picture_confirmed_unchanged_keeps_the_memory_of_the_mode_chosen() {
        use crate::scene::legacy_mat::alpha_mode::{BLEND, NONE};
        // tried in the picker before it closes; none: dropped on the face
        for tried in [&[HOLES][..], &[OPAQUE, HOLES], &[]] {
            fixture(|world, tool, env, prims| {
                store_modes(world, env, prims, &[BLEND, BLEND]);
                for &idx in prims {
                    set_texture(world, idx, 0, HOLES);
                }
                let sel = super::super::texture::selected(tool, world);
                tool.set_alpha_mode(env, world, &sel, NONE);
                if tried.is_empty() {
                    for &idx in prims {
                        tool.apply_inventory_surface_with(world, env, idx, &[0], HOLES, false, false, true);
                    }
                } else {
                    open(tool, world, env, PickTarget::Diffuse);
                    for &id in tried {
                        tool.preview_texture(world, env, id);
                    }
                    tool.dismiss_texture_picker();
                }
                update(tool, world, env);
                // the texture store drops the picture
                env.scene.textures.unregister_local(&HOLES);
                assert_eq!(env.scene.textures.picture_alpha(&HOLES), None);
                open(tool, world, env, PickTarget::Diffuse);
                tool.preview_texture(world, env, LEAVES);
                tool.dismiss_texture_picker();
                update(tool, world, env);
                assert_eq!(modes(tool, world, env, prims), [Some(NONE); 2], "{tried:?}");
            });
        }
    }

    #[test]
    fn a_none_chosen_for_several_faces_stays_only_where_the_picture_had_alpha() {
        use crate::scene::legacy_mat::alpha_mode::{BLEND, NONE};
        fixture(|world, tool, env, prims| {
            store_modes(world, env, prims, &[BLEND, NONE]);
            set_texture(world, prims[0], 0, HOLES);
            set_texture(world, prims[1], 0, OPAQUE);
            let sel = super::super::texture::selected(tool, world);
            tool.set_alpha_mode(env, world, &sel, NONE);
            open(tool, world, env, PickTarget::Diffuse);
            tool.preview_texture(world, env, LEAVES);
            tool.dismiss_texture_picker();
            update(tool, world, env);
            assert_eq!(modes(tool, world, env, prims), [Some(NONE), Some(BLEND)]);
        });
    }

    #[test]
    fn the_alpha_mode_follows_a_picture_tried_after_the_control_was_used() {
        use crate::scene::legacy_mat::alpha_mode::{MASK, NONE};
        for (to, expected) in [(OPAQUE, NONE), (LEAVES, MASK)] {
            fixture(|world, tool, env, prims| {
                store_modes(world, env, prims, &[NONE, NONE]);
                open(tool, world, env, PickTarget::Diffuse);
                tool.preview_texture(world, env, HOLES);
                let sel = super::super::texture::selected(tool, world);
                tool.set_alpha_mode(env, world, &sel, MASK);
                tool.preview_texture(world, env, to);
                tool.dismiss_texture_picker();
                update(tool, world, env);
                assert_eq!(modes(tool, world, env, prims), [Some(expected); 2], "{to}");
            });
        }
    }

    #[test]
    fn a_pasted_alpha_mode_wins_over_the_open_picker() {
        use super::super::texture::{copy_faces, paste_faces, selected};
        use crate::scene::legacy_mat::alpha_mode::NONE;
        use crate::ui::context::flags::{OBJECT_COPY, OBJECT_TRANSFER};
        for cancel in [false, true] {
            fixture(|world, tool, env, prims| {
                store_modes(world, env, prims, &[NONE, NONE]);
                set_texture(world, prims[1], 0, HOLES);
                for &idx in prims {
                    let o = world.objects.get_mut(idx).unwrap();
                    o.update_flags |= OBJECT_COPY | OBJECT_TRANSFER;
                    let props = aurora_net::build::ObjectProps {
                        object_id: o.full_id,
                        full: true,
                        owner_id: world.agent_id,
                        creator_id: world.agent_id,
                        ..Default::default()
                    };
                    tool.props.insert(o.full_id, props);
                }
                let both = std::mem::take(&mut tool.selection);
                tool.selection = vec![both[1]];
                let sel = selected(tool, world);
                tool.ui.face_clipboard = Some(copy_faces(tool, env, world, &sel));
                tool.selection = vec![both[0]];
                open(tool, world, env, PickTarget::Diffuse);
                tool.preview_texture(world, env, HOLES);
                tool.out.clear();
                let sel = selected(tool, world);
                paste_faces(tool, world, env, &sel);
                assert_eq!(modes_sent(tool), [Some(i32::from(NONE))], "the pasted material");
                // whichever way a picker left open is closed after it
                if cancel {
                    tool.cancel_texture_picker(world, env);
                } else {
                    tool.dismiss_texture_picker();
                }
                update(tool, world, env);
                assert_eq!(texture(world, prims[0], 0), HOLES, "cancel: {cancel}");
                assert_eq!(modes_sent(tool), [], "cancel: {cancel}");
            });
        }
    }

    /// The region has not answered yet: the face still has the material id of
    /// the material before, and that one is still loaded.
    #[test]
    fn a_picture_chosen_right_after_a_paste_keeps_the_pasted_material() {
        use super::super::texture::{copy_faces, paste_faces, selected};
        use crate::scene::legacy_mat::alpha_mode::{BLEND, NONE};
        use crate::ui::context::flags::{OBJECT_COPY, OBJECT_TRANSFER};
        for dropped in [false, true] {
            fixture(|world, tool, env, prims| {
                store_modes(world, env, prims, &[NONE, NONE]);
                let pasted = LegacyMaterial {
                    normal_st: [5.0, 1.0, 0.0, 0.0],
                    diffuse_alpha_mode: NONE,
                    env_intensity: 9,
                    ..Default::default()
                };
                env.scene.legacy_mats.insert(Uuid::from_u128(701), pasted.clone());
                set_texture(world, prims[1], 0, OPAQUE);
                for &idx in prims {
                    let o = world.objects.get_mut(idx).unwrap();
                    o.update_flags |= OBJECT_COPY | OBJECT_TRANSFER;
                    let props = aurora_net::build::ObjectProps {
                        object_id: o.full_id,
                        full: true,
                        owner_id: world.agent_id,
                        creator_id: world.agent_id,
                        ..Default::default()
                    };
                    tool.props.insert(o.full_id, props);
                }
                let both = std::mem::take(&mut tool.selection);
                tool.selection = vec![both[1]];
                let sel = selected(tool, world);
                tool.ui.face_clipboard = Some(copy_faces(tool, env, world, &sel));
                tool.selection = vec![both[0]];
                let sel = selected(tool, world);
                paste_faces(tool, world, env, &sel);
                assert_eq!(texture(world, prims[0], 0), OPAQUE);
                choose(tool, world, env, prims[0], dropped);
                let te = *world.objects.get(prims[0]).unwrap().te.as_ref().unwrap().face(0);
                let followed = LegacyMaterial {
                    diffuse_alpha_mode: BLEND,
                    ..pasted
                };
                assert_eq!(tool.face_legacy(env, world, prims[0], 0, &te), Some(followed), "dropped: {dropped}");
            });
        }
    }

    /// "Occlude water" removes the material this way.
    #[test]
    fn a_picture_chosen_right_after_a_material_was_removed_does_not_bring_it_back() {
        use crate::scene::legacy_mat::alpha_mode::NONE;
        for dropped in [false, true] {
            fixture(|world, tool, env, prims| {
                store_modes(world, env, prims, &[NONE, NONE]);
                tool.selection.truncate(1);
                tool.legacy_put(world, vec![(prims[0], 0, None)]);
                assert_eq!(modes_sent(tool), [None]);
                choose(tool, world, env, prims[0], dropped);
                assert_eq!(modes_sent(tool), [], "dropped: {dropped}");
            });
        }
    }

    /// The region gave the face a material that is not loaded yet, after an
    /// edit made here: the picture waits for it, not for the edit's.
    #[test]
    fn the_alpha_mode_waits_for_a_material_changed_elsewhere_after_an_edit() {
        use crate::scene::legacy_mat::alpha_mode::{BLEND, NONE};
        for dropped in [false, true] {
            fixture(|world, tool, env, prims| {
                store_modes(world, env, prims, &[NONE, NONE]);
                tool.selection.truncate(1);
                let edited = LegacyMaterial {
                    normal_st: [5.0, 1.0, 0.0, 0.0],
                    diffuse_alpha_mode: NONE,
                    ..Default::default()
                };
                tool.legacy_put(world, vec![(prims[0], 0, Some(edited))]);
                modes_sent(tool);
                let elsewhere = Uuid::from_u128(750);
                let o = world.objects.get_mut(prims[0]).unwrap();
                Arc::make_mut(o.te.as_mut().unwrap()).faces[0].material_id = elsewhere;
                choose(tool, world, env, prims[0], dropped);
                assert_eq!(modes_sent(tool), [], "dropped: {dropped}");
                let changed = LegacyMaterial {
                    normal_st: [7.0, 1.0, 0.0, 0.0],
                    diffuse_alpha_mode: NONE,
                    ..Default::default()
                };
                env.scene.legacy_mats.insert(elsewhere, changed.clone());
                update(tool, world, env);
                assert_eq!(modes_sent(tool), [Some(i32::from(BLEND))], "dropped: {dropped}");
                let te = *world.objects.get(prims[0]).unwrap().te.as_ref().unwrap().face(0);
                let followed = LegacyMaterial {
                    diffuse_alpha_mode: BLEND,
                    ..changed
                };
                assert_eq!(tool.face_legacy(env, world, prims[0], 0, &te), Some(followed), "dropped: {dropped}");
            });
        }
    }

    /// The tags of the materials sent since the last call.
    fn material_requests(tool: &mut BuildTool) -> Vec<u64> {
        tool.out
            .drain(..)
            .filter_map(|command| match command {
                NetCommand::Build(BuildCmd::Cap { cap, tag, .. }) if cap == "RenderMaterials" => Some(tag),
                _ => None,
            })
            .collect()
    }

    /// The region refuses a material, or a removal ("Occlude water"): the face
    /// still has its own, and the next picture starts from that one.
    #[test]
    fn a_refused_material_no_longer_counts_as_the_faces_own() {
        use crate::scene::legacy_mat::alpha_mode::{BLEND, NONE};
        let edited = LegacyMaterial {
            normal_st: [5.0, 1.0, 0.0, 0.0],
            diffuse_alpha_mode: NONE,
            ..Default::default()
        };
        for sent in [None, Some(edited)] {
            for dropped in [false, true] {
                fixture(|world, tool, env, prims| {
                    let case = format!("sent: {sent:?}, dropped: {dropped}");
                    store_modes(world, env, prims, &[NONE, NONE]);
                    tool.selection.truncate(1);
                    let te = *world.objects.get(prims[0]).unwrap().te.as_ref().unwrap().face(0);
                    let own = tool.face_legacy(env, world, prims[0], 0, &te);
                    tool.legacy_put(world, vec![(prims[0], 0, sent.clone())]);
                    assert_eq!(tool.face_legacy(env, world, prims[0], 0, &te), sent, "{case}");
                    let tags = material_requests(tool);
                    assert_eq!(tags.len(), 1, "{case}");
                    tool.on_cap_reply(world, tags[0], Err("refused".into()));
                    assert_eq!(tool.face_legacy(env, world, prims[0], 0, &te), own, "{case}");
                    choose(tool, world, env, prims[0], dropped);
                    assert_eq!(modes_sent(tool), [Some(i32::from(BLEND))], "{case}");
                    let followed = own.map(|own| LegacyMaterial {
                        diffuse_alpha_mode: BLEND,
                        ..own
                    });
                    assert_eq!(tool.face_legacy(env, world, prims[0], 0, &te), followed, "{case}");
                });
            }
        }
    }

    /// The answer was lost, but the region stored the material: the one sent
    /// stands in until the face's new one is loaded.
    #[test]
    fn a_lost_answer_keeps_the_material_sent_while_the_new_one_loads() {
        use crate::scene::legacy_mat::alpha_mode::NONE;
        fixture(|world, tool, env, prims| {
            store_modes(world, env, prims, &[NONE, NONE]);
            let sent = Some(LegacyMaterial {
                normal_st: [5.0, 1.0, 0.0, 0.0],
                ..Default::default()
            });
            tool.legacy_put(world, vec![(prims[0], 0, sent.clone())]);
            let tags = material_requests(tool);
            let o = world.objects.get_mut(prims[0]).unwrap();
            Arc::make_mut(o.te.as_mut().unwrap()).faces[0].material_id = Uuid::from_u128(750);
            tool.on_cap_reply(world, tags[0], Err("connection lost".into()));
            let te = *world.objects.get(prims[0]).unwrap().te.as_ref().unwrap().face(0);
            assert_eq!(tool.face_legacy(env, world, prims[0], 0, &te), sent);
        });
    }

    /// The object is out of view when the region refuses the material, and
    /// comes back unchanged.
    #[test]
    fn a_refused_material_does_not_wait_for_an_object_out_of_view() {
        use crate::scene::legacy_mat::alpha_mode::NONE;
        fixture(|world, tool, env, prims| {
            store_modes(world, env, prims, &[NONE, NONE]);
            let object = world.objects.get(prims[0]).unwrap();
            let (key, id) = (object.key, object.full_id);
            let te = *object.te.as_ref().unwrap().face(0);
            let own = tool.face_legacy(env, world, prims[0], 0, &te);
            tool.legacy_put(world, vec![(prims[0], 0, None)]);
            let tags = material_requests(tool);
            world.objects.remove(&key);
            assert_eq!(world.objects.index_of_uuid(&id), None);
            tool.on_cap_reply(world, tags[0], Err("refused".into()));
            for event in crate::demo::events() {
                if matches!(event, aurora_net::NetEvent::ObjectUpdates { .. }) {
                    world.apply(event);
                }
            }
            let idx = world.objects.index_of_uuid(&id).unwrap();
            let back = world.objects.get_mut(idx).unwrap();
            Arc::make_mut(back.te.as_mut().unwrap()).faces[0] = te;
            assert_eq!(tool.face_legacy(env, world, idx, 0, &te), own);
        });
    }

    /// Only the last material sent for a face counts, whatever the order of
    /// the region's answers.
    #[test]
    fn a_refused_material_leaves_a_newer_one_alone() {
        use crate::scene::legacy_mat::alpha_mode::NONE;
        fixture(|world, tool, env, prims| {
            store_modes(world, env, prims, &[NONE, NONE]);
            let te = *world.objects.get(prims[0]).unwrap().te.as_ref().unwrap().face(0);
            let own = tool.face_legacy(env, world, prims[0], 0, &te);
            let material = |repeats| {
                Some(LegacyMaterial {
                    normal_st: [repeats, 1.0, 0.0, 0.0],
                    ..Default::default()
                })
            };
            // the same material twice: told apart by the request, not by its values
            for older_first in [true, false] {
                tool.legacy_put(world, vec![(prims[0], 0, material(5.0))]);
                tool.legacy_put(world, vec![(prims[0], 0, material(5.0))]);
                let tags = material_requests(tool);
                assert_eq!(tags.len(), 2);
                if older_first {
                    tool.on_cap_reply(world, tags[0], Err("refused".into()));
                    assert_eq!(tool.face_legacy(env, world, prims[0], 0, &te), material(5.0));
                    tool.on_cap_reply(world, tags[1], Err("refused".into()));
                    assert_eq!(tool.face_legacy(env, world, prims[0], 0, &te), own);
                } else {
                    tool.on_cap_reply(world, tags[1], Ok(aurora_llsd::Llsd::Undef));
                    tool.on_cap_reply(world, tags[0], Err("refused".into()));
                    assert_eq!(tool.face_legacy(env, world, prims[0], 0, &te), material(5.0));
                }
            }
            // the newer one refused, the older one not answered yet
            tool.legacy_put(world, vec![(prims[0], 0, material(5.0))]);
            tool.legacy_put(world, vec![(prims[0], 0, material(6.0))]);
            let tags = material_requests(tool);
            tool.on_cap_reply(world, tags[1], Err("refused".into()));
            tool.on_cap_reply(world, tags[0], Ok(aurora_llsd::Llsd::Undef));
            assert_eq!(tool.face_legacy(env, world, prims[0], 0, &te), own);
            // one request for two faces, one of them edited again since
            let faces = |repeats| vec![(prims[0], 0, material(repeats)), (prims[1], 0, material(repeats))];
            let other = *world.objects.get(prims[1]).unwrap().te.as_ref().unwrap().face(0);
            let others_own = tool.face_legacy(env, world, prims[1], 0, &other);
            tool.legacy_put(world, faces(6.0));
            tool.legacy_put(world, vec![(prims[0], 0, material(7.0))]);
            let tags = material_requests(tool);
            tool.on_cap_reply(world, tags[0], Err("refused".into()));
            assert_eq!(tool.face_legacy(env, world, prims[0], 0, &te), material(7.0));
            assert_eq!(tool.face_legacy(env, world, prims[1], 0, &other), others_own);
        });
    }

    /// What the region is asked to store since the last call.
    fn materials_sent(tool: &mut BuildTool) -> Vec<Option<LegacyMaterial>> {
        tool.out
            .drain(..)
            .filter_map(|command| match command {
                NetCommand::Build(BuildCmd::Cap { cap, body, .. }) if cap == "RenderMaterials" => {
                    crate::scene::legacy_mat::unzip_llsd(body.get("Zipped").as_binary())
                }
                _ => None,
            })
            .flat_map(|body| body.get("FullMaterialsPerFace").as_array().to_vec())
            .map(|face| {
                let material = face.get("Material");
                material.as_map().map(|_| LegacyMaterial::from_llsd(material))
            })
            .collect()
    }

    /// A material told apart by the repeat of its normal map.
    fn repeated(repeats: f32) -> LegacyMaterial {
        LegacyMaterial {
            normal_map: Uuid::from_u128(860),
            normal_st: [repeats, 1.0, 0.0, 0.0],
            specular_map: Uuid::from_u128(861),
            specular_exp: 90,
            ..Default::default()
        }
    }

    /// The region gives face 0 another material.
    fn material_changed(world: &mut World, idx: usize, id: Uuid) {
        let o = world.objects.get_mut(idx).unwrap();
        Arc::make_mut(o.te.as_mut().unwrap()).faces[0].material_id = id;
    }

    /// The region's answer to the materials of face 0: their new ids.
    fn stored_as(world: &World, idx: usize, id: Uuid) -> Result<aurora_llsd::Llsd, String> {
        let mut face = aurora_llsd::Llsd::new_map();
        face.insert("Face", 0);
        face.insert("ID", world.objects.get(idx).unwrap().key.local_id as i32);
        face.insert("MaterialID", aurora_llsd::Llsd::Binary(id.as_bytes().to_vec()));
        let list = aurora_llsd::Llsd::Array(vec![face]);
        let mut answer = aurora_llsd::Llsd::new_map();
        answer.insert("Zipped", aurora_llsd::Llsd::Binary(crate::scene::legacy_mat::zip_llsd(&list)));
        Ok(answer)
    }

    const ELSEWHERE: Uuid = Uuid::from_u128(750);

    /// Face 0 of the first prim, the only one selected, has a material that
    /// is not loaded yet; an older edit made here was refused, or not.
    fn loading(world: &mut World, tool: &mut BuildTool, env: &mut Env, prims: &[usize], refused: bool) {
        use crate::scene::legacy_mat::alpha_mode::NONE;
        store_modes(world, env, prims, &[NONE, NONE]);
        tool.selection.truncate(1);
        let mut tags = Vec::new();
        if refused {
            tool.legacy_put(world, vec![(prims[0], 0, Some(repeated(5.0)))]);
            tags = material_requests(tool);
        }
        material_changed(world, prims[0], ELSEWHERE);
        for tag in tags {
            tool.on_cap_reply(world, tag, Err("refused".into()));
        }
        tool.status.clear();
    }

    /// Every control of the panel goes through `edit_legacy`: nothing is sent
    /// while the face's material is loading, and the user is told. Once it is
    /// there, its other values stay.
    #[test]
    fn an_edit_is_not_made_before_the_faces_material_is_loaded() {
        for refused in [false, true] {
            fixture(|world, tool, env, prims| {
                loading(world, tool, env, prims, refused);
                let sel = super::super::texture::selected(tool, world);
                tool.edit_legacy(env, world, &sel, |m| m.alpha_cutoff = 99);
                assert_eq!(materials_sent(tool), [], "refused: {refused}");
                assert!(!tool.status.is_empty(), "refused: {refused}");
                env.scene.legacy_mats.insert(ELSEWHERE, repeated(7.0));
                tool.edit_legacy(env, world, &sel, |m| m.alpha_cutoff = 99);
                let edited = LegacyMaterial {
                    alpha_cutoff: 99,
                    ..repeated(7.0)
                };
                assert_eq!(materials_sent(tool), [Some(edited)], "refused: {refused}");
            });
        }
    }

    /// One face still loading holds the edit of all the selected ones: none
    /// is changed without the others.
    #[test]
    fn an_edit_of_several_faces_waits_for_all_of_them() {
        fixture(|world, tool, env, prims| {
            let both = tool.selection.clone();
            loading(world, tool, env, prims, false);
            tool.selection = both;
            let sel = super::super::texture::selected(tool, world);
            assert_eq!(sel.len(), 2);
            tool.edit_legacy(env, world, &sel, |m| m.alpha_cutoff = 99);
            assert_eq!(materials_sent(tool), []);
            env.scene.legacy_mats.insert(ELSEWHERE, repeated(7.0));
            tool.edit_legacy(env, world, &sel, |m| m.alpha_cutoff = 99);
            assert_eq!(materials_sent(tool).len(), 2);
        });
    }

    /// The region does not know the material: there is nothing to keep, and
    /// the face can be given a new one.
    #[test]
    fn a_material_the_region_does_not_know_does_not_block_the_face() {
        fixture(|world, tool, env, prims| {
            loading(world, tool, env, prims, false);
            env.scene.legacy_mats.unknown_to_the_region(ELSEWHERE);
            let sel = super::super::texture::selected(tool, world);
            tool.edit_legacy(env, world, &sel, |m| m.alpha_cutoff = 99);
            assert_eq!(materials_sent(tool).len(), 1);
        });
    }

    #[test]
    fn copy_waits_for_the_material_and_keeps_what_was_copied_before() {
        use super::super::texture::{copy_to_clipboard, selected};
        fixture(|world, tool, env, prims| {
            loading(world, tool, env, prims, false);
            let both = std::mem::take(&mut tool.selection);
            tool.selection = vec![world.objects.get(prims[1]).unwrap().key];
            let sel = selected(tool, world);
            copy_to_clipboard(tool, env, world, &sel);
            let repeats = |tool: &BuildTool| {
                let clip = tool.ui.face_clipboard.as_ref().unwrap();
                clip[0].legacy.as_ref().map(|m| m.normal_st[0])
            };
            assert_eq!(repeats(tool), Some(3.0));
            tool.selection = both;
            let sel = selected(tool, world);
            copy_to_clipboard(tool, env, world, &sel);
            assert_eq!(repeats(tool), Some(3.0), "the face still loading is not copied");
            assert!(!tool.status.is_empty());
            env.scene.legacy_mats.insert(ELSEWHERE, repeated(7.0));
            copy_to_clipboard(tool, env, world, &sel);
            assert_eq!(repeats(tool), Some(7.0));
        });
    }

    /// A map that may not be copied stays the target's: Paste has to know it.
    #[test]
    fn paste_waits_when_it_keeps_a_map_of_the_face() {
        use super::super::texture::{copy_faces, paste_faces, selected};
        fixture(|world, tool, env, prims| {
            loading(world, tool, env, prims, false);
            let sel = selected(tool, world);
            for kept in [true, false] {
                let mut clip = copy_faces(tool, env, world, &sel);
                clip[0].legacy = Some(LegacyMaterial {
                    normal_map: Uuid::nil(),
                    ..repeated(4.0)
                });
                (clip[0].normal_kept, clip[0].specular_kept) = (kept, false);
                clip[0].face.glow = 0.5;
                clip[0].image.full = true;
                tool.ui.face_clipboard = Some(clip);
                let glow = |world: &World| world.objects.get(prims[0]).unwrap().te.as_ref().unwrap().face(0).glow;
                let before = glow(world);
                paste_faces(tool, world, env, &sel);
                if kept {
                    assert_eq!(materials_sent(tool), []);
                    assert_eq!(glow(world), before, "nothing of the paste is applied");
                    env.scene.legacy_mats.insert(ELSEWHERE, repeated(7.0));
                    paste_faces(tool, world, env, &sel);
                    let pasted = materials_sent(tool);
                    assert_eq!(pasted[0].as_ref().unwrap().normal_map, repeated(7.0).normal_map);
                    assert_eq!(pasted[0].as_ref().unwrap().normal_st[0], 4.0);
                    // the next round pastes everything on a face still loading
                    material_changed(world, prims[0], Uuid::from_u128(751));
                } else {
                    let whole = materials_sent(tool);
                    assert_eq!(whole.len(), 1, "a whole material needs nothing of the face's own");
                }
            }
        });
    }

    /// The picker opened, or turned to the face, before its material was
    /// loaded: Cancel puts back the map the material has.
    #[test]
    fn cancel_in_a_picker_opened_too_early_keeps_the_faces_own_map() {
        fixture(|world, tool, env, prims| {
            loading(world, tool, env, prims, false);
            open(tool, world, env, PickTarget::Normal);
            tool.preview_texture(world, env, Uuid::from_u128(870));
            assert_eq!(materials_sent(tool), []);
            env.scene.legacy_mats.insert(ELSEWHERE, repeated(7.0));
            tool.preview_texture(world, env, Uuid::from_u128(870));
            let previewed = LegacyMaterial {
                normal_map: Uuid::from_u128(870),
                ..repeated(7.0)
            };
            assert_eq!(materials_sent(tool), [Some(previewed)]);
            tool.cancel_texture_picker(world, env);
            assert_eq!(materials_sent(tool), [Some(repeated(7.0))]);
        });
    }

    /// A no-copy picture stays in the inventory while the face's material is
    /// loading, and goes into the object once it can be put on the face.
    #[test]
    fn a_picture_is_not_taken_from_the_inventory_while_the_material_loads() {
        use crate::world::inventory::actions;
        fixture(|world, tool, env, prims| {
            let (picture, owner_mask) = (Uuid::from_u128(400), actions::MODIFY | actions::TRANSFER);
            let item = pbr_map_faces(world, tool, prims, owner_mask);
            tool.selection = vec![world.objects.get(prims[0]).unwrap().key];
            loading(world, tool, env, prims, false);
            open(tool, world, env, PickTarget::Normal);
            tool.apply_choice(world, env, picture, Some(item));
            assert!(world.inventory.items.contains_key(&item));
            assert_eq!(materials_sent(tool), []);
            assert_eq!(tool.status, aurora_i18n::tr!("build-material-loading-wait"));
            env.scene.legacy_mats.insert(ELSEWHERE, repeated(7.0));
            tool.apply_choice(world, env, picture, Some(item));
            let sent = materials_sent(tool);
            assert_eq!(sent.len(), 1);
            assert_eq!(sent[0].as_ref().unwrap().normal_map, picture);
        });
    }

    /// "Align planar faces" is not ticked without aligning anything, and a
    /// resize says that it left the repeats of the maps.
    #[test]
    fn align_and_a_resize_say_that_the_material_is_loading() {
        use super::super::texture::{selected, set_planar_align};
        fixture(|world, tool, env, prims| {
            loading(world, tool, env, prims, false);
            let sel = selected(tool, world);
            set_planar_align(tool, world, env, &sel, true);
            assert!(!tool.ui.planar_align);
            assert_eq!(tool.status, aurora_i18n::tr!("build-material-loading-wait"));
            tool.status.clear();
            tool.send_stretch_materials(world, Some(env.scene), prims[0], false);
            assert_eq!(materials_sent(tool), []);
            assert_eq!(tool.status, aurora_i18n::tr!("build-material-loading-left"));
            env.scene.legacy_mats.insert(ELSEWHERE, repeated(7.0));
            set_planar_align(tool, world, env, &sel, true);
            assert!(tool.ui.planar_align);
        });
    }

    /// A resize does not send a material the face had before: one sent from
    /// here is only a guess at what the face has once its id has changed.
    #[test]
    fn a_resize_does_not_bring_back_a_material_sent_before() {
        use crate::scene::legacy_mat::alpha_mode::NONE;
        for unknown in [false, true] {
            fixture(|world, tool, env, prims| {
                store_modes(world, env, prims, &[NONE, NONE]);
                tool.legacy_put(world, vec![(prims[0], 0, Some(repeated(5.0)))]);
                let tag = material_requests(tool)[0];
                tool.on_cap_reply(world, tag, Ok(aurora_llsd::Llsd::Undef));
                material_changed(world, prims[0], ELSEWHERE);
                if unknown {
                    env.scene.legacy_mats.unknown_to_the_region(ELSEWHERE);
                }
                tool.status.clear();
                tool.send_stretch_materials(world, Some(env.scene), prims[0], false);
                assert_eq!(materials_sent(tool), [], "unknown: {unknown}");
                if unknown {
                    assert!(tool.status.is_empty(), "nothing is loading");
                } else {
                    assert_eq!(tool.status, aurora_i18n::tr!("build-material-loading-left"));
                }
                let own = LegacyMaterial {
                    specular_exp: 33,
                    ..repeated(7.0)
                };
                env.scene.legacy_mats.insert(ELSEWHERE, own.clone());
                tool.send_stretch_materials(world, Some(env.scene), prims[0], false);
                let te = *world.objects.get(prims[0]).unwrap().te.as_ref().unwrap().face(0);
                let resized = LegacyMaterial {
                    normal_st: [te.scale_s, te.scale_t, 0.0, 0.0],
                    specular_st: [te.scale_s, te.scale_t, own.specular_st[2], own.specular_st[3]],
                    ..own
                };
                assert_eq!(materials_sent(tool), [Some(resized)], "unknown: {unknown}");
            });
        }
    }

    /// A resize right after an edit changes the repeats of the material just
    /// sent: its new id is on the face before it is loaded, or the face still
    /// shows the first of two edits.
    #[test]
    fn a_resize_starts_from_the_last_edit() {
        use crate::scene::legacy_mat::alpha_mode::NONE;
        for (edits, loaded) in [(1, false), (1, true), (2, false), (2, true)] {
            fixture(|world, tool, env, prims| {
                store_modes(world, env, prims, &[NONE, NONE]);
                let mut tags = Vec::new();
                for n in 1..=edits {
                    tool.legacy_put(world, vec![(prims[0], 0, Some(repeated(4.0 + n as f32)))]);
                    tags.extend(material_requests(tool));
                }
                let first = Uuid::from_u128(761);
                tool.on_cap_reply(world, tags[0], stored_as(world, prims[0], first));
                material_changed(world, prims[0], first);
                if loaded {
                    env.scene.legacy_mats.insert(first, repeated(5.0));
                }
                let mut resized = repeated(4.0 + edits as f32);
                tool.status.clear();
                tool.send_stretch_materials(world, Some(env.scene), prims[0], false);
                let te = *world.objects.get(prims[0]).unwrap().te.as_ref().unwrap().face(0);
                resized.normal_st[..2].copy_from_slice(&[te.scale_s, te.scale_t]);
                resized.specular_st[..2].copy_from_slice(&[te.scale_s, te.scale_t]);
                assert_eq!(materials_sent(tool), [Some(resized)], "{edits} edits, loaded: {loaded}");
                assert!(tool.status.is_empty(), "{edits} edits, loaded: {loaded}: {}", tool.status);
            });
        }
    }

    /// Two quick edits, and the region answers the first one before the
    /// second: the face shows the first one's material for a moment. The next
    /// edit starts from the second.
    #[test]
    fn a_third_edit_starts_from_the_second_while_the_region_stores_the_first() {
        use crate::scene::legacy_mat::alpha_mode::NONE;
        for answered in [true, false] {
            fixture(|world, tool, env, prims| {
                store_modes(world, env, prims, &[NONE, NONE]);
                tool.selection.truncate(1);
                let mut tags = Vec::new();
                for repeats in [5.0, 6.0] {
                    tool.legacy_put(world, vec![(prims[0], 0, Some(repeated(repeats)))]);
                    tags.extend(material_requests(tool));
                }
                let first = Uuid::from_u128(761);
                if answered {
                    tool.on_cap_reply(world, tags[0], stored_as(world, prims[0], first));
                }
                material_changed(world, prims[0], first);
                env.scene.legacy_mats.insert(first, repeated(5.0));
                let sel = super::super::texture::selected(tool, world);
                tool.edit_legacy(env, world, &sel, |m| m.alpha_cutoff = 99);
                let third = LegacyMaterial {
                    alpha_cutoff: 99,
                    ..repeated(6.0)
                };
                assert_eq!(materials_sent(tool), [Some(third)], "answered: {answered}");
            });
        }
    }

    /// The same with another picture as the third change.
    #[test]
    fn a_picture_starts_from_the_second_edit_while_the_region_stores_the_first() {
        use crate::scene::legacy_mat::alpha_mode::{BLEND, NONE};
        for dropped in [false, true] {
            fixture(|world, tool, env, prims| {
                store_modes(world, env, prims, &[NONE, NONE]);
                tool.selection.truncate(1);
                let edit = |repeats| LegacyMaterial {
                    diffuse_alpha_mode: NONE,
                    ..repeated(repeats)
                };
                let mut tags = Vec::new();
                for repeats in [5.0, 6.0] {
                    tool.legacy_put(world, vec![(prims[0], 0, Some(edit(repeats)))]);
                    tags.extend(material_requests(tool));
                }
                let first = Uuid::from_u128(761);
                tool.on_cap_reply(world, tags[0], stored_as(world, prims[0], first));
                material_changed(world, prims[0], first);
                env.scene.legacy_mats.insert(first, edit(5.0));
                choose(tool, world, env, prims[0], dropped);
                let followed = LegacyMaterial {
                    diffuse_alpha_mode: BLEND,
                    ..edit(6.0)
                };
                assert_eq!(materials_sent(tool), [Some(followed)], "dropped: {dropped}");
            });
        }
    }

    /// The answers to two quick edits arrive in the other order: the first
    /// one's material is still our own, and the second keeps counting.
    #[test]
    fn the_second_edit_counts_when_its_answer_arrives_first() {
        use crate::scene::legacy_mat::alpha_mode::NONE;
        for loaded in [true, false] {
            fixture(|world, tool, env, prims| {
                store_modes(world, env, prims, &[NONE, NONE]);
                tool.selection.truncate(1);
                let mut tags = Vec::new();
                for repeats in [5.0, 6.0] {
                    tool.legacy_put(world, vec![(prims[0], 0, Some(repeated(repeats)))]);
                    tags.extend(material_requests(tool));
                }
                let first = Uuid::from_u128(761);
                tool.on_cap_reply(world, tags[1], stored_as(world, prims[0], Uuid::from_u128(762)));
                material_changed(world, prims[0], first);
                if loaded {
                    env.scene.legacy_mats.insert(first, repeated(5.0));
                }
                let sel = super::super::texture::selected(tool, world);
                tool.edit_legacy(env, world, &sel, |m| m.alpha_cutoff = 99);
                let edited = LegacyMaterial {
                    alpha_cutoff: 99,
                    ..repeated(6.0)
                };
                assert_eq!(materials_sent(tool), [Some(edited)], "loaded: {loaded}");
            });
        }
    }

    /// The region's answers name both materials sent; a third one on the face
    /// is somebody else's, and counts.
    #[test]
    fn a_material_changed_elsewhere_after_two_edits_is_waited_for() {
        use crate::scene::legacy_mat::alpha_mode::NONE;
        for removed in [false, true] {
            fixture(|world, tool, env, prims| {
                store_modes(world, env, prims, &[NONE, NONE]);
                tool.selection.truncate(1);
                let sent = [Some(repeated(5.0)), (!removed).then(|| repeated(6.0))];
                for (n, material) in sent.into_iter().enumerate() {
                    tool.legacy_put(world, vec![(prims[0], 0, material)]);
                    let id = if n == 1 && removed {
                        Uuid::nil()
                    } else {
                        Uuid::from_u128(761 + n as u128)
                    };
                    let tag = material_requests(tool)[0];
                    tool.on_cap_reply(world, tag, stored_as(world, prims[0], id));
                }
                material_changed(world, prims[0], ELSEWHERE);
                let sel = super::super::texture::selected(tool, world);
                tool.edit_legacy(env, world, &sel, |m| m.alpha_cutoff = 99);
                assert_eq!(materials_sent(tool), [], "removed: {removed}");
                env.scene.legacy_mats.insert(ELSEWHERE, repeated(7.0));
                tool.edit_legacy(env, world, &sel, |m| m.alpha_cutoff = 99);
                let edited = LegacyMaterial {
                    alpha_cutoff: 99,
                    ..repeated(7.0)
                };
                assert_eq!(materials_sent(tool), [Some(edited)], "removed: {removed}");
            });
        }
    }

    /// The user's own edit does not block the next one: the material the
    /// region gives the face for it counts as known before it is loaded.
    #[test]
    fn an_own_edit_does_not_block_the_next_one() {
        use crate::scene::legacy_mat::alpha_mode::NONE;
        // the object's update before the region's answer, and after it, with
        // and without the material's id in the answer
        for (update_first, named) in [(true, true), (false, true), (true, false), (false, false)] {
            let case = format!("update first: {update_first}, named: {named}");
            fixture(|world, tool, env, prims| {
                store_modes(world, env, prims, &[NONE, NONE]);
                tool.selection.truncate(1);
                tool.legacy_put(world, vec![(prims[0], 0, Some(repeated(5.0)))]);
                let tag = material_requests(tool)[0];
                let id = Uuid::from_u128(761);
                let edit = |tool: &mut BuildTool, world: &World, env: &Env, cutoff: u8| {
                    let sel = super::super::texture::selected(tool, world);
                    tool.edit_legacy(env, world, &sel, |m| m.alpha_cutoff = cutoff);
                };
                if update_first {
                    material_changed(world, prims[0], id);
                    edit(tool, world, env, 98);
                    assert_eq!(materials_sent(tool).len(), 1, "{case}");
                }
                let answer = if named {
                    stored_as(world, prims[0], id)
                } else {
                    Ok(aurora_llsd::Llsd::Undef)
                };
                tool.on_cap_reply(world, tag, answer);
                material_changed(world, prims[0], id);
                edit(tool, world, env, 99);
                let sent = materials_sent(tool);
                assert_eq!(sent.len(), 1, "{case}");
                assert_eq!(
                    sent[0].as_ref().map(|m| (m.normal_st[0], m.alpha_cutoff)),
                    Some((5.0, 99)),
                    "{case}"
                );
            });
        }
    }

    /// The picture with holes, dropped on the face or confirmed in the picker.
    fn choose(tool: &mut BuildTool, world: &mut World, env: &mut Env, idx: usize, dropped: bool) {
        if dropped {
            tool.apply_inventory_surface_with(world, env, idx, &[0], HOLES, false, false, true);
        } else {
            open(tool, world, env, PickTarget::Diffuse);
            tool.preview_texture(world, env, HOLES);
            tool.dismiss_texture_picker();
        }
        update(tool, world, env);
    }

    #[test]
    fn reopening_a_local_projector_shows_the_file_without_committing_the_server_value() {
        fixture(|world, tool, env, prims| {
            tool.selection.truncate(1);
            let idx = prims[0];
            let local = Uuid::from_u128(963);
            world.local_assets.insert(local, ("Local projector".into(), false));
            world.objects.get_mut(idx).unwrap().render.local_appearance.insert(
                Some(0),
                LocalAppearance::with_texture(None, LocalTextureSlot::Light, Some(local)).unwrap(),
            );
            let original = world.objects.get(idx).unwrap().extra.light_image;
            tool.ui
                .picker
                .open_with_defaults("Projector", original.map(|v| v.texture).unwrap_or_default(), None, true);
            tool.ui.pick_target = Some(PickTarget::LightTexture);
            tool.out.clear();
            let ctx = egui::Context::default();
            frame(&ctx, tool, world, env, 0.0, vec![]);
            assert_eq!(tool.ui.picker.shown(), Some(local));
            assert!(tool.ui.picker.allow_local);
            assert!(tool.out.is_empty());
            tool.cancel_texture_picker(world, env);
            let object = world.objects.get(idx).unwrap();
            assert_eq!(object.visual_light_image().unwrap().texture, local);
            assert_eq!(object.extra.light_image, original);
            assert!(tool.out.is_empty());
        });
    }

    #[test]
    fn light_picker_none_removes_only_projection_and_cancel_restores_its_settings() {
        fixture(|world, tool, env, prims| {
            tool.selection.truncate(1);
            let idx = prims[0];
            let light = aurora_prim::extra::LightParams {
                color: [0.2, 0.4, 0.7, 0.6],
                radius: 12.0,
                falloff: 1.25,
                ..crate::build::edits::LIGHT_DEFAULT
            };
            let projector = aurora_prim::extra::LightImageParams {
                texture: Uuid::from_u128(910),
                params: glam::Vec3::new(0.8, 2.5, 0.3),
            };
            let object = world.objects.get_mut(idx).unwrap();
            object.extra.light = Some(light);
            object.extra.light_image = Some(projector);
            let key = object.key;
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            // Open through the actual Features swatch, so the test also
            // covers whether this caller exposes the None preset.
            let mut draw_features = |time, events| {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ui| super::super::features::show(ui, &theme.palette(), tool, world, &mut Default::default(), env),
                );
                output.textures_delta.clear();
                output.shapes.into_iter().find_map(|shape| match shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == aurora_i18n::tr!("common-texture") => {
                        // Caption below the 40-point swatch, with a 14-point
                        // label and the theme's vertical item spacing.
                        Some(egui::pos2(text.pos.x + 20.0, text.pos.y - 24.0))
                    }
                    _ => None,
                })
            };
            let mut swatch = None;
            for i in 0..10 {
                swatch = draw_features(i as f64 / 60.0, vec![]);
            }
            let pos = swatch.expect("light texture swatch");
            for (i, pressed) in [true, false].into_iter().enumerate() {
                draw_features(
                    1.0 + i as f64 / 60.0,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
            assert_eq!(tool.ui.pick_target, Some(PickTarget::LightTexture));
            let mut positions = HashMap::new();
            for i in 0..10 {
                positions = frame(&ctx, tool, world, env, 2.0 + i as f64 / 60.0, vec![]);
            }
            tool.out.clear();
            click(&ctx, tool, world, env, 3.0, positions[aurora_i18n::tr!("common-none-2")]);
            assert!(tool.ui.picker.open);
            let object = world.objects.get(idx).unwrap();
            assert_eq!(object.extra.light, Some(light));
            assert!(object.extra.light_image.is_none());
            assert!(matches!(tool.out.as_slice(), [NetCommand::Build(BuildCmd::SetExtraParam {
                handle, local_id, param_type, in_use: false, ..
            })] if *handle == key.region && *local_id == key.local_id && *param_type == aurora_prim::extra::PARAMS_LIGHT_IMAGE));

            let positions = frame(&ctx, tool, world, env, 3.2, vec![]);
            click(&ctx, tool, world, env, 3.3, positions[aurora_i18n::tr!("common-blank")]);
            assert_eq!(world.objects.get(idx).unwrap().extra.light_image.unwrap().params, projector.params);
            let positions = frame(&ctx, tool, world, env, 3.5, vec![]);
            click(&ctx, tool, world, env, 3.6, positions[aurora_i18n::tr!("common-none-2")]);
            let positions = frame(&ctx, tool, world, env, 4.0, vec![]);
            click(&ctx, tool, world, env, 5.0, positions[aurora_i18n::tr!("common-cancel")]);
            assert_eq!(world.objects.get(idx).unwrap().extra.light_image, Some(projector));
            assert_eq!(world.objects.get(idx).unwrap().extra.light, Some(light));

            tool.ui.picker.open_with_defaults("Light", projector.texture, None, true);
            tool.ui.pick_target = Some(PickTarget::LightTexture);
            let positions = frame(&ctx, tool, world, env, 6.0, vec![]);
            tool.out.clear();
            click(&ctx, tool, world, env, 7.0, positions[aurora_i18n::tr!("common-none-2")]);
            let positions = frame(&ctx, tool, world, env, 8.0, vec![]);
            let sent = tool.out.len();
            click(&ctx, tool, world, env, 9.0, positions[aurora_i18n::tr!("common-ok")]);
            assert!(!tool.ui.picker.open);
            assert_eq!(tool.out.len(), sent, "OK confirms the removal without resending it");
            assert!(world.objects.get(idx).unwrap().extra.light_image.is_none());
            assert_eq!(world.objects.get(idx).unwrap().extra.light, Some(light));
        });
    }

    #[test]
    fn a_real_single_click_applies_before_ok_while_accept_and_cancel_keep_their_roles() {
        fixture(|world, tool, env, prims| {
            let root = Uuid::from_u128(10);
            let item = Uuid::from_u128(11);
            let asset = Uuid::from_u128(12);
            world.inventory.root = root;
            world.inventory.folders.insert(
                root,
                Folder {
                    info: InvFolder {
                        id: root,
                        name: "Textures".into(),
                        ..Default::default()
                    },
                    children: vec![],
                    items: vec![item],
                    state: FetchState::Fetched,
                    library: false,
                },
            );
            world.inventory.items.insert(
                item,
                InvItem {
                    id: item,
                    parent: root,
                    asset_id: asset,
                    inv_type: 0,
                    name: "A texture".into(),
                    owner: world.agent_id,
                    owner_mask: crate::world::inventory::actions::COPY | crate::world::inventory::actions::TRANSFER,
                    ..Default::default()
                },
            );
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            open(tool, world, env, PickTarget::Diffuse);
            let mut positions = HashMap::new();
            for i in 0..10 {
                positions = frame(&ctx, tool, world, env, i as f64 / 60.0, vec![]);
            }
            let row = positions["A texture"];
            click(&ctx, tool, world, env, 1.0, row);
            assert!(tool.ui.picker.open, "single click must keep the picker open");
            for &idx in prims {
                assert_eq!(texture(world, idx, 0), asset);
            }
            let positions = frame(&ctx, tool, world, env, 2.0, vec![]);
            let sent = tool.out.len();
            click(&ctx, tool, world, env, 3.0, positions[aurora_i18n::tr!("common-ok")]);
            assert!(!tool.ui.picker.open);
            assert!(tool.ui.texture_edit.is_none());
            assert_eq!(tool.out.len(), sent, "OK must not resend a preview");
            // Reopening and closing without a choice leaves the committed texture.
            open(tool, world, env, PickTarget::Diffuse);
            let positions = frame(&ctx, tool, world, env, 4.0, vec![]);
            click(&ctx, tool, world, env, 5.0, positions[aurora_i18n::tr!("common-cancel")]);
            for &idx in prims {
                assert_eq!(texture(world, idx, 0), asset);
            }
            // Cancel after a different preview restores those committed textures.
            open(tool, world, env, PickTarget::Diffuse);
            let positions = frame(&ctx, tool, world, env, 6.0, vec![]);
            click(&ctx, tool, world, env, 6.5, positions[aurora_i18n::tr!("common-blank")]);
            for &idx in prims {
                assert_eq!(texture(world, idx, 0), aurora_prim::te::BLANK_TEXTURE);
            }
            let positions = frame(&ctx, tool, world, env, 7.0, vec![]);
            click(&ctx, tool, world, env, 8.0, positions[aurora_i18n::tr!("common-cancel")]);
            for &idx in prims {
                assert_eq!(texture(world, idx, 0), asset);
            }
            // A selection change keeps the picker open and the preview applied
            // (#1555); Cancel then restores only the new selection.
            open(tool, world, env, PickTarget::Diffuse);
            tool.preview_texture(world, env, Uuid::from_u128(14));
            let second: Vec<_> = prims.iter().map(|&idx| texture(world, idx, 1)).collect();
            for &idx in prims {
                let key = world.objects.get(idx).unwrap().key;
                tool.faces.insert(key, vec![1]);
            }
            frame(&ctx, tool, world, env, 9.0, vec![]);
            assert!(tool.ui.picker.open);
            tool.preview_texture(world, env, Uuid::from_u128(17));
            tool.cancel_texture_picker(world, env);
            for (n, &idx) in prims.iter().enumerate() {
                assert_eq!(texture(world, idx, 0), Uuid::from_u128(14));
                assert_eq!(texture(world, idx, 1), second[n]);
            }
            for &idx in prims {
                let key = world.objects.get(idx).unwrap().key;
                tool.faces.insert(key, vec![0]);
                set_texture(world, idx, 0, asset);
            }
            // Closing keeps the already applied choice; only Cancel restores.
            open(tool, world, env, PickTarget::Diffuse);
            tool.preview_texture(world, env, Uuid::from_u128(15));
            tool.ui.picker.open = false;
            frame(&ctx, tool, world, env, 10.0, vec![]);
            for &idx in prims {
                assert_eq!(texture(world, idx, 0), Uuid::from_u128(15));
                set_texture(world, idx, 0, asset);
            }
            // Like the Legacy Viewer, no-copy items require OK instead of a
            // preview. A no-transfer item goes only on objects the agent owns
            // and does not sell: elsewhere neither a click nor OK applies it.
            // There a click applies it like OK, and its copy goes into each
            // object's contents once.
            world.inventory.items.get_mut(&item).unwrap().owner_mask = crate::world::inventory::actions::COPY;
            world.inventory.items.get_mut(&item).unwrap().asset_id = Uuid::from_u128(16);
            world.inventory.generation += 1;
            open(tool, world, env, PickTarget::Diffuse);
            let positions = frame(&ctx, tool, world, env, 11.0, vec![]);
            click(&ctx, tool, world, env, 12.0, positions["A texture"]);
            for &idx in prims {
                assert_eq!(texture(world, idx, 0), asset);
            }
            let positions = frame(&ctx, tool, world, env, 13.0, vec![]);
            assert!(positions.contains_key(aurora_i18n::tr!("ui-texture-picker-owner-only")));
            for &idx in prims {
                let o = world.objects.get_mut(idx).unwrap();
                o.update_flags |= crate::ui::context::flags::OBJECT_YOU_OWNER;
                let object = o.full_id;
                tool.props.insert(
                    object,
                    aurora_net::build::ObjectProps {
                        object_id: object,
                        full: true,
                        ..Default::default()
                    },
                );
                tool.contents_ready(world, idx);
                tool.on_task_inventory(world, object, Some(1), Vec::new());
            }
            let positions = frame(&ctx, tool, world, env, 13.5, vec![]);
            tool.out.clear();
            click(&ctx, tool, world, env, 13.75, positions["A texture"]);
            assert!(tool.ui.picker.open, "single click must keep the picker open");
            for &idx in prims {
                assert_eq!(texture(world, idx, 0), Uuid::from_u128(16), "a click applies it");
            }
            let positions = frame(&ctx, tool, world, env, 13.9, vec![]);
            click(&ctx, tool, world, env, 14.0, positions[aurora_i18n::tr!("common-ok")]);
            assert!(!tool.ui.picker.open);
            for &idx in prims {
                assert_eq!(texture(world, idx, 0), Uuid::from_u128(16));
            }
            let copies = tool
                .out
                .iter()
                .filter(|c| matches!(c, aurora_net::NetCommand::Build(BuildCmd::UpdateTaskInventory { .. })))
                .count();
            assert_eq!(copies, prims.len(), "one copy into each object, not one more on OK");
        });
    }
    #[test]
    fn stepping_faces_with_the_material_picker_open_keeps_each_local_mesh_face_material() {
        // #1555: on a local mesh preview, a material chosen face after face
        // (◄ ► with the picker open) was taken back at each change of face.
        fixture(|world, tool, env, prims| {
            let idx = prims[0];
            let o = world.objects.get_mut(idx).unwrap();
            let (key, id) = (o.key, o.full_id);
            let mut volume = o.volume;
            volume.sculpt = Some(aurora_prim::params::SculptParams {
                texture: Uuid::from_u128(0x1555),
                sculpt_type: aurora_prim::params::LL_SCULPT_TYPE_MESH,
            });
            o.render.local_volume = Some(Box::new(volume));
            tool.face_counts.insert(id, 8);
            tool.selection.truncate(1);
            tool.faces.clear();
            tool.faces.insert(key, vec![5]);
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let material = Uuid::from_u128(0x1555_0001);
            let fourth = BuildTool::gltf_asset(world, idx, 4);
            open(tool, world, env, PickTarget::PbrMaterial);
            for face in 5..8u8 {
                tool.faces.insert(key, vec![face]);
                frame(&ctx, tool, world, env, face as f64, vec![]);
                assert!(tool.ui.picker.open, "a change of face keeps the picker open");
                if face > 5 {
                    assert_eq!(
                        tool.ui.picker.shown(),
                        BuildTool::gltf_asset(world, idx, face),
                        "the picker shows the new face's material"
                    );
                }
                tool.preview_texture(world, env, material);
            }
            for face in 5..8u8 {
                assert_eq!(BuildTool::gltf_asset(world, idx, face), Some(material));
            }
            // Back on a done face, the picker shows its material.
            tool.faces.insert(key, vec![5]);
            frame(&ctx, tool, world, env, 9.0, vec![]);
            assert_eq!(tool.ui.picker.shown(), Some(material));
            // Cancel restores only the faces selected since the last change.
            tool.faces.insert(key, vec![4]);
            frame(&ctx, tool, world, env, 10.0, vec![]);
            tool.preview_texture(world, env, material);
            tool.cancel_texture_picker(world, env);
            assert_eq!(BuildTool::gltf_asset(world, idx, 4), fourth);
            for face in 5..8u8 {
                assert_eq!(BuildTool::gltf_asset(world, idx, face), Some(material));
            }
            // Nothing left to edit closes the picker without a cancel.
            open(tool, world, env, PickTarget::PbrMaterial);
            tool.preview_texture(world, env, Uuid::from_u128(0x1555_0002));
            tool.selection.clear();
            tool.faces.clear();
            frame(&ctx, tool, world, env, 11.0, vec![]);
            assert!(!tool.ui.picker.open);
            assert_eq!(BuildTool::gltf_asset(world, idx, 4), Some(Uuid::from_u128(0x1555_0002)));
        });
    }

    #[test]
    fn texture_library_surface_drop_preserves_selection_and_other_face_properties() {
        fixture(|world, tool, env, prims| {
            let idx = prims[0];
            let object = world.objects.get_mut(idx).unwrap();
            let mut te = object.te.as_deref().unwrap().clone();
            te.faces[1].color = [0.2, 0.4, 0.6, 0.8];
            te.faces[1].scale_s = 2.7;
            te.faces[1].offset_t = 0.21;
            te.faces[1].glow = 0.1;
            let mut expected = te.clone();
            let asset = Uuid::from_u128(906);
            expected.faces[1].texture = asset;
            object.te = Some(Arc::new(te));
            let selection = tool.selection.clone();
            let faces = tool.faces.clone();
            let other = world.objects.get(prims[1]).unwrap().te.clone();
            tool.apply_inventory_surface(world, env, idx, &[1], asset, false, false);
            assert_eq!(world.objects.get(idx).unwrap().te.as_deref(), Some(&expected));
            assert_eq!(world.objects.get(prims[1]).unwrap().te, other);
            assert_eq!(tool.selection, selection);
            assert_eq!(tool.faces, faces);
            assert!(!tool.out.is_empty(), "the face edit must enqueue a simulator update");
            let count = tool.num_faces(world, idx);
            let all: Vec<_> = (0..count).map(|i| i as u8).collect();
            tool.apply_inventory_surface(world, env, idx, &all, asset, false, false);
            assert!(
                world
                    .objects
                    .get(idx)
                    .unwrap()
                    .te
                    .as_ref()
                    .unwrap()
                    .faces
                    .iter()
                    .take(count)
                    .all(|f| f.texture == asset)
            );
        });
    }

    #[test]
    fn texture_library_pbr_texture_drop_keeps_other_maps_and_alt_clears_the_material() {
        fixture(|world, tool, env, prims| {
            let idx = prims[0];
            let asset = Uuid::from_u128(907);
            let map = Uuid::from_u128(908);
            tool.apply_inventory_surface(world, env, idx, &[1], asset, true, false);
            let mut over = BuildTool::gltf_override(world, idx, 1);
            over.textures[1] = Uuid::from_u128(909);
            over.roughness_factor = Some(0.25);
            tool.gltf_update(
                world,
                vec![crate::build::materials::GltfUpdate {
                    object: idx,
                    face: 1,
                    asset: None,
                    over: Some(over.clone()),
                }],
            );
            tool.apply_inventory_surface(world, env, idx, &[1], map, false, false);
            assert_eq!(BuildTool::gltf_asset(world, idx, 1), Some(asset));
            over.textures[0] = map;
            assert_eq!(BuildTool::gltf_override(world, idx, 1), over);
            assert_ne!(texture(world, idx, 1), map);
            tool.apply_inventory_surface(world, env, idx, &[1], map, false, true);
            assert_eq!(BuildTool::gltf_asset(world, idx, 1), None);
            assert_eq!(BuildTool::gltf_override(world, idx, 1), Default::default());
            assert_eq!(texture(world, idx, 1), map);
            assert_eq!(BuildTool::gltf_asset(world, idx, 0), None);
        });
    }

    #[test]
    fn blinn_phong_surface_drop_keeps_pbr_and_other_faces_unchanged() {
        fixture(|world, tool, env, prims| {
            let idx = prims[0];
            let material = Uuid::from_u128(1907);
            let map = Uuid::from_u128(1908);
            tool.apply_inventory_surface(world, env, idx, &[1], material, true, false);
            let original = BuildTool::gltf_override(world, idx, 1);
            let other = texture(world, idx, 0);
            world.objects.set_blinn_phong_preview(idx, true);
            tool.out.clear();
            tool.apply_inventory_surface(world, env, idx, &[1], map, false, false);
            assert_eq!(texture(world, idx, 1), map);
            assert_eq!(texture(world, idx, 0), other);
            assert_eq!(BuildTool::gltf_asset(world, idx, 1), Some(material));
            assert_eq!(BuildTool::gltf_override(world, idx, 1), original);
            assert!(!tool.out.iter().any(
                |cmd| matches!(cmd, aurora_net::NetCommand::Build(crate::build::BuildCmd::Cap { cap, .. }) if cap == "ModifyMaterialParams")
            ));

            world.objects.set_blinn_phong_preview(idx, false);
            let pbr_map = Uuid::from_u128(1909);
            tool.apply_inventory_surface(world, env, idx, &[1], pbr_map, false, false);
            assert_eq!(texture(world, idx, 1), map);
            assert_eq!(BuildTool::gltf_override(world, idx, 1).textures[0], pbr_map);
            world.objects.set_blinn_phong_preview(idx, true);
            tool.apply_inventory_surface(world, env, idx, &[1], pbr_map, false, true);
            assert_eq!(BuildTool::gltf_asset(world, idx, 1), None);
            assert_eq!(texture(world, idx, 1), pbr_map);
        });
    }

    #[test]
    fn a_blinn_phong_preview_face_does_not_divert_a_drop_on_another_face() {
        fixture(|world, tool, env, prims| {
            let idx = prims[0];
            let material = Uuid::from_u128(1910);
            let map = Uuid::from_u128(1911);
            tool.apply_inventory_surface(world, env, idx, &[1], material, true, false);
            let diffuse = texture(world, idx, 1);
            // Face 0 alone is shown in Blinn-Phong (#4467): a texture dropped
            // on face 1 still goes into its PBR override, not on the diffuse.
            world.objects.set_blinn_phong_faces(idx, 1 << 0, true);
            tool.apply_inventory_surface(world, env, idx, &[1], map, false, false);
            assert_eq!(BuildTool::gltf_override(world, idx, 1).textures[0], map);
            assert_eq!(texture(world, idx, 1), diffuse);
            assert!(world.objects.get(idx).unwrap().is_blinn_phong_preview(0));
            assert!(!world.objects.get(idx).unwrap().is_blinn_phong_preview(1));
        });
    }

    #[test]
    fn texture_library_drop_rejects_unmodifiable_objects_and_invalid_faces() {
        fixture(|world, tool, env, prims| {
            let idx = prims[0];
            let original = world.objects.get(idx).unwrap().te.clone();
            tool.out.clear();
            tool.apply_inventory_surface(
                world,
                env,
                idx,
                &[tool.num_faces(world, idx) as u8, u8::MAX],
                Uuid::from_u128(910),
                false,
                false,
            );
            assert_eq!(world.objects.get(idx).unwrap().te, original);
            assert!(tool.out.is_empty());
            world.objects.get_mut(idx).unwrap().owner_id = Uuid::from_u128(911);
            world.objects.get_mut(idx).unwrap().update_flags &= !crate::ui::context::flags::OBJECT_MODIFY;
            tool.apply_inventory_surface(world, env, idx, &[0], Uuid::from_u128(910), true, false);
            assert_eq!(world.objects.get(idx).unwrap().te, original);
            assert!(tool.out.is_empty());
        });
    }
    #[test]
    fn texture_library_click_targets_only_the_editable_selected_faces() {
        fixture(|world, tool, env, prims| {
            tool.open = true;
            tool.tool = crate::build::Tool::Edit;
            tool.edit_mode = crate::build::EditMode::Face;
            let first = world.objects.get(prims[0]).unwrap().key;
            tool.faces.insert(first, vec![1, 1, u8::MAX]);
            for material in [false, true] {
                let before: Vec<_> = prims.iter().map(|idx| world.objects.get(*idx).unwrap().te.clone()).collect();
                let selection = tool.selection.clone();
                let faces = tool.faces.clone();
                let targets = tool.inventory_surface_selection(world);
                assert_eq!(targets.len(), 2);
                assert!(targets.contains(&(prims[0], vec![1])));
                assert!(targets.contains(&(prims[1], vec![0])));
                let asset = Uuid::from_u128(if material { 920 } else { 921 });
                for (idx, faces) in targets {
                    tool.apply_inventory_surface(world, env, idx, &faces, asset, material, false);
                }
                for (n, &idx) in prims.iter().enumerate() {
                    let face = if n == 0 { 1 } else { 0 };
                    if material {
                        assert_eq!(BuildTool::gltf_asset(world, idx, face), Some(asset));
                    } else {
                        assert_eq!(texture(world, idx, face as usize), asset);
                    }
                    let other = if face == 0 { 1 } else { 0 };
                    assert_eq!(
                        world.objects.get(idx).unwrap().te.as_ref().unwrap().faces[other],
                        before[n].as_ref().unwrap().faces[other]
                    );
                }
                assert_eq!(tool.selection, selection);
                assert_eq!(tool.faces, faces);
            }
            world.objects.get_mut(prims[1]).unwrap().owner_id = Uuid::from_u128(922);
            world.objects.get_mut(prims[1]).unwrap().update_flags &= !crate::ui::context::flags::OBJECT_MODIFY;
            assert_eq!(tool.inventory_surface_selection(world), vec![(prims[0], vec![1])]);
            tool.open = false;
            assert!(tool.inventory_surface_selection(world).is_empty());
            tool.open = true;
            tool.tool = crate::build::Tool::Create;
            assert!(tool.inventory_surface_selection(world).is_empty());
        });
    }

    #[test]
    fn shared_objects_accept_inventory_and_library_surfaces_and_recheck_revoked_rights() {
        fixture(|world, tool, env, prims| {
            use crate::ui::context::flags::OBJECT_MODIFY;
            use aurora_net::build::{ObjectProps, perm};
            tool.open = true;
            tool.tool = crate::build::Tool::Edit;
            for &idx in prims {
                let object = world.objects.get_mut(idx).unwrap();
                object.owner_id = Uuid::from_u128(940);
                tool.props.insert(
                    object.full_id,
                    ObjectProps {
                        owner_id: object.owner_id,
                        owner_mask: perm::MODIFY,
                        ..Default::default()
                    },
                );
            }
            assert_eq!(tool.inventory_surface_selection(world).len(), 2);
            let idx = prims[0];
            tool.out.clear();
            tool.apply_inventory_surface(world, env, idx, &[0], Uuid::from_u128(941), false, false);
            assert_eq!(texture(world, idx, 0), Uuid::from_u128(941));
            tool.apply_inventory_surface(world, env, idx, &[0], Uuid::from_u128(942), true, false);
            assert_eq!(BuildTool::gltf_asset(world, idx, 0), Some(Uuid::from_u128(942)));
            assert!(
                tool.out
                    .iter()
                    .any(|cmd| matches!(cmd, aurora_net::NetCommand::Build(BuildCmd::SetTextures { .. })))
            );
            assert!(
                tool.out
                    .iter()
                    .any(|cmd| matches!(cmd, aurora_net::NetCommand::Build(BuildCmd::Cap { cap, .. }) if cap == "ModifyMaterialParams"))
            );
            world.objects.get_mut(idx).unwrap().update_flags &= !OBJECT_MODIFY;
            tool.out.clear();
            tool.apply_inventory_surface(world, env, idx, &[0], Uuid::from_u128(943), false, false);
            tool.apply_inventory_surface(world, env, idx, &[0], Uuid::from_u128(944), true, false);
            assert!(tool.out.is_empty());
            assert_eq!(texture(world, idx, 0), Uuid::from_u128(941));
            assert_eq!(BuildTool::gltf_asset(world, idx, 0), Some(Uuid::from_u128(942)));
            assert_eq!(tool.inventory_surface_selection(world), vec![(prims[1], vec![0])]);
        });
    }

    #[test]
    fn texture_library_commit_keeps_preceding_picker_edits_and_finishes_its_session() {
        fixture(|world, tool, env, prims| {
            open(tool, world, env, PickTarget::Diffuse);
            tool.preview_texture(world, env, Uuid::from_u128(923));
            tool.apply_inventory_surface(world, env, prims[0], &[0], Uuid::from_u128(924), false, false);
            assert!(!tool.ui.picker.open);
            assert!(tool.ui.texture_edit.is_none());
            tool.cancel_texture_picker(world, env);
            assert_eq!(texture(world, prims[0], 0), Uuid::from_u128(924));
            assert_eq!(texture(world, prims[1], 0), Uuid::from_u128(923));
        });
    }
}
