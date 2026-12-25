// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llgltfmateriallist.cpp, newview/llgltfmateriallist.h,
//   newview/llmaterialmgr.cpp, newview/llmaterialmgr.h,
//   newview/llselectmgr.cpp, newview/llselectmgr.h,
//   newview/llviewerobject.cpp, newview/llviewerobject.h,
//   newview/llviewerregion.cpp, newview/llviewerregion.h,
//   newview/llvovolume.cpp, newview/llvovolume.h
//     Copyright (C) 2010-2022, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Materials and media of the selected faces: GLTF materials and their
//! overrides (ModifyMaterialParams, LLGLTFMaterialList::queueApply /
//! queueModify), Blinn-Phong normal / specular maps (RenderMaterials PUT,
//! LLMaterialMgr::put / remove) and media on a prim (ObjectMedia UPDATE,
//! LLVOVolume::sendMediaDataUpdate). Originally LGPL 2.1 sources.

use super::BuildTool;
use super::edits::CapPurpose;
use crate::media::entry::ObjectMediaData;
use crate::scene::Scene;
use crate::scene::legacy_mat::{self, LegacyMaterial};
use crate::world::World;
use aurora_assets::material::PbrOverride;
use aurora_llsd::{Llsd, llsd_map};
use aurora_net::RegionHandle;
use std::collections::HashMap;
use std::sync::Arc;
use uuid::Uuid;

/// LLGLTFMaterialList MAX_TASK_UPDATES.
const MAX_TASK_UPDATES: usize = 255;
/// MF_HAS_MEDIA bit of the TE media byte.
pub const MF_HAS_MEDIA: u8 = 0x01;

/// One ModifyMaterialParams entry.
#[derive(Debug, Clone)]
pub struct GltfUpdate {
    pub object: usize,
    pub face: u8,
    /// Apply this material asset (null: remove the material).
    pub asset: Option<Uuid>,
    /// Override, `None` = clear the overrides ("").
    pub over: Option<PbrOverride>,
}

impl BuildTool {
    /// POST ModifyMaterialParams and echo the change locally (render
    /// material ids of the ExtraParams, overrides).
    pub fn gltf_update(&mut self, world: &mut World, updates: Vec<GltfUpdate>) {
        let mut by_region: HashMap<RegionHandle, Vec<Llsd>> = HashMap::new();
        for u in updates {
            if !world.rlva_can_edit(u.object) {
                continue;
            }
            let Some(o) = world.objects.get_mut(u.object) else { continue };
            let json = u.over.as_ref().map(|o| o.to_gltf_json()).unwrap_or_default();
            let mut e = llsd_map! {
                "object_id" => o.full_id,
                "side" => u.face as i32,
                "gltf_json" => json,
            };
            if let Some(a) = u.asset {
                e.insert("asset_id", a);
                // LLViewerObject::setRenderMaterialID: the local params first
                o.extra.render_materials.retain(|(f, _)| *f != u.face);
                if !a.is_nil() {
                    o.extra.render_materials.push((u.face, a));
                }
            }
            o.material_dirty = true;
            o.render.needs_records = true;
            let key = o.key;
            let mut list: Vec<(u8, PbrOverride)> = world.gltf_overrides.get(&key).map(|v| v.to_vec()).unwrap_or_default();
            list.retain(|(f, _)| *f != u.face);
            if let Some(ov) = u.over {
                list.push((u.face, ov));
            }
            world.gltf_overrides.insert(key, Arc::from(list));
            by_region.entry(key.region).or_default().push(e);
        }
        for (handle, list) in by_region {
            for chunk in list.chunks(MAX_TASK_UPDATES) {
                self.cap(
                    handle,
                    "ModifyMaterialParams",
                    false,
                    Llsd::Array(chunk.to_vec()),
                    CapPurpose::GltfMaterials,
                );
            }
        }
    }

    /// The override of one face (default: none).
    pub fn gltf_override(world: &World, idx: usize, face: u8) -> PbrOverride {
        world
            .objects
            .get(idx)
            .and_then(|o| world.gltf_overrides.get(&o.key))
            .and_then(|l| l.iter().find(|(f, _)| *f == face).map(|(_, o)| o.clone()))
            .unwrap_or_default()
    }

    /// The GLTF material asset of one face (None: Blinn-Phong).
    pub fn gltf_asset(world: &World, idx: usize, face: u8) -> Option<Uuid> {
        world
            .objects
            .get(idx)?
            .extra
            .render_materials
            .iter()
            .find(|(f, _)| *f == face || *f == u8::MAX)
            .map(|(_, id)| *id)
            .filter(|id| !id.is_nil())
    }

    /// RenderMaterials PUT of the Blinn-Phong maps of some faces
    /// (`None`: no material). The simulator answers with new material ids
    /// in the texture entries: until then each material counts as its face's
    /// own (`legacy_pending`), so that a change made right after it starts from
    /// it, not from the one before. A refusal ends that
    /// (`on_legacy_put_reply`).
    pub fn legacy_put(&mut self, world: &World, faces: Vec<(usize, u8, Option<LegacyMaterial>)>) {
        let mut by_region: HashMap<RegionHandle, Vec<(Uuid, (u8, u32, Option<LegacyMaterial>))>> = HashMap::new();
        for (idx, face, m) in faces {
            if !world.rlva_can_edit(idx) {
                continue;
            }
            let Some(o) = world.objects.get(idx) else { continue };
            if let Some(te) = o.te.as_ref().and_then(|te| te.faces.get(face as usize)) {
                self.ui.legacy_pending.insert((o.full_id, face), (te.material_id, m.clone()));
            }
            by_region
                .entry(o.key.region)
                .or_default()
                .push((o.full_id, (face, o.key.local_id, m)));
        }
        for (handle, list) in by_region {
            // getMaxMaterialsPerTransaction default
            for chunk in list.chunks(50) {
                let (objects, puts): (Vec<_>, Vec<_>) = chunk.iter().cloned().unzip();
                let faces: Vec<_> = objects.into_iter().zip(puts.iter().map(|(face, ..)| *face)).collect();
                let tag = self.cap(
                    handle,
                    "RenderMaterials",
                    true,
                    legacy_mat::put_body(&puts),
                    CapPurpose::LegacyMaterials(faces.clone()),
                );
                for face in faces {
                    let requests = self.ui.legacy_requests.entry(face).or_default();
                    requests.tags.retain(|tag| self.caps.contains_key(tag));
                    requests.tags.push(tag);
                    if requests.ids.len() > 8 {
                        requests.ids.remove(0);
                    }
                    (requests.answered, requests.failed) = (None, false);
                }
            }
        }
    }

    /// Answer to a `legacy_put`. Refused, the faces still have the material
    /// they had: the one sent no longer counts, unless another was sent for
    /// the face since. A face with a new material id keeps it until that
    /// material is loaded: an answer can be lost after the region stored it. Out
    /// of view, an object comes back with what the region has. Accepted, the
    /// answer names each face's new material id.
    pub(super) fn on_legacy_put_reply(&mut self, world: &World, tag: u64, faces: &[(Uuid, u8)], result: Result<Llsd, String>) {
        let stored = result.as_ref().map(legacy_mat::stored_ids).unwrap_or_default();
        if result.is_ok() {
            log::debug!("materials stored: the answer names {} of {} faces", stored.len(), faces.len());
        }
        for face in faces {
            let object = world.objects.index_of_uuid(&face.0).and_then(|idx| world.objects.get(idx));
            let new_id = object.and_then(|object| stored.get(&(object.key.local_id, face.1)).copied());
            let id = object
                .and_then(|object| object.te.as_ref()?.faces.get(face.1 as usize))
                .map(|te| te.material_id);
            let replaced = |sent_for: Uuid| id.is_some_and(|id| id != sent_for);
            // (while a colour is being tried, an edit sent before it waits here)
            if let Some((sent, Some(requests))) = self.ui.before_preview.get_mut(face)
                && requests.answer(tag, new_id, result.is_ok())
                && result.is_err()
            {
                sent.take_if(|(sent_for, _)| !replaced(*sent_for));
            }
            let Some(requests) = self.ui.legacy_requests.get_mut(face) else {
                continue;
            };
            if requests.answer(tag, new_id, result.is_ok())
                && result.is_err()
                && self.ui.legacy_pending.get(face).is_some_and(|(sent_for, _)| !replaced(*sent_for))
            {
                self.ui.legacy_pending.remove(face);
            }
        }
        if let Err(e) = result {
            self.status = aurora_i18n::tr!("build-materials-send-failed", e = e.to_string());
        }
    }

    /// Send the materials of a prim whose texture repeats a stretch changed
    /// (LLSelectMgr::adjustTexturesByScale): the Blinn-Phong normal and
    /// specular repeats track the diffuse ones, and the glTF override carries
    /// the transforms `Manip` already applied locally. Only the faces the
    /// stretch corrects are sent: planar ones with "Stretch Textures" on, the
    /// others with it off.
    pub fn send_stretch_materials(&mut self, world: &mut World, scene: Option<&Scene>, idx: usize, stretch: bool) {
        let Some(o) = world.objects.get(idx) else { return };
        let Some(te) = o.te.clone() else { return };
        let id = o.full_id;
        let mut puts = Vec::new();
        let mut gltf = Vec::new();
        for (face, tf) in te.faces.iter().enumerate() {
            if tf.planar() != stretch {
                continue;
            }
            let face = face as u8;
            if Self::gltf_asset(world, idx, face).is_some() {
                gltf.push(GltfUpdate {
                    object: idx,
                    face,
                    asset: None,
                    over: Some(Self::gltf_override(world, idx, face)),
                });
                continue;
            }
            if tf.material_id.is_nil() {
                continue;
            }
            if scene.is_some_and(|scene| self.material_unsure(scene, world, idx, face, tf)) {
                self.say_material_left();
                continue;
            }
            // (one sent for a material the face had before is not the face's
            // own, also when the region does not know the one it has now)
            let sent = self.ui.legacy_pending.get(&(id, face)).filter(|(old, _)| *old == tf.material_id);
            let current = match sent {
                Some((_, m)) => m.clone(),
                None => scene.and_then(|s| s.legacy_mats.peek(&tf.material_id)).map(|m| (*m).clone()),
            };
            let Some(mut m) = current else { continue };
            let st = [tf.scale_s, tf.scale_t];
            if m.normal_st[..2] == st && m.specular_st[..2] == st {
                continue;
            }
            m.normal_st[..2].copy_from_slice(&st);
            m.specular_st[..2].copy_from_slice(&st);
            self.ui.legacy_pending.insert((id, face), (tf.material_id, Some(m.clone())));
            puts.push((idx, face, Some(m)));
        }
        self.legacy_put(world, puts);
        if !gltf.is_empty() {
            self.gltf_update(world, gltf);
        }
    }

    /// ObjectMedia GET for an object of the selection.
    pub fn media_get(&mut self, world: &World, idx: usize) {
        let Some(o) = world.objects.get(idx) else { return };
        let body = llsd_map! { "verb" => "GET", "object_id" => o.full_id };
        let (handle, id) = (o.key.region, o.full_id);
        let announced = crate::media::entry::media_version(&o.media_url).unwrap_or(0);
        self.cap(handle, "ObjectMedia", false, body, CapPurpose::MediaGet(id, announced));
    }

    /// ObjectMedia UPDATE with every face's entry (LLVOVolume::sendMediaDataUpdate).
    pub fn media_update(&mut self, world: &World, idx: usize, data: &ObjectMediaData) {
        if !world.rlva_can_edit(idx) {
            return;
        }
        let Some(o) = world.objects.get(idx) else { return };
        let faces: Vec<Llsd> = data
            .faces
            .iter()
            .map(|f| match f {
                Some(e) => e.to_llsd(),
                None => Llsd::Undef,
            })
            .collect();
        let body = llsd_map! {
            "verb" => "UPDATE",
            "object_id" => o.full_id,
            "object_media_data" => Llsd::Array(faces),
        };
        let (handle, purpose) = (o.key.region, CapPurpose::MediaUpdate(o.full_id, data.version));
        self.cap(handle, "ObjectMedia", false, body, purpose);
    }

    /// Answers of the requests of this module.
    pub(super) fn on_media_reply(&mut self, world: &mut World, purpose: CapPurpose, result: Result<Llsd, String>) {
        match (purpose, result) {
            (CapPurpose::MediaGet(id, announced), Ok(v)) => {
                if let Ok(mut d) = crate::media::entry::parse_get_response(&v, id) {
                    if d.version == 0 {
                        // (an answer without a version: the object's when
                        // it was asked, not one announced since)
                        d.version = announced;
                    }
                    // only newer data (LLVOVolume::updateObjectMediaData): the
                    // same version may be an answer older than our own change
                    if self.ui.media_data.get(&id).is_none_or(|ours| ours.version < d.version) {
                        self.ui.media_data.insert(id, d);
                    }
                }
            }
            (CapPurpose::GltfMaterials, Ok(v)) if v.has("success") && !v.get("success").as_bool() => {
                self.status = aurora_i18n::tr!(
                    "build-materials-material-rejected",
                    value0 = v.get("message").to_string_value().to_string()
                );
            }
            (CapPurpose::MediaUpdate(id, version), Err(e)) => {
                self.status = aurora_i18n::tr!("build-materials-send-failed", e = e.to_string());
                // what was shown ahead of the answer is given up, unless a
                // later change of ours took its place, and the object's own
                // media are asked for
                if self.ui.media_data.get(&id).is_some_and(|ours| ours.version == version) {
                    self.ui.media_data.remove(&id);
                    self.ui.media_refused.push((id, version));
                    if let Some(idx) = world.objects.index_of_uuid(&id) {
                        self.media_get(world, idx);
                    }
                }
            }
            (CapPurpose::GltfMaterials, Err(e)) => {
                self.status = aurora_i18n::tr!("build-materials-send-failed", e = e.to_string());
            }
            _ => {}
        }
    }

    /// Media data of an object: ours (just sent / fetched for the panel) or
    /// the media manager's, whichever has the higher version: the manager
    /// follows the object's (LLVOVolume::updateObjectMediaData,
    /// indra/newview/llvovolume.cpp), changed by a script or another
    /// resident since.
    pub fn object_media<'a>(&'a self, media: &'a crate::media::MediaManager, id: &Uuid) -> Option<&'a ObjectMediaData> {
        match (self.ui.media_data.get(id), media.object_media(id)) {
            (Some(ours), Some(followed)) if ours.version > followed.version => Some(ours),
            (ours, followed) => followed.or(ours),
        }
    }
}
